use crate::common;
use crate::common::{NodeLink, Server};
use crate::continue_elsewhere::{expect_prompt, limit_message, next_command, node_with_accounts, with_usage};
use mycelium_proto::conversation::{AgentId, LoginInfo, LoginState};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use serde_json::{Value, json};
use uuid::Uuid;

async fn create_routed(server: &Server, node_id: Uuid, routing: &str) -> Value {
    let (status, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": node_id, "agent": "claude", "cwd": "/work/app", "prompt": "Build it", "routing": routing}))).await;
    assert_eq!(status, 201, "{created}");

    created
}

async fn started_on(link: &mut NodeLink) -> Option<String> {
    match next_command(link).await {
        ControlToNode::StartSession { account, .. } => account,
        other => panic!("expected start_session, got {other:?}"),
    }
}

async fn running(server: &Server, link: &mut NodeLink, routing: &str) -> Uuid {
    let created = create_routed(server, link.id, routing).await;
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();

    next_command(link).await;
    link.start_session(id, "acp-1").await;
    expect_prompt(link).await;

    id
}

async fn finish_turn(server: &Server, link: &mut NodeLink, id: Uuid, seq: i64) {
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq, stop_reason: "end_turn".into(), usage: None }).await;
    common::eventually("the turn to end", || async { (server.conversation(id).await["status"] == "review").then_some(()) }).await;
}

async fn save_any_model(server: &Server, entries: Value) {
    let (status, body) = server.user.json(server.user.put("/api/v1/agent-settings").json(&json!({"default_modes": {}, "any_model": entries}))).await;
    assert_eq!(status, 200, "{body}");
}

async fn report(server: &Server, link: &mut NodeLink, accounts: Vec<mycelium_proto::conversation::LoginInfo>, account: &str, left: i64) {
    link.send(NodeToControl::Logins { logins: accounts }).await;

    let user = server.user.clone();
    common::eventually("the usage to be recorded", || async {
        let (_, nodes) = user.json(user.get("/api/v1/nodes")).await;
        let found = nodes[0]["logins"].as_array().unwrap().iter().any(|login| login["account"] == account && login["usage_left"] == json!(left));

        found.then_some(())
    })
    .await;
}

#[tokio::test]
async fn claude_code_any_account_starts_on_the_account_with_most_usage_left() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 20), with_usage("work@example.org", 70)]).await;

    let created = create_routed(&server, link.id, "claude_any").await;

    assert_eq!(started_on(&mut link).await.as_deref(), Some("work@example.org"));
    assert_eq!((created["account"].clone(), created["routing"].clone()), (json!("work@example.org"), json!("claude_any")));
}

#[tokio::test]
async fn starting_on_any_account_with_nobody_signed_in_says_how_to_fix_it() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;

    let (status, body) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "routing": "claude_any"}))).await;

    assert_eq!((status, body["error"].as_str()), (409, Some("no_routing_choice")));
    assert!(body["message"].as_str().unwrap().starts_with("No Claude Code account is signed in on this node."), "{body}");
}

#[tokio::test]
async fn a_usage_limit_moves_a_routed_conversation_to_the_next_best_account_and_records_why() {
    let server = Server::start().await;
    server.user.json(server.user.put("/api/v1/usage-limit").json(&json!({"on_usage_limit": "ask"}))).await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 90), with_usage("work@example.org", 40), with_usage("spare@example.org", 10)]).await;
    let id = running(&server, &mut link, "claude_any").await;

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 1, update: json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Building."}}}) }).await;
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: limit_message() }).await;

    assert!(matches!(next_command(&mut link).await, ControlToNode::CloseSession { .. }));
    assert_eq!(started_on(&mut link).await.as_deref(), Some("work@example.org"));
    assert_eq!(expect_prompt(&mut link).await, "The usage limit was reached on sam@example.com. Continue from where you stopped.");

    let events = server.events(id).await;
    let continued = events.iter().find(|event| event["kind"] == "continued").expect("a continued event")["payload"].clone();
    assert_eq!((continued["reason"].clone(), continued["window"].clone(), continued["account"].clone()), (json!("usage_limit"), json!("five_hour"), json!("work@example.org")));
    assert_eq!((continued["from"]["agent"].clone(), continued["from"]["account"].clone()), (json!("claude"), json!("sam@example.com")));
    assert_eq!(server.conversation(id).await["routing"], "claude_any");
}

#[tokio::test]
async fn at_a_limit_every_other_signed_in_account_of_the_agent_is_tried_before_another_agent() {
    let server = Server::start().await;
    server.user.json(server.user.put("/api/v1/usage-limit").json(&json!({"on_usage_limit": "ask"}))).await;
    save_any_model(&server, json!([{"agent": "claude", "account": "sam@example.com"}, {"agent": "codex", "account": "work@example.org"}])).await;
    let codex = mycelium_proto::conversation::LoginInfo { agent: mycelium_proto::conversation::AgentId::Codex, ..with_usage("work@example.org", 90) };
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 90), with_usage("alex@example.net", 50), codex]).await;
    let id = running(&server, &mut link, "any_model").await;

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: limit_message() }).await;

    assert!(matches!(next_command(&mut link).await, ControlToNode::CloseSession { .. }));
    match next_command(&mut link).await {
        ControlToNode::StartSession { agent, account, .. } => assert_eq!((agent, account.as_deref()), (mycelium_proto::conversation::AgentId::Claude, Some("alex@example.net"))),
        other => panic!("expected start_session, got {other:?}"),
    }
}

#[tokio::test]
async fn an_account_at_its_limit_is_not_chosen_again_while_the_limit_lasts_and_the_thread_says_so() {
    let server = Server::start().await;
    server.user.json(server.user.put("/api/v1/usage-limit").json(&json!({"on_usage_limit": "ask"}))).await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 90), with_usage("work@example.org", 80)]).await;
    let id = running(&server, &mut link, "claude_any").await;
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: limit_message() }).await;
    assert!(matches!(next_command(&mut link).await, ControlToNode::CloseSession { .. }));
    assert_eq!(started_on(&mut link).await.as_deref(), Some("work@example.org"));
    link.start_session(id, "acp-2").await;
    expect_prompt(&mut link).await;
    report(&server, &mut link, vec![with_usage("sam@example.com", 0), with_usage("work@example.org", 80)], "sam@example.com", 0).await;

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 5, message: limit_message() }).await;

    let notice = common::eventually("the notice", || async {
        server.events(id).await.into_iter().find(|event| event["kind"] == "session_notice").map(|event| event["payload"]["message"].as_str().unwrap_or_default().to_string())
    })
    .await;
    assert!(notice.starts_with("Every signed-in account for Claude Code is at its limit. The next resets at "), "{notice}");
    let starts = server.events(id).await.iter().filter(|event| event["kind"] == "continued").count();
    assert_eq!(starts, 1);
}

#[tokio::test]
async fn an_account_that_signs_out_is_left_at_the_next_turn() {
    let server = Server::start().await;
    let accounts = vec![with_usage("sam@example.com", 90), with_usage("work@example.org", 40)];
    let mut link = node_with_accounts(&server, "v0.11.0", accounts).await;
    let id = running(&server, &mut link, "claude_any").await;
    finish_turn(&server, &mut link, id, 2).await;
    let signed_out = mycelium_proto::conversation::LoginInfo { managed: false, plan: None, usage_note: None, state: mycelium_proto::conversation::LoginState::SignedOut, ..with_usage("sam@example.com", 90) };
    link.send(NodeToControl::Logins { logins: vec![signed_out, with_usage("work@example.org", 40)] }).await;
    common::eventually("sam to be signed out", || async {
        let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;
        let signed_out = nodes[0]["logins"].as_array().unwrap().iter().any(|login| login["account"] == "sam@example.com" && login["state"] == "signed_out");

        signed_out.then_some(())
    })
    .await;

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "More"}))).await;

    assert_eq!(status, 204);
    assert!(matches!(next_command(&mut link).await, ControlToNode::CloseSession { .. }));
    assert_eq!(started_on(&mut link).await.as_deref(), Some("work@example.org"));
    let events = server.events(id).await;
    let reason = events.iter().rev().find(|event| event["kind"] == "continued").unwrap()["payload"]["reason"].clone();
    assert_eq!(reason, "signed_out");
}

#[tokio::test]
async fn any_model_moves_down_the_list_at_a_limit_and_stays_there_when_usage_returns() {
    let server = Server::start().await;
    save_any_model(&server, json!([{"agent": "claude", "account": "sam@example.com"}, {"agent": "claude"}])).await;
    let accounts = vec![with_usage("sam@example.com", 60), with_usage("work@example.org", 50)];
    let mut link = node_with_accounts(&server, "v0.11.0", accounts).await;
    let created = create_routed(&server, link.id, "any_model").await;
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
    assert_eq!(started_on(&mut link).await.as_deref(), Some("sam@example.com"));
    link.start_session(id, "acp-1").await;
    expect_prompt(&mut link).await;

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: limit_message() }).await;

    assert!(matches!(next_command(&mut link).await, ControlToNode::CloseSession { .. }));
    assert_eq!(started_on(&mut link).await.as_deref(), Some("work@example.org"));
    expect_prompt(&mut link).await;
    finish_turn(&server, &mut link, id, 4).await;
    report(&server, &mut link, vec![with_usage("sam@example.com", 80), with_usage("work@example.org", 50)], "sam@example.com", 80).await;

    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "More"}))).await;

    assert!(matches!(next_command(&mut link).await, ControlToNode::Prompt { .. }));
    let events = server.events(id).await;
    let moves: Vec<Value> = events.iter().filter(|event| event["kind"] == "continued").map(|event| event["payload"]["reason"].clone()).collect();
    assert_eq!(moves, vec![json!("usage_limit")]);
}

#[tokio::test]
async fn any_model_at_a_limit_moves_to_the_first_favourite_with_usage_even_one_above() {
    let server = Server::start().await;
    save_any_model(&server, json!([{"agent": "claude", "account": "sam@example.com"}, {"agent": "claude", "account": "work@example.org"}, {"agent": "claude", "account": "spare@example.net"}])).await;
    let accounts = vec![with_usage("sam@example.com", 0), with_usage("work@example.org", 50), with_usage("spare@example.net", 90)];
    let mut link = node_with_accounts(&server, "v0.11.0", accounts).await;
    let created = create_routed(&server, link.id, "any_model").await;
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
    assert_eq!(started_on(&mut link).await.as_deref(), Some("work@example.org"));
    link.start_session(id, "acp-1").await;
    expect_prompt(&mut link).await;
    report(&server, &mut link, vec![with_usage("sam@example.com", 80), with_usage("work@example.org", 50), with_usage("spare@example.net", 90)], "sam@example.com", 80).await;

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: limit_message() }).await;

    assert!(matches!(next_command(&mut link).await, ControlToNode::CloseSession { .. }));
    assert_eq!(started_on(&mut link).await.as_deref(), Some("sam@example.com"));
}

async fn running_on_codex_before_claude(server: &Server, claude: mycelium_proto::conversation::LoginInfo) -> (NodeLink, Uuid) {
    save_any_model(server, json!([{"agent": "codex"}, {"agent": "claude"}])).await;
    let codex = mycelium_proto::conversation::LoginInfo { agent: mycelium_proto::conversation::AgentId::Codex, ..with_usage("alex@example.com", 70) };
    let mut link = node_with_accounts(server, "v0.11.0", vec![codex, claude]).await;
    let (status, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "codex", "cwd": "/work/app", "prompt": "Build it", "routing": "any_model"}))).await;
    assert_eq!(status, 201, "{created}");
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
    assert_eq!(started_on(&mut link).await.as_deref(), Some("alex@example.com"));
    link.start_session(id, "codex-1").await;
    expect_prompt(&mut link).await;

    (link, id)
}

async fn expect_carried_on_with_claude(server: &Server, link: &mut NodeLink, id: Uuid) {
    assert!(matches!(next_command(link).await, ControlToNode::CloseSession { .. }));
    assert_eq!(started_on(link).await.as_deref(), Some("work@example.org"));
    link.start_session(id, "acp-2").await;
    assert!(expect_prompt(link).await.ends_with("The usage limit was reached on alex@example.com. Continue from where you stopped."));
    assert_eq!(server.conversation(id).await["status"], "working");
}

#[tokio::test]
async fn any_model_carries_on_the_interrupted_turn_on_claude_when_the_codex_workspace_runs_out_of_credits() {
    let server = Server::start().await;
    let (mut link, id) = running_on_codex_before_claude(&server, with_usage("work@example.org", 60)).await;

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 1, update: json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Building."}}}) }).await;
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: "Your workspace is out of credits. Add credits to keep going.".into() }).await;

    expect_carried_on_with_claude(&server, &mut link, id).await;
}

#[tokio::test]
async fn exhausted_credits_with_every_other_account_at_its_limit_resume_when_one_resets() {
    let server = Server::start_with(|config| config.scheduler_tick = std::time::Duration::from_millis(50)).await;
    let resets = chrono::Utc::now() + chrono::Duration::hours(2);
    let spent = mycelium_proto::conversation::UsageWindow { name: "five_hour".into(), used_percent: 100.0, resets_at: Some(resets), rate_per_hour: None, runs_out_at: None };
    let claude = mycelium_proto::conversation::LoginInfo { windows: vec![spent], ..with_usage("work@example.org", 0) };
    let (mut link, id) = running_on_codex_before_claude(&server, claude).await;

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 1, update: json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Building."}}}) }).await;
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: "Your workspace is out of credits. Add credits to keep going.".into() }).await;

    let resume_at = common::eventually("a resume to be scheduled", || async { server.conversation(id).await["resume_at"].as_str().map(|at| at.parse::<chrono::DateTime<chrono::Utc>>().unwrap()) }).await;
    assert_eq!(server.conversation(id).await["status"], "failed");
    assert!(resume_at > resets && resume_at <= resets + chrono::Duration::minutes(2), "{resume_at} against {resets}");

    let codex = mycelium_proto::conversation::LoginInfo { agent: mycelium_proto::conversation::AgentId::Codex, ..with_usage("alex@example.com", 0) };
    report(&server, &mut link, vec![codex, with_usage("work@example.org", 80)], "work@example.org", 80).await;
    sqlx::query("update conversations set resume_at = now() - interval '1 second' where id = $1").bind(id).execute(&server.pool).await.unwrap();

    common::next_matching(&mut link, |message| matches!(message, ControlToNode::StartSession { account: Some(account), .. } if account == "work@example.org").then_some(())).await;
    link.start_session(id, "acp-2").await;
    let carried_on = common::next_matching(&mut link, |message| match message {
        ControlToNode::Prompt { text, .. } => Some(text.clone()),
        _ => None,
    })
    .await;
    assert!(carried_on.ends_with("Continue from where you stopped."), "{carried_on}");
}

#[tokio::test]
async fn a_side_chat_at_a_limit_with_every_other_account_spent_moves_on_when_one_resets() {
    let server = Server::start().await;
    let resets = chrono::Utc::now() + chrono::Duration::minutes(10);
    let spent = mycelium_proto::conversation::UsageWindow { name: "five_hour".into(), used_percent: 100.0, resets_at: Some(resets), rate_per_hour: None, runs_out_at: None };
    let work = mycelium_proto::conversation::LoginInfo { windows: vec![spent], ..with_usage("work@example.org", 0) };
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 90), work]).await;
    let id = running(&server, &mut link, "claude_any").await;
    let parent = server.create_conversation(link.id, None).await;
    sqlx::query("update conversations set parent_id = $2, side_kind = 'side' where id = $1").bind(id).bind(parent.id).execute(&server.pool).await.unwrap();

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: limit_message() }).await;

    let resume_at = common::eventually("a resume to be scheduled", || async { server.conversation(id).await["resume_at"].as_str().map(|at| at.parse::<chrono::DateTime<chrono::Utc>>().unwrap()) }).await;
    assert_eq!(server.conversation(id).await["status"], "failed");
    assert!(resume_at > resets && resume_at <= resets + chrono::Duration::minutes(2), "{resume_at} against {resets}");
}

#[tokio::test]
async fn an_approval_review_refused_for_lack_of_credits_carries_the_turn_on_another_account() {
    let server = Server::start().await;
    let (mut link, id) = running_on_codex_before_claude(&server, with_usage("work@example.org", 60)).await;
    let review = json!({"update": {
        "sessionUpdate": "tool_call_update", "toolCallId": "guardian_assessment:r-1", "status": "failed",
        "content": [{"type": "content", "content": {"type": "text", "text": "Status: Denied\nAction: shell git commit -m wip\nRationale: The review could not run because your workspace is out of credits. The action was not executed; do not bypass review."}}],
    }});

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 3, update: review }).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 4, update: json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "The commit was not executed because the review was refused. Ask the owner to add credits so I can finish."}}}) }).await;
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 5, stop_reason: "end_turn".into(), usage: None }).await;

    expect_carried_on_with_claude(&server, &mut link, id).await;
}

#[tokio::test]
async fn continuing_on_a_named_account_pins_the_conversation() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 90), with_usage("work@example.org", 40)]).await;
    let id = running(&server, &mut link, "claude_any").await;
    finish_turn(&server, &mut link, id, 2).await;

    let (status, body) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/continue")).json(&json!({"agent": "claude", "account": "work@example.org"}))).await;

    assert_eq!(status, 200, "{body}");
    assert!(body["routing"].is_null(), "{body}");
    assert!(server.conversation(id).await["routing"].is_null());
}

#[tokio::test]
async fn choosing_a_routing_account_on_a_started_conversation_moves_it_and_keeps_routing() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 20), with_usage("work@example.org", 80)]).await;
    let created = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "account": "sam@example.com", "prompt": "Build it"}))).await.1;
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
    next_command(&mut link).await;
    link.start_session(id, "acp-1").await;
    expect_prompt(&mut link).await;
    finish_turn(&server, &mut link, id, 2).await;

    let (status, body) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/continue")).json(&json!({"agent": "claude", "routing": "claude_any"}))).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!((body["routing"].clone(), body["account"].clone()), (json!("claude_any"), json!("work@example.org")));
}

#[tokio::test]
async fn an_explicit_claude_model_survives_account_fallback() {
    let server = Server::start().await;
    let primary = "sam@example.com";
    let backup = "alex@example.org";
    let (mut link, id) = running_on_codex_before_claude(&server, with_usage(primary, 80)).await;
    finish_turn(&server, &mut link, id, 2).await;
    let limited_codex = LoginInfo { agent: AgentId::Codex, ..with_usage("alex@example.com", 0) };
    let spare_codex = LoginInfo { agent: AgentId::Codex, ..with_usage("willow@example.com", 90) };
    report(&server, &mut link, vec![limited_codex, spare_codex, with_usage(primary, 80), with_usage(backup, 40)], backup, 40).await;

    let path = format!("/api/v1/conversations/{id}");
    let (status, selected) = server.user.json(server.user.post(&format!("{path}/continue")).json(&json!({"agent": "claude", "model": "fable", "routing": "claude_any"}))).await;
    assert_eq!((status, &selected["agent"], &selected["model"], &selected["routing"]), (200, &json!("claude"), &json!("fable"), &json!("claude_any")));
    assert!(selected["account"] == primary);

    let (status, _) = server.user.json(server.user.post(&format!("{path}/prompt")).json(&json!({"text": "Continue the check"}))).await;
    assert_eq!(status, 204);
    let model_started_with = |message: &ControlToNode| match message {
        ControlToNode::StartSession { agent, account, model, .. } => Some((*agent, account.clone(), model.clone())),
        _ => None,
    };
    let started = common::next_matching(&mut link, model_started_with).await;
    assert_eq!(started, (AgentId::Claude, Some(primary.to_string()), Some("fable".to_string())));
    expect_prompt(&mut link).await;
    let models = json!({"currentModelId": "fable", "availableModels": [{"modelId": "sonnet", "name": "Sonnet"}, {"modelId": "fable", "name": "Fable"}]});
    link.send(NodeToControl::SessionClosed { conversation_id: id }).await;
    link.send(NodeToControl::SessionStarted { conversation_id: id, acp_session_id: "claude-1".into(), modes: None, models: Some(models), config_options: None }).await;
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 5, message: limit_message() }).await;

    let fallback = common::eventually("the other Claude profile", || async {
        let conversation = server.conversation(id).await;

        (conversation["account"] == backup).then_some(conversation)
    }).await;
    assert_eq!((&fallback["agent"], &fallback["model"], &fallback["routing"]), (&json!("claude"), &json!("fable"), &json!("claude_any")));

    let started_on_backup = common::next_matching(&mut link, model_started_with).await;
    assert_eq!(started_on_backup, (AgentId::Claude, Some(backup.to_string()), Some("fable".to_string())));
    expect_prompt(&mut link).await;
}

#[tokio::test]
async fn an_explicit_claude_model_uses_the_signed_in_duplicate() {
    let server = Server::start().await;
    let profile = "sam@example.com";
    let (mut link, id) = running_on_codex_before_claude(&server, with_usage(profile, 80)).await;
    finish_turn(&server, &mut link, id, 2).await;
    let valid = LoginInfo { managed: true, ..with_usage(profile, 70) };
    let expired = LoginInfo { state: LoginState::Expired, managed: true, ..with_usage(profile, 0) };
    report(&server, &mut link, vec![valid, expired, with_usage("willow@example.org", 30)], "willow@example.org", 30).await;

    let (status, selected) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/continue")).json(&json!({"agent": "claude", "model": "opus", "routing": "claude_any"}))).await;
    assert_eq!((status, &selected["agent"], &selected["model"]), (200, &json!("claude"), &json!("opus")));
    assert!(selected["account"] == profile);
}

#[tokio::test]
async fn an_explicit_claude_model_can_change_the_model_on_its_current_account() {
    let server = Server::start().await;
    let profile = "sam@example.com";
    let link = node_with_accounts(&server, "v0.11.0", vec![with_usage(profile, 80)]).await;
    let (status, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "account": profile, "cwd": "/work/app", "model": "sonnet"}))).await;
    assert_eq!((status, &created["model"]), (201, &json!("sonnet")));
    let id = created["id"].as_str().unwrap();

    let (status, selected) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/continue")).json(&json!({"agent": "claude", "model": "fable", "routing": "claude_any"}))).await;
    assert_eq!((status, &selected["agent"], &selected["model"], &selected["routing"]), (200, &json!("claude"), &json!("fable"), &json!("claude_any")));
    assert!(selected["account"] == profile);
}

#[tokio::test]
async fn an_explicit_claude_model_without_eligible_accounts_leaves_codex_in_place() {
    let server = Server::start().await;
    let expired = LoginInfo { state: LoginState::Expired, managed: true, ..with_usage("sam@example.com", 80) };
    let (mut link, id) = running_on_codex_before_claude(&server, expired).await;
    finish_turn(&server, &mut link, id, 2).await;

    let (status, refusal) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/continue")).json(&json!({"agent": "claude", "model": "fable", "routing": "claude_any"}))).await;
    assert_eq!((status, &refusal["error"]), (409, &json!("no_routing_choice")));
    assert!(refusal["message"].as_str().unwrap().contains("Claude"));
    let current = server.conversation(id).await;
    assert_eq!((&current["agent"], &current["routing"]), (&json!("codex"), &json!("any_model")));
}

#[tokio::test]
async fn a_schedule_on_any_account_starts_each_run_on_the_best_account() {
    let server = Server::start_with(|config| config.scheduler_tick = std::time::Duration::from_millis(50)).await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 20), with_usage("work@example.org", 80)]).await;

    let (status, schedule) = server
        .user
        .json(server.user.post("/api/v1/schedules").json(&json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "prompt": "Update dependencies", "cron": "* * * * *", "each_run": "new", "routing": "claude_any"})))
        .await;
    assert_eq!(status, 201, "{schedule}");
    assert_eq!(schedule["routing"], "claude_any");
    sqlx::query("update schedules set next_run_at = now() - interval '1 minute'").execute(&server.pool).await.unwrap();

    assert_eq!(started_on(&mut link).await.as_deref(), Some("work@example.org"));
}

fn reading(agent: AgentId, account: &str, five_hour_used: f64, resets_in: chrono::Duration, out_of_credits: Option<bool>) -> LoginInfo {
    let five_hour = mycelium_proto::conversation::UsageWindow { name: "five_hour".into(), used_percent: five_hour_used, resets_at: Some(chrono::Utc::now() + resets_in), rate_per_hour: None, runs_out_at: None };
    let left = (100.0 - five_hour_used) as u8;

    LoginInfo { agent, windows: vec![five_hour], usage_read_at: Some(chrono::Utc::now()), out_of_credits, ..with_usage(account, left) }
}

async fn fail_for_credits(server: &Server, link: &mut NodeLink, id: Uuid) {
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: "Your workspace is out of credits. Ask your workspace owner to refill in order to continue.".into() }).await;
    common::eventually("the limit notice", || async { server.events(id).await.into_iter().any(|event| event["kind"] == "session_notice").then_some(()) }).await;
}

async fn next_start(link: &mut NodeLink) -> Option<String> {
    common::next_matching(link, |message| match message {
        ControlToNode::StartSession { account, .. } => Some(account.clone()),
        _ => None,
    })
    .await
}

#[tokio::test]
async fn a_waiting_any_model_conversation_moves_to_claude_as_soon_as_its_window_resets_while_codex_is_out_of_credits() {
    let server = Server::start_with(|config| config.scheduler_tick = std::time::Duration::from_millis(50)).await;
    let resets = chrono::Duration::hours(2);
    let (mut link, id) = running_on_codex_before_claude(&server, reading(AgentId::Claude, "work@example.org", 100.0, resets, None)).await;
    sqlx::query("insert into account_limits (node_id, agent, account, limited_until) values ($1, 'claude', 'work@example.org', now() + interval '2 hours 1 minute')").bind(link.id).execute(&server.pool).await.unwrap();

    fail_for_credits(&server, &mut link, id).await;
    common::eventually("a resume to be scheduled", || async { server.conversation(id).await["resume_at"].as_str().map(str::to_string) }).await;

    let codex = reading(AgentId::Codex, "alex@example.com", 3.0, chrono::Duration::hours(4), Some(true));
    report(&server, &mut link, vec![codex, reading(AgentId::Claude, "work@example.org", 0.0, chrono::Duration::hours(5), None)], "work@example.org", 100).await;

    assert_eq!(next_start(&mut link).await.as_deref(), Some("work@example.org"));
    link.start_session(id, "acp-2").await;
    assert!(expect_prompt(&mut link).await.ends_with("Build it"));
}

#[tokio::test]
async fn an_out_of_credits_codex_account_gets_no_timed_retry_and_carries_on_once_its_usage_shows_credits() {
    let server = Server::start_with(|config| config.scheduler_tick = std::time::Duration::from_millis(50)).await;
    save_any_model(&server, json!([{"agent": "codex"}])).await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![reading(AgentId::Codex, "alex@example.com", 3.0, chrono::Duration::hours(4), None)]).await;
    let (status, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "codex", "cwd": "/work/app", "prompt": "Build it", "routing": "any_model"}))).await;
    assert_eq!(status, 201, "{created}");
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
    assert_eq!(started_on(&mut link).await.as_deref(), Some("alex@example.com"));
    link.start_session(id, "codex-1").await;
    expect_prompt(&mut link).await;

    fail_for_credits(&server, &mut link, id).await;
    let notice = server.events(id).await.into_iter().find(|event| event["kind"] == "session_notice").unwrap();
    assert_eq!(notice["payload"]["message"], "Every signed-in account for Codex is at its limit.");
    sqlx::query("update account_limits set recorded_at = now() - interval '30 minutes'").execute(&server.pool).await.unwrap();
    report(&server, &mut link, vec![reading(AgentId::Codex, "alex@example.com", 4.0, chrono::Duration::hours(4), Some(true))], "alex@example.com", 96).await;
    assert_eq!(server.conversation(id).await["resume_at"], Value::Null);
    assert_eq!(server.conversation(id).await["status"], "failed");

    report(&server, &mut link, vec![reading(AgentId::Codex, "alex@example.com", 5.0, chrono::Duration::hours(4), Some(false))], "alex@example.com", 95).await;

    assert_eq!(next_start(&mut link).await.as_deref(), Some("alex@example.com"));
    link.start_session(id, "codex-2").await;
    assert!(expect_prompt(&mut link).await.ends_with("Build it"));
}

#[tokio::test]
async fn send_all_now_moves_a_chat_paused_at_its_limit_to_an_account_with_usage_and_sends_its_messages() {
    let server = Server::start().await;
    server.user.json(server.user.put("/api/v1/usage-limit").json(&json!({"on_usage_limit": "ask"}))).await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 90), with_usage("work@example.org", 0)]).await;
    let id = running(&server, &mut link, "claude_any").await;
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: limit_message() }).await;
    common::eventually("the limit notice", || async { server.events(id).await.into_iter().any(|event| event["kind"] == "session_notice").then_some(()) }).await;
    sqlx::query("update logins set usage_left = 60 where account = 'work@example.org'").execute(&server.pool).await.unwrap();
    server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "and the tests"})).send().await.unwrap();

    let (status, body) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/queue/send-all-now"))).await;

    assert_eq!(status, 204, "{body}");
    assert_eq!(next_start(&mut link).await.as_deref(), Some("work@example.org"));
}

#[tokio::test]
async fn a_limit_notice_names_the_accounts_out_of_credits_and_the_accounts_to_sign_in_on_this_node() {
    let server = Server::start().await;
    server.user.json(server.user.put("/api/v1/usage-limit").json(&json!({"on_usage_limit": "ask"}))).await;
    save_any_model(&server, json!([{"agent": "claude"}, {"agent": "codex"}])).await;
    let mut elsewhere = server.online_node("orion").await;
    elsewhere.send(NodeToControl::Logins { logins: vec![with_usage("alex@example.net", 60)] }).await;
    let codex = reading(AgentId::Codex, "work@example.org", 0.0, chrono::Duration::hours(4), Some(true));
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 90), codex]).await;
    sqlx::query("insert into account_limits (node_id, agent, account, limited_until) values ($1, 'codex', 'work@example.org', null)").bind(link.id).execute(&server.pool).await.unwrap();
    sqlx::query("update account_limits set recorded_at = now() - interval '30 minutes'").execute(&server.pool).await.unwrap();
    let id = running(&server, &mut link, "any_model").await;

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: limit_message() }).await;

    let notice = common::eventually("the notice", || async {
        server.events(id).await.into_iter().find(|event| event["kind"] == "session_notice" && event["payload"]["setting"] == "usage_limit").map(|event| event["payload"]["message"].as_str().unwrap_or_default().to_string())
    })
    .await;
    assert!(notice.starts_with("Every signed-in account for Claude Code and Codex is at its limit."), "{notice}");
    assert!(notice.ends_with(" Codex work@example.org is out of credits. Sign in Claude Code alex@example.net on the laptop node to use it here."), "{notice}");
}

#[tokio::test]
async fn a_limit_without_a_reset_waits_for_the_spent_window_and_not_a_quiet_weekly_reset() {
    let server = Server::start().await;
    let now = chrono::Utc::now();
    let window = |name: &str, used: f64, resets_at: chrono::DateTime<chrono::Utc>| mycelium_proto::conversation::UsageWindow { name: name.into(), used_percent: used, resets_at: Some(resets_at), rate_per_hour: None, runs_out_at: None };
    let five_hour_read_before_its_reset = window("five_hour", 100.0, now - chrono::Duration::minutes(5));
    let quiet_week = window("seven_day", 12.0, now + chrono::Duration::days(5));
    let sam = LoginInfo { windows: vec![five_hour_read_before_its_reset, quiet_week], usage_read_at: Some(now - chrono::Duration::hours(1)), ..with_usage("sam@example.com", 0) };
    let mut link = node_with_accounts(&server, "v0.11.0", vec![sam]).await;
    let id = running(&server, &mut link, "claude_any").await;

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: "You've hit your usage limit".into() }).await;

    let resume_at: chrono::DateTime<chrono::Utc> = common::eventually("a resume to be scheduled", || async { server.conversation(id).await["resume_at"].as_str().map(|at| at.parse().unwrap()) }).await;
    assert!(resume_at < now + chrono::Duration::hours(2), "{resume_at}");
}

#[tokio::test]
async fn a_reply_held_by_an_account_limit_says_which_account_and_until_when() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 90)]).await;
    let id = running(&server, &mut link, "claude_any").await;
    finish_turn(&server, &mut link, id, 3).await;
    sqlx::query("insert into account_limits (node_id, agent, account, limited_until) values ($1, 'claude', 'sam@example.com', now() + interval '2 hours')").bind(link.id).execute(&server.pool).await.unwrap();
    sqlx::query("update logins set usage_left = 0 where node_id = $1 and agent = 'claude' and account = 'sam@example.com'").bind(link.id).execute(&server.pool).await.unwrap();

    server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "and the tests"})).send().await.unwrap();

    let notice = common::eventually("the notice", || async {
        server.events(id).await.into_iter().find(|event| event["kind"] == "session_notice" && event["payload"]["setting"] == "usage_limit").map(|event| event["payload"]["message"].as_str().unwrap_or_default().to_string())
    })
    .await;
    assert!(notice.starts_with("sam@example.com is at its usage limit until "), "{notice}");
    assert!(notice.ends_with(". Messages in the queue go then."), "{notice}");
}

#[tokio::test]
async fn a_codex_account_with_an_empty_credit_balance_but_room_in_its_windows_is_not_out_of_credits() {
    let server = Server::start().await;
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 90)]).await;

    report(&server, &mut link, vec![reading(AgentId::Codex, "alex@example.com", 0.0, chrono::Duration::hours(5), Some(true))], "alex@example.com", 100).await;

    let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;
    let codex = nodes[0]["logins"].as_array().unwrap().iter().find(|login| login["account"] == "alex@example.com").unwrap().clone();
    assert_eq!(codex["out_of_credits"], json!(false));
}

#[tokio::test]
async fn when_every_account_is_at_its_limit_the_chat_waits_for_the_earliest_reset_instead_of_switching_back() {
    let server = Server::start().await;
    let now = chrono::Utc::now();
    let limit_at = |hours: i64| format!("Internal error: You've hit your session limit · resets {} (UTC)", (now + chrono::Duration::hours(hours)).format("%-I:%M%P"));
    let room_read_before_the_refusal = |account: &str| LoginInfo {
        windows: vec![mycelium_proto::conversation::UsageWindow { name: "five_hour".into(), used_percent: 20.0, resets_at: Some(now + chrono::Duration::hours(4)), rate_per_hour: None, runs_out_at: None }],
        usage_read_at: Some(now - chrono::Duration::minutes(2)),
        ..with_usage(account, 80)
    };
    let mut link = node_with_accounts(&server, "v0.11.0", vec![room_read_before_the_refusal("sam@example.com"), room_read_before_the_refusal("work@example.org")]).await;
    let id = running(&server, &mut link, "claude_any").await;
    let first = server.conversation(id).await["account"].as_str().unwrap().to_string();
    let second = if first == "sam@example.com" { "work@example.org" } else { "sam@example.com" };

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: limit_at(1) }).await;
    assert!(matches!(next_command(&mut link).await, ControlToNode::CloseSession { .. }));
    assert_eq!(started_on(&mut link).await.as_deref(), Some(second));
    link.start_session(id, "acp-2").await;
    expect_prompt(&mut link).await;
    link.send(NodeToControl::Logins { logins: vec![room_read_before_the_refusal("sam@example.com"), room_read_before_the_refusal("work@example.org")] }).await;

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 5, message: limit_at(3) }).await;

    let resume_at: chrono::DateTime<chrono::Utc> = common::eventually("a resume to be scheduled", || async { server.conversation(id).await["resume_at"].as_str().map(|at| at.parse().unwrap()) }).await;
    assert!(resume_at > now + chrono::Duration::minutes(50) && resume_at < now + chrono::Duration::hours(2), "{resume_at}");
    assert_eq!(server.events(id).await.iter().filter(|event| event["kind"] == "continued").count(), 1);
}

#[tokio::test]
async fn a_credits_refusal_recorded_after_a_fresh_reading_clears_once_that_reading_shows_room() {
    let server = Server::start().await;
    let now = chrono::Utc::now();
    let window = |name: &str, used: f64, resets_at: chrono::DateTime<chrono::Utc>| mycelium_proto::conversation::UsageWindow { name: name.into(), used_percent: used, resets_at: Some(resets_at), rate_per_hour: None, runs_out_at: None };
    let codex = mycelium_proto::conversation::LoginInfo { agent: AgentId::Codex, windows: vec![window("five_hour", 0.0, now + chrono::Duration::hours(5)), window("seven_day", 0.0, now + chrono::Duration::days(7))], usage_read_at: Some(now - chrono::Duration::minutes(2)), out_of_credits: Some(true), ..with_usage("alex@example.com", 100) };
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 90), codex]).await;
    sqlx::query("insert into account_limits (node_id, agent, account, limited_until) values ($1, 'codex', 'alex@example.com', null)").bind(link.id).execute(&server.pool).await.unwrap();

    let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;
    let login = nodes[0]["logins"].as_array().unwrap().iter().find(|login| login["account"] == "alex@example.com").unwrap().clone();
    assert_eq!(login["out_of_credits"], json!(false), "a refusal recorded after the latest reading must not outlive a reading with room in every window");
}

#[tokio::test]
async fn a_credits_refusal_still_shows_out_of_credits_while_a_window_is_spent() {
    let server = Server::start().await;
    let codex = reading(AgentId::Codex, "alex@example.com", 100.0, chrono::Duration::hours(4), Some(true));
    let mut link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 90), codex]).await;
    sqlx::query("insert into account_limits (node_id, agent, account, limited_until) values ($1, 'codex', 'alex@example.com', null)").bind(link.id).execute(&server.pool).await.unwrap();

    let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;
    let login = nodes[0]["logins"].as_array().unwrap().iter().find(|login| login["account"] == "alex@example.com").unwrap().clone();
    assert_eq!(login["out_of_credits"], json!(true), "a spent window keeps the credits refusal");
}
