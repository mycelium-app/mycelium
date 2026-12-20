use crate::auth::AuthUser;
use crate::chat_tool_servers::{ServerRow, bearer, list_owned};
use crate::error::{ApiError, ApiResult};
use crate::integration_proxy::api_base;
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

const OUTLINE_TIMEOUT: Duration = Duration::from_secs(30);
const MOST_DOCUMENTS: i64 = 100;
const TEAM_DOCUMENT: &str = "Team";
const BASE_ROLES: [(&str, &str); 4] = [
    ("Patch scout", "Prepares a tested patch and a write-up for open issues.\n\n## Duty\n\nFor each open issue in your projects, prepare a tested patch on its own branch and a write-up: the change, the test evidence and the directions you considered. Re-test prepared branches when main moves.\n\n## Defaults\n\n- Wake on: issue, push, ci\n- Every: 2 h\n- Branch prefix: scout/"),
    ("Gardener", "Tests dependency upgrades and fixes what they break.\n\n## Duty\n\nWhen a dependency releases a new version, upgrade it on its own branch, run the tests, fix what breaks and write up what changed.\n\n## Defaults\n\n- Wake on: dependency release, push\n- Every: 6 h\n- Branch prefix: gardener/"),
    ("Scribe", "Keeps docs and agent context current.\n\n## Duty\n\nWhen main moves, update the documentation and agent context files the change left out of date, on its own branch, with a write-up of what changed.\n\n## Defaults\n\n- Wake on: push\n- Every: 6 h\n- Branch prefix: scribe/"),
    ("Flake hunter", "Finds flaky tests and fixes their cause.\n\n## Duty\n\nWhen a CI run fails, find the tests that fail without a code change, reproduce the failure and fix its cause on its own branch, never by retrying or raising a timeout. Write up the evidence.\n\n## Defaults\n\n- Wake on: ci, push\n- Every: 6 h\n- Branch prefix: flake/"),
];

#[derive(Debug, Clone, Serialize)]
pub struct Role {
    pub name: String,
    pub path: String,
    pub description: String,
    pub duty: String,
    pub wake_on: Option<Vec<String>>,
    pub wake_every_seconds: Option<i32>,
    pub five_hour_limit: Option<f64>,
    pub weekly_limit: Option<f64>,
    pub daily_token_cap: Option<i64>,
    pub branch_prefix: Option<String>,
    pub comment_write_up: Option<bool>,
    pub post_digest: Option<bool>,
    #[serde(skip)]
    pub text: String,
}

#[derive(Serialize)]
pub struct OutlineAccount {
    id: Uuid,
    name: String,
}

#[derive(Serialize)]
pub struct Collection {
    id: String,
    name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Location {
    pub integration_id: Uuid,
    pub collection_id: String,
    #[serde(default, skip_deserializing)]
    pub integration_name: String,
    #[serde(default, skip_deserializing)]
    pub collection_name: String,
}

pub async fn outlines(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<OutlineAccount>>> {
    let servers = list_owned(&state, user.id).await?;

    Ok(Json(servers.iter().filter(|server| is_outline(server)).map(|server| OutlineAccount { id: server.id, name: server.name.clone() }).collect()))
}

pub async fn collections(State(state): State<AppState>, user: AuthUser, Path(integration_id): Path<Uuid>) -> ApiResult<Json<Vec<Collection>>> {
    let server = outline_owned(&state, user.id, integration_id).await?;

    Ok(Json(collections_in(&state, &server).await?))
}

pub async fn location(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Option<Location>>> {
    Ok(Json(stored_location(&state, user.id).await?))
}

pub async fn put_location(State(state): State<AppState>, user: AuthUser, Json(request): Json<Location>) -> ApiResult<Json<Location>> {
    let server = outline_owned(&state, user.id, request.integration_id).await?;
    let located = named(&state, &server, request.collection_id).await?;

    sqlx::query("insert into user_settings (owner, team_roles_integration_id, team_roles_collection_id) values ($1, $2, $3) on conflict (owner) do update set team_roles_integration_id = excluded.team_roles_integration_id, team_roles_collection_id = excluded.team_roles_collection_id")
        .bind(user.id)
        .bind(server.id)
        .bind(&located.collection_id)
        .execute(&state.pool)
        .await?;

    Ok(Json(located))
}

pub async fn list(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<Role>>> {
    Ok(Json(read(&state, user.id).await?))
}

pub async fn add_base(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<Role>>> {
    let (server, location) = located(&state, user.id).await?;
    let team = match team_document(&state, &server, &location.collection_id).await? {
        Some(team) => team,
        None => create_document(&state, &server, json!({"collectionId": location.collection_id, "title": TEAM_DOCUMENT, "text": "", "publish": true})).await?,
    };
    let existing = children(&state, &server, &team).await?;

    for (name, text) in BASE_ROLES {
        if !existing.iter().any(|document| document["title"].as_str().is_some_and(|title| title.eq_ignore_ascii_case(name))) {
            create_document(&state, &server, json!({"collectionId": location.collection_id, "parentDocumentId": team, "title": name, "text": text, "publish": true})).await?;
        }
    }

    Ok(Json(read(&state, user.id).await?))
}

pub async fn read(state: &AppState, owner: Uuid) -> ApiResult<Vec<Role>> {
    let (server, location) = located(state, owner).await?;
    let Some(team) = team_document(state, &server, &location.collection_id).await? else {
        return Ok(Vec::new());
    };
    let documents = children(state, &server, &team).await?;
    let prefix = format!("{}/{TEAM_DOCUMENT}", location.collection_name);

    Ok(documents.iter().filter_map(|document| Some(parse(&prefix, document["title"].as_str()?, document["text"].as_str().unwrap_or_default()))).collect())
}

fn is_outline(server: &ServerRow) -> bool {
    server.enabled && server.is_outline() && api_base(server).is_some()
}

async fn outline_owned(state: &AppState, owner: Uuid, integration_id: Uuid) -> ApiResult<ServerRow> {
    let servers = list_owned(state, owner).await?;

    servers.into_iter().find(|server| server.id == integration_id && is_outline(server)).ok_or_else(|| ApiError::not_found("That Outline integration"))
}

async fn stored_location(state: &AppState, owner: Uuid) -> ApiResult<Option<Location>> {
    let stored = sqlx::query_as::<_, (Option<Uuid>, Option<String>)>("select team_roles_integration_id, team_roles_collection_id from user_settings where owner = $1").bind(owner).fetch_optional(&state.pool).await?;
    let Some((Some(integration_id), Some(collection_id))) = stored else {
        return Ok(None);
    };
    let Ok(server) = outline_owned(state, owner, integration_id).await else {
        return Ok(None);
    };

    Ok(Some(named(state, &server, collection_id).await?))
}

async fn located(state: &AppState, owner: Uuid) -> ApiResult<(ServerRow, Location)> {
    let unset = || ApiError::conflict("roles_location_unset", "Choose where team roles live: an Outline account and a collection, in the New team agent dialog or in Settings, Team.");
    let location = stored_location(state, owner).await?.ok_or_else(unset)?;
    let server = outline_owned(state, owner, location.integration_id).await?;

    Ok((server, location))
}

async fn named(state: &AppState, server: &ServerRow, collection_id: String) -> ApiResult<Location> {
    let collections = collections_in(state, server).await?;
    let collection = collections.into_iter().find(|collection| collection.id == collection_id).ok_or_else(|| ApiError::not_found("That collection"))?;

    Ok(Location { integration_id: server.id, collection_id: collection.id, integration_name: server.name.clone(), collection_name: collection.name })
}

async fn collections_in(state: &AppState, server: &ServerRow) -> ApiResult<Vec<Collection>> {
    let listed = outline(state, server, "collections.list", json!({"limit": MOST_DOCUMENTS})).await?;

    Ok(listed.iter().filter_map(|collection| Some(Collection { id: collection["id"].as_str()?.to_string(), name: collection["name"].as_str()?.to_string() })).collect())
}

async fn team_document(state: &AppState, server: &ServerRow, collection_id: &str) -> ApiResult<Option<String>> {
    let top = outline(state, server, "documents.list", json!({"collectionId": collection_id, "limit": MOST_DOCUMENTS})).await?;

    Ok(top.iter().find(|document| document["parentDocumentId"].is_null() && document["title"].as_str().is_some_and(|title| title.eq_ignore_ascii_case(TEAM_DOCUMENT))).and_then(|team| team["id"].as_str().map(str::to_string)))
}

async fn children(state: &AppState, server: &ServerRow, team: &str) -> ApiResult<Vec<Value>> {
    outline(state, server, "documents.list", json!({"parentDocumentId": team, "sort": "index", "direction": "ASC", "limit": MOST_DOCUMENTS})).await
}

async fn create_document(state: &AppState, server: &ServerRow, body: Value) -> ApiResult<String> {
    let created = call(state, server, "documents.create", body).await?;

    created["id"].as_str().map(str::to_string).ok_or_else(|| ApiError::conflict("outline_unreachable", format!("{} did not answer with the new document. Check the integration in Settings, Integrations, then try again.", server.name)))
}

async fn outline(state: &AppState, server: &ServerRow, action: &str, body: Value) -> ApiResult<Vec<Value>> {
    let answer = call(state, server, action, body).await?;

    Ok(answer.as_array().cloned().unwrap_or_default())
}

async fn call(state: &AppState, server: &ServerRow, action: &str, body: Value) -> ApiResult<Value> {
    let unreachable = || ApiError::conflict("outline_unreachable", format!("Mycelium could not reach {} for the team roles. Check the integration in Settings, Integrations, then try again.", server.name));
    let base = api_base(server).ok_or_else(unreachable)?;
    let credential = bearer(state, server).await?.unwrap_or_default();
    let response = crate::traces::send(state.http.post(format!("{base}{action}")).timeout(OUTLINE_TIMEOUT).bearer_auth(credential).json(&body)).await.map_err(|_| unreachable())?;

    if !response.status().is_success() {
        return Err(unreachable());
    }

    let answer: Value = response.json().await.map_err(|_| unreachable())?;

    Ok(answer["data"].clone())
}

fn parse(prefix: &str, name: &str, text: &str) -> Role {
    let mut description = Vec::new();
    let mut sections: Vec<(String, Vec<&str>)> = Vec::new();

    for line in text.lines() {
        match line.trim().strip_prefix("## ") {
            Some(heading) => sections.push((heading.trim().to_lowercase(), Vec::new())),
            None => match sections.last_mut() {
                Some((_, lines)) => lines.push(line),
                None => description.push(line),
            },
        }
    }

    let section = |wanted: &str| sections.iter().find(|(heading, _)| heading == wanted).map(|(_, lines)| lines.join("\n").trim().to_string()).unwrap_or_default();
    let defaults: Vec<(String, String)> = section("defaults")
        .lines()
        .filter_map(|line| line.trim().trim_start_matches(['-', '*']).trim().split_once(':').map(|(key, value)| (key.trim().to_lowercase(), value.trim().to_string())))
        .collect();
    let default = |wanted: &str| defaults.iter().find(|(key, _)| key == wanted).map(|(_, value)| value.as_str());

    Role {
        name: name.to_string(),
        path: format!("{prefix}/{name}"),
        description: description.join(" ").split_whitespace().collect::<Vec<_>>().join(" "),
        duty: section("duty"),
        wake_on: default("wake on").map(wake_kinds),
        wake_every_seconds: default("every").and_then(seconds),
        five_hour_limit: default("five-hour limit").and_then(percent),
        weekly_limit: default("weekly limit").and_then(percent),
        daily_token_cap: default("tokens a day").and_then(tokens),
        branch_prefix: default("branch prefix").map(|prefix| format!("{}/", prefix.trim_end_matches('/'))),
        comment_write_up: default("comment write-up").and_then(yes_or_no),
        post_digest: default("daily digest").and_then(yes_or_no),
        text: text.to_string(),
    }
}

fn wake_kinds(listed: &str) -> Vec<String> {
    listed
        .split(',')
        .filter_map(|word| match word.trim().to_lowercase().as_str() {
            "issue" | "issues" | "new issue" => Some("issue"),
            "push" | "push to main" => Some("push"),
            "ci" | "ci failure" | "ci_failure" => Some("ci_failure"),
            "dependency" | "dependency release" | "dependency_release" => Some("dependency_release"),
            _ => None,
        })
        .map(str::to_string)
        .collect()
}

fn seconds(given: &str) -> Option<i32> {
    let (number, unit) = given.trim().split_once(' ').unwrap_or((given.trim(), "h"));
    let number: f64 = number.parse().ok()?;
    let unit_seconds = match unit.trim() {
        "h" | "hour" | "hours" => 3600.0,
        "min" | "minute" | "minutes" => 60.0,
        _ => return None,
    };

    Some((number * unit_seconds) as i32)
}

fn percent(given: &str) -> Option<f64> {
    given.trim().trim_end_matches('%').trim().parse().ok()
}

fn tokens(given: &str) -> Option<i64> {
    let given = given.trim().to_uppercase();
    let (number, scale) = match given.strip_suffix('M') {
        Some(number) => (number, 1_000_000.0),
        None => match given.strip_suffix('K') {
            Some(number) => (number, 1_000.0),
            None => (given.as_str(), 1.0),
        },
    };

    number.trim().parse::<f64>().ok().map(|count| (count * scale) as i64)
}

fn yes_or_no(given: &str) -> Option<bool> {
    match given.trim().to_lowercase().as_str() {
        "yes" | "on" | "true" => Some(true),
        "no" | "off" | "false" => Some(false),
        _ => None,
    }
}
