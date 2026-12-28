use crate::common;
use axum::Json;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::response::Response;
use axum::routing::{get, post};
use crate::common::{NodeLink, Server, serve};
use futures_util::stream;
use mycelium_proto::conversation::{AgentId, LoginInfo, LoginState};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use serde_json::{Value, json};
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

type Requests = Arc<Mutex<Vec<Value>>>;

pub(super) fn fake_openai() -> (Router, Requests) {
    async fn models() -> Json<Value> {
        Json(json!({"object": "list", "data": [{"id": "llama3.2"}]}))
    }

    async fn completions(State(requests): State<Requests>, Json(request): Json<Value>) -> Response {
        requests.lock().unwrap().push(request);

        let chunk = |content: &str| format!("data: {}\n\n", json!({"choices": [{"delta": {"content": content}}]}));
        let lines = vec![chunk("Hello"), chunk(" there"), "data: [DONE]\n\n".to_string()];
        let body = stream::iter(lines.into_iter().map(|line| Ok::<Bytes, Infallible>(Bytes::from(line))));

        Response::builder().header("content-type", "text/event-stream").body(Body::from_stream(body)).unwrap()
    }

    let requests = Requests::default();
    let router = Router::new().route("/v1/models", get(models)).route("/v1/chat/completions", post(completions)).with_state(requests.clone());

    (router, requests)
}

pub(super) async fn add_provider(server: &Server, base: &str) -> Value {
    let (status, provider) = server.user.json(server.user.post("/api/v1/model-providers").json(&json!({"kind": "openai_compatible", "name": "Ollama", "base_url": format!("{base}/v1")}))).await;
    assert_eq!(status, 201, "{provider}");

    provider
}

async fn finished_turns(server: &Server, id: Uuid, turns: usize) {
    common::eventually("the reply to end", || async { (server.events(id).await.iter().filter(|event| event["kind"] == "turn_end").count() == turns).then_some(()) }).await;
}

pub fn login(account: &str, state: LoginState) -> LoginInfo {
    LoginInfo { managed: false, plan: None, usage_note: None, agent: AgentId::Claude, account: Some(account.into()), method: "oauth_token".into(), state, usage_left: None, windows: vec![], usage_read_at: None, reset_credits: None, out_of_credits: None }
}

pub async fn next_command(link: &mut NodeLink) -> ControlToNode {
    loop {
        let message = link.next().await;

        if !matches!(message, ControlToNode::Git { .. }) {
            return message;
        }
    }
}

pub async fn expect_prompt(link: &mut NodeLink) -> String {
    match next_command(link).await {
        ControlToNode::Prompt { text, .. } => text,
        other => panic!("expected prompt, got {other:?}"),
    }
}

pub async fn report_accounts(server: &Server, link: &mut NodeLink, accounts: Vec<LoginInfo>) {
    link.send(NodeToControl::Logins { logins: accounts }).await;

    let user = server.user.clone();
    let id = link.id;
    common::eventually("the accounts", || async {
        let (_, nodes) = user.json(user.get("/api/v1/nodes")).await;
        let node = nodes.as_array().unwrap().iter().find(|node| node["id"] == json!(id)).unwrap().clone();

        (!node["logins"].as_array().unwrap().is_empty()).then_some(())
    })
    .await;
}

pub async fn allow_any_model_on(server: &Server, link: &mut NodeLink) {
    let (status, body) = server.user.json(server.user.put("/api/v1/agent-settings").json(&json!({"default_modes": {}, "any_model": [{"agent": "claude"}]}))).await;
    assert_eq!(status, 200, "{body}");

    report_accounts(server, link, vec![with_usage("sam@example.com", 80)]).await;
}

pub async fn node_with_accounts(server: &Server, version: &str, accounts: Vec<LoginInfo>) -> NodeLink {
    let mut link = server.online_node_as("laptop", version).await;
    report_accounts(server, &mut link, accounts).await;

    link
}

async fn idle_conversation(server: &Server, link: &mut NodeLink, account: &str) -> Uuid {
    let (status, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "account": account, "prompt": "Fix the flaky test"}))).await;
    assert_eq!(status, 201, "{created}");
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();

    match next_command(link).await {
        ControlToNode::StartSession { .. } => {}
        other => panic!("expected start_session, got {other:?}"),
    }
    link.start_session(id, "acp-1").await;
    expect_prompt(link).await;
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "end_turn".into(), usage: None }).await;

    let user = server.user.clone();
    common::eventually("the turn to end", || async { (user.json(user.get(&format!("/api/v1/conversations/{id}"))).await.1["status"] == "review").then_some(()) }).await;

    id
}

async fn continue_on(server: &Server, id: Uuid, body: Value) -> (u16, Value) {
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/continue")).json(&body)).await
}

#[tokio::test]
async fn moving_to_another_agent_drops_the_old_agents_models_and_settings() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let id = idle_conversation(&server, &mut link, "sam@example.com").await;
    sqlx::query("update conversations set model = 'gpt-6.1-sol', mode = 'auto', options = $2 where id = $1")
        .bind(id)
        .bind(json!({"models": {"currentModelId": "gpt-6.1-sol", "availableModels": [{"modelId": "gpt-6.1-sol", "name": "gpt-6.1-sol"}]}, "config_options": [{"id": "reasoning", "currentValue": "medium"}]}))
        .execute(&server.pool)
        .await
        .unwrap();

    let (status, body) = continue_on(&server, id, json!({"agent": "codex"})).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!((body["agent"].clone(), body.get("options").cloned().unwrap_or(Value::Null), body["model"].clone()), (json!("codex"), Value::Null, Value::Null), "{body}");
}

#[tokio::test]
async fn continuing_on_another_account_resumes_the_same_session_there() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn), login("work@example.org", LoginState::SignedIn)]).await;
    let id = idle_conversation(&server, &mut link, "sam@example.com").await;

    let (status, body) = continue_on(&server, id, json!({"agent": "claude", "account": "work@example.org"})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["account"], "work@example.org");
    assert_eq!(body["acp_session_id"], "acp-1");

    match next_command(&mut link).await {
        ControlToNode::CloseSession { conversation_id } => assert_eq!(conversation_id, id),
        other => panic!("expected close_session, got {other:?}"),
    }

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Carry on"}))).await;
    assert_eq!(status, 204);

    match next_command(&mut link).await {
        ControlToNode::StartSession { resume, account, .. } => assert_eq!((resume.as_deref(), account.as_deref()), (Some("acp-1"), Some("work@example.org"))),
        other => panic!("expected start_session, got {other:?}"),
    }

    let events = server.events(id).await;
    let continued = events.iter().find(|event| event["kind"] == "continued").expect("a continued event");
    assert_eq!(continued["payload"]["kind"], "account");
    assert_eq!(continued["payload"]["account"], "work@example.org");
    assert_eq!(continued["payload"]["from"]["account"], "sam@example.com");
}

#[tokio::test]
async fn continuing_on_another_node_that_lacks_the_folder_is_refused_and_says_to_move() {
    let server = Server::start().await;
    let mut laptop = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let id = idle_conversation(&server, &mut laptop, "sam@example.com").await;
    let mut desktop = server.online_node_as("desktop", "v0.11.0").await;
    desktop.send(NodeToControl::Logins { logins: vec![login("sam@example.com", LoginState::SignedIn)] }).await;
    let user = server.user.clone();
    let desktop_id = desktop.id;
    common::eventually("the desktop's account", || async {
        let (_, nodes) = user.json(user.get("/api/v1/nodes")).await;

        nodes.as_array().unwrap().iter().any(|node| node["id"] == json!(desktop_id) && !node["logins"].as_array().unwrap().is_empty()).then_some(())
    })
    .await;

    let answer_missing = async {
        loop {
            if let ControlToNode::Git { request_id, .. } = desktop.next().await {
                desktop.send(NodeToControl::GitResult { request_id, ok: false, output: Value::Null, error: Some("The folder /work/app does not exist on this node.".into()) }).await;

                break;
            }
        }
    };
    let ((status, body), ()) = tokio::join!(continue_on(&server, id, json!({"agent": "claude", "account": "sam@example.com", "node_id": desktop_id})), answer_missing);
    let (_, unchanged) = server.user.json(server.user.get(&format!("/api/v1/conversations/{id}"))).await;

    assert_eq!((status, body["error"].clone()), (409, json!("folder_missing")), "{body}");
    assert_eq!(unchanged["node_id"], json!(laptop.id));
}

#[tokio::test]
async fn continuing_on_an_account_that_is_not_signed_in_is_refused() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn), login("work@example.org", LoginState::SignedOut)]).await;
    let id = idle_conversation(&server, &mut link, "sam@example.com").await;

    let (status, body) = continue_on(&server, id, json!({"agent": "claude", "account": "work@example.org"})).await;

    assert_eq!((status, body["error"].as_str()), (409, Some("account_not_signed_in")));
}

#[tokio::test]
async fn continuing_on_the_account_it_already_uses_is_refused() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let id = idle_conversation(&server, &mut link, "sam@example.com").await;

    let (status, body) = continue_on(&server, id, json!({"agent": "claude", "account": "sam@example.com"})).await;

    assert_eq!((status, body["error"].as_str()), (409, Some("same_target")));
}

#[tokio::test]
async fn picking_the_account_a_routed_conversation_already_runs_on_pins_it_instead_of_refusing() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn), login("work@example.org", LoginState::SignedIn)]).await;
    let (status, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "prompt": "Fix the flaky test", "routing": "claude_any"}))).await;
    assert_eq!(status, 201, "{created}");
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();

    match next_command(&mut link).await {
        ControlToNode::StartSession { account, .. } => assert_eq!(account.as_deref(), Some("sam@example.com")),
        other => panic!("expected start_session, got {other:?}"),
    }
    link.start_session(id, "acp-1").await;
    expect_prompt(&mut link).await;
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "end_turn".into(), usage: None }).await;
    common::eventually("the turn to end", || async { (server.conversation(id).await["status"] == "review").then_some(()) }).await;

    let (status, body) = continue_on(&server, id, json!({"agent": "claude", "account": "sam@example.com"})).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!((body["routing"].clone(), body["account"].clone()), (Value::Null, json!("sam@example.com")), "{body}");
    assert_eq!(server.conversation(id).await["routing"], Value::Null);
}

#[tokio::test]
async fn a_turn_error_after_an_account_switch_starts_a_fresh_session_and_redelivers_the_queue_once() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn), login("work@example.org", LoginState::SignedIn)]).await;
    let id = idle_conversation(&server, &mut link, "sam@example.com").await;
    let events_before = server.events(id).await;

    let (status, body) = continue_on(&server, id, json!({"agent": "claude", "account": "work@example.org"})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["acp_session_id"], "acp-1");

    match next_command(&mut link).await {
        ControlToNode::CloseSession { conversation_id } => assert_eq!(conversation_id, id),
        other => panic!("expected close_session, got {other:?}"),
    }
    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Carry on"}))).await;
    assert_eq!(status, 204);
    match next_command(&mut link).await {
        ControlToNode::StartSession { resume, account, .. } => assert_eq!((resume.as_deref(), account.as_deref()), (Some("acp-1"), Some("work@example.org"))),
        other => panic!("expected start_session, got {other:?}"),
    }
    link.start_session(id, "acp-2").await;
    assert_eq!(expect_prompt(&mut link).await, "Carry on");

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 5, message: "A turn is already running".into() }).await;
    common::eventually("the failure to retire the stale session id", || async {
        let row = server.conversation(id).await;
        (row["status"] == "failed" && row["acp_session_id"].is_null()).then_some(())
    })
    .await;
    let history: Option<Vec<String>> = sqlx::query_scalar("select previous_session_ids from conversations where id = $1").bind(id).fetch_one(&server.pool).await.unwrap();
    assert_eq!(history, Some(vec!["acp-2".to_string()]), "the stale session id must be kept in the history");

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Try again"}))).await;
    assert_eq!(status, 204);
    match next_command(&mut link).await {
        ControlToNode::StartSession { resume, account, .. } => assert_eq!((resume, account.as_deref()), (None, Some("work@example.org"))),
        other => panic!("expected a fresh start_session, got {other:?}"),
    }
    link.start_session(id, "acp-3").await;
    let redelivered = expect_prompt(&mut link).await;
    assert!(redelivered.starts_with("This conversation continues from Claude Code (work@example.org).") && redelivered.ends_with("\n\nCarry on"), "{redelivered}");
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 6, stop_reason: "end_turn".into(), usage: None }).await;
    assert_eq!(expect_prompt(&mut link).await, "Try again");

    let events = server.events(id).await;
    assert!(events.starts_with(&events_before), "history must be preserved");
    assert_eq!(events.iter().filter(|event| event["kind"] == "user_message" && !event["payload"]["redelivery_of"].is_null()).count(), 1, "each queued message is redelivered exactly once");
}

#[tokio::test]
async fn continuing_while_the_agent_is_working_interrupts_it_and_then_continues() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn), login("work@example.org", LoginState::SignedIn)]).await;
    let (_, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "account": "sam@example.com", "prompt": "Work"}))).await;
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
    match next_command(&mut link).await {
        ControlToNode::StartSession { .. } => {}
        other => panic!("expected start_session, got {other:?}"),
    }
    link.start_session(id, "acp-1").await;
    expect_prompt(&mut link).await;

    let asked = std::time::Instant::now();
    let continuing = tokio::spawn({
        let server_user = server.user.clone();
        async move { server_user.json(server_user.post(&format!("/api/v1/conversations/{id}/continue")).json(&json!({"agent": "claude", "account": "work@example.org"}))).await }
    });

    loop {
        if let ControlToNode::Cancel { conversation_id } = next_command(&mut link).await
            && conversation_id == id
        {
            break;
        }
    }

    let interrupted_after = asked.elapsed();
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 1, stop_reason: "cancelled".into(), usage: None }).await;
    let (status, body) = continuing.await.unwrap();

    assert!(interrupted_after < std::time::Duration::from_secs(1), "{interrupted_after:?}");
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["account"], "work@example.org");
}

#[tokio::test]
async fn continuing_on_an_outdated_node_asks_for_an_update() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.9.0", vec![login("sam@example.com", LoginState::SignedIn), login("work@example.org", LoginState::SignedIn)]).await;
    let id = idle_conversation(&server, &mut link, "sam@example.com").await;

    let (status, body) = continue_on(&server, id, json!({"agent": "claude", "account": "work@example.org"})).await;

    assert_eq!((status, body["error"].as_str()), (409, Some("node_outdated")));
    assert_eq!(body["message"], "Update laptop to continue on another account.");
}

#[tokio::test]
async fn continuing_on_another_harness_seeds_the_first_prompt_with_the_handoff() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let id = idle_conversation(&server, &mut link, "sam@example.com").await;
    let touched = json!({"update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Edit", "locations": [{"path": "/work/app/src/lib.rs"}]}});
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 10, update: touched }).await;
    link.barrier(id, 11).await;

    let (status, body) = continue_on(&server, id, json!({"agent": "codex"})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!((body["agent"].clone(), body["acp_session_id"].clone()), (json!("codex"), Value::Null));

    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Carry on"}))).await;
    match next_command(&mut link).await {
        ControlToNode::CloseSession { .. } => {}
        other => panic!("expected close_session, got {other:?}"),
    }
    match next_command(&mut link).await {
        ControlToNode::StartSession { agent, resume, .. } => assert_eq!((agent, resume), (AgentId::Codex, None)),
        other => panic!("expected start_session, got {other:?}"),
    }

    link.start_session(id, "codex-1").await;
    let first = expect_prompt(&mut link).await;
    assert!(first.starts_with("This conversation continues from Claude Code (sam@example.com)."), "{first}");
    assert!(first.contains("Fix the flaky test") && first.contains("/work/app/src/lib.rs"), "{first}");
    assert!(first.ends_with("Carry on"), "{first}");

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 20, stop_reason: "end_turn".into(), usage: None }).await;
    let user = server.user.clone();
    common::eventually("the second turn to end", || async { (user.json(user.get(&format!("/api/v1/conversations/{id}"))).await.1["status"] == "review").then_some(()) }).await;
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Again"}))).await;

    assert_eq!(expect_prompt(&mut link).await, "Again");

    let events = server.events(id).await;
    let typed: Vec<&str> = events.iter().filter(|event| event["kind"] == "user_message").map(|event| event["payload"]["text"].as_str().unwrap()).collect();
    assert_eq!(typed, vec!["Fix the flaky test", "Carry on", "Again"]);
}

#[tokio::test]
async fn the_handoff_tells_the_new_agent_the_current_to_do_list() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let id = idle_conversation(&server, &mut link, "sam@example.com").await;
    let plan = json!({"update": {"sessionUpdate": "plan", "entries": [{"content": "Reproduce the flake", "status": "completed"}, {"content": "Fix the race", "status": "in_progress"}, {"content": "Open a merge request", "status": "pending"}]}});
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 10, update: plan }).await;
    link.barrier(id, 11).await;

    continue_on(&server, id, json!({"agent": "codex"})).await;
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Carry on"}))).await;
    next_command(&mut link).await;
    next_command(&mut link).await;
    link.start_session(id, "codex-1").await;
    let first = expect_prompt(&mut link).await;

    assert!(first.contains("- [completed] Reproduce the flake\n- [in_progress] Fix the race\n- [pending] Open a merge request"), "{first}");
}

#[tokio::test]
async fn a_refused_start_after_continuing_elsewhere_fails_the_conversation_and_the_next_prompt_starts_afresh() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let id = idle_conversation(&server, &mut link, "sam@example.com").await;
    continue_on(&server, id, json!({"agent": "codex"})).await;

    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Carry on"}))).await;
    assert!(matches!(next_command(&mut link).await, ControlToNode::CloseSession { .. }));
    assert!(matches!(next_command(&mut link).await, ControlToNode::StartSession { .. }));
    expect_prompt(&mut link).await;
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 30, message: "codex is not installed on this node.".into() }).await;

    let user = server.user.clone();
    let failed = common::eventually("the conversation to fail", || async {
        let (_, conversation) = user.json(user.get(&format!("/api/v1/conversations/{id}"))).await;

        (conversation["status"] == "failed").then_some(conversation)
    })
    .await;
    assert_eq!(failed["agent_active"], json!(false));

    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Try again"}))).await;
    assert!(matches!(next_command(&mut link).await, ControlToNode::StartSession { agent: AgentId::Codex, .. }));
}

#[tokio::test]
async fn the_handoff_is_prepended_once_even_if_the_new_session_has_not_reported_its_id() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let id = idle_conversation(&server, &mut link, "sam@example.com").await;
    continue_on(&server, id, json!({"agent": "codex"})).await;

    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Carry on"}))).await;
    assert!(matches!(next_command(&mut link).await, ControlToNode::CloseSession { .. }));
    assert!(matches!(next_command(&mut link).await, ControlToNode::StartSession { .. }));
    let first = expect_prompt(&mut link).await;
    assert!(first.starts_with("This conversation continues from"), "{first}");

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 20, stop_reason: "end_turn".into(), usage: None }).await;
    let user = server.user.clone();
    common::eventually("the first turn to end", || async { (user.json(user.get(&format!("/api/v1/conversations/{id}"))).await.1["status"] == "review").then_some(()) }).await;
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Again"}))).await;

    assert_eq!(expect_prompt(&mut link).await, "Again");
}

#[tokio::test]
async fn the_previous_session_is_not_offered_for_import_after_a_harness_switch() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let id = idle_conversation(&server, &mut link, "sam@example.com").await;
    continue_on(&server, id, json!({"agent": "codex"})).await;
    sqlx::query("insert into transcripts (node_id, path, bytes) values ($1, '.claude/projects/-work-app/acp-1.jsonl', 10)").bind(link.id).execute(&server.pool).await.unwrap();

    let (_, statuses) = server.user.json(server.user.get("/api/v1/imports")).await;
    let claude = statuses.as_array().unwrap().iter().find(|row| row["node_id"] == json!(link.id) && row["agent"] == "claude").unwrap();

    assert_eq!((claude["found"].clone(), claude["imported"].clone()), (json!(1), json!(1)));
}

#[tokio::test]
async fn continuing_on_a_chat_model_sends_the_handoff_then_only_new_turns_and_can_return_to_the_harness() {
    let server = Server::start().await;
    let (router, requests) = fake_openai();
    let base = serve(router).await;
    let provider = add_provider(&server, &base).await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let id = idle_conversation(&server, &mut link, "sam@example.com").await;

    let (status, body) = continue_on(&server, id, json!({"agent": "chat", "provider_id": provider["id"]})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!((body["agent"].clone(), body["model"].clone()), (json!("chat"), json!("llama3.2")));

    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "More"}))).await;
    finished_turns(&server, id, 2).await;
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Again"}))).await;
    finished_turns(&server, id, 3).await;

    let sent = requests.lock().unwrap().clone();
    let said = |request: &Value| request["messages"].as_array().unwrap().iter().filter(|message| message["role"] != "system").cloned().collect::<Vec<_>>();
    let first = said(&sent[0]);
    let content = first[0]["content"].as_str().unwrap();
    assert_eq!(first.len(), 1);
    assert!(content.starts_with("This conversation continues from Claude Code (sam@example.com)."), "{content}");
    assert!(content.contains("Fix the flaky test") && content.ends_with("More"), "{content}");
    assert_eq!(said(&sent[1]).len(), 3);

    let (status, back) = continue_on(&server, id, json!({"agent": "claude"})).await;
    assert_eq!(status, 200, "{back}");
    assert_eq!((back["node_id"].clone(), back["cwd"].clone(), back["agent"].clone()), (json!(link.id), json!("/work/app"), json!("claude")));
}

pub async fn said(server: &Server, link: &mut NodeLink, id: Uuid, user_text: &str, answer: &str, seq: i64) {
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": user_text}))).await;
    expect_prompt(link).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq, update: json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": answer}}}) }).await;
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: seq + 1, stop_reason: "end_turn".into(), usage: None }).await;
    let user = server.user.clone();
    common::eventually("the turn to end", || async { (user.json(user.get(&format!("/api/v1/conversations/{id}"))).await.1["status"] == "review").then_some(()) }).await;
}

fn earlier_turns(arguments: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "read_earlier_turns", "arguments": arguments}})
}

fn answer_text(reply: &Value) -> String {
    reply["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

#[tokio::test]
async fn read_earlier_turns_pages_back_and_searches_this_conversation_only() {
    let server = Server::start().await;
    let (mut link, token) = server.online_node_with_token("laptop", "v0.11.0").await;
    let (_, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app"}))).await;
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
    let (_, other) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": "/work/other"}))).await;
    let other_id: Uuid = serde_json::from_value(other["id"].clone()).unwrap();

    for conversation in [id, other_id] {
        match next_command(&mut link).await {
            ControlToNode::StartSession { conversation_id, .. } => assert_eq!(conversation_id, conversation),
            other => panic!("expected start_session, got {other:?}"),
        }
        link.start_session(conversation, &format!("s-{conversation}")).await;
    }

    said(&server, &mut link, id, "Plan the zeppelin hangar", "Understood.", 3).await;
    said(&server, &mut link, other_id, "Secret kumquat budget", "Understood.", 3).await;

    for (n, text) in ["Second", "Third", "Fourth"].iter().enumerate() {
        said(&server, &mut link, id, text, &format!("Reply {text}"), 10 + n as i64 * 2).await;
    }

    let first_page = answer_text(&server.agent_mcp(&token, id, earlier_turns(json!({"limit": 2}))).await);
    assert!(first_page.contains("Agent: Reply Fourth") && first_page.contains("User: Fourth"), "{first_page}");
    assert!(!first_page.contains("zeppelin") && first_page.contains("Call again with before="), "{first_page}");

    let before: i64 = first_page.rsplit("before=").next().unwrap().split(' ').next().unwrap().parse().unwrap();
    let older = answer_text(&server.agent_mcp(&token, id, earlier_turns(json!({"limit": 2, "before": before}))).await);
    assert!(older.contains("Reply Third") && !older.contains("Fourth"), "{older}");

    let found = answer_text(&server.agent_mcp(&token, id, earlier_turns(json!({"query": "zeppelin"}))).await);
    assert!(found.contains("Plan the zeppelin hangar"), "{found}");

    let elsewhere = answer_text(&server.agent_mcp(&token, id, earlier_turns(json!({"query": "kumquat"}))).await);
    assert_eq!(elsewhere, "No earlier messages match.");
}

async fn failed(server: &Server, link: &mut NodeLink, id: Uuid, seq: i64, message: &str) {
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq, message: message.into() }).await;
    common::eventually("the conversation to fail", || async { (server.conversation(id).await["status"] == "failed").then_some(()) }).await;
}

async fn says(link: &mut NodeLink, id: Uuid, seq: i64, text: &str) {
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq, update: json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}}) }).await;
}

#[tokio::test]
async fn a_reply_cut_off_by_a_usage_limit_or_an_error_is_in_the_handoff_and_in_the_earlier_turns() {
    for message in [limit_message(), "API Error: 500 internal server error".to_string()] {
        let server = Server::start().await;
        server.user.json(server.user.put("/api/v1/usage-limit").json(&json!({"on_usage_limit": "ask"}))).await;
        let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn), LoginInfo { agent: AgentId::Codex, ..with_usage("alex@example.org", 90) }]).await;
        let id = idle_conversation(&server, &mut link, "sam@example.com").await;
        server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Find the race"}))).await;
        expect_prompt(&mut link).await;
        says(&mut link, id, 10, "The race is in the ").await;
        says(&mut link, id, 11, "harbour queue").await;
        failed(&server, &mut link, id, 12, &message).await;

        let token = link.token.clone();
        let earlier = answer_text(&server.agent_mcp(&token, id, earlier_turns(json!({}))).await);
        assert_eq!(earlier.matches("Agent: The race is in the harbour queue").count(), 1, "{message}: {earlier}");

        let (status, body) = continue_on(&server, id, json!({"agent": "codex", "account": "alex@example.org"})).await;
        assert_eq!(status, 200, "{body}");
        server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Carry on"}))).await;
        let note = loop {
            if let ControlToNode::Prompt { text, .. } = next_command(&mut link).await {
                break text;
            }
        };
        assert!(note.starts_with("This conversation continues from Claude Code (sam@example.com).") && note.contains("Agent: The race is in the harbour queue"), "{message}: {note}");
    }
}

#[tokio::test]
async fn a_reply_is_found_once_when_its_session_fails_after_the_turn_ended() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let id = idle_conversation(&server, &mut link, "sam@example.com").await;
    said(&server, &mut link, id, "Find the race", "It is in the harbour queue", 10).await;
    failed(&server, &mut link, id, 20, "API Error: 500 internal server error").await;

    let token = link.token.clone();
    let earlier = answer_text(&server.agent_mcp(&token, id, earlier_turns(json!({}))).await);

    assert_eq!(earlier.matches("It is in the harbour queue").count(), 1, "{earlier}");
}

#[tokio::test]
async fn a_session_that_cannot_be_resumed_is_followed_by_one_that_starts_with_the_handoff_once() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let id = idle_conversation(&server, &mut link, "sam@example.com").await;
    said(&server, &mut link, id, "Find the race", "It is in the harbour queue", 10).await;
    failed(&server, &mut link, id, 20, "The agent could not resume the session: no such session").await;
    common::eventually("the session to be retired", || async { server.conversation(id).await["acp_session_id"].is_null().then_some(()) }).await;

    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Carry on"}))).await;
    match next_command(&mut link).await {
        ControlToNode::StartSession { agent, resume, .. } => assert_eq!((agent, resume), (AgentId::Claude, None)),
        other => panic!("expected start_session, got {other:?}"),
    }
    link.start_session(id, "acp-2").await;
    let note = expect_prompt(&mut link).await;

    assert!(note.starts_with("This conversation continues from Claude Code (sam@example.com).") && note.contains("Agent: It is in the harbour queue") && note.ends_with("Carry on"), "{note}");

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 30, stop_reason: "end_turn".into(), usage: None }).await;
    common::eventually("the turn to end", || async { (server.conversation(id).await["status"] == "review").then_some(()) }).await;
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Again"}))).await;

    assert_eq!(expect_prompt(&mut link).await, "Again");
}

#[tokio::test]
async fn find_in_a_conversation_lists_matching_messages_newest_first_and_pages_back() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let (_, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app"}))).await;
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();

    match next_command(&mut link).await {
        ControlToNode::StartSession { .. } => link.start_session(id, "s-find").await,
        other => panic!("expected start_session, got {other:?}"),
    }

    said(&server, &mut link, id, "Which hangar holds the zeppelin?", "The north hangar holds the zeppelin.", 3).await;
    said(&server, &mut link, id, "And the glider?", "The glider is outside.", 10).await;
    said(&server, &mut link, id, "Move the zeppelin south", "Moved.", 20).await;

    let (status, found) = server.user.json(server.user.get(&format!("/api/v1/conversations/{id}/find?q=zeppelin"))).await;
    let texts: Vec<&str> = found["messages"].as_array().unwrap().iter().map(|message| message["text"].as_str().unwrap()).collect();
    let kinds: Vec<&str> = found["messages"].as_array().unwrap().iter().map(|message| message["kind"].as_str().unwrap()).collect();

    assert_eq!(status, 200, "{found}");
    assert_eq!(texts, ["Move the zeppelin south", "The north hangar holds the zeppelin.", "Which hangar holds the zeppelin?"]);
    assert_eq!(kinds, ["user_message", "turn_end", "user_message"]);
    assert!(found["messages"][0]["at"].is_string() && found["more"] == false, "{found}");

    let newest = found["messages"][0]["seq"].as_i64().unwrap();
    let (_, older) = server.user.json(server.user.get(&format!("/api/v1/conversations/{id}/find?q=zeppelin&before={newest}"))).await;
    assert_eq!(older["messages"].as_array().unwrap().len(), 2, "{older}");

    let (empty, _) = server.user.json(server.user.get(&format!("/api/v1/conversations/{id}/find?q=%20"))).await;
    let stranger = server.second_user("alex@example.com").await;
    let (hidden, _) = stranger.json(stranger.get(&format!("/api/v1/conversations/{id}/find?q=zeppelin"))).await;
    assert_eq!((empty, hidden), (400, 404));
}

pub fn limit_message() -> String {
    let resets = chrono::Utc::now() + chrono::Duration::hours(2);

    format!("Internal error: You've hit your session limit · resets {} (UTC)", resets.format("%-I:%M%P"))
}

pub fn with_usage(account: &str, left: u8) -> LoginInfo {
    LoginInfo { managed: false, plan: None, usage_note: None, usage_left: Some(left), ..login(account, LoginState::SignedIn) }
}

async fn working_on(server: &Server, link: &mut NodeLink, account: &str) -> Uuid {
    let (_, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "account": account, "prompt": "Build it"}))).await;
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
    next_command(link).await;
    link.start_session(id, "acp-1").await;
    expect_prompt(link).await;

    id
}

#[tokio::test]
async fn a_pinned_account_waits_for_reset_even_when_another_account_has_usage_left() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 0), with_usage("work@example.org", 30), with_usage("spare@example.org", 80)]).await;
    let id = working_on(&server, &mut link, "sam@example.com").await;

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: limit_message() }).await;
    let user = server.user.clone();
    common::eventually("the resume to be scheduled", || async { (!user.json(user.get(&format!("/api/v1/conversations/{id}"))).await.1["resume_at"].is_null()).then_some(()) }).await;

    assert_eq!(server.conversation(id).await["account"], "sam@example.com");
    assert!(server.events(id).await.iter().all(|event| event["kind"] != "continued"));
}

#[tokio::test]
async fn a_chat_moved_off_a_used_up_account_sends_its_next_message_at_once_to_an_agent_with_no_signed_in_account() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 0)]).await;
    let id = working_on(&server, &mut link, "sam@example.com").await;
    failed(&server, &mut link, id, 3, &limit_message()).await;

    let (status, body) = continue_on(&server, id, json!({"agent": "codex"})).await;
    assert_eq!((status, body["account"].clone()), (200, Value::Null), "{body}");
    let (status, sent) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Carry on"}))).await;
    assert!(status < 300, "{sent}");
    assert!(server.conversation(id).await["resume_at"].is_null());

    let started = common::next_matching(&mut link, |message| match message {
        ControlToNode::StartSession { agent, .. } => Some(*agent),
        _ => None,
    })
    .await;
    assert_eq!(started, AgentId::Codex);
    link.start_session(id, "codex-1").await;
    let stopped = expect_prompt(&mut link).await;
    assert!(stopped.ends_with("Build it"), "{stopped}");
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 10, stop_reason: "end_turn".into(), usage: None }).await;
    assert_eq!(expect_prompt(&mut link).await, "Carry on");
}

#[tokio::test]
async fn a_change_of_model_on_the_agent_that_reached_its_limit_still_waits_for_the_reset() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("alex@example.org", 90)]).await;
    let (_, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "prompt": "Build it"}))).await;
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
    next_command(&mut link).await;
    link.start_session(id, "acp-1").await;
    expect_prompt(&mut link).await;
    sqlx::query("update conversations set account = null where id = $1").bind(id).execute(&server.pool).await.unwrap();
    failed(&server, &mut link, id, 3, &limit_message()).await;

    let (status, body) = continue_on(&server, id, json!({"agent": "claude", "model": "sonnet"})).await;
    assert_eq!(status, 200, "{body}");
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Carry on"}))).await;

    let conversation = server.conversation(id).await;
    assert_eq!((conversation["status"].clone(), conversation["resume_at"].is_null()), (json!("failed"), false), "{conversation}");
}

#[tokio::test]
async fn a_used_reset_resumes_the_chat_paused_on_that_account_at_once() {
    let server = Server::start_with(|config| config.scheduler_tick = std::time::Duration::from_millis(50)).await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 0), with_usage("work@example.org", 80)]).await;
    let id = working_on(&server, &mut link, "sam@example.com").await;
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: limit_message() }).await;
    let user = server.user.clone();
    common::eventually("the resume to be scheduled", || async { (!user.json(user.get(&format!("/api/v1/conversations/{id}"))).await.1["resume_at"].is_null()).then_some(()) }).await;

    let five_hour = mycelium_proto::conversation::UsageWindow { name: "five_hour".into(), used_percent: 0.0, resets_at: Some(chrono::Utc::now() + chrono::Duration::hours(5)), rate_per_hour: None, runs_out_at: None };
    link.send(NodeToControl::Logins { logins: vec![LoginInfo { windows: vec![five_hour], usage_read_at: Some(chrono::Utc::now()), ..with_usage("sam@example.com", 100) }, with_usage("work@example.org", 80)] }).await;

    let started = common::next_matching(&mut link, |message| match message {
        ControlToNode::StartSession { account, .. } => Some(account.clone()),
        _ => None,
    })
    .await;
    assert_eq!(started.as_deref(), Some("sam@example.com"));
}

#[tokio::test]
async fn a_goal_is_held_when_a_pinned_account_reaches_a_limit_without_a_known_reset() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.9.0", vec![with_usage("sam@example.com", 0), with_usage("work@example.org", 80)]).await;
    let id = working_on(&server, &mut link, "sam@example.com").await;
    server.user.json(server.user.put(&format!("/api/v1/conversations/{id}/goal")).json(&json!({"text": "Every test passes", "token_budget": 100000}))).await;

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: "You've hit your usage limit. Try again later.".into() }).await;
    let user = server.user.clone();
    let goal = common::eventually("the goal to be held", || async { Some(user.json(user.get(&format!("/api/v1/conversations/{id}/goal"))).await.1).filter(|goal| goal["held_since"].is_string()) }).await;
    assert_eq!(goal["state"], "active");
}

#[tokio::test]
async fn a_full_window_with_no_other_account_waits_for_the_reset() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 0), with_usage("work@example.org", 0)]).await;
    let id = working_on(&server, &mut link, "sam@example.com").await;

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: limit_message() }).await;
    let user = server.user.clone();
    common::eventually("the resume to be scheduled", || async { (!user.json(user.get(&format!("/api/v1/conversations/{id}"))).await.1["resume_at"].is_null()).then_some(()) }).await;

    assert!(server.events(id).await.iter().all(|event| event["kind"] != "continued"));
}

#[tokio::test]
async fn a_chat_on_an_agent_continued_on_a_model_and_back_stays_a_chat_with_a_scratch_folder() {
    let server = Server::start().await;
    let (router, _) = fake_openai();
    let base = serve(router).await;
    let provider = add_provider(&server, &base).await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let (_, chat) = server.user.json(server.user.post("/api/v1/chats").json(&json!({"agent": "claude", "account": "sam@example.com"}))).await;
    let id: Uuid = chat["id"].as_str().unwrap().parse().unwrap();
    let folder = format!(".mycelium-assistants/{id}");

    assert!(matches!(next_command(&mut link).await, ControlToNode::WriteFolder { .. }));
    link.expect_start_session().await;
    link.start_session(id, "acp-1").await;
    common::eventually("the session", || async { (!server.conversation(id).await["acp_session_id"].is_null()).then_some(()) }).await;

    let (status, model) = continue_on(&server, id, json!({"agent": "chat", "provider_id": provider["id"]})).await;
    assert_eq!(status, 200, "{model}");

    let deleted = loop {
        if let ControlToNode::DeleteFolder { root } = next_command(&mut link).await {
            break root;
        }
    };
    assert_eq!(deleted, folder);

    let (status, back) = continue_on(&server, id, json!({"agent": "claude", "account": "sam@example.com", "node_id": link.id})).await;

    assert_eq!(status, 200, "{back}");
    assert_eq!((back["scratch"].clone(), back["cwd"].clone()), (json!(true), json!(folder)));

    let written = loop {
        if let ControlToNode::WriteFolder { root, .. } = next_command(&mut link).await {
            break root;
        }
    };
    assert_eq!(written, folder);
}

async fn scratch_chat(server: &Server, link: &mut NodeLink) -> Uuid {
    let (_, chat) = server.user.json(server.user.post("/api/v1/chats").json(&json!({"agent": "claude", "account": "sam@example.com"}))).await;
    let id: Uuid = chat["id"].as_str().unwrap().parse().unwrap();

    assert!(matches!(next_command(link).await, ControlToNode::WriteFolder { .. }));
    link.expect_start_session().await;
    link.start_session(id, "acp-1").await;
    common::eventually("the session", || async { (!server.conversation(id).await["acp_session_id"].is_null()).then_some(()) }).await;

    id
}

async fn next_folder_written(link: &mut NodeLink) -> String {
    loop {
        if let ControlToNode::WriteFolder { root, .. } = next_command(link).await {
            return root;
        }
    }
}

#[tokio::test]
async fn a_model_chat_continued_on_an_agent_with_no_folder_becomes_a_chat_on_an_agent_with_a_scratch_folder() {
    let server = Server::start().await;
    let (router, _) = fake_openai();
    let base = serve(router).await;
    let provider = add_provider(&server, &base).await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let (status, chat) = server.user.json(server.user.post("/api/v1/chats").json(&json!({"provider_id": provider["id"]}))).await;
    assert_eq!(status, 201, "{chat}");
    let id: Uuid = chat["id"].as_str().unwrap().parse().unwrap();

    let (status, moved) = continue_on(&server, id, json!({"agent": "claude", "account": "sam@example.com", "node_id": link.id})).await;
    let folder = format!(".mycelium-assistants/{id}");

    assert_eq!(status, 200, "{moved}");
    assert_eq!((moved["agent"].clone(), moved["scratch"].clone(), moved["cwd"].clone(), moved["node_id"].clone()), (json!("claude"), json!(true), json!(folder), json!(link.id)));
    assert_eq!(next_folder_written(&mut link).await, folder);
}

#[tokio::test]
async fn a_chat_continued_back_to_an_agent_is_scratch_even_when_its_earlier_handoff_did_not_record_scratch() {
    let server = Server::start().await;
    let (router, _) = fake_openai();
    let base = serve(router).await;
    let provider = add_provider(&server, &base).await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let id = scratch_chat(&server, &mut link).await;
    let (status, model) = continue_on(&server, id, json!({"agent": "chat", "provider_id": provider["id"]})).await;
    assert_eq!(status, 200, "{model}");
    sqlx::query("update events set payload = payload #- '{from,scratch}' where conversation_id = $1 and kind = 'continued'").bind(id).execute(&server.pool).await.unwrap();

    let (status, back) = continue_on(&server, id, json!({"agent": "claude", "account": "sam@example.com", "node_id": link.id})).await;

    assert_eq!(status, 200, "{back}");
    assert_eq!((back["scratch"].clone(), back["cwd"].clone()), (json!(true), json!(format!(".mycelium-assistants/{id}"))));
}

#[tokio::test]
async fn continuing_a_chat_on_an_agent_on_a_model_keeps_the_folder_its_side_chat_still_uses() {
    let server = Server::start().await;
    let (router, _) = fake_openai();
    let base = serve(router).await;
    let provider = add_provider(&server, &base).await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![login("sam@example.com", LoginState::SignedIn)]).await;
    let id = scratch_chat(&server, &mut link).await;
    let (status, side) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/side")).json(&json!({"kind": "side"}))).await;
    assert_eq!(status, 201, "{side}");

    let (status, model) = continue_on(&server, id, json!({"agent": "chat", "provider_id": provider["id"]})).await;
    assert_eq!(status, 200, "{model}");

    let (_, marker) = server.user.json(server.user.post("/api/v1/chats").json(&json!({"agent": "claude", "account": "sam@example.com"}))).await;
    let marker_folder = format!(".mycelium-assistants/{}", marker["id"].as_str().unwrap());
    let mut deleted = Vec::new();

    loop {
        match next_command(&mut link).await {
            ControlToNode::DeleteFolder { root } => deleted.push(root),
            ControlToNode::WriteFolder { root, .. } if root == marker_folder => break,
            _ => {}
        }
    }

    assert!(deleted.is_empty(), "the folder the side chat uses was deleted: {deleted:?}");
    let kept = server.conversation(side["id"].as_str().unwrap().parse().unwrap()).await;

    assert_eq!((kept["scratch"].clone(), kept["cwd"].clone()), (json!(true), json!(format!(".mycelium-assistants/{id}"))));
}

#[tokio::test]
async fn an_assistants_new_session_reads_the_turns_of_its_earlier_sessions() {
    let server = Server::start().await;
    let (mut link, token) = server.online_node_with_token("laptop", "v0.11.0").await;
    let (_, assistant) = server.user.json(server.user.post("/api/v1/assistants").json(&json!({"name": "Project Manager"}))).await;
    let mut sessions = Vec::new();

    for cwd in ["/work/first", "/work/second"] {
        let (_, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": cwd}))).await;
        let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
        next_command(&mut link).await;
        link.start_session(id, &format!("s-{id}")).await;
        sessions.push(id);
    }

    let (first, second) = (sessions[0], sessions[1]);
    said(&server, &mut link, first, "Plan the zeppelin hangar", "Hangar planned.", 3).await;
    said(&server, &mut link, second, "The chat broke", "Back again.", 3).await;
    sqlx::query("update conversations set assistant_id = $1 where id = any($2)").bind(Uuid::parse_str(assistant["id"].as_str().unwrap()).unwrap()).bind(&sessions).execute(&server.pool).await.unwrap();
    sqlx::query("update assistants set conversation_id = $1 where id = $2").bind(second).bind(Uuid::parse_str(assistant["id"].as_str().unwrap()).unwrap()).execute(&server.pool).await.unwrap();

    let page = answer_text(&server.agent_mcp(&token, second, earlier_turns(json!({}))).await);
    let found = answer_text(&server.agent_mcp(&token, second, earlier_turns(json!({"query": "zeppelin"}))).await);

    assert!(page.find("Plan the zeppelin hangar") < page.find("The chat broke") && page.contains("Agent: Hangar planned."), "{page}");
    assert!(found.contains("Plan the zeppelin hangar"), "{found}");
}
