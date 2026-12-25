use crate::common::{NodeLink, Server, eventually, serve};
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::Json;
use mycelium_proto::link::ControlToNode;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const API_TOKEN: &str = "glitchtip-api-token-0123456789";

#[derive(Default)]
struct Fake {
    envelopes: Vec<String>,
    bearer: Vec<String>,
    events_today: usize,
    last_seen: Option<String>,
}

type Shared = Arc<Mutex<Fake>>;

fn issue(id: &str, level: &str) -> Value {
    json!({
        "id": id, "title": format!("TypeError in issue {id}"), "culprit": "app.ts in render", "level": level,
        "permalink": format!("https://glitchtip.example.com/slop/issues/{id}"), "status": "unresolved",
        "firstSeen": "2026-12-11T10:00:00Z", "lastSeen": "2026-12-11T11:00:00Z", "lastRelease": {"version": "0.34.134"}
    })
}

fn fake_glitchtip(shared: Shared) -> Router {
    async fn projects(State(shared): State<Shared>, headers: HeaderMap) -> Json<Value> {
        shared.lock().unwrap().bearer.push(headers.get("authorization").and_then(|value| value.to_str().ok()).unwrap_or_default().to_string());

        Json(json!([{"id": "1", "slug": "mycelium-server", "name": "mycelium-server", "organization": {"slug": "slop"}}]))
    }

    async fn project_issues() -> Json<Value> {
        Json(json!([issue("7", "error")]))
    }

    async fn one_issue(State(shared): State<Shared>, Path(id): Path<String>) -> Json<Value> {
        let level = if id == "9" { "warning" } else { "error" };
        let mut found = issue(&id, level);

        if let Some(last_seen) = shared.lock().unwrap().last_seen.clone() {
            found["lastSeen"] = json!(last_seen);
        }

        if id == "5" {
            found["title"] = json!("Error: Test error from the bridge");
        }

        Json(found)
    }

    async fn events(State(shared): State<Shared>) -> Json<Value> {
        let count = shared.lock().unwrap().events_today;
        let now = chrono::Utc::now().to_rfc3339();

        Json(Value::Array((0..count).map(|n| json!({"date_received": now, "tags": [{"key": "user.id", "value": format!("install-{n}")}]})).collect()))
    }

    async fn envelope(State(shared): State<Shared>, body: Bytes) -> &'static str {
        shared.lock().unwrap().envelopes.push(String::from_utf8_lossy(&body).to_string());

        "{}"
    }

    Router::new()
        .route("/api/0/projects/", get(projects))
        .route("/api/0/projects/slop/mycelium-server/issues/", get(project_issues))
        .route("/api/0/issues/{id}/", get(one_issue))
        .route("/api/0/issues/{id}/events/", get(events))
        .route("/api/1/envelope/", post(envelope))
        .with_state(shared)
}

async fn operator_with_glitchtip() -> (Server, Shared, String) {
    let server = Server::start_with(|config| config.operators = vec!["dev@example.com".into()]).await;
    let shared = Shared::default();
    let address = serve(fake_glitchtip(shared.clone())).await;
    let (status, _) = server.user.json(server.user.put("/api/v1/error-reporting").json(&json!({"address": address, "api_token": API_TOKEN}))).await;

    assert_eq!(status, 204);

    (server, shared, address)
}

fn dsn(address: &str) -> String {
    address.replacen("http://", "http://0123456789abcdef@", 1) + "/1"
}

async fn project_in_a_group(server: &Server, node_id: Uuid) -> (Uuid, Uuid) {
    let (_, group) = server.user.json(server.user.post("/api/v1/groups").json(&json!({"name": "acme"}))).await;
    let group_id: Uuid = group["id"].as_str().unwrap().parse().unwrap();
    let owner = sqlx::query_scalar::<_, Uuid>("select id from users where email = 'dev@example.com'").fetch_one(&server.pool).await.unwrap();
    let project = sqlx::query_scalar::<_, Uuid>("insert into projects (owner, node_id, name, path, group_id) values ($1, $2, 'app', '/work/app', $3) returning id").bind(owner).bind(node_id).bind(group_id).fetch_one(&server.pool).await.unwrap();

    (project, group_id)
}

#[tokio::test]
async fn a_server_error_reaches_glitchtip_without_its_token_or_email_address_even_on_a_thread_that_reported_before() {
    let (server, shared, address) = operator_with_glitchtip().await;

    sentry::capture_message("nothing is sent before the DSN is set", sentry::Level::Error);

    let (status, _) = server.user.json(server.user.put("/api/v1/error-reporting/parts/server").json(&json!({"dsn": dsn(&address)}))).await;

    assert_eq!(status, 204);

    sentry::capture_message("sign-in for sam@example.com failed with Bearer myc_0123456789abcdef", sentry::Level::Error);
    sentry::Hub::current().client().expect("the server always has a client").flush(Some(std::time::Duration::from_secs(5)));

    let sent = eventually("the report reaches GlitchTip", || {
        let shared = shared.clone();

        async move { shared.lock().unwrap().envelopes.first().cloned() }
    })
    .await;

    assert_eq!(shared.lock().unwrap().envelopes.len(), 1);
    assert!(sent.contains("sign-in for"));
    assert!(sent.contains("\"environment\":\"test\""));
    assert!(!sent.contains("sam@example.com"));
    assert!(!sent.contains("myc_0123456789abcdef"));
}

#[tokio::test]
async fn a_node_is_told_its_dsn_when_it_connects_and_when_it_changes() {
    let (server, _, address) = operator_with_glitchtip().await;
    let mut link = server.online_node("atlas").await;
    let first = next_error_reporting(&mut link).await;

    server.user.json(server.user.put("/api/v1/error-reporting/parts/node").json(&json!({"dsn": dsn(&address)}))).await;

    let changed = next_error_reporting(&mut link).await;

    assert_eq!(first, (None, "test".to_string()));
    assert_eq!(changed, (Some(dsn(&address)), "test".to_string()));
}

async fn next_error_reporting(link: &mut NodeLink) -> (Option<String>, String) {
    loop {
        if let ControlToNode::ErrorReporting { dsn, environment } = link.raw().await {
            return (dsn, environment);
        }
    }
}

#[tokio::test]
async fn an_app_reads_only_its_own_dsn_and_settings_are_for_operators() {
    let (server, _, address) = operator_with_glitchtip().await;

    server.user.json(server.user.put("/api/v1/error-reporting/parts/web").json(&json!({"dsn": dsn(&address)}))).await;

    let other = server.second_user("alex@example.org").await;
    let (status, web) = other.json(other.get("/api/v1/error-reporting/client?part=web")).await;
    let (_, desktop) = other.json(other.get("/api/v1/error-reporting/client?part=desktop")).await;
    let (refused, _) = other.json(other.get("/api/v1/error-reporting/client?part=server")).await;
    let (forbidden, _) = other.json(other.get("/api/v1/error-reporting")).await;

    assert_eq!(status, 200);
    assert_eq!(web["dsn"], dsn(&address));
    assert_eq!(desktop["dsn"], Value::Null);
    assert_eq!(web["user"].as_str().unwrap().len(), 16);
    assert!(!web["user"].as_str().unwrap().contains("alex"));
    assert_eq!(refused, 404);
    assert_eq!(forbidden, 403);
}

#[tokio::test]
async fn settings_name_each_part_s_glitchtip_project_and_never_return_a_secret() {
    let (server, shared, address) = operator_with_glitchtip().await;

    server.user.json(server.user.put("/api/v1/error-reporting/parts/server").json(&json!({"dsn": dsn(&address)}))).await;

    let (status, settings) = server.user.json(server.user.get("/api/v1/error-reporting")).await;
    let text = settings.to_string();
    let server_part = settings["parts"].as_array().unwrap().iter().find(|part| part["part"] == "server").unwrap();
    let web_part = settings["parts"].as_array().unwrap().iter().find(|part| part["part"] == "web").unwrap();

    assert_eq!(status, 200);
    assert_eq!(server_part["project"], "mycelium-server");
    assert_eq!(server_part["last_report_at"], "2026-12-11T11:00:00Z");
    assert_eq!(web_part["has_dsn"], false);
    assert_eq!(settings["has_api_token"], true);
    assert!(!text.contains(API_TOKEN));
    assert!(!text.contains("0123456789abcdef@"));
    assert!(shared.lock().unwrap().bearer.contains(&format!("Bearer {API_TOKEN}")));
}

#[tokio::test]
async fn a_dsn_that_is_not_a_dsn_is_refused_with_how_to_fix_it() {
    let (server, _, _) = operator_with_glitchtip().await;
    let (status, body) = server.user.json(server.user.put("/api/v1/error-reporting/parts/server").json(&json!({"dsn": "not a dsn"}))).await;

    assert_eq!(status, 400);
    assert!(body["message"].as_str().unwrap().starts_with("Enter the DSN"));
}

#[tokio::test]
async fn a_new_error_opens_one_issue_with_no_owner_and_a_repeat_comments_on_it() {
    let (server, _, _) = operator_with_glitchtip().await;
    let link = server.online_node("atlas").await;
    let (project_id, group_id) = project_in_a_group(&server, link.id).await;
    let (status, route) = server.user.json(server.user.post("/api/v1/error-reporting/routes").json(&json!({"glitchtip_project": "mycelium-server", "project_id": project_id}))).await;
    let webhook = route["webhook_url"].as_str().unwrap().to_string();
    let path = webhook.split_once("/hooks/").map(|(_, rest)| format!("/hooks/{rest}")).unwrap();
    let alert = json!({"text": "GlitchTip Alert", "attachments": [{"title": "TypeError", "title_link": "https://glitchtip.example.com/slop/issues/7", "text": "app.ts"}]});

    assert_eq!(status, 200);

    let anonymous = server.anonymous();
    let first = anonymous.send(anonymous.post(&path).json(&alert)).await;
    let second = anonymous.send(anonymous.post(&path).json(&alert)).await;

    assert_eq!(first.status(), 204);
    assert_eq!(second.status(), 204);

    let issues = sqlx::query_as::<_, (Uuid, Vec<String>, Option<Uuid>, Option<String>)>("select id, labels, owner_conversation_id, author_name from group_issues where group_id = $1").bind(group_id).fetch_all(&server.pool).await.unwrap();

    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].1, vec!["error report".to_string()]);
    assert_eq!(issues[0].2, None);
    assert_eq!(issues[0].3.as_deref(), Some("GlitchTip"));

    let comments = sqlx::query_scalar::<_, String>("select body from group_issue_entries where issue_id = $1 and kind = 'comment'").bind(issues[0].0).fetch_all(&server.pool).await.unwrap();

    assert_eq!(comments.len(), 1);
    assert!(comments[0].contains("reported this error again"));
}

#[tokio::test]
async fn glitchtip_issues_reach_the_group_s_assistants_like_any_issue_when_opened_and_when_reported_again() {
    let (server, _, _) = operator_with_glitchtip().await;
    let link = server.online_node("atlas").await;
    let (project_id, group_id) = project_in_a_group(&server, link.id).await;
    let (provider, _) = crate::assistants::chat_provider(&server).await;
    let assistant = crate::assistants::create(&server.user, json!({"name": "Project Manager", "group_id": group_id})).await;
    let assistant_chat = crate::assistants::prompt_on(&server.user, assistant["id"].as_str().unwrap(), "Hello", crate::assistants::llama(&provider)).await;
    let assistant_chat_id: Uuid = assistant_chat["id"].as_str().unwrap().parse().unwrap();
    crate::assistants::finished_turns(&server, assistant_chat["id"].as_str().unwrap(), 1).await;
    let (_, route) = server.user.json(server.user.post("/api/v1/error-reporting/routes").json(&json!({"glitchtip_project": "mycelium-server", "project_id": project_id}))).await;
    let path = route["webhook_url"].as_str().unwrap().split_once("/hooks/").map(|(_, rest)| format!("/hooks/{rest}")).unwrap();
    let alert = json!({"attachments": [{"title": "TypeError", "title_link": "https://glitchtip.example.com/slop/issues/7"}]});
    let anonymous = server.anonymous();
    let heard = |words: &'static str| {
        let server = &server;

        async move { server.events(assistant_chat_id).await.iter().any(|event| event.to_string().contains(words)).then_some(()) }
    };

    anonymous.send(anonymous.post(&path).json(&alert)).await;
    eventually("the group's assistant to hear about the new issue", || heard("GlitchTip opened issue #1")).await;
    anonymous.send(anonymous.post(&path).json(&alert)).await;
    eventually("the group's assistant to hear the error came back", || heard("GlitchTip commented on issue #1")).await;

    let body = sqlx::query_scalar::<_, String>("select body from group_issues where group_id = $1").bind(group_id).fetch_one(&server.pool).await.unwrap();

    assert!(body.starts_with("GlitchTip reported an error in app."), "{body}");
}

#[tokio::test]
async fn a_closed_issue_stays_closed_on_a_repeated_alert_and_reopens_when_a_new_event_arrives() {
    let (server, shared, _) = operator_with_glitchtip().await;
    let link = server.online_node("atlas").await;
    let (project_id, group_id) = project_in_a_group(&server, link.id).await;
    let (_, route) = server.user.json(server.user.post("/api/v1/error-reporting/routes").json(&json!({"glitchtip_project": "mycelium-server", "project_id": project_id}))).await;
    let path = route["webhook_url"].as_str().unwrap().split_once("/hooks/").map(|(_, rest)| format!("/hooks/{rest}")).unwrap();
    let alert = json!({"attachments": [{"title": "Error", "title_link": "https://glitchtip.example.com/slop/issues/5"}]});
    let anonymous = server.anonymous();

    anonymous.send(anonymous.post(&path).json(&alert)).await;

    let (issue_id, title) = sqlx::query_as::<_, (Uuid, String)>("select id, title from group_issues where group_id = $1").bind(group_id).fetch_one(&server.pool).await.unwrap();

    assert_eq!(title, "Error: Test error from the bridge");

    let (status, _) = server.user.json(server.user.patch(&format!("/api/v1/group-issues/{issue_id}")).json(&json!({"open": false}))).await;

    assert_eq!(status, 200);

    anonymous.send(anonymous.post(&path).json(&alert)).await;

    let after_repeat = sqlx::query_as::<_, (Uuid, bool)>("select id, open from group_issues where group_id = $1").bind(group_id).fetch_all(&server.pool).await.unwrap();

    assert_eq!(after_repeat, vec![(issue_id, false)]);

    shared.lock().unwrap().last_seen = Some((chrono::Utc::now() + chrono::Duration::minutes(1)).to_rfc3339());
    anonymous.send(anonymous.post(&path).json(&alert)).await;

    let after_new_event = sqlx::query_as::<_, (Uuid, bool)>("select id, open from group_issues where group_id = $1").bind(group_id).fetch_all(&server.pool).await.unwrap();
    let comments = sqlx::query_scalar::<_, i64>("select count(*) from group_issue_entries where issue_id = $1 and kind = 'comment'").bind(issue_id).fetch_one(&server.pool).await.unwrap();

    assert_eq!(after_new_event, vec![(issue_id, true)]);
    assert_eq!(comments, 1);
}

#[tokio::test]
async fn a_warning_waits_until_it_reaches_the_limits() {
    let (server, shared, _) = operator_with_glitchtip().await;
    let link = server.online_node("atlas").await;
    let (project_id, group_id) = project_in_a_group(&server, link.id).await;
    let (_, route) = server.user.json(server.user.post("/api/v1/error-reporting/routes").json(&json!({"glitchtip_project": "mycelium-server", "project_id": project_id}))).await;
    let path = route["webhook_url"].as_str().unwrap().split_once("/hooks/").map(|(_, rest)| format!("/hooks/{rest}")).unwrap();
    let alert = json!({"attachments": [{"title": "Network error", "title_link": "https://glitchtip.example.com/slop/issues/9"}]});
    let anonymous = server.anonymous();
    let count = || sqlx::query_scalar::<_, i64>("select count(*) from group_issues where group_id = $1").bind(group_id).fetch_one(&server.pool);

    shared.lock().unwrap().events_today = 4;
    anonymous.send(anonymous.post(&path).json(&alert)).await;

    assert_eq!(count().await.unwrap(), 0);

    shared.lock().unwrap().events_today = 5;
    anonymous.send(anonymous.post(&path).json(&alert)).await;

    assert_eq!(count().await.unwrap(), 1);
}

#[tokio::test]
async fn a_webhook_with_the_wrong_secret_is_refused() {
    let (server, _, _) = operator_with_glitchtip().await;
    let link = server.online_node("atlas").await;
    let (project_id, _) = project_in_a_group(&server, link.id).await;
    let (_, route) = server.user.json(server.user.post("/api/v1/error-reporting/routes").json(&json!({"glitchtip_project": "mycelium-server", "project_id": project_id}))).await;
    let anonymous = server.anonymous();
    let response = anonymous.send(anonymous.post(&format!("/hooks/glitchtip/{}/wrong", route["id"].as_str().unwrap())).json(&json!({"attachments": []}))).await;

    assert_eq!(response.status(), 401);
}

#[tokio::test]
#[ignore = "needs a GlitchTip whose worker can reach 127.0.0.1: set MYCELIUM_TEST_GLITCHTIP_URL, _TOKEN, _ORGANISATION and _DSN for its mycelium-server project, then run with --ignored"]
async fn a_real_server_error_reaches_glitchtip_scrubbed_and_its_alert_opens_an_issue() {
    let setting = |name: &str| std::env::var(format!("MYCELIUM_TEST_GLITCHTIP_{name}")).unwrap_or_else(|_| panic!("set MYCELIUM_TEST_GLITCHTIP_{name}"));
    let (address, token, organisation, server_dsn) = (setting("URL"), setting("TOKEN"), setting("ORGANISATION"), setting("DSN"));
    let server = Server::start_with(|config| config.operators = vec!["dev@example.com".into()]).await;
    let link = server.online_node("atlas").await;
    let (project_id, group_id) = project_in_a_group(&server, link.id).await;

    server.user.json(server.user.put("/api/v1/error-reporting").json(&json!({"address": address, "api_token": token}))).await;
    server.user.json(server.user.put("/api/v1/error-reporting/parts/server").json(&json!({"dsn": server_dsn}))).await;

    let (_, route) = server.user.json(server.user.post("/api/v1/error-reporting/routes").json(&json!({"glitchtip_project": "mycelium-server", "project_id": project_id}))).await;
    let glitchtip = reqwest::Client::new();
    let alert = glitchtip
        .post(format!("{address}/api/0/projects/{organisation}/mycelium-server/alerts/"))
        .bearer_auth(&token)
        .json(&json!({"name": format!("mycelium {}", Uuid::new_v4()), "timespan_minutes": 1, "quantity": 1, "uptime": false, "alertRecipients": [{"recipientType": "webhook", "url": route["webhook_url"]}]}))
        .send()
        .await
        .unwrap();

    assert!(alert.status().is_success(), "GlitchTip refused the alert: {}", alert.status());

    let marker = Uuid::new_v4().simple().to_string();

    sentry::capture_message(&format!("sign-in {marker} for sam@example.com failed with Bearer myc_0123456789abcdef"), sentry::Level::Error);
    sentry::Hub::main().client().expect("the server reports to GlitchTip once its DSN is set").flush(Some(std::time::Duration::from_secs(10)));

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(240);
    let opened = loop {
        let found = sqlx::query_as::<_, (Uuid, Vec<String>, Option<Uuid>, String)>("select id, labels, owner_conversation_id, title from group_issues where group_id = $1").bind(group_id).fetch_all(&server.pool).await.unwrap();

        if let Some(issue) = found.into_iter().find(|issue| issue.3.contains(&marker)) {
            break issue;
        }

        assert!(tokio::time::Instant::now() < deadline, "GlitchTip's alert never opened an issue");
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    };

    assert_eq!(opened.1, vec!["error report".to_string()]);
    assert_eq!(opened.2, None);

    let issues: Value = glitchtip.get(format!("{address}/api/0/projects/{organisation}/mycelium-server/issues/?limit=100")).bearer_auth(&token).send().await.unwrap().json().await.unwrap();
    let issue_id = issues.as_array().unwrap().iter().find(|issue| issue["title"].as_str().is_some_and(|title| title.contains(&marker))).and_then(|issue| issue["id"].as_str()).expect("GlitchTip has the report").to_string();
    let stored = glitchtip.get(format!("{address}/api/0/issues/{issue_id}/events/latest/")).bearer_auth(&token).send().await.unwrap().text().await.unwrap();

    assert!(stored.contains(&marker), "{stored}");
    assert!(!stored.contains("sam@example.com"));
    assert!(!stored.contains("myc_0123456789abcdef"));
}


fn envelope_for(dsn: &str) -> String {
    format!("{}\n{}\n{}\n", json!({"dsn": dsn, "sent_at": "2026-12-21T10:00:00Z"}), json!({"type": "event"}), json!({"message": "Sam's page failed"}))
}

#[tokio::test]
async fn a_browser_error_report_for_the_web_dsn_reaches_glitchtip_through_the_tunnel() {
    let (server, shared, address) = operator_with_glitchtip().await;

    server.user.json(server.user.put("/api/v1/error-reporting/parts/web").json(&json!({"dsn": dsn(&address)}))).await;

    let anonymous = server.anonymous();
    let envelope = envelope_for(&dsn(&address));
    let response = anonymous.send(anonymous.post("/api/v1/error-reporting/tunnel").header("content-type", "application/x-sentry-envelope").body(envelope.clone())).await;

    assert_eq!(response.status(), 200);
    assert_eq!(shared.lock().unwrap().envelopes, vec![envelope]);
}

#[tokio::test]
async fn the_tunnel_refuses_an_envelope_for_any_other_dsn_or_none() {
    let (server, shared, address) = operator_with_glitchtip().await;

    server.user.json(server.user.put("/api/v1/error-reporting/parts/web").json(&json!({"dsn": dsn(&address)}))).await;
    server.user.json(server.user.put("/api/v1/error-reporting/parts/desktop").json(&json!({"dsn": address.replacen("http://", "http://fedcba9876543210@", 1) + "/2"}))).await;

    let anonymous = server.anonymous();
    let other = anonymous.send(anonymous.post("/api/v1/error-reporting/tunnel").body(envelope_for("https://0123456789abcdef@errors.example.org/7"))).await;
    let desktop = anonymous.send(anonymous.post("/api/v1/error-reporting/tunnel").body(envelope_for(&(address.replacen("http://", "http://fedcba9876543210@", 1) + "/2")))).await;
    let headless = anonymous.send(anonymous.post("/api/v1/error-reporting/tunnel").body("{}\n{\"type\":\"event\"}\n{}\n")).await;
    let garbage = anonymous.send(anonymous.post("/api/v1/error-reporting/tunnel").body("not an envelope")).await;

    assert_eq!([other.status(), desktop.status(), headless.status(), garbage.status()], [400, 400, 400, 400]);
    assert!(shared.lock().unwrap().envelopes.is_empty());
}

#[tokio::test]
async fn the_tunnel_refuses_an_envelope_over_one_megabyte() {
    let (server, shared, address) = operator_with_glitchtip().await;

    server.user.json(server.user.put("/api/v1/error-reporting/parts/web").json(&json!({"dsn": dsn(&address)}))).await;

    let anonymous = server.anonymous();
    let envelope = envelope_for(&dsn(&address)) + &"x".repeat(1024 * 1024);
    let response = anonymous.send(anonymous.post("/api/v1/error-reporting/tunnel").body(envelope)).await;

    assert_eq!(response.status(), 413);
    assert!(shared.lock().unwrap().envelopes.is_empty());
}

#[tokio::test]
async fn a_pool_timeout_report_names_the_connections_in_use_and_what_the_database_was_waiting_on() {
    let server = Server::start_with(|config| {
        config.operators = vec!["dev@example.com".into()];
        config.database_pool_size = 3;
        config.database_acquire_timeout = std::time::Duration::from_millis(250);
        config.scheduler_tick = std::time::Duration::from_millis(200);
    })
    .await;
    let shared = Shared::default();
    let address = serve(fake_glitchtip(shared.clone())).await;

    server.user.json(server.user.put("/api/v1/error-reporting").json(&json!({"address": address, "api_token": API_TOKEN}))).await;
    server.user.json(server.user.put("/api/v1/error-reporting/parts/server").json(&json!({"dsn": dsn(&address)}))).await;

    let mut holder = server.pool.begin().await.unwrap();
    sqlx::query("lock table schedules, watches, conversations in access exclusive mode").execute(&mut *holder).await.unwrap();

    let report = eventually("a background loop reports the exhausted pool", || {
        let shared = shared.clone();

        async move { shared.lock().unwrap().envelopes.iter().find(|envelope| envelope.contains("pool timed out")).cloned() }
    })
    .await;

    holder.rollback().await.unwrap();

    assert!(report.contains("1 of 1"), "{report}");
    assert!(report.contains("on Lock/"), "{report}");
}
