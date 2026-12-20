use crate::auth::AuthUser;
use crate::chat_tool_servers::{ServerRow, bearer, list_owned};
use crate::error::{ApiError, ApiResult};
use crate::integration_access::Audience;
use crate::integration_proxy::api_base;
use crate::state::AppState;
use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

const OUTLINE_TIMEOUT: Duration = Duration::from_secs(30);
const MOST_DOCUMENTS: i64 = 100;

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

#[derive(Deserialize)]
pub struct RolesQuery {
    group_id: Option<Uuid>,
}

pub async fn list(State(state): State<AppState>, user: AuthUser, Query(query): Query<RolesQuery>) -> ApiResult<Json<Vec<Role>>> {
    let audience = Audience { group: query.group_id, group_name: None, local: false, chosen: None };

    Ok(Json(read(&state, user.id, &audience).await?))
}

pub async fn read(state: &AppState, owner: Uuid, audience: &Audience) -> ApiResult<Vec<Role>> {
    let servers = list_owned(state, owner).await?;
    let outlines: Vec<&ServerRow> = servers.iter().filter(|server| server.settings["app"] == "outline" && server.enabled && server.allows(audience) && api_base(server).is_some()).collect();

    if outlines.is_empty() {
        return Err(ApiError::conflict("outline_missing", "Team roles are documents in Outline under Agents/Team. Add an Outline integration in Settings, Integrations, then try again."));
    }

    for server in outlines {
        if let Some(roles) = roles_in(state, server).await? {
            return Ok(roles);
        }
    }

    Err(ApiError::conflict("roles_missing", "No Outline integration has a Team document in an Agents collection. Add a Team document to the Agents collection, with one document under it for each role."))
}

async fn roles_in(state: &AppState, server: &ServerRow) -> ApiResult<Option<Vec<Role>>> {
    let collections = outline(state, server, "collections.list", json!({"limit": MOST_DOCUMENTS})).await?;
    let Some(agents) = collections.iter().find(|collection| collection["name"].as_str().is_some_and(|name| name.eq_ignore_ascii_case("Agents"))) else {
        return Ok(None);
    };
    let top = outline(state, server, "documents.list", json!({"collectionId": agents["id"], "limit": MOST_DOCUMENTS})).await?;
    let Some(team) = top.iter().find(|document| document["parentDocumentId"].is_null() && document["title"].as_str().is_some_and(|title| title.eq_ignore_ascii_case("Team"))) else {
        return Ok(None);
    };
    let documents = outline(state, server, "documents.list", json!({"parentDocumentId": team["id"], "sort": "index", "direction": "ASC", "limit": MOST_DOCUMENTS})).await?;

    Ok(Some(documents.iter().filter_map(|document| Some(parse(document["title"].as_str()?, document["text"].as_str().unwrap_or_default()))).collect()))
}

async fn outline(state: &AppState, server: &ServerRow, action: &str, body: Value) -> ApiResult<Vec<Value>> {
    let unreachable = || ApiError::conflict("outline_unreachable", format!("Mycelium could not read the team roles from {}. Check the integration in Settings, Integrations, then try again.", server.name));
    let base = api_base(server).ok_or_else(unreachable)?;
    let credential = bearer(state, server).await?.unwrap_or_default();
    let response = crate::traces::send(state.http.post(format!("{base}{action}")).timeout(OUTLINE_TIMEOUT).bearer_auth(credential).json(&body)).await.map_err(|_| unreachable())?;

    if !response.status().is_success() {
        return Err(unreachable());
    }

    let answer: Value = response.json().await.map_err(|_| unreachable())?;

    Ok(answer["data"].as_array().cloned().unwrap_or_default())
}

fn parse(name: &str, text: &str) -> Role {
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
        path: format!("Agents/Team/{name}"),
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
