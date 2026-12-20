use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::state::AppState;
use crate::store::find_owned;
use axum::Json;
use axum::extract::{Path, State};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

pub struct WorkingCopy {
    pub node_id: Uuid,
    pub copy: Value,
    pub taken_at: DateTime<Utc>,
}

pub async fn store(state: &AppState, node_id: Uuid, conversation_id: Uuid, copy: Value) -> ApiResult<()> {
    sqlx::query(
        "insert into working_copies (conversation_id, node_id, copy, taken_at) select id, node_id, $3, now() from conversations where id = $1 and node_id = $2
         on conflict (conversation_id) do update set node_id = excluded.node_id, copy = excluded.copy, taken_at = excluded.taken_at",
    )
    .bind(conversation_id)
    .bind(node_id)
    .bind(copy)
    .execute(&state.pool)
    .await?;

    Ok(())
}

pub async fn leave_behind(state: &AppState, node_id: Uuid, conversation_id: Uuid, branch: String, changed_files: u64) -> ApiResult<()> {
    sqlx::query("insert into left_behind (conversation_id, node_id, branch, changed_files) values ($1, $2, $3, $4) on conflict (conversation_id, branch) do nothing")
        .bind(conversation_id)
        .bind(node_id)
        .bind(branch)
        .bind(changed_files as i64)
        .execute(&state.pool)
        .await?;

    Ok(())
}

pub async fn load(state: &AppState, conversation_id: Uuid) -> ApiResult<Option<WorkingCopy>> {
    let row = sqlx::query_as::<_, (Uuid, Value, DateTime<Utc>)>("select node_id, copy, taken_at from working_copies where conversation_id = $1").bind(conversation_id).fetch_optional(&state.pool).await?;

    Ok(row.map(|(node_id, copy, taken_at)| WorkingCopy { node_id, copy, taken_at }))
}

pub async fn get(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    find_owned(&state.pool, id, user.id).await?;
    let Some(copy) = load(&state, id).await? else {
        return Ok(Json(Value::Null));
    };
    let ready = crate::standby::ready(&state, id, copy.copy["transcript"]["bytes"].as_i64().unwrap_or(0)).await?;
    let left_behind = sqlx::query_as::<_, (Uuid, String, i64, DateTime<Utc>)>("select node_id, branch, changed_files, left_at from left_behind where conversation_id = $1 order by left_at desc, branch").bind(id).fetch_all(&state.pool).await?;
    let left_behind: Vec<Value> = left_behind.into_iter().map(|(node_id, branch, changed_files, left_at)| json!({"node_id": node_id, "branch": branch, "changed_files": changed_files, "left_at": left_at})).collect();

    Ok(Json(json!({"node_id": copy.node_id, "branch": copy.copy["branch"], "head": copy.copy["head"], "changed_files": copy.copy["changed_files"], "taken_at": copy.taken_at, "ready": ready, "left_behind": left_behind, "ignored_files": copy.copy["ignored_files"], "bytes": copy_bytes(&copy.copy)})))
}

fn copy_bytes(copy: &Value) -> usize {
    let engine = base64::engine::general_purpose::STANDARD;
    let decoded = |field: &str| copy[field].as_str().and_then(|encoded| base64::Engine::decode(&engine, encoded).ok()).map_or(0, |bytes| bytes.len());

    decoded("patch") + decoded("bundle") + copy["transcript"]["bytes"].as_u64().unwrap_or(0) as usize
}
