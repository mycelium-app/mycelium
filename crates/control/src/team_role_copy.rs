use crate::chat_tool_servers::{ServerRow, bearer, list_owned};
use crate::error::{ApiError, ApiResult};
use crate::integration_proxy::api_base;
use crate::knowledge;
use crate::state::AppState;
use crate::store::text_without_nul;
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

const OUTLINE_TIMEOUT: Duration = Duration::from_secs(30);
const RETRY_AFTER_SECONDS: f64 = 300.0;
const MOST_DOCUMENTS: i64 = 100;
const MOST_TITLE_CHARACTERS: usize = 300;
const TEAM_DOCUMENT: &str = "Team";
const EDITED_BY: &str = "Outline";

pub async fn run_regularly(state: AppState) {
    crate::boot::run_while_ready(&state, "copy the team roles from Outline", state.config.scheduler_tick, || copy_waiting(&state)).await;
}

async fn copy_waiting(state: &AppState) -> ApiResult<()> {
    let waiting = sqlx::query_as::<_, (Uuid, Option<Uuid>, String)>("select owner, integration_id, collection_id from team_role_copies where retry_at <= now() and not exists (select 1 from moved_to_artefacts where owner = team_role_copies.owner)").fetch_all(&state.pool).await?;

    for (owner, integration_id, collection_id) in waiting {
        if let Err(failure) = copy(state, owner, integration_id, &collection_id).await {
            tracing::warn!("the team roles in Outline are not copied to the knowledge base yet, trying again in five minutes: {}", failure.into_cause());
            sqlx::query("update team_role_copies set retry_at = now() + make_interval(secs => $2) where owner = $1").bind(owner).bind(RETRY_AFTER_SECONDS).execute(&state.pool).await?;
        }
    }

    Ok(())
}

async fn copy(state: &AppState, owner: Uuid, integration_id: Option<Uuid>, collection_id: &str) -> ApiResult<()> {
    let documents = match integration_id {
        Some(integration_id) => role_documents(state, owner, integration_id, collection_id).await?,
        None => Vec::new(),
    };
    let mut tx = state.pool.begin().await?;
    let still_waiting = sqlx::query_scalar::<_, Uuid>("delete from team_role_copies where owner = $1 returning owner").bind(owner).fetch_optional(&mut *tx).await?;

    if still_waiting.is_none() {
        return Ok(());
    }

    let (collection, team) = sqlx::query_as::<_, (Uuid, Uuid)>("select c.id, team.id from knowledge_collections c join knowledge_pages team on team.collection_id = c.id and team.builtin_key = 'team' where c.owner = $1 and c.builtin_key = 'swarm'")
        .bind(owner)
        .fetch_one(&mut *tx)
        .await?;
    let (titles, bodies): (Vec<String>, Vec<String>) = documents.into_iter().unzip();

    sqlx::query(
        "insert into knowledge_pages (collection_id, parent_id, title, body, position, edited_by)
         select $1, $2, copied.title, copied.body, (select coalesce(max(position) + 1, 0) from knowledge_pages where parent_id = $2) + copied.place, $5
         from unnest($3::text[], $4::text[]) with ordinality as copied(title, body, place)
         where not exists (select 1 from knowledge_pages taken where taken.parent_id = $2 and lower(taken.title) = lower(copied.title) and taken.body = copied.body)",
    )
    .bind(collection)
    .bind(team)
    .bind(titles)
    .bind(bodies)
    .bind(EDITED_BY)
    .execute(&mut *tx)
    .await?;
    sqlx::query("select add_base_team_roles($1)").bind(owner).execute(&mut *tx).await?;
    tx.commit().await?;
    knowledge::announce(state, owner, collection, Some(team.to_string()));

    Ok(())
}

async fn role_documents(state: &AppState, owner: Uuid, integration_id: Uuid, collection_id: &str) -> ApiResult<Vec<(String, String)>> {
    let servers = list_owned(state, owner).await?;
    let server = servers.into_iter().find(|server| server.id == integration_id).ok_or_else(|| ApiError::not_found("That Outline integration"))?;
    let top = documents(state, &server, json!({"collectionId": collection_id, "limit": MOST_DOCUMENTS})).await?;
    let Some(team) = top.iter().find(|document| document["parentDocumentId"].is_null() && document["title"].as_str().is_some_and(|title| title.eq_ignore_ascii_case(TEAM_DOCUMENT))) else {
        return Ok(Vec::new());
    };
    let roles = documents(state, &server, json!({"parentDocumentId": team["id"], "sort": "index", "direction": "ASC", "limit": MOST_DOCUMENTS})).await?;

    Ok(roles.iter().map(|role| (page_title(&role["title"]), text_without_nul(role["text"].as_str().unwrap_or_default()))).collect())
}

fn page_title(title: &Value) -> String {
    let title = text_without_nul(title.as_str().unwrap_or_default().trim());

    match title.is_empty() {
        true => "Untitled role".to_string(),
        false => title.chars().take(MOST_TITLE_CHARACTERS).collect(),
    }
}

async fn documents(state: &AppState, server: &ServerRow, body: Value) -> ApiResult<Vec<Value>> {
    let unreachable = || ApiError::conflict("outline_unreachable", format!("Mycelium could not reach {} for the team roles. Check the integration in Settings, Integrations, then try again.", server.name));
    let base = api_base(server).ok_or_else(unreachable)?;
    let credential = bearer(state, server).await?.unwrap_or_default();
    let response = crate::traces::send(state.http.post(format!("{base}documents.list")).timeout(OUTLINE_TIMEOUT).bearer_auth(credential).json(&body)).await.map_err(|_| unreachable())?;

    if !response.status().is_success() {
        return Err(unreachable());
    }

    let answer: Value = response.json().await.map_err(|_| unreachable())?;

    answer["data"].as_array().cloned().ok_or_else(unreachable)
}
