use super::tool_definitions;
use crate::error::ApiResult;
use crate::state::{AppState, hash_token};
use serde_json::{Map, Value, json};
use std::sync::LazyLock;
use uuid::Uuid;

static CURRENT: LazyLock<(Vec<u8>, Value)> = LazyLock::new(|| {
    let definitions = tool_definitions();

    (hash_token(&definitions.to_string()), definitions)
});

async fn keep_current(state: &AppState) -> ApiResult<()> {
    let (hash, definitions) = &*CURRENT;
    sqlx::query("insert into tool_lists (hash, definitions) values ($1, $2) on conflict (hash) do nothing").bind(hash).bind(definitions).execute(&state.pool).await?;

    Ok(())
}

pub async fn listed(state: &AppState, conversation_id: Uuid) -> ApiResult<()> {
    keep_current(state).await?;
    sqlx::query("insert into conversation_tool_lists (conversation_id, tool_list) values ($1, $2) on conflict (conversation_id) do nothing").bind(conversation_id).bind(&CURRENT.0).execute(&state.pool).await?;

    Ok(())
}

pub async fn loaded(state: &AppState, token_hash: &[u8]) -> ApiResult<()> {
    keep_current(state).await?;
    sqlx::query("update mcp_session_tokens set tool_list = $2 where token_hash = $1 and tool_list is null").bind(token_hash).bind(&CURRENT.0).execute(&state.pool).await?;

    Ok(())
}

pub async fn gained_a_tool(state: &AppState, conversation_id: Uuid) -> ApiResult<bool> {
    let loaded = sqlx::query_scalar::<_, Value>(
        "select known.definitions from (select tool_list from mcp_session_tokens where conversation_id = $1 order by created_at desc limit 1) latest
         join tool_lists known on known.hash = latest.tool_list where known.hash <> $2",
    )
    .bind(conversation_id)
    .bind(&CURRENT.0)
    .fetch_optional(&state.pool)
    .await?;
    let loaded = loaded.as_ref().and_then(Value::as_array);

    Ok(loaded.is_some_and(|loaded| CURRENT.1.as_array().into_iter().flatten().any(|tool| !loaded.iter().any(|known| known["name"] == tool["name"]))))
}

pub async fn inherit(state: &AppState, from: Uuid, to: Uuid) -> ApiResult<()> {
    sqlx::query("insert into conversation_tool_lists (conversation_id, tool_list) select $2, tool_list from conversation_tool_lists where conversation_id = $1 on conflict (conversation_id) do nothing").bind(from).bind(to).execute(&state.pool).await?;

    Ok(())
}

pub async fn forget_without_session(state: &AppState, conversation_id: Uuid) -> ApiResult<()> {
    sqlx::query("delete from conversation_tool_lists t using conversations c where t.conversation_id = $1 and c.id = t.conversation_id and c.acp_session_id is null").bind(conversation_id).execute(&state.pool).await?;

    Ok(())
}

pub async fn untold(state: &AppState, conversation_id: Uuid) -> ApiResult<Option<String>> {
    let (hash, definitions) = &*CURRENT;
    let outdated = sqlx::query_scalar::<_, bool>("select exists (select 1 from conversation_tool_lists where conversation_id = $1 and tool_list <> $2)").bind(conversation_id).bind(hash).fetch_one(&state.pool).await?;

    if !outdated {
        return Ok(None);
    }

    keep_current(state).await?;

    let known = sqlx::query_scalar::<_, Value>(
        "update conversation_tool_lists c set tool_list = $2 from tool_lists known
         where c.conversation_id = $1 and c.tool_list <> $2 and known.hash = c.tool_list returning known.definitions",
    )
    .bind(conversation_id)
    .bind(hash)
    .fetch_optional(&state.pool)
    .await?;

    let Some(known) = known else {
        return Ok(None);
    };
    let learning = crate::learned::active_source(state, conversation_id).await?.is_some();
    let offered: Vec<&Value> = definitions.as_array().into_iter().flatten().filter(|tool| learning || tool["name"] != "note_learned").collect();

    Ok(note(&known, &offered))
}

fn note(known: &Value, offered: &[&Value]) -> Option<String> {
    let changes: Vec<String> = offered
        .iter()
        .filter_map(|tool| {
            let before = known.as_array()?.iter().find(|before| before["name"] == tool["name"])?;

            change(before, tool)
        })
        .collect();

    if changes.is_empty() {
        return None;
    }

    Some(format!(
        "Mycelium was updated, and these tools changed after this conversation loaded them. Your tool list may still show the old definitions. The server already uses the new ones, so call the tools as described here.\n\n{}",
        changes.join("\n\n")
    ))
}

fn change(before: &Value, after: &Value) -> Option<String> {
    let (old, new) = (&before["inputSchema"], &after["inputSchema"]);
    let none = Map::new();
    let old_parameters = old["properties"].as_object().unwrap_or(&none);
    let new_parameters = new["properties"].as_object().unwrap_or(&none);
    let mut lines = Vec::new();

    if before["description"] != after["description"] {
        lines.push(format!("Description: {}", after["description"].as_str().unwrap_or_default()));
    }

    let added: Map<String, Value> = new_parameters.iter().filter(|(name, _)| !old_parameters.contains_key(*name)).map(|(name, schema)| (name.clone(), schema.clone())).collect();
    let changed: Map<String, Value> = new_parameters.iter().filter(|(name, schema)| old_parameters.get(*name).is_some_and(|old| old != *schema)).map(|(name, schema)| (name.clone(), schema.clone())).collect();
    let removed: Vec<&str> = old_parameters.keys().filter(|name| !new_parameters.contains_key(*name)).map(String::as_str).collect();

    if !added.is_empty() {
        lines.push(format!("New parameters: {}", Value::Object(added)));
    }

    if !changed.is_empty() {
        lines.push(format!("Changed parameters: {}", Value::Object(changed)));
    }

    if !removed.is_empty() {
        lines.push(format!("Removed parameters: {}", removed.join(", ")));
    }

    if old["required"] != new["required"] {
        lines.push(format!("Required parameters: {}", new.get("required").unwrap_or(&json!([]))));
    }

    if lines.is_empty() {
        return None;
    }

    Some(format!("{}\n{}", after["name"].as_str().unwrap_or_default(), lines.join("\n")))
}
