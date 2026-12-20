use crate::error::ApiResult;
use crate::state::AppState;
use base64::Engine;
use chrono::{DateTime, Utc};
use mycelium_proto::link::ControlToNode;
use serde_json::{Value, json};
use uuid::Uuid;

const CHUNK_BYTES: usize = 192 * 1024;

pub async fn spread(state: AppState, conversation_id: Uuid) {
    if let Err(error) = keep_ready(&state, conversation_id).await {
        tracing::debug!(conversation = %conversation_id, "could not keep the ready copies: {}", error.message());
    }
}

async fn keep_ready(state: &AppState, conversation_id: Uuid) -> ApiResult<()> {
    let Some(copy) = crate::working_copies::load(state, conversation_id).await? else {
        return Ok(());
    };
    let Some(path) = copy.copy["transcript"]["path"].as_str() else {
        return Ok(());
    };
    let held = sqlx::query_as::<_, (Option<Uuid>, Option<String>)>("select project_id, acp_session_id from conversations where id = $1 and node_id = $2").bind(conversation_id).bind(copy.node_id).fetch_optional(&state.pool).await?;
    let Some((project_id, Some(session_id))) = held else {
        return Ok(());
    };
    let Ok(content) = tokio::fs::read(state.config.data_dir.join("transcripts").join(copy.node_id.to_string()).join(path)).await else {
        return Ok(());
    };
    let nodes = sqlx::query_as::<_, (Uuid, Option<String>, Option<i64>)>(
        "select distinct holders.node_id, standby.session_id, standby.bytes from (
             select node_id from project_checkouts where project_id = $2
             union
             select l.node_id from logins l join nodes n on n.id = l.node_id and n.revoked_at is null join conversations c on c.id = $1
             where c.assistant_id is not null and l.agent = c.agent and l.state = 'signed_in' and (c.account is null or l.account = c.account)
         ) holders
         left join standby_copies standby on standby.conversation_id = $1 and standby.node_id = holders.node_id
         where holders.node_id <> $3",
    )
    .bind(conversation_id)
    .bind(project_id)
    .bind(copy.node_id)
    .fetch_all(&state.pool)
    .await?;
    let length = content.len() as i64;

    for (node_id, kept_session, kept_bytes) in nodes {
        let from = match (&kept_session, kept_bytes) {
            (Some(kept_session), Some(kept_bytes)) if *kept_session == session_id && kept_bytes <= length => kept_bytes,
            _ => 0,
        };

        if from == length || !state.hub.is_online(node_id) {
            continue;
        }

        let claimed = sqlx::query(
            "insert into standby_copies (conversation_id, node_id, session_id, bytes, taken_at) values ($1, $2, $3, $4, $5)
             on conflict (conversation_id, node_id) do update set session_id = excluded.session_id, bytes = excluded.bytes, taken_at = excluded.taken_at
             where standby_copies.bytes is not distinct from $6 and standby_copies.session_id is not distinct from $7",
        )
        .bind(conversation_id)
        .bind(node_id)
        .bind(&session_id)
        .bind(length)
        .bind(copy.taken_at)
        .bind(kept_bytes)
        .bind(&kept_session)
        .execute(&state.pool)
        .await?;

        if claimed.rows_affected() == 0 {
            continue;
        }

        let sent = send_chunks(state, node_id, &content, from as usize, |offset, data| ControlToNode::KeepStandby { conversation_id, offset, data });

        if !sent {
            sqlx::query("delete from standby_copies where conversation_id = $1 and node_id = $2").bind(conversation_id).bind(node_id).execute(&state.pool).await?;
        }
    }

    Ok(())
}

pub async fn take(state: &AppState, conversation_id: Uuid, node_id: Uuid, session_id: &str) -> ApiResult<Option<i64>> {
    let kept = sqlx::query_scalar::<_, i64>("delete from standby_copies where conversation_id = $1 and node_id = $2 and session_id = $3 returning bytes").bind(conversation_id).bind(node_id).bind(session_id).fetch_optional(&state.pool).await?;

    Ok(kept)
}

pub async fn ready(state: &AppState, conversation_id: Uuid, transcript_bytes: i64) -> ApiResult<Vec<Value>> {
    let rows = sqlx::query_as::<_, (Uuid, DateTime<Utc>)>("select node_id, taken_at from standby_copies where conversation_id = $1 and bytes >= $2 order by taken_at desc, node_id").bind(conversation_id).bind(transcript_bytes).fetch_all(&state.pool).await?;

    Ok(rows.into_iter().map(|(node_id, taken_at)| json!({"node_id": node_id, "taken_at": taken_at})).collect())
}

pub fn send_chunks(state: &AppState, node_id: Uuid, content: &[u8], from: usize, message: impl Fn(i64, String) -> ControlToNode) -> bool {
    let engine = base64::engine::general_purpose::STANDARD;
    let mut offset = from;

    loop {
        let end = (offset + CHUNK_BYTES).min(content.len());

        if !state.hub.send(node_id, message(offset as i64, engine.encode(&content[offset..end]))) {
            return false;
        }

        offset = end;

        if offset >= content.len() {
            return true;
        }
    }
}
