use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{Next, from_fn};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use crate::common::{Server, serve};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const TOKEN: &str = "made-up-glitchtip-token";
const PROJECTS_ONLY_TOKEN: &str = "made-up-projects-only";

#[derive(Default)]
struct FakeGlitchtip {
    listings: Mutex<Vec<(String, HashMap<String, String>)>>,
}

fn issue(id: &str, title: &str, project: &str, last_seen: &str) -> Value {
    json!({
        "id": id, "shortId": format!("{}-{id}", project.to_uppercase()), "title": title, "culprit": "load(orders)", "level": "error", "status": "unresolved", "count": "12", "userCount": 3,
        "firstSeen": "2026-12-20T08:00:00Z", "lastSeen": last_seen, "permalink": format!("https://glitchtip.example.com/harbour/issues/{id}"),
        "project": {"id": "1", "slug": project, "name": project, "platform": "javascript"}, "metadata": {"type": "TypeError"}, "lastRelease": {"version": "1.4.0"}
    })
}

async fn authorise(headers: HeaderMap, request: axum::extract::Request, next: Next) -> Response {
    let given = headers.get("authorization").and_then(|value| value.to_str().ok()).unwrap_or_default().to_string();

    if given == format!("Bearer {TOKEN}") || (given == format!("Bearer {PROJECTS_ONLY_TOKEN}") && request.uri().path() == "/api/0/projects/") {
        return next.run(request).await;
    }

    let status = if given == format!("Bearer {PROJECTS_ONLY_TOKEN}") { StatusCode::FORBIDDEN } else { StatusCode::UNAUTHORIZED };

    (status, Json(json!({"detail": "Unauthorized"}))).into_response()
}

async fn projects() -> Json<Value> {
    Json(json!([
        {"id": "1", "slug": "web", "name": "Web shop", "organization": {"id": "1", "slug": "harbour"}},
        {"id": "2", "slug": "api", "name": "Shop API", "organization": {"id": "1", "slug": "harbour"}},
        {"id": "3", "slug": "atlas", "name": "Atlas", "organization": {"id": "2", "slug": "orion"}}
    ]))
}

async fn organisation_issues(State(fake): State<Arc<FakeGlitchtip>>, Path(organisation): Path<String>, Query(query): Query<HashMap<String, String>>) -> Json<Value> {
    fake.listings.lock().unwrap().push((organisation.clone(), query));

    match organisation.as_str() {
        "harbour" => Json(json!([issue("7", "TypeError: total is undefined", "web", "2026-12-24T10:00:00Z")])),
        _ => Json(json!([issue("9", "Timeout reading the chart", "atlas", "2026-12-25T10:00:00Z")])),
    }
}

async fn project_issues(State(fake): State<Arc<FakeGlitchtip>>, Path((organisation, project)): Path<(String, String)>, Query(query): Query<HashMap<String, String>>) -> Json<Value> {
    fake.listings.lock().unwrap().push((format!("{organisation}/{project}"), query));

    Json(json!([issue("7", "TypeError: total is undefined", &project, "2026-12-24T10:00:00Z")]))
}

async fn one_issue(Path(id): Path<String>) -> Response {
    match id.as_str() {
        "7" => Json(issue("7", "TypeError: total is undefined", "web", "2026-12-24T10:00:00Z")).into_response(),
        _ => (StatusCode::NOT_FOUND, Json(json!({"detail": "Not Found"}))).into_response(),
    }
}

async fn latest_event(Path(id): Path<String>) -> Response {
    if id != "7" {
        return (StatusCode::NOT_FOUND, Json(json!({"detail": "Not Found"}))).into_response();
    }

    Json(json!({
        "id": "0a", "eventID": "0a", "title": "TypeError: total is undefined", "message": "", "platform": "javascript", "culprit": "load(orders)", "dateCreated": "2026-12-24T10:00:00Z",
        "tags": [{"key": "release", "value": "1.4.0"}, {"key": "browser", "value": "Firefox 140"}],
        "user": {"email": "sam@example.com"},
        "entries": [
            {"type": "exception", "data": {"values": [{"type": "TypeError", "value": "total is undefined", "stacktrace": {"frames": [
                {"filename": "/app.js", "function": "start", "lineNo": 3, "colNo": 1, "inApp": true, "context_line": "load(orders)", "vars": {"held": "made-up-local-value"}},
                {"filename": "/orders.js", "function": "load", "lineNo": 41, "colNo": 9, "inApp": true, "context_line": "return order.total.toFixed(2)"}
            ]}}]}},
            {"type": "breadcrumbs", "data": {"values": [{"type": "http", "category": "fetch", "message": "GET /orders", "level": "info", "timestamp": "2026-12-24T09:59:59Z", "data": {"status_code": 200}}]}},
            {"type": "request", "data": {"url": "https://shop.example.com/orders", "method": "GET", "headers": [["Cookie", "made-up-cookie"]]}}
        ]
    }))
    .into_response()
}

async fn fake_glitchtip() -> (String, Arc<FakeGlitchtip>) {
    let fake = Arc::new(FakeGlitchtip::default());
    let router = Router::new()
        .route("/api/0/projects/", get(projects))
        .route("/api/0/organizations/{organisation}/issues/", get(organisation_issues))
        .route("/api/0/projects/{organisation}/{project}/issues/", get(project_issues))
        .route("/api/0/issues/{id}/", get(one_issue))
        .route("/api/0/issues/{id}/events/latest/", get(latest_event))
        .layer(from_fn(authorise))
        .with_state(fake.clone());

    (serve(router).await, fake)
}

async fn add_glitchtip(server: &Server, base: &str, token: &str) -> (u16, Value) {
    server.user.json(server.user.post("/api/v1/chat-tool-servers").json(&json!({"name": "GlitchTip", "kind": "glitchtip", "url": base, "bearer_token": token}))).await
}

async fn call(server: &Server, token: &str, tool: &str, arguments: Value) -> Value {
    let anonymous = server.anonymous();
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": format!("glitchtip__{tool}"), "arguments": arguments}});
    let (status, reply) = anonymous.json(anonymous.post("/api/v1/mcp").header("authorization", format!("Bearer {token}")).json(&body)).await;

    assert_eq!(status, 200, "{reply}");

    reply["result"].clone()
}

fn text(result: &Value) -> String {
    result["content"][0]["text"].as_str().unwrap().to_string()
}

fn answer(result: &Value) -> Value {
    serde_json::from_str(&text(result)).unwrap_or_else(|_| panic!("not an answer: {result}"))
}

#[tokio::test]
async fn a_token_glitchtip_refuses_or_that_cannot_read_issues_is_not_added_and_says_what_to_check() {
    let server = Server::start().await;
    let (base, _) = fake_glitchtip().await;
    let expected = "GlitchTip refused that API token. Check it was copied whole, has the project:read and event:read scopes, and has not been revoked.";

    let (wrong, wrong_body) = add_glitchtip(&server, &base, "wrong").await;
    let (partial, partial_body) = add_glitchtip(&server, &base, PROJECTS_ONLY_TOKEN).await;
    let (missing, missing_body) = add_glitchtip(&server, &base, "").await;

    assert_eq!((wrong, wrong_body["message"].as_str()), (400, Some(expected)));
    assert_eq!((partial, partial_body["message"].as_str()), (400, Some(expected)));
    assert_eq!((missing, missing_body["error"].as_str()), (400, Some("api_key_required")));
}

#[tokio::test]
async fn an_address_that_is_not_a_glitchtip_is_not_added() {
    let server = Server::start().await;
    let elsewhere = serve(Router::new().fallback(|| async { "<!doctype html><title>Harbour</title>" })).await;

    let (status, body) = add_glitchtip(&server, &elsewhere, TOKEN).await;

    assert_eq!((status, body["message"].as_str()), (400, Some("Mycelium could not read GlitchTip's answer. Check the address is your GlitchTip's own, such as https://glitchtip.example.com.")));
}

#[tokio::test]
async fn it_offers_read_tools_only_and_never_returns_the_token() {
    let server = Server::start().await;
    let (base, _) = fake_glitchtip().await;

    let (status, added) = add_glitchtip(&server, &base, TOKEN).await;
    let stored = server.user.get("/api/v1/chat-tool-servers").send().await.unwrap().text().await.unwrap();
    let tools: Vec<(&str, &str, bool)> = added["tools"].as_array().unwrap().iter().map(|tool| (tool["name"].as_str().unwrap(), tool["kind"].as_str().unwrap(), tool["asks"].as_bool().unwrap())).collect();

    assert_eq!((status, added["kind"].as_str()), (201, Some("glitchtip")), "{added}");
    assert_eq!(tools, vec![("list_issues", "read", false), ("get_issue", "read", false), ("get_latest_event", "read", false)]);
    assert!(!stored.contains(TOKEN));
}

#[tokio::test]
async fn unresolved_issues_of_every_organisation_are_listed_newest_first() {
    let server = Server::start().await;
    let node = server.online_node("laptop").await;
    let (base, fake) = fake_glitchtip().await;
    add_glitchtip(&server, &base, TOKEN).await;
    fake.listings.lock().unwrap().clear();

    let listed = answer(&call(&server, &node.token, "list_issues", json!({})).await);
    let asked = fake.listings.lock().unwrap().clone();

    assert_eq!(listed["issues"].as_array().unwrap().iter().map(|issue| issue["id"].as_str().unwrap()).collect::<Vec<_>>(), vec!["9", "7"]);
    assert_eq!((listed["issues"][1]["title"].as_str(), listed["issues"][1]["project"].as_str(), listed["issues"][1]["events"].as_str()), (Some("TypeError: total is undefined"), Some("web"), Some("12")));
    assert_eq!(asked.iter().map(|(place, query)| (place.as_str(), query["query"].as_str())).collect::<Vec<_>>(), vec![("harbour", "is:unresolved"), ("orion", "is:unresolved")]);
}

#[tokio::test]
async fn issues_are_filtered_by_project_and_status() {
    let server = Server::start().await;
    let node = server.online_node("laptop").await;
    let (base, fake) = fake_glitchtip().await;
    add_glitchtip(&server, &base, TOKEN).await;
    fake.listings.lock().unwrap().clear();

    call(&server, &node.token, "list_issues", json!({"project": "Web shop", "status": "resolved", "limit": 5})).await;
    call(&server, &node.token, "list_issues", json!({"project": "api", "status": "all"})).await;
    let unknown = call(&server, &node.token, "list_issues", json!({"project": "willow"})).await;
    let strange = call(&server, &node.token, "list_issues", json!({"status": "lost"})).await;
    let asked = fake.listings.lock().unwrap().clone();

    assert_eq!((asked[0].0.as_str(), asked[0].1["query"].as_str(), asked[0].1["limit"].as_str()), ("harbour/web", "is:resolved", "5"));
    assert_eq!((asked[1].0.as_str(), asked[1].1.contains_key("query")), ("harbour/api", false));
    assert_eq!((unknown["isError"].clone(), text(&unknown)), (json!(true), "GlitchTip has no project called willow. Choose one of: web, api, atlas.".to_string()));
    assert_eq!((strange["isError"].clone(), text(&strange)), (json!(true), "Choose a status: unresolved, resolved, ignored, all.".to_string()));
    assert_eq!(asked.len(), 2);
}

#[tokio::test]
async fn an_issue_is_read_by_its_id_and_a_missing_one_says_so() {
    let server = Server::start().await;
    let node = server.online_node("laptop").await;
    let (base, _) = fake_glitchtip().await;
    add_glitchtip(&server, &base, TOKEN).await;

    let read = answer(&call(&server, &node.token, "get_issue", json!({"issue": "7"})).await);
    let missing = call(&server, &node.token, "get_issue", json!({"issue": 404})).await;
    let path = call(&server, &node.token, "get_issue", json!({"issue": "../projects"})).await;

    assert_eq!((read["title"].as_str(), read["release"].as_str(), read["link"].as_str()), (Some("TypeError: total is undefined"), Some("1.4.0"), Some("https://glitchtip.example.com/harbour/issues/7")));
    assert_eq!((missing["isError"].clone(), text(&missing)), (json!(true), "GlitchTip has no issue with that id.".to_string()));
    assert_eq!((path["isError"].clone(), text(&path)), (json!(true), "Give the issue's id in issue, the number from list_issues.".to_string()));
}

#[tokio::test]
async fn the_latest_event_has_its_stack_trace_breadcrumbs_url_and_tags_without_cookies_variables_or_the_user() {
    let server = Server::start().await;
    let node = server.online_node("laptop").await;
    let (base, _) = fake_glitchtip().await;
    add_glitchtip(&server, &base, TOKEN).await;

    let result = call(&server, &node.token, "get_latest_event", json!({"issue": "7"})).await;
    let event = answer(&result);
    let frames = event["exceptions"][0]["frames"].as_array().unwrap();

    assert_eq!((event["exceptions"][0]["type"].as_str(), event["exceptions"][0]["value"].as_str()), (Some("TypeError"), Some("total is undefined")));
    assert_eq!(frames.iter().map(|frame| (frame["file"].as_str().unwrap(), frame["function"].as_str().unwrap(), frame["line"].as_u64().unwrap())).collect::<Vec<_>>(), vec![("/app.js", "start", 3), ("/orders.js", "load", 41)]);
    assert_eq!(frames[1]["code"], "return order.total.toFixed(2)");
    assert_eq!(event["breadcrumbs"][0]["message"], "GET /orders");
    assert_eq!(event["url"], "https://shop.example.com/orders");
    assert_eq!(event["tags"], json!({"release": "1.4.0", "browser": "Firefox 140"}));

    for private in ["made-up-cookie", "made-up-local-value", "sam@example.com"] {
        assert!(!text(&result).contains(private), "{private} was returned");
    }
}
