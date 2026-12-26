use crate::chat_tool_servers::StoredTool;
use crate::integrations::{CallOutput, Credentials};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::time::Duration;

const STATUSES: [&str; 4] = ["unresolved", "resolved", "ignored", "all"];
const DEFAULT_LIMIT: u64 = 20;
const MAX_LIMIT: u64 = 100;
const MAX_FRAMES: usize = 50;
const MAX_BREADCRUMBS: usize = 30;
const TIMEOUT: Duration = Duration::from_secs(30);

pub fn tools() -> Vec<StoredTool> {
    let issue = json!({"type": ["string", "integer"], "description": "The issue's id, from list_issues or the number at the end of its GlitchTip address."});

    vec![
        StoredTool {
            name: "list_issues".to_string(),
            description: "List the errors GlitchTip has recorded, most recently seen first, with how often and when each happened. Covers every project the token can read unless you give one.".to_string(),
            input_schema: json!({"type": "object", "properties": {
                "project": {"type": "string", "description": "Only issues of this project, by its slug or name."},
                "status": {"type": "string", "enum": STATUSES, "description": "Defaults to unresolved."},
                "limit": {"type": "integer", "description": format!("How many to return. Defaults to {DEFAULT_LIMIT}, at most {MAX_LIMIT}.")}
            }}),
            read_only: None,
        },
        StoredTool {
            name: "get_issue".to_string(),
            description: "Read one issue: its title, where it happens, level, status, project, counts, first and last time seen, latest release and link.".to_string(),
            input_schema: json!({"type": "object", "properties": {"issue": issue.clone()}, "required": ["issue"]}),
            read_only: None,
        },
        StoredTool {
            name: "get_latest_event".to_string(),
            description: format!("Read the latest event of an issue: each exception with its stack trace, the most recent call last, the breadcrumbs before it, the page or request URL and the tags. At most the {MAX_FRAMES} most recent calls and the last {MAX_BREADCRUMBS} breadcrumbs. Cookies, headers, variables and the user are left out."),
            input_schema: json!({"type": "object", "properties": {"issue": issue}, "required": ["issue"]}),
            read_only: None,
        },
    ]
}

async fn get(http: &reqwest::Client, credentials: &Credentials, path: &str) -> Result<Value, String> {
    let address = format!("{}/api/0/{path}", credentials.address.trim_end_matches('/'));
    let response = crate::traces::send(http.get(address).bearer_auth(&credentials.secret).timeout(TIMEOUT))
        .await
        .map_err(|_| "Mycelium could not reach GlitchTip. Check the GlitchTip address and that the server is running, then try again.".to_string())?;
    let status = response.status();

    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err("GlitchTip refused that API token. Check it was copied whole, has the project:read and event:read scopes, and has not been revoked.".to_string());
    }

    if status == reqwest::StatusCode::NOT_FOUND && path.starts_with("issues/") {
        return Err("GlitchTip has no issue with that id.".to_string());
    }

    if !status.is_success() {
        return Err(format!("GlitchTip answered with an error: status {}", status.as_u16()));
    }

    response.json().await.map_err(|_| "Mycelium could not read GlitchTip's answer. Check the address is your GlitchTip's own, such as https://glitchtip.example.com.".to_string())
}

fn rows(body: &Value) -> impl Iterator<Item = &Value> {
    body.as_array().into_iter().flatten()
}

fn organisations(projects: &Value) -> BTreeSet<&str> {
    rows(projects).filter_map(|project| project["organization"]["slug"].as_str()).collect()
}

pub async fn verify(http: &reqwest::Client, credentials: &Credentials) -> Result<(), String> {
    let projects = get(http, credentials, "projects/").await?;

    if let Some(organisation) = organisations(&projects).first() {
        get(http, credentials, &format!("organizations/{organisation}/issues/?limit=1")).await?;
    }

    Ok(())
}

fn summary(issue: &Value) -> Value {
    json!({
        "id": issue["id"], "short_id": issue["shortId"], "title": issue["title"], "culprit": issue["culprit"], "level": issue["level"], "status": issue["status"], "project": issue["project"]["slug"],
        "events": issue["count"], "users": issue["userCount"], "first_seen": issue["firstSeen"], "last_seen": issue["lastSeen"], "link": issue["permalink"]
    })
}

async fn list_issues(http: &reqwest::Client, credentials: &Credentials, arguments: &Value) -> Result<Value, String> {
    let status = arguments["status"].as_str().unwrap_or(STATUSES[0]);

    if !STATUSES.contains(&status) {
        return Err(format!("Choose a status: {}.", STATUSES.join(", ")));
    }

    let limit = arguments["limit"].as_u64().unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let projects = get(http, credentials, "projects/").await?;
    let places: Vec<String> = match arguments["project"].as_str().map(str::trim).filter(|project| !project.is_empty()) {
        Some(wanted) => rows(&projects)
            .filter(|project| ["slug", "name"].iter().any(|field| project[*field].as_str().is_some_and(|value| value.eq_ignore_ascii_case(wanted))))
            .filter_map(|project| Some(format!("projects/{}/{}", project["organization"]["slug"].as_str()?, project["slug"].as_str()?)))
            .collect(),
        None => organisations(&projects).into_iter().map(|organisation| format!("organizations/{organisation}")).collect(),
    };

    if let (true, Some(wanted)) = (places.is_empty(), arguments["project"].as_str()) {
        let known: Vec<&str> = rows(&projects).filter_map(|project| project["slug"].as_str()).collect();

        return Err(format!("GlitchTip has no project called {}. Choose one of: {}.", wanted.trim(), known.join(", ")));
    }

    let filter = if status == "all" { String::new() } else { format!("&query=is:{status}") };
    let mut issues = Vec::new();

    for place in places {
        let body = get(http, credentials, &format!("{place}/issues/?limit={limit}{filter}")).await?;

        issues.extend(rows(&body).map(summary));
    }

    issues.sort_by(|a, b| b["last_seen"].as_str().cmp(&a["last_seen"].as_str()));
    issues.truncate(limit as usize);

    Ok(json!({"issues": issues}))
}

fn last<T>(mut items: Vec<T>, most: usize) -> Vec<T> {
    items.split_off(items.len().saturating_sub(most))
}

fn exception(value: &Value) -> Value {
    let frames = rows(&value["stacktrace"]["frames"])
        .map(|frame| json!({"file": frame["filename"], "function": frame["function"], "module": frame["module"], "line": frame["lineNo"], "column": frame["colNo"], "in_app": frame["inApp"], "code": frame["context_line"]}))
        .collect();

    json!({"type": value["type"], "value": value["value"], "frames": last(frames, MAX_FRAMES)})
}

fn event_detail(event: &Value) -> Value {
    let entry = |kind: &str| rows(&event["entries"]).find(|entry| entry["type"] == kind).map(|entry| &entry["data"]).unwrap_or(&Value::Null);
    let breadcrumbs = rows(&entry("breadcrumbs")["values"])
        .map(|crumb| json!({"at": crumb["timestamp"], "category": crumb["category"], "level": crumb["level"], "message": crumb["message"], "data": crumb["data"]}))
        .collect();
    let tags: serde_json::Map<String, Value> = rows(&event["tags"]).filter_map(|tag| Some((tag["key"].as_str()?.to_string(), tag["value"].clone()))).collect();

    json!({
        "id": event["eventID"], "title": event["title"], "message": event["message"], "culprit": event["culprit"], "platform": event["platform"], "at": event["dateCreated"],
        "url": entry("request")["url"], "method": entry("request")["method"], "tags": tags,
        "exceptions": rows(&entry("exception")["values"]).map(exception).collect::<Vec<_>>(), "breadcrumbs": last(breadcrumbs, MAX_BREADCRUMBS)
    })
}

pub async fn call(http: &reqwest::Client, credentials: &Credentials, tool: &str, arguments: &Value) -> CallOutput {
    let id = arguments["issue"].as_u64().or_else(|| arguments["issue"].as_str().and_then(|id| id.trim().parse().ok()));
    let outcome = match (tool, id) {
        ("list_issues", _) => list_issues(http, credentials, arguments).await,
        ("get_issue" | "get_latest_event", None) => Err("Give the issue's id in issue, the number from list_issues.".to_string()),
        ("get_issue", Some(id)) => get(http, credentials, &format!("issues/{id}/")).await.map(|issue| {
            let mut detail = summary(&issue);

            detail["release"] = issue["lastRelease"]["version"].clone();
            detail
        }),
        ("get_latest_event", Some(id)) => get(http, credentials, &format!("issues/{id}/events/latest/")).await.map(|event| event_detail(&event)),
        _ => Err(format!("GlitchTip has no tool called {tool}.")),
    };

    match outcome {
        Ok(value) => CallOutput { text: value.to_string(), is_error: false, binary: None, images: Vec::new() },
        Err(reason) => CallOutput { text: reason, is_error: true, binary: None, images: Vec::new() },
    }
}
