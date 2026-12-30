use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::Json;
use axum::extract::{Query, State};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

const PAGE: i64 = 500;

#[derive(Deserialize)]
pub struct ExportQuery {
    after: Option<String>,
}

#[derive(Serialize)]
pub struct MemoriesExport {
    memories: Vec<ExportedMemory>,
    next: Option<String>,
}

#[derive(Serialize)]
struct ExportedMemory {
    id: Uuid,
    text: String,
    global: bool,
    groups: Vec<ExportedGroup>,
    project: Option<String>,
    bank: Option<String>,
    models: String,
    author: ExportedAuthor,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct ExportedGroup {
    id: Uuid,
    name: String,
}

#[derive(Serialize)]
struct ExportedAuthor {
    agent: Option<String>,
    model: Option<String>,
    chat_id: Option<Uuid>,
    chat: Option<String>,
}

#[derive(sqlx::FromRow)]
struct ExportRow {
    id: Uuid,
    text: String,
    scopes: Vec<String>,
    agent: Option<String>,
    model: Option<String>,
    chat_id: Option<Uuid>,
    chat: Option<String>,
    project: Option<String>,
    bank: Option<String>,
    bank_groups: Option<Vec<Uuid>>,
    models: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

pub(crate) fn readers(scopes: &[String], bank_groups: Option<&[Uuid]>) -> (bool, Vec<Uuid>) {
    if let Some(groups) = bank_groups {
        return (groups.is_empty(), groups.to_vec());
    }

    if scopes.iter().any(|scope| scope == "global") {
        return (true, Vec::new());
    }

    (false, scopes.iter().filter_map(|scope| scope.strip_prefix("group:")?.parse().ok()).collect())
}

pub async fn export(State(state): State<AppState>, user: AuthUser, Query(query): Query<ExportQuery>) -> ApiResult<Json<MemoriesExport>> {
    let after = query.after.as_deref().map(parse_position).transpose()?;
    let (after_time, after_id) = after.unzip();
    let mut rows = sqlx::query_as::<_, ExportRow>(
        "select m.id, m.text, m.scopes, m.agent, m.model, m.conversation_id as chat_id, nullif(trim(c.title), '') as chat, m.project_name as project, b.name as bank, b.group_ids as bank_groups,
                coalesce(b.model_class, 'cloud') as models, m.created_at, m.updated_at
         from memories m
         left join conversations c on c.id = m.conversation_id
         left join memory_banks b on b.id = m.bank_id
         where m.owner = $1 and ($2::timestamptz is null or (m.created_at, m.id) > ($2, $3))
         order by m.created_at, m.id
         limit $4",
    )
    .bind(user.id)
    .bind(after_time)
    .bind(after_id)
    .bind(PAGE + 1)
    .fetch_all(&state.pool)
    .await?;

    let more = rows.len() as i64 > PAGE;
    rows.truncate(PAGE as usize);
    let next = rows.last().filter(|_| more).map(|row| format!("{}_{}", row.created_at.timestamp_micros(), row.id));

    let group_names: HashMap<Uuid, String> = sqlx::query_as::<_, (Uuid, String)>("select id, name from groups where owner = $1").bind(user.id).fetch_all(&state.pool).await?.into_iter().collect();
    let memories = rows
        .into_iter()
        .map(|row| {
            let (global, readers) = readers(&row.scopes, row.bank_groups.as_deref());
            let groups = readers.into_iter().filter_map(|id| group_names.get(&id).map(|name| ExportedGroup { id, name: name.clone() })).collect();

            ExportedMemory {
                id: row.id,
                text: row.text,
                global,
                groups,
                project: row.project,
                bank: row.bank,
                models: row.models,
                author: ExportedAuthor { agent: row.agent, model: row.model, chat_id: row.chat_id, chat: row.chat },
                created_at: row.created_at,
                updated_at: row.updated_at,
            }
        })
        .collect();

    Ok(Json(MemoriesExport { memories, next }))
}

fn parse_position(after: &str) -> ApiResult<(DateTime<Utc>, Uuid)> {
    let position = after.split_once('_').and_then(|(micros, id)| Some((DateTime::from_timestamp_micros(micros.parse().ok()?)?, id.parse().ok()?)));

    position.ok_or_else(|| ApiError::bad_request("after_invalid", "Send the next value of the previous page as after, or leave it out to start again."))
}
