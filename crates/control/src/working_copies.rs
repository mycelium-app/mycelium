use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::find_owned;
use axum::Json;
use axum::extract::{Path, State};
use chrono::{DateTime, Utc};
use mycelium_proto::conversation::EventKind;
use mycelium_proto::link::{ControlToNode, GitCommand, MAX_MESSAGE_BYTES, SyncSettings};
use mycelium_proto::stream::StreamMessage;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use uuid::Uuid;

pub struct WorkingCopy {
    pub node_id: Uuid,
    pub copy: Value,
    pub taken_at: DateTime<Utc>,
}

pub struct WorkingCopyQueue {
    parts: HashMap<Uuid, String>,
    waiting: mpsc::UnboundedSender<(Uuid, Value)>,
    saving: JoinHandle<()>,
}

impl WorkingCopyQueue {
    pub fn start(state: &AppState, node_id: Uuid) -> WorkingCopyQueue {
        let (waiting, mut copies) = mpsc::unbounded_channel::<(Uuid, Value)>();
        let state = state.clone();

        let saving = tokio::spawn(async move {
            while let Some((conversation_id, copy)) = copies.recv().await {
                match store(&state, node_id, conversation_id, copy).await {
                    Ok(()) => {
                        tokio::spawn(crate::standby::spread(state.clone(), conversation_id));
                    }
                    Err(cause) => tracing::warn!("could not save the working copy of conversation {conversation_id} from node {node_id}: {cause:?}"),
                }
            }
        });

        WorkingCopyQueue { parts: HashMap::new(), waiting, saving }
    }

    pub fn push(&mut self, conversation_id: Uuid, copy: Value) {
        self.parts.remove(&conversation_id);
        let _ = self.waiting.send((conversation_id, copy));
    }

    pub fn push_part(&mut self, conversation_id: Uuid, first: bool, last: bool, data: &str) {
        if first {
            self.parts.insert(conversation_id, String::new());
        }

        let Some(copy) = self.parts.get_mut(&conversation_id) else {
            return;
        };

        if copy.len() + data.len() > MAX_MESSAGE_BYTES {
            tracing::warn!("the working copy of conversation {conversation_id} is over {MAX_MESSAGE_BYTES} bytes, so it is not saved");
            self.parts.remove(&conversation_id);

            return;
        }

        copy.push_str(data);

        if !last {
            return;
        }

        let copy = self.parts.remove(&conversation_id).unwrap_or_default();

        match serde_json::from_str(&copy) {
            Ok(copy) => self.push(conversation_id, copy),
            Err(cause) => tracing::warn!("the working copy of conversation {conversation_id} is unreadable: {cause}"),
        }
    }

    pub async fn finish(self) {
        drop(self.waiting);
        let _ = self.saving.await;
    }
}

pub async fn store(state: &AppState, node_id: Uuid, conversation_id: Uuid, copy: Value) -> ApiResult<()> {
    if let Some(paused) = copy.get("paused") {
        sqlx::query(
            "insert into sync_pauses (conversation_id, node_id, paused) select id, node_id, $3 from conversations where id = $1 and node_id = $2
             on conflict (conversation_id) do update set node_id = excluded.node_id, paused = excluded.paused, paused_at = case when sync_pauses.node_id = excluded.node_id then sync_pauses.paused_at else now() end",
        )
        .bind(conversation_id)
        .bind(node_id)
        .bind(paused)
        .execute(&state.pool)
        .await?;

        return Ok(());
    }

    sqlx::query("delete from sync_pauses where conversation_id = $1").bind(conversation_id).execute(&state.pool).await?;
    sqlx::query(
        "insert into working_copies (conversation_id, node_id, copy, summary, taken_at)
         select id, node_id, $3, ($3 - array['patch', 'bundle']) || jsonb_build_object('change_bytes', (coalesce(octet_length($3->>'patch'), 0) + coalesce(octet_length($3->>'bundle'), 0))::bigint * 3 / 4), now() from conversations where id = $1 and node_id = $2
         on conflict (conversation_id) do update set node_id = excluded.node_id, copy = excluded.copy, summary = excluded.summary, taken_at = excluded.taken_at",
    )
    .bind(conversation_id)
    .bind(node_id)
    .bind(copy)
    .execute(&state.pool)
    .await?;

    Ok(())
}

pub async fn leave_behind(state: &AppState, node_id: Uuid, conversation_id: Uuid, branch: String, changed_files: u64, base: Option<String>, patch: Option<String>) -> ApiResult<()> {
    let stored = sqlx::query("insert into left_behind (conversation_id, node_id, branch, changed_files, base, patch) values ($1, $2, $3, $4, $5, $6) on conflict (conversation_id, branch) do nothing")
        .bind(conversation_id)
        .bind(node_id)
        .bind(&branch)
        .bind(changed_files as i64)
        .bind(&base)
        .bind(&patch)
        .execute(&state.pool)
        .await?;

    if let (1, Some(base), Some(patch)) = (stored.rows_affected(), base, patch) {
        tokio::spawn(keep_left_behind(state.clone(), node_id, conversation_id, branch, changed_files, base, patch));
    }

    Ok(())
}

async fn keep_left_behind(state: AppState, from_node_id: Uuid, conversation_id: Uuid, branch: String, changed_files: u64, base: String, patch: String) {
    let kept = async {
        let (owner, node_id, cwd) = sqlx::query_as::<_, (Uuid, Uuid, String)>("select owner, node_id, cwd from conversations where id = $1").bind(conversation_id).fetch_one(&state.pool).await?;
        let commit = match crate::git::relay(&state, node_id, cwd, GitCommand::KeepLeftBehind { branch: branch.clone(), base, patch }).await {
            Ok(kept) => kept["commit"].as_str().map(str::to_string),
            Err(error) => {
                tracing::warn!("could not keep the changes left behind for conversation {conversation_id} on node {node_id}: {}", error.message());
                None
            }
        };
        let (left_at, from_node_name) = sqlx::query_as::<_, (DateTime<Utc>, String)>("update left_behind l set commit = $3 from nodes n where l.conversation_id = $1 and l.branch = $2 and n.id = l.node_id returning l.left_at, n.name")
            .bind(conversation_id)
            .bind(&branch)
            .bind(&commit)
            .fetch_one(&state.pool)
            .await?;
        let copied_at = sqlx::query_scalar::<_, Option<DateTime<Utc>>>("select max(copied_at) from handovers where conversation_id = $1 and from_node_id = $2").bind(conversation_id).bind(from_node_id).fetch_one(&state.pool).await?;
        let payload = json!({"from_node_id": from_node_id, "from_node_name": from_node_name, "branch": branch, "changed_files": changed_files, "left_at": left_at, "copied_at": copied_at, "commit": commit});
        let mut tx = state.pool.begin().await?;
        let event = crate::store::append_event(&mut tx, conversation_id, EventKind::LeftBehind, &payload, None).await?;
        tx.commit().await?;

        Ok::<_, sqlx::Error>(event.map(|event| (owner, event)))
    };

    match kept.await {
        Ok(Some((owner, event))) => state.publish(Some(owner), StreamMessage::Event(event)),
        Ok(None) => {}
        Err(error) => tracing::warn!("could not record the changes left behind for conversation {conversation_id}: {error}"),
    }
}

#[derive(Deserialize)]
pub struct ApplyLeftBehindRequest {
    branch: String,
}

pub async fn apply_left_behind(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<ApplyLeftBehindRequest>) -> ApiResult<Json<Value>> {
    let conversation = find_owned(&state.pool, id, user.id).await?;
    let commit = sqlx::query_scalar::<_, Option<String>>("select commit from left_behind where conversation_id = $1 and branch = $2").bind(id).bind(&request.branch).fetch_optional(&state.pool).await?;
    let Some(Some(commit)) = commit else {
        return Err(ApiError::conflict("left_behind_not_here", "These changes are not on this conversation's node. Apply them on the node they were left on."));
    };
    let applied = crate::git::relay(&state, conversation.node_id, conversation.cwd, GitCommand::ApplyLeftBehind { commit }).await?;

    Ok(Json(json!({"applied_files": applied["applied_files"]})))
}

pub async fn load(state: &AppState, conversation_id: Uuid) -> ApiResult<Option<WorkingCopy>> {
    let row = sqlx::query_as::<_, (Uuid, Value, DateTime<Utc>)>("select node_id, copy, taken_at from working_copies where conversation_id = $1").bind(conversation_id).fetch_optional(&state.pool).await?;

    Ok(row.map(|(node_id, copy, taken_at)| WorkingCopy { node_id, copy, taken_at }))
}

pub async fn list_on_node(State(state): State<AppState>, user: AuthUser, Path(node_id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let conversations = sqlx::query_as::<_, (Uuid, String, Option<DateTime<Utc>>, i64, i64)>(
        "select c.id, c.title, w.taken_at, coalesce((w.summary -> 'transcript' ->> 'bytes')::bigint, 0), coalesce((w.summary ->> 'change_bytes')::bigint, 0) from conversations c
         left join working_copies w on w.conversation_id = c.id and w.node_id = c.node_id
         where c.node_id = $1 and c.owner = $2 and c.archived_at is null and c.cwd <> ''
         order by w.taken_at desc nulls last, c.title, c.id",
    )
    .bind(node_id)
    .bind(user.id)
    .fetch_all(&state.pool)
    .await?;
    let ids: Vec<Uuid> = conversations.iter().map(|(id, ..)| *id).collect();
    let ready = sqlx::query_as::<_, (Uuid, Uuid, i64, DateTime<Utc>)>("select conversation_id, node_id, bytes, taken_at from standby_copies where conversation_id = any($1) order by taken_at desc, node_id").bind(&ids).fetch_all(&state.pool).await?;
    let listed: Vec<Value> = conversations
        .into_iter()
        .map(|(conversation_id, title, taken_at, transcript_bytes, change_bytes)| {
            let covering: Vec<&(Uuid, Uuid, i64, DateTime<Utc>)> = ready.iter().filter(|(ready_for, _, bytes, _)| taken_at.is_some() && *ready_for == conversation_id && *bytes >= transcript_bytes).collect();
            let goes_to = covering.iter().find(|(_, ready_on, ..)| state.hub.is_online(*ready_on)).map(|(_, ready_on, ..)| *ready_on);
            let ready: Vec<Value> = covering.iter().map(|(_, ready_on, _, ready_at)| json!({"node_id": ready_on, "taken_at": ready_at})).collect();

            json!({"conversation_id": conversation_id, "title": title, "taken_at": taken_at, "goes_to": goes_to, "ready": ready, "bytes": change_bytes + transcript_bytes})
        })
        .collect();

    Ok(Json(Value::Array(listed)))
}

pub async fn get(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    find_owned(&state.pool, id, user.id).await?;
    let paused = sqlx::query_as::<_, (Uuid, Value, DateTime<Utc>)>("select node_id, paused, paused_at from sync_pauses where conversation_id = $1").bind(id).fetch_optional(&state.pool).await?;
    let paused_json = paused.as_ref().map(|(_, paused, at)| json!({"at": at, "bytes": paused["bytes"], "limit": paused["limit"], "largest": paused["largest"]}));
    let Some(copy) = load(&state, id).await? else {
        return Ok(Json(paused.map_or(Value::Null, |(node_id, _, _)| json!({"node_id": node_id, "ready": [], "left_behind": [], "ignored_files": [], "bytes": 0, "paused": paused_json}))));
    };
    let ready = crate::standby::ready(&state, id, copy.copy["transcript"]["bytes"].as_i64().unwrap_or(0)).await?;
    let left_behind = sqlx::query_as::<_, (Uuid, String, i64, DateTime<Utc>, Option<String>)>("select node_id, branch, changed_files, left_at, commit from left_behind where conversation_id = $1 order by left_at desc, branch").bind(id).fetch_all(&state.pool).await?;
    let left_behind: Vec<Value> = left_behind.into_iter().map(|(node_id, branch, changed_files, left_at, commit)| json!({"node_id": node_id, "branch": branch, "changed_files": changed_files, "left_at": left_at, "commit": commit})).collect();

    Ok(Json(json!({"node_id": copy.node_id, "branch": copy.copy["branch"], "head": copy.copy["head"], "changed_files": copy.copy["changed_files"], "taken_at": copy.taken_at, "ready": ready, "left_behind": left_behind, "ignored_files": copy.copy["ignored_files"], "bytes": copy_bytes(&copy.copy), "paused": paused_json})))
}

fn copy_bytes(copy: &Value) -> usize {
    let engine = base64::engine::general_purpose::STANDARD;
    let decoded = |field: &str| copy[field].as_str().and_then(|encoded| base64::Engine::decode(&engine, encoded).ok()).map_or(0, |bytes| bytes.len());

    decoded("patch") + decoded("bundle") + copy["transcript"]["bytes"].as_u64().unwrap_or(0) as usize
}

pub async fn send_sync_settings(state: &AppState, node_id: Uuid, conversation_id: Uuid) -> ApiResult<()> {
    let found = sqlx::query_as::<_, (i64, Vec<String>)>("select p.sync_limit_bytes, p.sync_left_out from conversations c join projects p on p.id = c.project_id where c.id = $1").bind(conversation_id).fetch_optional(&state.pool).await?;
    let sync = found.map_or_else(SyncSettings::default, |(limit_bytes, left_out)| SyncSettings { limit_bytes: limit_bytes as u64, left_out });

    if sync == SyncSettings::default() {
        return Ok(());
    }

    state.hub.send(node_id, ControlToNode::SyncSettings { conversation_id, sync });

    Ok(())
}
