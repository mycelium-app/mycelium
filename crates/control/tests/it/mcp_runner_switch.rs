use crate::common::{NodeLink, Server, eventually, serve};
use crate::continue_elsewhere::{add_provider, fake_openai, limit_message, next_command, report_accounts, with_usage};
use mycelium_proto::conversation::AgentId;
use mycelium_proto::link::{ControlToNode, NodeToControl};
use serde_json::{Value, json};
use uuid::Uuid;

async fn manager(server: &Server) -> (Uuid, String) {
    let mut node = server.online_node("orion").await;
    let id = server.create_conversation(node.id, None).await.id;
    let ControlToNode::StartSession { mcp_token, .. } = next_command(&mut node).await else {
        panic!("expected a conversation session");
    };

    (id, mcp_token)
}

async fn connect(server: &Server, manager: Uuid, target: Uuid) -> Uuid {
    let (status, connection) = server.user.json(server.user.post("/api/v1/conversation-connections").json(&json!({"source_id": manager, "target_id": target}))).await;
    assert_eq!(status, 201, "{connection}");

    serde_json::from_value(connection["id"].clone()).unwrap()
}

async fn managed_by(server: &Server, manager: Option<Uuid>, target: Uuid) {
    sqlx::query("update conversations set managed_by = $2 where id = $1").bind(target).bind(manager).execute(&server.pool).await.unwrap();
}

async fn switch(server: &Server, caller: &(Uuid, String), target: Uuid, mut arguments: Value) -> Result<Value, String> {
    arguments["conversation"] = json!(target);
    let reply = server.agent_mcp(&caller.1, caller.0, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "switch_conversation_runner", "arguments": arguments}})).await;
    let result = &reply["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{reply}"));

    if result["isError"] == true {
        return Err(text.to_string());
    }

    Ok(serde_json::from_str(text).unwrap())
}

async fn with_runners(server: &Server) -> NodeLink {
    let mut link = server.online_node_as("atlas", "v0.21.0").await;
    sqlx::query("insert into agents (node_id, agent, available) values ($1, 'codex', true)").bind(link.id).execute(&server.pool).await.unwrap();
    let mut codex = with_usage("alex@example.org", 90);
    codex.agent = AgentId::Codex;
    report_accounts(server, &mut link, vec![with_usage("sam@example.com", 0), with_usage("backup@example.com", 70), codex]).await;

    link
}

async fn queue(server: &Server, id: Uuid) -> Vec<Value> {
    let (status, queued) = server.user.json(server.user.get(&format!("/api/v1/conversations/{id}/queue"))).await;
    assert_eq!(status, 200, "{queued}");

    queued.as_array().unwrap().clone()
}

async fn next_prompt(link: &mut NodeLink) -> String {
    crate::common::next_matching(link, |message| match message {
        ControlToNode::Prompt { text, .. } => Some(text.clone()),
        _ => None,
    })
    .await
}

#[tokio::test]
async fn a_manager_can_switch_a_quota_failed_worktree_and_resume_its_queue_once() {
    let server = Server::start().await;
    let caller = manager(&server).await;
    let mut link = with_runners(&server).await;
    let cwd = "/work/app-fix";
    let (status, conversation) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({
        "node_id": link.id, "agent": "claude", "account": "sam@example.com", "cwd": cwd, "title": "Fix app", "prompt": "Fix the app",
    }))).await;
    assert_eq!(status, 201, "{conversation}");
    let id: Uuid = serde_json::from_value(conversation["id"].clone()).unwrap();
    link.expect_start_session().await;
    link.start_session(id, "claude-session").await;
    next_prompt(&mut link).await;
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: limit_message() }).await;
    eventually("the usage limit to stop the conversation", || async { (server.conversation(id).await["status"] == "failed" && !queue(&server, id).await.is_empty()).then_some(()) }).await;

    connect(&server, caller.0, id).await;
    managed_by(&server, Some(caller.0), id).await;
    let project = sqlx::query_scalar::<_, Uuid>("insert into projects (owner, node_id, name, path) select owner, node_id, 'App', '/work/app' from conversations where id = $1 returning id").bind(id).fetch_one(&server.pool).await.unwrap();
    sqlx::query("insert into worktrees (project_id, checkout_id, branch, path) values ($1, $1, 'fix-app', $2)").bind(project).bind(cwd).execute(&server.pool).await.unwrap();
    sqlx::query("update conversations set project_id = $2, branch = 'fix-app' where id = $1").bind(id).bind(project).execute(&server.pool).await.unwrap();
    let watch = sqlx::query_scalar::<_, Uuid>("insert into watches (owner, watcher_id, kind, target_id) select owner, $2, 'conversation', id from conversations where id = $1 returning id").bind(id).bind(caller.0).fetch_one(&server.pool).await.unwrap();
    let events = server.events(id).await;
    let pending = queue(&server, id).await;

    let result = switch(&server, &caller, id, json!({"agent": "codex"})).await.unwrap();
    assert_eq!(result["conversation"], json!(id));
    assert_eq!(result["node_id"], json!(link.id));
    assert_eq!(result["agent"], "codex");
    assert_eq!(result["account"], "alex@example.org");
    assert_eq!(result["resume"], "not_requested");
    let updated = server.conversation(id).await;
    assert_eq!(updated["status"], "failed");
    assert_eq!(updated["cwd"], cwd);
    assert_eq!(updated["project_id"], json!(project));
    assert_eq!(updated["branch"], "fix-app");
    assert!(server.events(id).await.starts_with(&events));
    assert_eq!(queue(&server, id).await, pending);

    let (resumed, duplicate) = tokio::join!(
        switch(&server, &caller, id, json!({"agent": "codex", "resume": true})),
        switch(&server, &caller, id, json!({"agent": "codex", "resume": true})),
    );
    assert!([resumed, duplicate].into_iter().any(|reply| reply.is_ok_and(|value| value["resume"] == "accepted")));
    match next_command(&mut link).await {
        ControlToNode::StartSession { conversation_id, agent, cwd: selected_cwd, account, resume, .. } => {
            assert_eq!(conversation_id, id);
            assert_eq!(agent, AgentId::Codex);
            assert_eq!(selected_cwd, cwd);
            assert_eq!(account.as_deref(), Some("alex@example.org"));
            assert!(resume.is_none());
        }
        _ => panic!("expected the Codex session to start"),
    }
    let prompt = next_prompt(&mut link).await;
    assert!(prompt.ends_with("Fix the app"), "{prompt}");
    assert!(queue(&server, id).await.is_empty());
    let events = server.events(id).await;
    assert_eq!(events.iter().filter(|event| event["kind"] == "user_message" && !event["payload"]["redelivery_of"].is_null()).count(), 1);
    let still_watched: bool = sqlx::query_scalar("select exists (select 1 from watches where id = $1 and ended_at is null)").bind(watch).fetch_one(&server.pool).await.unwrap();
    assert!(still_watched);
    assert_eq!(server.conversation(id).await["managed_by"], json!(caller.0));
}

#[tokio::test]
async fn switching_requires_a_writable_managed_conversation_and_an_eligible_runner() {
    let server = Server::start().await;
    let caller = manager(&server).await;
    let mut link = with_runners(&server).await;
    let target = server.create_conversation(link.id, None).await.id;
    link.expect_start_session().await;
    let connection = connect(&server, caller.0, target).await;

    assert!(switch(&server, &caller, target, json!({"agent": "codex"})).await.unwrap_err().contains("you manage"));
    managed_by(&server, Some(caller.0), target).await;
    sqlx::query("update conversations set status = 'input' where id = $1").bind(target).execute(&server.pool).await.unwrap();
    assert_eq!(switch(&server, &caller, target, json!({"agent": "codex"})).await.unwrap()["pending"], true);
    sqlx::query("update conversations set pending_runner = null where id = $1").bind(target).execute(&server.pool).await.unwrap();
    sqlx::query("update conversations set status = 'done' where id = $1").bind(target).execute(&server.pool).await.unwrap();

    assert!(switch(&server, &caller, target, json!({"agent": "vibe"})).await.unwrap_err().contains("unavailable"));
    assert!(switch(&server, &caller, target, json!({"agent": "codex", "account": "missing@example.org"})).await.unwrap_err().contains("not signed in"));
    assert!(switch(&server, &caller, target, json!({"agent": "claude", "account": "sam@example.com"})).await.unwrap_err().contains("usage limit"));
    assert!(switch(&server, &caller, target, json!({"provider_id": Uuid::new_v4()})).await.unwrap_err().contains("workspace"));
    assert_eq!(server.conversation(target).await["agent"], "claude");

    let account = switch(&server, &caller, target, json!({"agent": "claude", "account": "backup@example.com"})).await.unwrap();
    assert_eq!(account["account"], "backup@example.com");
    sqlx::query("update conversation_connections set revoked_at = now() where id = $1").bind(connection).execute(&server.pool).await.unwrap();
    assert!(switch(&server, &caller, target, json!({"agent": "codex"})).await.unwrap_err().contains("Nothing was switched"));
    assert_eq!(server.conversation(target).await["agent"], "claude");
}

#[tokio::test]
async fn a_managed_model_chat_can_resume_pending_work_on_a_configured_provider() {
    let server = Server::start().await;
    let caller = manager(&server).await;
    let (first, first_requests) = fake_openai();
    let (second, second_requests) = fake_openai();
    let first = add_provider(&server, &serve(first).await).await;
    let second = add_provider(&server, &serve(second).await).await;
    let (status, chat) = server.user.json(server.user.post("/api/v1/chats").json(&json!({"provider_id": first["id"], "model": "first-model", "prompt": "Earlier message"}))).await;
    assert_eq!(status, 201, "{chat}");
    let id = serde_json::from_value(chat["id"].clone()).unwrap();
    eventually("the first model to reply", || async { (server.conversation(id).await["status"] == "review").then_some(()) }).await;
    connect(&server, caller.0, id).await;
    managed_by(&server, Some(caller.0), id).await;
    sqlx::query("insert into queued_prompts (conversation_id, position, text) values ($1, 1, 'Queued follow-up')").bind(id).execute(&server.pool).await.unwrap();

    assert!(switch(&server, &caller, id, json!({"agent": "codex"})).await.unwrap_err().contains("provider"));
    assert!(switch(&server, &caller, id, json!({"provider_id": Uuid::new_v4(), "model": "new-model"})).await.is_err());
    let switched = switch(&server, &caller, id, json!({"provider_id": second["id"], "model": "new-model", "resume": true})).await.unwrap();
    assert_eq!(switched["provider_id"], second["id"]);
    assert_eq!(switched["model"], "new-model");
    assert_eq!(switched["node_id"], chat["node_id"]);
    assert_eq!(switched["resume"], "accepted");
    eventually("the selected model to reply", || async { (server.conversation(id).await["status"] == "review").then_some(()) }).await;

    let retry = switch(&server, &caller, id, json!({"provider_id": second["id"], "model": "new-model", "resume": true})).await.unwrap();
    assert_eq!(retry["switched"], false);
    assert_eq!(retry["resume"], "no_pending_work");
    assert!(queue(&server, id).await.is_empty());
    assert_eq!(first_requests.lock().unwrap().len(), 1);
    let requests = second_requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["model"], "new-model");
    let messages = requests[0]["messages"].to_string();
    assert!(messages.contains("Earlier message") && messages.contains("Queued follow-up"), "{messages}");
}

#[tokio::test]
async fn a_manager_can_switch_a_conversation_still_running_on_an_account_at_its_limit() {
    let server = Server::start().await;
    let caller = manager(&server).await;
    let mut link = with_runners(&server).await;
    let (status, conversation) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "account": "sam@example.com", "cwd": "/work/app", "prompt": "Fix the app"}))).await;
    assert_eq!(status, 201, "{conversation}");
    let id: Uuid = serde_json::from_value(conversation["id"].clone()).unwrap();
    link.expect_start_session().await;
    link.start_session(id, "claude-session").await;
    next_prompt(&mut link).await;
    connect(&server, caller.0, id).await;
    managed_by(&server, Some(caller.0), id).await;

    let switching = switch(&server, &caller, id, json!({"agent": "codex"}));
    let node = async {
        crate::common::next_matching(&mut link, |message| matches!(message, ControlToNode::Cancel { conversation_id } if *conversation_id == id).then_some(())).await;
        link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 2, stop_reason: "cancelled".into(), usage: None }).await;
    };
    let (switched, ()) = tokio::join!(switching, node);

    assert_eq!(switched.unwrap()["account"], "alex@example.org");
}

#[tokio::test]
async fn picking_an_account_whose_latest_reading_shows_room_works_when_its_refusal_is_older_than_that_reading() {
    let server = Server::start().await;
    let caller = manager(&server).await;
    let mut link = server.online_node_as("atlas", "v0.21.0").await;
    let now = chrono::Utc::now();
    let window = |name: &str, used: f64, resets_at: chrono::DateTime<chrono::Utc>| mycelium_proto::conversation::UsageWindow { name: name.into(), used_percent: used, resets_at: Some(resets_at), rate_per_hour: None, runs_out_at: None };
    let backup = mycelium_proto::conversation::LoginInfo { windows: vec![window("five_hour", 2.0, now + chrono::Duration::hours(5)), window("seven_day", 12.0, now + chrono::Duration::days(7))], usage_read_at: Some(now - chrono::Duration::minutes(2)), ..with_usage("backup@example.com", 98) };
    report_accounts(&server, &mut link, vec![with_usage("sam@example.com", 0), backup]).await;
    sqlx::query("insert into account_limits (node_id, agent, account, limited_until, recorded_at) values ($1, 'claude', 'backup@example.com', now() + interval '5 hours', now() - interval '10 minutes')").bind(link.id).execute(&server.pool).await.unwrap();

    let target = server.create_conversation(link.id, None).await.id;
    link.expect_start_session().await;
    sqlx::query("update conversations set account = 'sam@example.com', status = 'done' where id = $1").bind(target).execute(&server.pool).await.unwrap();
    connect(&server, caller.0, target).await;
    managed_by(&server, Some(caller.0), target).await;

    let switched = switch(&server, &caller, target, json!({"agent": "claude", "account": "backup@example.com"})).await.unwrap();
    assert_eq!(switched["account"], "backup@example.com");
}

#[tokio::test]
async fn a_switch_asked_for_during_a_turn_waits_for_the_turn_to_end_and_the_latest_request_wins() {
    let server = Server::start().await;
    let caller = manager(&server).await;
    let mut link = with_runners(&server).await;
    let (status, conversation) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({
        "node_id": link.id, "agent": "claude", "account": "backup@example.com", "cwd": "/work/app", "title": "Fix app", "prompt": "Fix the app",
    }))).await;
    assert_eq!(status, 201, "{conversation}");
    let id: Uuid = serde_json::from_value(conversation["id"].clone()).unwrap();
    link.expect_start_session().await;
    link.start_session(id, "claude-session").await;
    next_prompt(&mut link).await;
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Then add tests"}))).await;
    connect(&server, caller.0, id).await;
    managed_by(&server, Some(caller.0), id).await;

    let first = switch(&server, &caller, id, json!({"agent": "claude", "account": "sam@example.com"})).await.unwrap();
    let latest = switch(&server, &caller, id, json!({"agent": "codex"})).await.unwrap();
    let during = server.conversation(id).await;
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "end_turn".into(), usage: None }).await;
    let started = crate::common::next_matching(&mut link, |message| match message {
        ControlToNode::StartSession { agent, account, .. } => Some((agent.clone(), account.clone())),
        _ => None,
    })
    .await;
    let prompt = next_prompt(&mut link).await;

    assert_eq!((first["switched"].clone(), first["pending"].clone()), (json!(false), json!(true)), "{first}");
    assert_eq!(latest["pending"], true, "{latest}");
    assert_eq!((during["agent"].clone(), during["account"].clone()), (json!("claude"), json!("backup@example.com")));
    assert_eq!((started.0, started.1.as_deref()), (AgentId::Codex, Some("alex@example.org")));
    assert!(prompt.ends_with("Then add tests"), "{prompt}");
    assert_eq!(server.conversation(id).await["agent"], "codex");
}

#[tokio::test]
async fn a_pending_switch_that_fails_when_the_turn_ends_tells_its_manager_why_and_keeps_the_runner() {
    let server = Server::start().await;
    let caller = manager(&server).await;
    let mut link = with_runners(&server).await;
    let (status, conversation) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({
        "node_id": link.id, "agent": "claude", "account": "backup@example.com", "cwd": "/work/app", "title": "Fix app", "prompt": "Fix the app",
    }))).await;
    assert_eq!(status, 201, "{conversation}");
    let id: Uuid = serde_json::from_value(conversation["id"].clone()).unwrap();
    link.expect_start_session().await;
    link.start_session(id, "claude-session").await;
    next_prompt(&mut link).await;
    connect(&server, caller.0, id).await;
    managed_by(&server, Some(caller.0), id).await;

    let pending = switch(&server, &caller, id, json!({"agent": "vibe"})).await.unwrap();
    crate::watches::end_turn(&mut link, id, 3).await;
    let told = eventually("the manager to hear why the switch failed", || async {
        queue(&server, caller.0).await.into_iter().filter_map(|item| item["text"].as_str().map(String::from)).find(|text| text.contains("could not switch Fix app"))
    })
    .await;

    assert_eq!(pending["pending"], true, "{pending}");
    assert!(told.contains("stays on its current runner") && told.contains("unavailable"), "{told}");
    let after = server.conversation(id).await;
    assert_eq!((after["agent"].clone(), after["account"].clone()), (json!("claude"), json!("backup@example.com")));
}
