use super::call::{ToolCall, ToolReply};
use crate::error::ApiResult;
use crate::state::AppState;
use serde_json::{Value, json};
use uuid::Uuid;

pub fn definitions() -> Value {
    json!([
        {
            "name": "read_earlier_turns",
            "description": "Read earlier messages of this conversation, including turns from before it moved to this model or account and, for an assistant, its earlier sessions. Search with query, or page back with before.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Words to search for in the earlier messages."},
                    "before": {"type": "integer", "description": "Only messages before this number, as given in the last answer, to page back."},
                    "limit": {"type": "integer", "description": "How many messages to return. Defaults to 10, at most 50."},
                },
            },
        },
    ])
}

pub struct Page {
    pub messages: Vec<(i64, String, String, chrono::DateTime<chrono::Utc>)>,
    pub more: bool,
}

pub fn speaker(kind: &str) -> &'static str {
    if kind == "user_message" { "User" } else { "Agent" }
}

pub async fn page(state: &AppState, conversation_id: Uuid, arguments: &Value) -> ApiResult<Page> {
    let query = arguments.get("query").and_then(Value::as_str).map(str::trim).filter(|query| !query.is_empty());
    let before = arguments.get("before").and_then(Value::as_i64).unwrap_or(i64::MAX);
    let limit = arguments.get("limit").and_then(Value::as_i64).unwrap_or(10).clamp(1, 50);
    let mut messages = sqlx::query_as::<_, (i64, String, String, chrono::DateTime<chrono::Utc>)>(
        "select s.seq, e.kind, s.text, e.created_at from search_entries s join events e on e.conversation_id = s.conversation_id and e.seq = s.seq
         where s.conversation_id = $1 and s.seq < $2 and ($3::text is null or s.tsv @@ websearch_to_tsquery('english', $3))
         order by s.seq desc limit $4",
    )
    .bind(conversation_id)
    .bind(before)
    .bind(query)
    .bind(limit + 1)
    .fetch_all(&state.pool)
    .await?;
    let more = messages.len() as i64 > limit;

    messages.truncate(limit as usize);
    messages.reverse();

    Ok(Page { messages, more })
}

async fn sessions_of(state: &AppState, conversation_id: Uuid) -> ApiResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        "select other.id from conversations c join conversations other on other.id = c.id
             or (c.assistant_id is not null and c.parent_id is null and other.assistant_id = c.assistant_id and other.parent_id is null and other.owner = c.owner and other.created_at <= c.created_at)
         where c.id = $1",
    )
    .bind(conversation_id)
    .fetch_all(&state.pool)
    .await?)
}

pub async fn call(call: ToolCall<'_>) -> ApiResult<ToolReply> {
    let ToolCall { caller, arguments, .. } = call;
    let state = caller.state;
    let Some((conversation_id, _)) = caller.conversation().await? else {
        return Ok(ToolReply::text("There is nothing to read. Earlier turns belong to a conversation, and this call did not come from one.", true));
    };
    let sessions = sessions_of(state, conversation_id).await?;
    let query = arguments.get("query").and_then(Value::as_str).map(str::trim).filter(|query| !query.is_empty());
    let before = arguments.get("before").and_then(Value::as_i64).unwrap_or(i64::MAX);
    let limit = arguments.get("limit").and_then(Value::as_i64).unwrap_or(10).clamp(1, 50);
    let mut messages = sqlx::query_as::<_, (i64, String, String)>(
        "select e.id, e.kind, s.text from search_entries s join events e on e.conversation_id = s.conversation_id and e.seq = s.seq
         where s.conversation_id = any($1) and e.id < $2 and ($3::text is null or s.tsv @@ websearch_to_tsquery('english', $3))
         order by e.id desc limit $4",
    )
    .bind(&sessions)
    .bind(before)
    .bind(query)
    .bind(limit + 1)
    .fetch_all(&state.pool)
    .await?;
    let more = messages.len() as i64 > limit;
    messages.truncate(limit as usize);
    messages.reverse();
    let Some(oldest) = messages.first().map(|(number, _, _)| *number) else {
        return Ok(ToolReply::text("No earlier messages match.", false));
    };
    let mut lines: Vec<String> = messages.iter().map(|(number, kind, text)| format!("#{number} {}: {}", speaker(kind), text.chars().take(4000).collect::<String>())).collect();

    if more {
        lines.push(format!("Call again with before={oldest} for older turns."));
    }

    Ok(ToolReply::text(&lines.join("\n\n"), false))
}
