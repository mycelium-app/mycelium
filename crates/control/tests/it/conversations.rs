use crate::common;
use crate::common::{NodeLink, Server};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use mycelium_proto::stream::StreamMessage;
use serde_json::json;
use uuid::Uuid;

async fn started_conversation(server: &Server, link: &mut NodeLink, prompt: Option<&str>) -> Uuid {
    let conversation = server.create_conversation(link.id, prompt).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;
    common::eventually("the node to list the started session", || async {
        let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;

        nodes.as_array().unwrap().iter().any(|node| node["sessions"].as_array().is_some_and(|sessions| sessions.contains(&json!(conversation.id)))).then_some(())
    }).await;

    conversation.id
}

async fn prompt(server: &Server, id: Uuid, text: &str) -> u16 {
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": text}))).await.0
}

async fn queue(server: &Server, id: Uuid) -> Vec<serde_json::Value> {
    let (_, queue) = server.user.json(server.user.get(&format!("/api/v1/conversations/{id}/queue"))).await;

    queue.as_array().unwrap().clone()
}

async fn status_of(server: &Server, id: Uuid) -> String {
    server.conversation(id).await["status"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_new_conversation_without_a_prompt_starts_a_session_and_waits_idle() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let mut stream = server.user.stream().await;

    let conversation = server.create_conversation(link.id, None).await;
    assert_eq!(conversation.title, "New conversation");
    assert_eq!(conversation.cwd, "/work/app");

    match link.next().await {
        ControlToNode::StartSession { conversation_id, cwd, resume, .. } => {
            assert_eq!(conversation_id, conversation.id);
            assert_eq!(cwd, "/work/app");
            assert_eq!(resume, None);
        }
        other => panic!("expected start_session, got {other:?}"),
    }

    link.send(NodeToControl::SessionStarted {
        conversation_id: conversation.id,
        acp_session_id: "acp-9".into(),
        modes: Some(json!({"currentModeId": "plan"})),
        models: Some(json!({"currentModelId": "opus"})),
        config_options: None,
    })
    .await;

    let started = stream.until(|message| match message {
        StreamMessage::Conversation(started) if started.acp_session_id.is_some() => Some(started),
        _ => None,
    })
    .await;

    assert_eq!(started.mode.as_deref(), Some("plan"));
    assert_eq!(started.model.as_deref(), Some("opus"));
    assert_eq!(status_of(&server, conversation.id).await, "done");
}

#[tokio::test]
async fn the_first_prompt_is_sent_once_the_session_has_started_and_the_turn_ends_in_review() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let mut stream = server.user.stream().await;

    let conversation = server.create_conversation(link.id, Some("Fix the flaky test\nthen run it")).await;
    assert_eq!(conversation.title, "Fix the flaky test");
    assert_eq!(serde_json::to_value(conversation.status).unwrap(), json!("working"));

    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;

    let (prompt_id, text) = link.expect_prompt().await;
    assert_eq!(text, "Fix the flaky test\nthen run it");

    link.send(NodeToControl::AcpUpdate { conversation_id: conversation.id, seq: 3, update: json!({"sessionUpdate": "agent_message_chunk"}) }).await;
    link.send(NodeToControl::TurnEnd { conversation_id: conversation.id, seq: 4, stop_reason: "end_turn".into(), usage: None }).await;

    let review = stream.conversation_with_status("review").await;
    assert_eq!(review.id, conversation.id);

    let events = server.events(conversation.id).await;
    let kinds: Vec<&str> = events.iter().map(|event| event["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, vec!["user_message", "acp_update", "turn_end"]);
    assert_eq!(events[0]["payload"]["text"], "Fix the flaky test\nthen run it");
    assert_eq!(events[0]["payload"]["prompt_id"], json!(prompt_id));
    assert_eq!(events[2]["payload"]["stop_reason"], "end_turn");

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{}/opened", conversation.id))).await;
    assert_eq!(status, 204);
    assert_eq!(status_of(&server, conversation.id).await, "done");

    server.user.json(server.user.post(&format!("/api/v1/conversations/{}/opened", conversation.id))).await;
    assert_eq!(status_of(&server, conversation.id).await, "done");
}

#[tokio::test]
async fn events_are_paged_by_seq() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;

    for seq in 1..=5 {
        link.send(NodeToControl::AcpUpdate { conversation_id: id, seq, update: json!({"n": seq}) }).await;
    }

    link.barrier(id, 6).await;

    let (_, page) = server.user.json(server.user.get(&format!("/api/v1/conversations/{id}/events?after=2&limit=2"))).await;
    let numbers: Vec<i64> = page.as_array().unwrap().iter().map(|event| event["payload"]["n"].as_i64().unwrap()).collect();

    assert_eq!(numbers, vec![3, 4]);
}

async fn seed_turns(server: &Server, id: Uuid, turns: i64, updates_per_turn: i64) {
    let mut seq = 100;

    for turn in 0..turns {
        seq += 1;
        sqlx::query("insert into events (conversation_id, seq, kind, payload) values ($1, $2, 'user_message', $3)")
            .bind(id)
            .bind(seq)
            .bind(json!({"text": format!("turn {turn}")}))
            .execute(&server.pool)
            .await
            .unwrap();

        for _ in 0..updates_per_turn {
            seq += 1;
            sqlx::query("insert into events (conversation_id, seq, kind, payload) values ($1, $2, 'acp_update', $3)")
                .bind(id)
                .bind(seq)
                .bind(json!({}))
                .execute(&server.pool)
                .await
                .unwrap();
        }
    }
}

async fn events_before(server: &Server, id: Uuid, before: i64, limit: i64) -> Vec<(i64, String)> {
    let (_, page) = server.user.json(server.user.get(&format!("/api/v1/conversations/{id}/events?before={before}&limit={limit}"))).await;

    page.as_array().unwrap().iter().map(|event| (event["seq"].as_i64().unwrap(), event["kind"].as_str().unwrap().to_string())).collect()
}

#[tokio::test]
async fn the_newest_events_page_is_ascending_and_starts_at_a_user_message() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    seed_turns(&server, id, 10, 4).await;

    let page = events_before(&server, id, i64::MAX, 12).await;

    let seqs: Vec<i64> = page.iter().map(|(seq, _)| *seq).collect();
    assert!(seqs.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(page[0].1, "user_message");
    assert_eq!(*seqs.last().unwrap(), 150);
    assert!(page.len() >= 12);
}

#[tokio::test]
async fn a_turn_far_longer_than_a_page_is_not_loaded_whole() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    seed_turns(&server, id, 1, 400).await;

    let page = events_before(&server, id, i64::MAX, 20).await;

    assert!(page.len() <= 40, "loaded {} events", page.len());
    assert_eq!(page.last().unwrap().0, 501);
}

#[tokio::test]
async fn paging_backwards_from_the_oldest_seq_has_no_gap_and_no_overlap() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    seed_turns(&server, id, 10, 4).await;

    let newest = events_before(&server, id, i64::MAX, 12).await;
    let previous = events_before(&server, id, newest[0].0, 12).await;

    assert_eq!(previous.last().unwrap().0 + 1, newest[0].0);
    assert_eq!(previous[0].1, "user_message");
}

#[tokio::test]
async fn a_conversation_shorter_than_a_page_is_returned_whole_before_any_seq() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    seed_turns(&server, id, 2, 2).await;

    let page = events_before(&server, id, i64::MAX, 500).await;
    let all = server.events(id).await;

    assert_eq!(page.len(), all.len());
    assert_eq!(page[0].0, all[0]["seq"].as_i64().unwrap());

    let beyond_the_start = events_before(&server, id, page[0].0, 500).await;
    assert!(beyond_the_start.is_empty());
}

#[tokio::test]
async fn events_before_a_seq_of_another_persons_conversation_is_not_found() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    let other = server.second_user("eve@example.com").await;

    let (status, _) = other.json(other.get(&format!("/api/v1/conversations/{id}/events?before=100"))).await;

    assert_eq!(status, 404);
}

#[tokio::test]
async fn a_permission_request_asks_for_input_and_the_answer_goes_back_to_the_agent() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let mut stream = server.user.stream().await;
    let id = started_conversation(&server, &mut link, Some("Delete the build folder")).await;
    link.expect_prompt().await;

    link.send(NodeToControl::PermissionRequest {
        conversation_id: id,
        seq: 5,
        request_id: "req-1".into(),
        request: json!({"toolCall": {"title": "rm -rf build"}, "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}, {"optionId": "reject", "name": "Reject", "kind": "reject_once"}]}),
    })
    .await;

    let waiting = stream.conversation_with_status("input").await;
    assert_eq!(waiting.id, id);

    let events = server.events(id).await;
    let request = events.iter().find(|event| event["kind"] == "permission_request").unwrap();
    assert_eq!(request["payload"]["request_id"], "req-1");
    assert_eq!(request["payload"]["toolCall"]["title"], "rm -rf build");

    let answer = |option: &str| json!({"request_id": "req-1", "option_id": option});
    let url = format!("/api/v1/conversations/{id}/permission");

    let (status, body) = server.user.json(server.user.post(&url).json(&answer("sudo"))).await;
    assert_eq!((status, body["error"].as_str()), (400, Some("unknown_option")));

    let (status, _) = server.user.json(server.user.post(&url).json(&json!({"request_id": "missing", "option_id": "allow"}))).await;
    assert_eq!(status, 404);

    let (status, _) = server.user.json(server.user.post(&url).json(&answer("allow"))).await;
    assert_eq!(status, 204);

    match link.next().await {
        ControlToNode::PermissionResponse { conversation_id, request_id, outcome } => {
            assert_eq!(conversation_id, id);
            assert_eq!(request_id, "req-1");
            assert_eq!(outcome, json!({"outcome": "selected", "optionId": "allow"}));
        }
        other => panic!("expected permission_response, got {other:?}"),
    }

    stream.conversation_with_status("working").await;

    let kinds: Vec<String> = server.events(id).await.iter().map(|event| event["kind"].as_str().unwrap().to_string()).collect();
    assert_eq!(kinds, vec!["user_message", "permission_request", "permission_resolved"]);

    let (status, body) = server.user.json(server.user.post(&url).json(&answer("allow"))).await;
    assert_eq!((status, body["error"].as_str()), (409, Some("already_resolved")));
}

async fn waiting_for_permission(server: &Server, link: &mut NodeLink) -> Uuid {
    let id = started_conversation(server, link, Some("Delete the build folder")).await;
    link.expect_prompt().await;
    link.send(NodeToControl::PermissionRequest {
        conversation_id: id,
        seq: 5,
        request_id: "req-1".into(),
        request: json!({"options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}]}),
    })
    .await;

    common::eventually("the conversation to wait for input", || async { (status_of(server, id).await == "input").then_some(()) }).await;

    id
}

async fn answer_permission(server: &Server, id: Uuid) -> (u16, serde_json::Value) {
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/permission")).json(&json!({"request_id": "req-1", "option_id": "allow"}))).await
}

#[tokio::test]
async fn answering_a_permission_the_turn_already_ended_without_does_not_resume_the_conversation() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = waiting_for_permission(&server, &mut link).await;

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 6, stop_reason: "cancelled".into(), usage: None }).await;
    link.barrier(id, 7).await;
    assert_eq!(status_of(&server, id).await, "review");

    let (status, body) = answer_permission(&server, id).await;

    assert_eq!((status, body["error"].as_str()), (409, Some("already_resolved")));
    assert_eq!(status_of(&server, id).await, "review");
}

#[tokio::test]
async fn a_permission_request_left_unanswered_when_the_turn_ends_is_withdrawn() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = waiting_for_permission(&server, &mut link).await;

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 6, stop_reason: "cancelled".into(), usage: None }).await;
    link.barrier(id, 7).await;
    let events = server.events(id).await;
    let withdrawal = events.iter().find(|event| event["kind"] == "permission_resolved").unwrap();

    assert_eq!((withdrawal["payload"]["request_id"].clone(), withdrawal["payload"]["option_id"].clone()), (json!("req-1"), json!("withdrawn")));
}

#[tokio::test]
async fn a_permission_request_left_unanswered_when_the_session_fails_is_withdrawn() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = waiting_for_permission(&server, &mut link).await;

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 6, message: "agent exited with code 1".into() }).await;
    common::eventually("the request to be withdrawn", || async { server.events(id).await.iter().any(|event| event["kind"] == "permission_resolved" && event["payload"]["option_id"] == "withdrawn").then_some(()) }).await;
}

#[tokio::test]
async fn a_new_session_reusing_an_answered_request_id_can_still_be_answered() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = waiting_for_permission(&server, &mut link).await;
    let (status, _) = answer_permission(&server, id).await;
    assert_eq!(status, 204);
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 6, stop_reason: "end_turn".into(), usage: None }).await;
    common::eventually("the turn to end", || async { (status_of(&server, id).await == "review").then_some(()) }).await;

    link.send(NodeToControl::PermissionRequest { conversation_id: id, seq: 7, request_id: "req-1".into(), request: json!({"options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}]}) }).await;
    common::eventually("the conversation to wait for input again", || async { (status_of(&server, id).await == "input").then_some(()) }).await;

    let (status, body) = answer_permission(&server, id).await;

    assert_eq!((status, body["error"].as_str()), (204, None));
    assert_eq!(status_of(&server, id).await, "working");
}

#[tokio::test]
async fn answering_a_permission_on_a_failed_conversation_leaves_it_failed() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = waiting_for_permission(&server, &mut link).await;

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 6, message: "agent exited with code 1".into() }).await;
    common::eventually("the conversation to fail", || async { (status_of(&server, id).await == "failed").then_some(()) }).await;

    let (status, body) = answer_permission(&server, id).await;

    assert_eq!((status, body["error"].as_str()), (409, Some("session_failed")));
    assert_eq!(status_of(&server, id).await, "failed");
}

#[tokio::test]
async fn a_session_started_replayed_on_reconnect_keeps_the_mode_and_model_the_person_chose() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    let started = |link_id: Uuid| NodeToControl::SessionStarted {
        conversation_id: link_id,
        acp_session_id: "acp-1".into(),
        modes: Some(json!({"currentModeId": "default", "availableModes": [{"id": "default", "name": "Default"}, {"id": "plan", "name": "Plan"}]})),
        models: Some(json!({"currentModelId": "sonnet", "availableModels": [{"modelId": "sonnet", "name": "Sonnet"}, {"modelId": "opus", "name": "Opus"}]})),
        config_options: None,
    };

    link.send(started(id)).await;
    common::eventually("the initial mode", || async { (server.conversation(id).await["mode"] == "default").then_some(()) }).await;

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/config")).json(&json!({"mode": "plan", "model": "opus"}))).await;
    assert_eq!(status, 204);

    link.send(started(id)).await;
    link.barrier(id, 1).await;

    let conversation = server.conversation(id).await;
    assert_eq!((conversation["mode"].as_str(), conversation["model"].as_str()), (Some("plan"), Some("opus")));
}

#[tokio::test]
async fn a_started_session_reports_its_models_to_the_node_for_conversations_not_yet_open() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;

    link.send(NodeToControl::SessionStarted {
        conversation_id: id,
        acp_session_id: "acp-1".into(),
        modes: None,
        models: Some(json!({"currentModelId": "opus", "availableModels": [{"modelId": "opus", "name": "Opus 5.5"}, {"modelId": "sonnet", "name": "Sonnet 5.5"}]})),
        config_options: None,
    })
    .await;

    let user = server.user.clone();
    let reported = common::eventually("the node to carry its models", || async {
        let (_, nodes) = user.json(user.get("/api/v1/nodes")).await;

        nodes[0]["harness_models"].as_array().filter(|models| !models.is_empty()).map(|models| models[0].clone())
    })
    .await;

    assert_eq!(reported["agent"], "claude");
    assert_eq!(reported["default_model"], "opus");
    assert_eq!(reported["models"], json!([{"id": "opus", "name": "Opus 5.5"}, {"id": "sonnet", "name": "Sonnet 5.5"}]));
}

#[tokio::test]
async fn a_model_chosen_before_the_session_starts_is_set_once_it_has() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let (status, body) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "model": "sonnet"}))).await;
    assert_eq!(status, 201, "{body}");
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    link.expect_start_session().await;

    link.send(NodeToControl::SessionStarted {
        conversation_id: id,
        acp_session_id: "acp-1".into(),
        modes: None,
        models: Some(json!({"currentModelId": "opus", "availableModels": [{"modelId": "opus", "name": "Opus 5.5"}, {"modelId": "sonnet", "name": "Sonnet 5.5"}]})),
        config_options: None,
    })
    .await;

    match link.next().await {
        ControlToNode::SetConfig { model, .. } => assert_eq!(model.as_deref(), Some("sonnet")),
        other => panic!("expected set_config, got {other:?}"),
    }

    assert_eq!(server.conversation(id).await["model"], "sonnet");
}

#[tokio::test]
async fn a_send_now_whose_cancel_never_landed_does_not_release_the_queue_after_a_later_stop() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    let (prompt_id, _) = link.expect_prompt().await;
    link.send(NodeToControl::PromptReceived { conversation_id: id, prompt_id }).await;

    prompt(&server, id, "urgent").await;
    let urgent = queue(&server, id).await[0]["id"].as_str().unwrap().to_string();
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/queue/{urgent}/send-now"))).await;
    assert_eq!(link.next().await, ControlToNode::Cancel { conversation_id: id });

    let (node_id, token) = (link.id, link.token.clone());
    drop(link);

    let mut returned = server.connect_node(node_id, &token).await;
    returned.hello(vec![(id, 2)]).await;
    returned.expect_ack().await;

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/cancel"))).await;
    assert_eq!(status, 204);
    assert_eq!(returned.next().await, ControlToNode::Cancel { conversation_id: id });

    returned.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "cancelled".into(), usage: None }).await;
    returned.barrier(id, 4).await;

    assert_eq!(status_of(&server, id).await, "review");
    assert_eq!(queue(&server, id).await.len(), 1);
}

#[tokio::test]
async fn a_prompt_sent_while_a_turn_runs_is_queued_and_sent_when_the_turn_ends() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let mut stream = server.user.stream().await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;

    assert_eq!(prompt(&server, id, "second").await, 204);
    assert_eq!(prompt(&server, id, "third").await, 204);

    let waiting = queue(&server, id).await;
    let texts: Vec<&str> = waiting.iter().map(|item| item["text"].as_str().unwrap()).collect();
    assert_eq!(texts, vec!["second", "third"]);

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "end_turn".into(), usage: None }).await;
    assert_eq!(link.expect_prompt().await.1, "second\n\nthird");

    assert!(queue(&server, id).await.is_empty());
    stream.until(|message| matches!(message, StreamMessage::Queue { queue, .. } if queue.is_empty()).then_some(())).await;
}

#[tokio::test]
async fn sending_a_prompt_to_a_long_conversation_does_not_read_its_whole_history() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let id = started_conversation(&server, &mut link, Some("plan the garden")).await;
    common::next_matching(&mut link, |message| matches!(message, ControlToNode::Prompt { conversation_id, .. } if *conversation_id == id).then_some(())).await;
    server.long_history(id).await;
    let before = server.event_rows_read().await;

    assert_eq!(prompt(&server, id, "water the beans").await, 204);
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 1, stop_reason: "end_turn".into(), usage: None }).await;
    common::next_matching(&mut link, |message| matches!(message, ControlToNode::Prompt { conversation_id, .. } if *conversation_id == id).then_some(())).await;

    let read = server.event_rows_read().await - before;
    assert!(read < 1000, "{read} events read");
}

#[tokio::test]
async fn a_prompt_to_an_idle_conversation_is_sent_straight_away() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    link.barrier(id, 1).await;

    assert_eq!(prompt(&server, id, "hello").await, 204);

    assert_eq!(link.expect_prompt().await.1, "hello");
    assert_eq!(status_of(&server, id).await, "working");
}

#[tokio::test]
async fn queued_prompts_can_be_edited_and_removed() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;

    prompt(&server, id, "second").await;
    prompt(&server, id, "third").await;
    let waiting = queue(&server, id).await;
    let second = waiting[0]["id"].as_str().unwrap();
    let third = waiting[1]["id"].as_str().unwrap();

    let (status, _) = server.user.json(server.user.patch(&format!("/api/v1/conversations/{id}/queue/{second}")).json(&json!({"text": "second, reworded"}))).await;
    assert_eq!(status, 204);

    let (status, _) = server.user.json(server.user.delete(&format!("/api/v1/conversations/{id}/queue/{third}"))).await;
    assert_eq!(status, 204);

    let (status, _) = server.user.json(server.user.delete(&format!("/api/v1/conversations/{id}/queue/{third}"))).await;
    assert_eq!(status, 404);

    let remaining = queue(&server, id).await;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0]["text"], "second, reworded");
}

#[tokio::test]
async fn a_queued_message_being_edited_is_held_back_when_the_turn_ends_and_sent_after_it_is_saved() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;

    prompt(&server, id, "second").await;
    prompt(&server, id, "third").await;
    let second = queue(&server, id).await[0]["id"].as_str().unwrap().to_string();
    let url = format!("/api/v1/conversations/{id}/queue/{second}");

    let (status, _) = server.user.json(server.user.patch(&url).json(&json!({"editing": true}))).await;
    assert_eq!(status, 204);
    assert_eq!(queue(&server, id).await[0]["editing"], true);

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "end_turn".into(), usage: None }).await;
    assert_eq!(link.expect_prompt().await.1, "third");

    let held = queue(&server, id).await;
    assert_eq!((held.len(), held[0]["text"].as_str()), (1, Some("second")));

    let (status, _) = server.user.json(server.user.patch(&url).json(&json!({"text": "second, reworded", "editing": false}))).await;
    assert_eq!(status, 204);

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 5, stop_reason: "end_turn".into(), usage: None }).await;
    assert_eq!(link.expect_prompt().await.1, "second, reworded");
}

#[tokio::test]
async fn a_queued_message_saved_after_the_turn_ended_is_sent_straight_away() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;

    prompt(&server, id, "second").await;
    let second = queue(&server, id).await[0]["id"].as_str().unwrap().to_string();
    let url = format!("/api/v1/conversations/{id}/queue/{second}");
    server.user.json(server.user.patch(&url).json(&json!({"editing": true}))).await;

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "end_turn".into(), usage: None }).await;
    assert_eq!(queue(&server, id).await.len(), 1);

    server.user.json(server.user.patch(&url).json(&json!({"editing": false}))).await;

    assert_eq!(link.expect_prompt().await.1, "second");
}

#[tokio::test]
async fn a_queued_message_moves_to_the_place_it_is_dropped() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;

    prompt(&server, id, "second").await;
    prompt(&server, id, "third").await;
    prompt(&server, id, "fourth").await;
    let third = queue(&server, id).await[1]["id"].as_str().unwrap().to_string();

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/queue/{third}/move")).json(&json!({"index": 0}))).await;

    assert_eq!(status, 204);
    assert_eq!(queue(&server, id).await.iter().map(|item| item["text"].as_str().unwrap().to_string()).collect::<Vec<_>>(), vec!["third", "second", "fourth"]);
}

#[tokio::test]
async fn send_now_cancels_the_running_turn_then_sends_that_message_first() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    link.expect_prompt().await;

    prompt(&server, id, "later").await;
    prompt(&server, id, "urgent").await;
    let urgent = queue(&server, id).await[1]["id"].as_str().unwrap().to_string();

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/queue/{urgent}/send-now"))).await;
    assert_eq!(status, 204);

    assert_eq!(link.next().await, ControlToNode::Cancel { conversation_id: id });

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "cancelled".into(), usage: None }).await;
    assert_eq!(link.expect_prompt().await.1, "urgent");

    let remaining = queue(&server, id).await;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0]["text"], "later");
}

#[tokio::test]
async fn a_send_now_whose_node_never_ends_the_turn_still_ends_it_and_sends_that_message() {
    let server = Server::start_with(|config| config.stop_deadline = std::time::Duration::from_millis(200)).await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    link.expect_prompt().await;

    prompt(&server, id, "urgent").await;
    let urgent = queue(&server, id).await[0]["id"].as_str().unwrap().to_string();
    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/queue/{urgent}/send-now"))).await;
    assert_eq!(status, 204);
    assert_eq!(link.next().await, ControlToNode::Cancel { conversation_id: id });

    assert_eq!(link.expect_prompt().await.1, "urgent");
    assert!(server.events(id).await.iter().any(|event| event["kind"] == "turn_end" && event["payload"]["stop_reason"] == "cancelled"));
}

#[tokio::test]
async fn a_stop_the_node_never_answers_ends_the_turn_so_the_conversation_stops_working() {
    let server = Server::start_with(|config| config.stop_deadline = std::time::Duration::from_millis(200)).await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    link.expect_prompt().await;

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/cancel"))).await;
    assert_eq!(status, 204);
    assert_eq!(link.next().await, ControlToNode::Cancel { conversation_id: id });

    common::eventually("the stopped turn to end", || async {
        (server.conversation(id).await["status"] == "review").then_some(())
    })
    .await;
}

#[tokio::test]
async fn queued_messages_arrive_as_one_prompt_when_the_turn_ends() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    link.expect_prompt().await;

    prompt(&server, id, "first").await;
    prompt(&server, id, "second").await;

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "end_turn".into(), usage: None }).await;

    assert_eq!(link.expect_prompt().await.1, "first\n\nsecond");
    assert!(queue(&server, id).await.is_empty());
}

#[tokio::test]
async fn send_all_now_cancels_the_running_turn_then_sends_the_combined_prompt() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    link.expect_prompt().await;

    prompt(&server, id, "first").await;
    prompt(&server, id, "second").await;

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/queue/send-all-now"))).await;
    assert_eq!(status, 204);

    assert_eq!(link.next().await, ControlToNode::Cancel { conversation_id: id });

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "cancelled".into(), usage: None }).await;
    assert_eq!(link.expect_prompt().await.1, "first\n\nsecond");
    assert!(queue(&server, id).await.is_empty());
}

const STEERING_NODE: &str = "0.10.1";

async fn next_but_git(link: &mut NodeLink) -> ControlToNode {
    loop {
        let message = link.next().await;

        if !matches!(message, ControlToNode::Git { .. }) {
            return message;
        }
    }
}

async fn answer_steer(link: &mut NodeLink, outcome: &str) -> String {
    let ControlToNode::Steer { request_id, text, .. } = next_but_git(link).await else {
        panic!("expected a steer");
    };
    link.send(NodeToControl::Steered { request_id, outcome: outcome.into(), error: None }).await;

    text
}

async fn user_message_texts(server: &Server, id: Uuid) -> Vec<String> {
    server.events(id).await.iter().filter(|event| event["kind"] == "user_message").map(|event| event["payload"]["text"].as_str().unwrap().to_string()).collect()
}

async fn first_notice_after_a_matching_failure(server: &Server, link: &mut NodeLink, id: Uuid, seq: i64) -> String {
    sqlx::query("insert into memories (text, scopes, created_by, owner) values ('op cannot reach the desktop app; prefix PATH=/run/wrappers/bin', '{global}', 'someone', (select id from users limit 1))").execute(&server.pool).await.unwrap();
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call", "toolCallId": "control", "kind": "execute", "rawInput": {"command": "op read op://infra/key"}}}) }).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: seq + 1, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call_update", "toolCallId": "control", "status": "failed", "rawOutput": {"stderr": "[ERROR] connecting to the desktop app: connection refused"}}}) }).await;
    let text = answer_steer(link, "injected").await;
    assert!(text.contains("prefix PATH=/run/wrappers/bin"), "{text}");

    text
}

async fn assert_turn_not_cancelled(server: &Server, link: &mut NodeLink, id: Uuid) {
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/cancel"))).await;

    assert_eq!(next_but_git(link).await, ControlToNode::Cancel { conversation_id: id });
}

#[tokio::test]
async fn a_failed_command_shows_the_running_turn_the_memories_about_its_error_once() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("read the kubeconfig")).await;
    next_but_git(&mut link).await;
    sqlx::query("insert into memories (text, scopes, created_by, owner) values ('op can''t reach the desktop app; prefix PATH=/run/wrappers/bin', '{global}', 'someone', (select id from users limit 1))").execute(&server.pool).await.unwrap();
    let fail = |seq: i64, call: &str| NodeToControl::AcpUpdate { conversation_id: id, seq, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "failed", "rawOutput": {"stderr": "[ERROR] connecting to the desktop app: connection refused"}}}) };

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 3, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "execute", "rawInput": {"command": "KUBECONFIG=/tmp/k op read op://infra/kube/config > /tmp/k"}}}) }).await;
    link.send(fail(4, "t1")).await;
    let text = answer_steer(&mut link, "injected").await;

    assert!(text.contains("`op`") && text.contains("prefix PATH=/run/wrappers/bin"), "{text}");
    common::eventually("the memories to be recorded in the conversation", || async {
        let events = server.events(id).await;

        events.iter().any(|event| event["kind"] == "user_message" && event["payload"]["origin"] == "memory").then_some(())
    }).await;

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 5, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call", "toolCallId": "t2", "kind": "execute", "rawInput": {"command": "op whoami"}}}) }).await;
    link.send(fail(6, "t2")).await;
    assert_turn_not_cancelled(&server, &mut link, id).await;
}

#[tokio::test]
async fn a_failed_command_shows_only_the_memories_that_share_its_error() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("check the box")).await;
    next_but_git(&mut link).await;
    for text in ["ssh keys are loaded by the agent at login", "ssh to atlas.example.com resets the connection unless it goes through the jump host"] {
        sqlx::query("insert into memories (text, scopes, created_by, owner) values ($1, '{global}', 'someone', (select id from users limit 1))").bind(text).execute(&server.pool).await.unwrap();
    }

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 3, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "execute", "rawInput": {"command": "ssh atlas.example.com uptime"}}}) }).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 4, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed", "content": [{"type": "content", "content": {"type": "text", "text": "Connection reset by peer"}}]}}) }).await;
    let text = answer_steer(&mut link, "injected").await;

    assert!(text.contains("jump host") && !text.contains("loaded by the agent"), "{text}");
}

#[tokio::test]
async fn a_failed_command_whose_error_no_memory_is_about_adds_no_notice() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("check the versions")).await;
    next_but_git(&mut link).await;
    for text in [
        "Identity terms to keep out of repositories: Sam, sam@example.com, atlas",
        "mycelium-node v0.3.11 fixed sign-in after curl showed the control plane answering 401",
        "mycelium builds fill the disk on orion; clear the build cache first",
    ] {
        sqlx::query("insert into memories (text, scopes, created_by, owner) values ($1, '{global}', 'someone', (select id from users limit 1))").bind(text).execute(&server.pool).await.unwrap();
    }

    let command = "curl -s https://example.com/latest; ls /tmp/mycelium-node; mycelium --version";
    let error = "error: unexpected argument '--version' found\n\nUsage: mycelium <COMMAND>\n\nFor more information, try '--help'.";
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 3, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "execute", "rawInput": {"command": command}}}) }).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 4, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed", "rawOutput": {"output": "", "stderr": error}}}) }).await;
    let text = first_notice_after_a_matching_failure(&server, &mut link, id, 5).await;

    assert!(!text.contains("Identity terms") && !text.contains("fixed sign-in") && !text.contains("build cache"), "{text}");
}

#[tokio::test]
async fn an_expected_outcome_such_as_nothing_to_resolve_adds_no_notice() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("tidy up")).await;
    next_but_git(&mut link).await;
    sqlx::query("insert into memories (text, scopes, created_by, owner) values ('The working draft of the release notes is open in Outline, and this conversation keeps it up to date', '{global}', 'someone', (select id from users limit 1))").execute(&server.pool).await.unwrap();

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 3, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "other", "title": "mcp__mycelium__resolve_action_item", "rawInput": {"id": "a1"}}}) }).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 4, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed", "content": [{"type": "content", "content": {"type": "text", "text": "Nothing was resolved. This conversation has no open action item with that id."}}]}}) }).await;
    let text = first_notice_after_a_matching_failure(&server, &mut link, id, 5).await;

    assert!(!text.contains("release notes"), "{text}");
}

#[tokio::test]
async fn words_most_memories_share_do_not_count_towards_a_match() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("ship it")).await;
    next_but_git(&mut link).await;
    for text in [
        "the deploy server needs the agent forwarded",
        "a deploy key without write access answers permission denied for the key",
        "deploy to the staging server first",
        "the deploy server keeps two releases",
        "every deploy server runs the same image",
        "restart the server after a deploy",
    ] {
        sqlx::query("insert into memories (text, scopes, created_by, owner) values ($1, '{global}', 'someone', (select id from users limit 1))").bind(text).execute(&server.pool).await.unwrap();
    }

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 3, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "execute", "rawInput": {"command": "git push origin main"}}}) }).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 4, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed", "rawOutput": {"stderr": "deploy to server rejected: permission denied for this key"}}}) }).await;
    let text = answer_steer(&mut link, "injected").await;

    assert!(text.contains("without write access"), "{text}");
    assert!(!text.contains("agent forwarded") && !text.contains("staging server") && !text.contains("same image"), "{text}");
}

#[tokio::test]
async fn a_memory_about_the_persons_identity_is_never_added_to_a_failure_notice() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("commit it")).await;
    next_but_git(&mut link).await;
    sqlx::query("insert into memories (text, scopes, created_by, owner) values ('Identity: commits are authored as Sam <sam@example.com>, and the author identity is unknown until git config sets it', '{global}', 'someone', (select id from users limit 1))").execute(&server.pool).await.unwrap();

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 3, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "execute", "rawInput": {"command": "git commit -m wip"}}}) }).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 4, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed", "rawOutput": {"stderr": "Author identity unknown. Please tell me who you are: git config user.email"}}}) }).await;
    let text = first_notice_after_a_matching_failure(&server, &mut link, id, 5).await;

    assert!(!text.contains("commits are authored"), "{text}");
}

#[tokio::test]
async fn a_failed_tool_call_shows_the_memories_about_its_error() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("deploy the app")).await;
    next_but_git(&mut link).await;
    sqlx::query("insert into memories (text, scopes, created_by, owner) values ('coolify rejects a domain without the apps suffix with a bare Validation failed', '{global}', 'someone', (select id from users limit 1))").execute(&server.pool).await.unwrap();

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 3, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "other", "title": "mcp__mycelium__coolify__create_app", "rawInput": {"name": "garden"}}}) }).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 4, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed", "content": [{"type": "content", "content": {"type": "text", "text": "Validation failed"}}]}}) }).await;
    let text = answer_steer(&mut link, "injected").await;

    assert!(text.contains("apps suffix"), "{text}");
}

#[tokio::test]
async fn a_failed_command_with_no_memories_about_it_leaves_the_turn_alone() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("build it")).await;
    next_but_git(&mut link).await;

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 3, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "execute", "rawInput": {"command": "cargo build"}}}) }).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 4, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed"}}) }).await;
    assert_turn_not_cancelled(&server, &mut link, id).await;
}

#[tokio::test]
async fn a_failed_file_edit_or_everyday_command_is_not_searched_by_its_title() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("edit it")).await;
    next_but_git(&mut link).await;
    sqlx::query("insert into memories (text, scopes, created_by, owner) values ('Write to tmp with sleep and tail on the garden kotlin tests', '{global}', 'someone', (select id from users limit 1))").execute(&server.pool).await.unwrap();

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 3, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "edit", "title": "Write /tmp/garden/src/test/kotlin/GardenTest.kt"}}) }).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 4, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed"}}) }).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 5, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call", "toolCallId": "t2", "kind": "execute", "title": "sleep 60; tail -5 /tmp/garden.log"}}) }).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 6, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "tool_call_update", "toolCallId": "t2", "status": "failed"}}) }).await;
    let text = first_notice_after_a_matching_failure(&server, &mut link, id, 7).await;

    assert!(!text.contains("garden kotlin"), "{text}");
}

#[tokio::test]
async fn send_now_on_a_steering_node_injects_into_the_running_turn_instead_of_stopping_it() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    next_but_git(&mut link).await;

    prompt(&server, id, "later").await;
    prompt(&server, id, "urgent").await;
    let urgent = queue(&server, id).await[1]["id"].as_str().unwrap().to_string();

    let url = format!("/api/v1/conversations/{id}/queue/{urgent}/send-now");
    let ((status, _), text) = tokio::join!(server.user.json(server.user.post(&url)), answer_steer(&mut link, "injected"));

    assert_eq!((status, text.as_str()), (204, "urgent"));
    assert_eq!(user_message_texts(&server, id).await, vec!["long task", "urgent"]);
    let remaining = queue(&server, id).await;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0]["text"], "later");
    assert_eq!(status_of(&server, id).await, "working");
    assert_turn_not_cancelled(&server, &mut link, id).await;
}

#[tokio::test]
async fn send_now_pressed_repeatedly_steers_the_message_into_the_turn_once() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    next_but_git(&mut link).await;

    prompt(&server, id, "give me a command I can rerun").await;
    let queued = queue(&server, id).await[0]["id"].as_str().unwrap().to_string();

    let url = format!("/api/v1/conversations/{id}/queue/{queued}/send-now");
    let presses = async { tokio::join!(server.user.json(server.user.post(&url)), server.user.json(server.user.post(&url)), server.user.json(server.user.post(&url))) };
    let (_, text) = tokio::join!(presses, answer_steer(&mut link, "injected"));

    assert_eq!(text, "give me a command I can rerun");
    let recorded = common::eventually("the injected message to be recorded", || async {
        let texts = user_message_texts(&server, id).await;

        (texts.len() > 1).then_some(texts)
    })
    .await;
    assert_eq!(recorded, vec!["long task", "give me a command I can rerun"]);
    assert_turn_not_cancelled(&server, &mut link, id).await;
    assert_eq!(user_message_texts(&server, id).await, vec!["long task", "give me a command I can rerun"]);
}

#[tokio::test]
async fn pressing_send_now_again_while_the_steered_message_is_recorded_does_not_lose_the_record() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    next_but_git(&mut link).await;
    prompt(&server, id, "add a test").await;
    let queued = queue(&server, id).await[0]["id"].as_str().unwrap().to_string();
    let url = format!("/api/v1/conversations/{id}/queue/{queued}/send-now");
    let mut pressed_again = server.pool.begin().await.unwrap();

    let press = async { server.user.json(server.user.post(&url)).await.0 };
    let meanwhile = async {
        let ControlToNode::Steer { request_id, .. } = next_but_git(&mut link).await else { panic!("expected a steer") };
        sqlx::query("select 1 from conversations where id = $1 for update").bind(id).execute(&mut *pressed_again).await.unwrap();
        link.send(NodeToControl::Steered { request_id, outcome: "injected".into(), error: None }).await;
        common::eventually("the record to wait for the conversation", || async { sqlx::query_scalar::<_, bool>("select exists (select 1 from pg_stat_activity where datname = current_database() and wait_event_type = 'Lock')").fetch_one(&server.pool).await.unwrap().then_some(()) }).await;
        let moved = sqlx::query("update queued_prompts set position = position - 1 where conversation_id = $1").bind(id).execute(&mut *pressed_again).await;
        let released = pressed_again.commit().await;

        moved.is_ok() && released.is_ok()
    };
    let (status, kept) = tokio::join!(press, meanwhile);

    assert_eq!((status, kept), (204, true));
    assert_eq!(user_message_texts(&server, id).await, vec!["long task", "add a test"]);
    assert!(queue(&server, id).await.is_empty());
}

#[tokio::test]
async fn send_all_now_on_a_steering_node_injects_the_combined_message() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    next_but_git(&mut link).await;

    prompt(&server, id, "first").await;
    prompt(&server, id, "second").await;

    let url = format!("/api/v1/conversations/{id}/queue/send-all-now");
    let ((status, _), text) = tokio::join!(server.user.json(server.user.post(&url)), answer_steer(&mut link, "injected"));

    assert_eq!((status, text.as_str()), (204, "first\n\nsecond"));
    assert_eq!(user_message_texts(&server, id).await, vec!["long task", "first\n\nsecond"]);
    assert!(queue(&server, id).await.is_empty());
    assert_turn_not_cancelled(&server, &mut link, id).await;
}

#[tokio::test]
async fn send_now_whose_turn_had_just_ended_is_sent_as_a_normal_prompt() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    next_but_git(&mut link).await;

    prompt(&server, id, "urgent").await;
    let urgent = queue(&server, id).await[0]["id"].as_str().unwrap().to_string();

    let url = format!("/api/v1/conversations/{id}/queue/{urgent}/send-now");
    let answering = async {
        let ControlToNode::Steer { request_id, .. } = next_but_git(&mut link).await else {
            panic!("expected a steer");
        };
        link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "end_turn".into(), usage: None }).await;
        link.send(NodeToControl::Steered { request_id, outcome: "prompt_required".into(), error: None }).await;
    };
    let ((status, _), ()) = tokio::join!(server.user.json(server.user.post(&url)), answering);

    assert_eq!(status, 204);
    assert!(matches!(next_but_git(&mut link).await, ControlToNode::Prompt { text, .. } if text == "urgent"));
    assert_turn_not_cancelled(&server, &mut link, id).await;
}

#[tokio::test]
async fn send_now_falls_back_to_stopping_the_turn_when_the_agent_cannot_be_steered() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    next_but_git(&mut link).await;

    prompt(&server, id, "urgent").await;
    let urgent = queue(&server, id).await[0]["id"].as_str().unwrap().to_string();

    let url = format!("/api/v1/conversations/{id}/queue/{urgent}/send-now");
    let ((status, _), _) = tokio::join!(server.user.json(server.user.post(&url)), answer_steer(&mut link, "unsupported"));

    assert_eq!(status, 204);
    assert_eq!(queue(&server, id).await.len(), 1);
    assert_eq!(next_but_git(&mut link).await, ControlToNode::Cancel { conversation_id: id });

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "cancelled".into(), usage: None }).await;
    assert!(matches!(next_but_git(&mut link).await, ControlToNode::Prompt { text, .. } if text == "urgent"));
}

#[tokio::test]
async fn send_now_whose_steer_goes_unanswered_leaves_the_message_queued_without_stopping_the_turn() {
    let server = Server::start_with(|config| config.steer_timeout = std::time::Duration::from_millis(200)).await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    next_but_git(&mut link).await;

    prompt(&server, id, "urgent").await;
    let urgent = queue(&server, id).await[0]["id"].as_str().unwrap().to_string();

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/queue/{urgent}/send-now"))).await;
    let ControlToNode::Steer { request_id, .. } = next_but_git(&mut link).await else {
        panic!("expected a steer");
    };

    assert_eq!(status, 204);
    assert_eq!(queue(&server, id).await.len(), 1);

    link.send(NodeToControl::Steered { request_id, outcome: "injected".into(), error: None }).await;

    for _ in 0..100 {
        if queue(&server, id).await.is_empty() {
            break;
        }

        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    assert!(queue(&server, id).await.is_empty());
    assert_eq!(user_message_texts(&server, id).await, vec!["long task", "urgent"]);
    assert_turn_not_cancelled(&server, &mut link, id).await;
}

#[tokio::test]
async fn send_now_injected_after_the_queue_row_was_already_sent_still_records_the_injection() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", STEERING_NODE).await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    next_but_git(&mut link).await;

    prompt(&server, id, "urgent").await;
    let urgent = queue(&server, id).await[0]["id"].as_str().unwrap().to_string();

    let url = format!("/api/v1/conversations/{id}/queue/{urgent}/send-now");
    let answering = async {
        let ControlToNode::Steer { request_id, .. } = next_but_git(&mut link).await else {
            panic!("expected a steer");
        };
        link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "end_turn".into(), usage: None }).await;
        assert!(matches!(next_but_git(&mut link).await, ControlToNode::Prompt { text, .. } if text == "urgent"));
        link.send(NodeToControl::Steered { request_id, outcome: "injected".into(), error: None }).await;
    };
    let ((status, _), ()) = tokio::join!(server.user.json(server.user.post(&url)), answering);

    assert_eq!(status, 204);
    assert_eq!(user_message_texts(&server, id).await, vec!["long task", "urgent", "urgent"]);
}

#[tokio::test]
async fn send_now_on_a_node_older_than_steering_stops_the_turn_without_asking() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", "0.9.0").await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    next_but_git(&mut link).await;

    prompt(&server, id, "urgent").await;
    let urgent = queue(&server, id).await[0]["id"].as_str().unwrap().to_string();

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/queue/{urgent}/send-now"))).await;

    assert_eq!(status, 204);
    assert_eq!(next_but_git(&mut link).await, ControlToNode::Cancel { conversation_id: id });
}

#[tokio::test]
async fn send_all_now_on_an_empty_queue_is_not_found() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    link.expect_prompt().await;

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/queue/send-all-now"))).await;

    assert_eq!(status, 404);
}

#[tokio::test]
async fn send_now_on_an_idle_conversation_just_sends_it() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;

    prompt(&server, id, "queued").await;
    let queued = queue(&server, id).await[0]["id"].as_str().unwrap().to_string();

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "cancelled".into(), usage: None }).await;
    link.barrier(id, 4).await;
    assert_eq!(queue(&server, id).await.len(), 1);

    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/queue/{queued}/send-now"))).await;

    assert_eq!(link.expect_prompt().await.1, "queued");
}

#[tokio::test]
async fn stopping_a_turn_holds_the_queue_until_the_person_decides() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;
    prompt(&server, id, "held").await;

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/cancel"))).await;
    assert_eq!(status, 204);
    assert_eq!(link.next().await, ControlToNode::Cancel { conversation_id: id });

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "cancelled".into(), usage: None }).await;
    link.barrier(id, 4).await;

    assert_eq!(status_of(&server, id).await, "review");
    assert_eq!(queue(&server, id).await.len(), 1);
}

#[tokio::test]
async fn a_failed_session_marks_the_conversation_failed_and_a_message_to_it_retries_the_session_first() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let mut stream = server.user.stream().await;
    let id = started_conversation(&server, &mut link, Some("go")).await;
    link.expect_prompt().await;

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: "agent exited with code 1".into() }).await;
    stream.conversation_with_status("failed").await;

    let events = server.events(id).await;
    let error = events.last().unwrap();
    assert_eq!(error["kind"], "error");
    assert_eq!(error["payload"]["message"], "agent exited with code 1");

    assert_eq!(prompt(&server, id, "again").await, 204);

    match link.next().await {
        ControlToNode::StartSession { conversation_id, resume, .. } => assert_eq!((conversation_id, resume.as_deref()), (id, Some("acp-1"))),
        other => panic!("expected start_session, got {other:?}"),
    }
    assert_eq!(link.expect_prompt().await.1, "go");
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 4, stop_reason: "end_turn".into(), usage: None }).await;
    assert_eq!(link.expect_prompt().await.1, "again");
    assert_eq!(status_of(&server, id).await, "working");
}

async fn failed_conversation(server: &Server, link: &mut NodeLink) -> Uuid {
    let id = started_conversation(server, link, None).await;
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: "This node already runs 4 conversations, its limit.".into() }).await;
    common::eventually("the conversation to fail", || async { (status_of(server, id).await == "failed").then_some(()) }).await;

    id
}

#[tokio::test]
async fn retrying_a_failed_conversation_starts_its_session_again_and_delivers_what_was_queued() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = failed_conversation(&server, &mut link).await;
    sqlx::query("insert into queued_prompts (conversation_id, position, text) values ($1, 1, 'waiting')").bind(id).execute(&server.pool).await.unwrap();

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/retry"))).await;

    assert_eq!(status, 204);
    match link.next().await {
        ControlToNode::StartSession { conversation_id, resume, .. } => assert_eq!((conversation_id, resume.as_deref()), (id, Some("acp-1"))),
        other => panic!("expected start_session, got {other:?}"),
    }
    assert_eq!(link.expect_prompt().await.1, "waiting");
}

#[tokio::test]
async fn retrying_a_failed_conversation_with_nothing_queued_tells_the_agent_to_continue() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = failed_conversation(&server, &mut link).await;

    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/retry"))).await;

    link.expect_start_session().await;
    assert_eq!(link.expect_prompt().await.1, "Continue from where you stopped.");
}

#[tokio::test]
async fn retrying_a_failed_conversation_that_never_started_asks_for_a_new_session_in_the_same_folder() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    link.expect_start_session().await;
    link.send(NodeToControl::SessionFailed { conversation_id: conversation.id, seq: 1, message: "limit".into() }).await;
    common::eventually("the conversation to fail", || async { (status_of(&server, conversation.id).await == "failed").then_some(()) }).await;

    server.user.json(server.user.post(&format!("/api/v1/conversations/{}/retry", conversation.id))).await;

    match link.next().await {
        ControlToNode::StartSession { conversation_id, resume, cwd, .. } => assert_eq!((conversation_id, resume, cwd.as_str()), (conversation.id, None, "/work/app")),
        other => panic!("expected start_session, got {other:?}"),
    }
    assert_eq!(status_of(&server, conversation.id).await, "done");
}

#[tokio::test]
async fn retrying_while_the_node_is_offline_says_to_start_it() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = failed_conversation(&server, &mut link).await;
    let node = link.id;
    drop(link);
    common::eventually("the node to go offline", || async {
        let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;

        nodes.as_array().unwrap().iter().any(|candidate| candidate["id"] == json!(node) && candidate["online"] == false).then_some(())
    })
    .await;

    let (status, body) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/retry"))).await;

    assert_eq!((status, body["error"].as_str(), body["message"].as_str()), (409, Some("node_offline"), Some("This node is offline. Start it, then try again.")));
    assert_eq!(status_of(&server, id).await, "failed");
}

async fn failed_conversation_on_an_offline_node(server: &Server) -> (Uuid, Uuid, String) {
    let mut link = server.online_node("laptop").await;
    let id = failed_conversation(server, &mut link).await;
    let (node, token) = (link.id, link.token.clone());
    drop(link);
    common::eventually("the node to go offline", || async {
        let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;

        (nodes[0]["online"] == false).then_some(())
    })
    .await;

    (id, node, token)
}

#[tokio::test]
async fn a_message_to_a_failed_conversation_waits_for_its_offline_node_and_goes_when_it_returns() {
    let server = Server::start().await;
    let (id, node, token) = failed_conversation_on_an_offline_node(&server).await;

    let (status, answer) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "water the beans"}))).await;

    assert_eq!((status, answer["queued"].as_bool()), (202, Some(true)), "{answer}");
    let mut returned = server.connect_node(node, &token).await;
    returned.hello(vec![(id, 3)]).await;
    match returned.next().await {
        ControlToNode::StartSession { conversation_id, resume, .. } => assert_eq!((conversation_id, resume.as_deref()), (id, Some("acp-1"))),
        other => panic!("expected start_session, got {other:?}"),
    }
    assert_eq!(returned.expect_prompt().await.1, "water the beans");
}

#[tokio::test]
async fn a_message_queued_before_its_conversation_failed_does_not_start_it_again_when_the_node_returns() {
    let server = Server::start().await;
    let (id, node, token) = failed_conversation_on_an_offline_node(&server).await;
    sqlx::query("insert into queued_prompts (conversation_id, position, text, created_at) values ($1, 1, 'waiting', now() - interval '1 hour')").bind(id).execute(&server.pool).await.unwrap();

    let mut returned = server.connect_node(node, &token).await;
    returned.hello(vec![(id, 3)]).await;
    returned.barrier(id, 4).await;

    assert_eq!(status_of(&server, id).await, "failed");
    assert_eq!(queue(&server, id).await.len(), 1);
}

#[tokio::test]
async fn a_message_to_a_failed_conversation_whose_node_was_removed_is_refused() {
    let server = Server::start().await;
    let (id, node, _) = failed_conversation_on_an_offline_node(&server).await;
    sqlx::query("update nodes set revoked_at = now() where id = $1").bind(node).execute(&server.pool).await.unwrap();

    let (status, body) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "water the beans"}))).await;

    assert_eq!((status, body["error"].as_str()), (409, Some("node_removed")));
    assert_eq!(queue(&server, id).await.len(), 0);
}

#[tokio::test]
async fn retrying_a_conversation_whose_node_was_removed_says_to_start_a_new_one() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = failed_conversation(&server, &mut link).await;
    sqlx::query("update nodes set revoked_at = now() where id = $1").bind(link.id).execute(&server.pool).await.unwrap();

    let (status, body) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/retry"))).await;

    assert_eq!((status, body["error"].as_str()), (409, Some("node_removed")));
}

#[tokio::test]
async fn another_person_cannot_retry_a_conversation() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = failed_conversation(&server, &mut link).await;
    let other = server.second_user("other@example.com").await;

    let (status, _) = other.json(other.post(&format!("/api/v1/conversations/{id}/retry"))).await;

    assert_eq!((status, status_of(&server, id).await.as_str()), (404, "failed"));
}

#[tokio::test]
async fn mode_and_model_changes_reach_the_node_and_the_conversation() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    link.barrier(id, 1).await;

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/config")).json(&json!({"mode": "acceptEdits", "model": "sonnet"}))).await;
    assert_eq!(status, 204);

    match link.next().await {
        ControlToNode::SetConfig { conversation_id, mode, model, config } => {
            assert_eq!((conversation_id, mode.as_deref(), model.as_deref(), config), (id, Some("acceptEdits"), Some("sonnet"), None));
        }
        other => panic!("expected set_config, got {other:?}"),
    }

    let conversation = server.conversation(id).await;
    assert_eq!(conversation["mode"], "acceptEdits");
    assert_eq!(conversation["model"], "sonnet");
}

#[tokio::test]
async fn renaming_and_archiving_move_a_conversation_between_the_lists_and_close_its_session() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    link.barrier(id, 1).await;
    let url = format!("/api/v1/conversations/{id}");

    let (status, renamed) = server.user.json(server.user.patch(&url).json(&json!({"title": "  Tidy the build  "}))).await;
    assert_eq!((status, renamed["title"].as_str()), (200, Some("Tidy the build")));

    let (status, body) = server.user.json(server.user.patch(&url).json(&json!({"title": " "}))).await;
    assert_eq!((status, body["error"].as_str()), (400, Some("title_required")));

    let (_, archived) = server.user.json(server.user.patch(&url).json(&json!({"archived": true}))).await;
    assert!(archived["archived_at"].is_string());
    assert_eq!(link.next().await, ControlToNode::CloseSession { conversation_id: id });

    let (_, active) = server.user.json(server.user.get("/api/v1/conversations?archived=false")).await;
    let (_, past) = server.user.json(server.user.get("/api/v1/conversations?archived=true")).await;
    assert!(active.as_array().unwrap().is_empty());
    assert_eq!(past[0]["id"], json!(id));

    let (_, restored) = server.user.json(server.user.patch(&url).json(&json!({"archived": false}))).await;
    assert_eq!(restored["archived_at"], json!(null));
}

#[tokio::test]
async fn pinning_a_conversation_keeps_pin_order_and_unpinning_clears_it() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let first = started_conversation(&server, &mut link, None).await;
    link.barrier(first, 1).await;
    let second = started_conversation(&server, &mut link, None).await;
    link.barrier(second, 1).await;
    sqlx::query("update conversations set updated_at = '2026-09-01T00:00:00Z'").execute(&server.pool).await.unwrap();

    let (_, pinned) = server.user.json(server.user.patch(&format!("/api/v1/conversations/{second}")).json(&json!({"pinned": true}))).await;
    let (_, repinned) = server.user.json(server.user.patch(&format!("/api/v1/conversations/{second}")).json(&json!({"pinned": true}))).await;
    server.user.json(server.user.patch(&format!("/api/v1/conversations/{first}")).json(&json!({"pinned": true}))).await;

    assert!(pinned["pinned_at"].is_string());
    assert_eq!(repinned["pinned_at"], pinned["pinned_at"]);
    assert_eq!(pinned["updated_at"], json!("2026-09-01T00:00:00Z"));
    let (_, listed) = server.user.json(server.user.get("/api/v1/conversations?archived=false")).await;
    let mut order: Vec<(String, String)> = listed.as_array().unwrap().iter().map(|row| (row["pinned_at"].as_str().unwrap().to_string(), row["id"].as_str().unwrap().to_string())).collect();
    order.sort();
    assert_eq!(order.iter().map(|(_, id)| id.clone()).collect::<Vec<_>>(), vec![second.to_string(), first.to_string()]);

    let (_, unpinned) = server.user.json(server.user.patch(&format!("/api/v1/conversations/{second}")).json(&json!({"pinned": false}))).await;
    assert_eq!(unpinned["pinned_at"], json!(null));
}

#[tokio::test]
async fn a_snoozed_conversation_wakes_by_itself_when_its_time_comes() {
    let server = Server::start_with(|config| config.scheduler_tick = std::time::Duration::from_millis(50)).await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    let url = format!("/api/v1/conversations/{id}");
    let until = chrono::Utc::now() + chrono::Duration::seconds(1);

    let (_, snoozed) = server.user.json(server.user.patch(&url).json(&json!({"snoozed_until": until}))).await;
    assert!(snoozed["snoozed_until"].is_string());

    common::eventually("the snooze to end", || async {
        let (_, woken) = server.user.json(server.user.get(&url)).await;
        woken["snoozed_until"].is_null().then_some(())
    })
    .await;
}

#[tokio::test]
async fn a_snooze_can_be_ended_early_and_cannot_be_set_in_the_past() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    let url = format!("/api/v1/conversations/{id}");
    let past = chrono::Utc::now() - chrono::Duration::minutes(1);
    let later = chrono::Utc::now() + chrono::Duration::hours(3);

    let rejected = server.user.patch(&url).json(&json!({"snoozed_until": past})).send().await.unwrap();
    assert_eq!(rejected.status(), 400);

    server.user.json(server.user.patch(&url).json(&json!({"snoozed_until": later}))).await;
    let (_, woken) = server.user.json(server.user.patch(&url).json(&json!({"clear_snooze": true}))).await;
    assert!(woken["snoozed_until"].is_null());
}

#[tokio::test]
async fn renaming_or_archiving_a_conversation_leaves_its_last_activity_alone() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    link.barrier(id, 1).await;
    let url = format!("/api/v1/conversations/{id}");
    sqlx::query("update conversations set updated_at = '2026-09-01T00:00:00Z'").execute(&server.pool).await.unwrap();

    server.user.json(server.user.patch(&url).json(&json!({"title": "Renamed"}))).await;
    let (_, archived) = server.user.json(server.user.patch(&url).json(&json!({"archived": true}))).await;

    assert_eq!(archived["updated_at"], json!("2026-09-01T00:00:00Z"));
}

#[tokio::test]
async fn sending_a_message_to_an_archived_conversation_unarchives_it() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    link.barrier(id, 1).await;
    let url = format!("/api/v1/conversations/{id}");
    server.user.json(server.user.patch(&url).json(&json!({"archived": true}))).await;

    let (status, _) = server.user.json(server.user.post(&format!("{url}/prompt")).json(&json!({"text": "hello again"}))).await;
    assert_eq!(status, 204);

    let (_, active) = server.user.json(server.user.get("/api/v1/conversations?archived=false")).await;
    assert_eq!(active[0]["id"], json!(id));
    assert_eq!(active[0]["archived_at"], json!(null));
}

async fn close(server: &Server, id: Uuid) -> u16 {
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/close"))).await.0
}

#[tokio::test]
async fn closing_a_working_conversation_ends_its_turn_once_the_node_confirms_the_agent_exited() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    link.expect_prompt().await;
    assert_eq!(status_of(&server, id).await, "working");

    assert_eq!(close(&server, id).await, 204);

    assert_eq!(link.next().await, ControlToNode::CloseSession { conversation_id: id });
    assert_ne!(server.events(id).await.last().unwrap()["kind"], "turn_end");

    link.send(NodeToControl::SessionClosed { conversation_id: id }).await;

    let events = common::eventually("the close to be confirmed", || async { let events = server.events(id).await; (events.last().unwrap()["kind"] == "turn_end").then_some(events) }).await;
    let last = events.last().unwrap();
    assert_eq!((last["kind"].as_str(), last["payload"]["stop_reason"].as_str()), (Some("turn_end"), Some("cancelled")));
    assert_eq!(server.conversation(id).await["agent_active"], false);
    let (_, listed) = server.user.json(server.user.get("/api/v1/conversations")).await;
    assert!(listed.as_array().unwrap().iter().any(|conversation| conversation["id"] == id.to_string()));
}

#[tokio::test]
async fn a_message_after_closing_a_working_conversation_resumes_the_session() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    link.expect_prompt().await;
    close(&server, id).await;
    assert_eq!(link.next().await, ControlToNode::CloseSession { conversation_id: id });

    prompt(&server, id, "carry on").await;

    link.expect_start_session().await;
    assert_eq!(link.expect_prompt().await.1, "carry on");
}

#[tokio::test]
async fn closing_an_idle_conversation_ends_its_running_agent_and_keeps_its_status() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    sqlx::query("update conversations set status = 'review' where id = $1").bind(id).execute(&server.pool).await.unwrap();

    assert_eq!(close(&server, id).await, 204);

    assert_eq!(link.next().await, ControlToNode::CloseSession { conversation_id: id });
    assert_eq!(status_of(&server, id).await, "review");
}

#[tokio::test]
async fn closing_again_asks_the_node_again_so_a_leftover_agent_is_ended() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    close(&server, id).await;
    assert_eq!(link.next().await, ControlToNode::CloseSession { conversation_id: id });

    assert_eq!(close(&server, id).await, 204);
    assert_eq!(link.next().await, ControlToNode::CloseSession { conversation_id: id });

    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/cancel"))).await;
    assert_eq!(link.next().await, ControlToNode::Cancel { conversation_id: id });
}

#[tokio::test]
async fn a_failed_turn_has_ended_so_stopping_it_sends_the_node_no_cancel() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    link.expect_prompt().await;
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: "Authentication required".into() }).await;
    common::eventually("the conversation to fail", || async { (status_of(&server, id).await == "failed").then_some(()) }).await;
    assert_eq!(link.next().await, ControlToNode::LoginRejected { agent: mycelium_proto::conversation::AgentId::Claude, account: None });

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/cancel"))).await;
    assert_eq!(status, 204);
    close(&server, id).await;

    assert_eq!(link.next().await, ControlToNode::CloseSession { conversation_id: id });
}

#[tokio::test]
async fn closing_a_failed_conversation_dismisses_it_and_ends_its_agent() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("long task")).await;
    link.expect_prompt().await;
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: "Authentication required".into() }).await;
    common::eventually("the conversation to fail", || async { (status_of(&server, id).await == "failed").then_some(()) }).await;
    assert_eq!(link.next().await, ControlToNode::LoginRejected { agent: mycelium_proto::conversation::AgentId::Claude, account: None });

    assert_eq!(close(&server, id).await, 204);

    assert_eq!(link.next().await, ControlToNode::CloseSession { conversation_id: id });
    assert_eq!(status_of(&server, id).await, "done");
}

#[tokio::test]
async fn a_conversation_belongs_to_its_owner() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("secret plans")).await;
    let other = server.second_user("eve@example.com").await;
    let mut other_stream = other.stream().await;

    for request in [
        other.get(&format!("/api/v1/conversations/{id}")),
        other.get(&format!("/api/v1/conversations/{id}/events")),
        other.post(&format!("/api/v1/conversations/{id}/cancel")),
        other.post(&format!("/api/v1/conversations/{id}/close")),
        other.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "hi"})),
    ] {
        assert_eq!(other.json(request).await.0, 404);
    }

    let (_, listed) = other.json(other.get("/api/v1/conversations")).await;
    assert!(listed.as_array().unwrap().is_empty());

    server.user.json(server.user.post(&format!("/api/v1/nodes/{}/drain", link.id)).json(&json!({"draining": true}))).await;
    let first = other_stream.next().await;
    assert!(matches!(first, StreamMessage::Node(_)), "{first:?}");
}

#[tokio::test]
async fn the_conversation_api_needs_a_signed_in_person() {
    let server = Server::start().await;
    let anonymous = server.anonymous();

    for path in ["/api/v1/conversations", "/api/v1/nodes", "/api/v1/me"] {
        let (status, body) = anonymous.json(anonymous.get(path)).await;

        assert_eq!((status, body["error"].as_str()), (401, Some("unauthorised")), "{path}");
    }
}

#[tokio::test]
async fn a_client_token_can_open_the_stream() {
    let server = Server::start().await;
    let (_, token) = server.join("client", "desktop").await;
    let link = server.online_node("laptop").await;

    let url = format!("ws://127.0.0.1:{}/api/v1/stream", server.address.port());
    let mut request = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(url).unwrap();
    request.headers_mut().insert("authorization", format!("Bearer {token}").parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();

    server.user.json(server.user.post(&format!("/api/v1/nodes/{}/drain", link.id)).json(&json!({"draining": true}))).await;

    use futures_util::StreamExt;

    loop {
        let frame = tokio::time::timeout(common::WAIT, socket.next()).await.unwrap().unwrap().unwrap();
        let message: StreamMessage = serde_json::from_str(frame.to_text().unwrap()).unwrap();

        if matches!(message, StreamMessage::Node(node) if node.draining) {
            return;
        }
    }
}

#[tokio::test]
async fn queued_prompts_wait_for_a_node_that_is_offline_and_go_out_when_it_returns() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    link.barrier(id, 1).await;
    let (node_id, token) = (link.id, link.token.clone());
    drop(link);

    let user = server.user.clone();
    common::eventually("the node to go offline", || async {
        let (_, nodes) = user.json(user.get("/api/v1/nodes")).await;

        (nodes[0]["online"] == false).then_some(())
    })
    .await;

    let (status, answer) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "while you were away"}))).await;
    assert_eq!(status, 202);
    assert_eq!(answer["message"], "The node is not connected. Your message is queued and goes as soon as it reconnects.");
    assert_eq!(queue(&server, id).await.len(), 1);

    let mut returned = server.connect_node(node_id, &token).await;
    returned.hello(vec![(id, 1)]).await;

    assert_eq!(returned.expect_prompt().await.1, "while you were away");
}

#[tokio::test]
async fn the_queue_is_sent_when_a_turn_ends_even_if_recording_the_turn_fails() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;
    sqlx::query("alter table usage_turns rename to usage_turns_gone").execute(&server.pool).await.unwrap();

    assert_eq!(prompt(&server, id, "second").await, 204);
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "end_turn".into(), usage: None }).await;

    assert_eq!(link.expect_prompt().await.1, "second");
    assert!(queue(&server, id).await.is_empty());
}

#[tokio::test]
async fn a_prompt_after_archiving_and_restoring_resumes_the_session_before_sending() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    link.barrier(id, 1).await;
    let url = format!("/api/v1/conversations/{id}");

    server.user.json(server.user.patch(&url).json(&json!({"archived": true}))).await;
    assert_eq!(link.next().await, ControlToNode::CloseSession { conversation_id: id });
    server.user.json(server.user.patch(&url).json(&json!({"archived": false}))).await;

    assert_eq!(prompt(&server, id, "back again").await, 204);

    match link.next().await {
        ControlToNode::StartSession { conversation_id, resume, cwd, .. } => {
            assert_eq!((conversation_id, resume.as_deref(), cwd.as_str()), (id, Some("acp-1"), "/work/app"));
        }
        other => panic!("expected start_session, got {other:?}"),
    }
    assert_eq!(link.expect_prompt().await.1, "back again");
}

#[tokio::test]
async fn a_prompt_to_a_session_the_node_reports_as_ended_resumes_it_first() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    link.barrier(id, 1).await;
    let (node_id, token) = (link.id, link.token.clone());
    drop(link);

    let mut returned = server.connect_node(node_id, &token).await;
    returned
        .send(NodeToControl::Hello {
            version: "0.1.0".into(),
            hostname: "laptop".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            agents: vec![],
            sessions: vec![mycelium_proto::conversation::SessionPosition { conversation_id: id, last_seq: 1, live: false, failure_follows: false }],
            kubernetes: None,
            queues_agent_updates: true,
        })
        .await;
    common::eventually("the node to be back online", || async {
        let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;

        nodes.as_array().unwrap().iter().any(|node| node["id"] == json!(node_id) && node["online"] == true).then_some(())
    })
    .await;

    assert_eq!(prompt(&server, id, "wake up").await, 204);

    assert!(matches!(returned.next().await, ControlToNode::StartSession { resume: Some(_), .. }));
    assert_eq!(returned.expect_prompt().await.1, "wake up");
}

#[tokio::test]
async fn a_running_conversation_the_node_no_longer_holds_is_failed_when_the_node_reconnects() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("go")).await;
    link.expect_prompt().await;
    assert_eq!(status_of(&server, id).await, "working");
    let (node_id, token) = (link.id, link.token.clone());
    drop(link);

    let mut returned = server.connect_node(node_id, &token).await;
    returned.hello(vec![]).await;

    common::eventually("the conversation to fail", || async { (status_of(&server, id).await == "failed").then_some(()) }).await;
    let events = server.events(id).await;
    assert_eq!(events.last().unwrap()["kind"], "error");
}

#[tokio::test]
async fn a_conversation_whose_node_still_has_to_say_why_it_failed_shows_that_reason_alone() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("go")).await;
    link.expect_prompt().await;
    let (node_id, token) = (link.id, link.token.clone());
    drop(link);

    let mut returned = server.connect_node(node_id, &token).await;
    returned
        .send(NodeToControl::Hello {
            version: "0.1.0".into(),
            hostname: "laptop".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            agents: vec![],
            sessions: vec![mycelium_proto::conversation::SessionPosition { conversation_id: id, last_seq: 0, live: false, failure_follows: true }],
            kubernetes: None,
            queues_agent_updates: true,
        })
        .await;
    returned.send(NodeToControl::SessionFailed { conversation_id: id, seq: 1, message: "The folder /work/app does not exist on this node.".into() }).await;

    common::eventually("the conversation to fail", || async { (status_of(&server, id).await == "failed").then_some(()) }).await;
    let events = server.events(id).await;
    let reasons: Vec<&serde_json::Value> = events.iter().filter(|event| event["kind"] == "error").map(|event| &event["payload"]["message"]).collect();
    assert_eq!(reasons, [&json!("The folder /work/app does not exist on this node.")]);
}

#[tokio::test]
async fn a_failure_sent_again_after_the_conversation_started_anew_leaves_its_session_alone() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("go")).await;
    link.expect_prompt().await;
    let failure = NodeToControl::SessionFailed { conversation_id: id, seq: 1, message: "The folder /work/app does not exist on this node.".into() };
    link.send(failure.clone()).await;
    common::eventually("the conversation to fail", || async { (status_of(&server, id).await == "failed").then_some(()) }).await;
    let (status, body) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/retry")).json(&json!({}))).await;
    assert!((200..300).contains(&status), "{body}");
    link.expect_start_session().await;

    link.send(failure).await;
    link.barrier(id, 2).await;

    let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;
    assert_eq!(nodes[0]["sessions"], json!([id]));
}

#[tokio::test]
async fn a_running_conversation_the_node_still_holds_is_left_running_when_it_reconnects() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("go")).await;
    link.expect_prompt().await;
    let (node_id, token) = (link.id, link.token.clone());
    drop(link);

    let mut returned = server.connect_node(node_id, &token).await;
    returned.hello(vec![(id, 0)]).await;
    returned.barrier(id, 1).await;

    assert_eq!(status_of(&server, id).await, "working");
}

#[tokio::test]
async fn a_prompt_sent_before_the_node_says_hello_waits_for_the_sessions_it_reports() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    link.barrier(id, 1).await;
    let (node_id, token) = (link.id, link.token.clone());
    drop(link);

    let user = server.user.clone();
    common::eventually("the node to go offline", || async {
        let (_, nodes) = user.json(user.get("/api/v1/nodes")).await;

        (nodes[0]["online"] == false).then_some(())
    })
    .await;

    let mut returned = server.connect_node(node_id, &token).await;
    assert_eq!(prompt(&server, id, "before hello").await, 202);
    returned.hello(vec![(id, 1)]).await;

    assert_eq!(returned.expect_prompt().await.1, "before hello");
    assert_eq!(status_of(&server, id).await, "working");
}

async fn stream_request(server: &Server, origin: Option<&str>) -> Result<(), u16> {
    let url = format!("ws://127.0.0.1:{}/api/v1/stream", server.address.port());
    let mut request = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(url).unwrap();
    request.headers_mut().insert("cookie", server.user.cookie.parse().unwrap());

    if let Some(origin) = origin {
        request.headers_mut().insert("origin", origin.parse().unwrap());
    }

    match tokio_tungstenite::connect_async(request).await {
        Ok(_) => Ok(()),
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => Err(response.status().as_u16()),
        Err(other) => panic!("unexpected error {other:?}"),
    }
}

#[tokio::test]
async fn the_stream_refuses_a_browser_page_from_another_origin() {
    let server = Server::start().await;

    assert_eq!(stream_request(&server, Some("https://evil.example")).await, Err(403));
    assert_eq!(stream_request(&server, Some("http://127.0.0.1:1")).await, Err(403));
}

#[tokio::test]
async fn the_stream_accepts_the_control_planes_own_origin_and_clients_that_send_none() {
    let server = Server::start().await;

    assert_eq!(stream_request(&server, Some(&server.base)).await, Ok(()));
    assert_eq!(stream_request(&server, None).await, Ok(()));
}

#[tokio::test]
async fn files_are_listed_by_the_node_running_the_conversation_in_its_folder() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let created = server.create_conversation(link.id, None).await;
    link.expect_start_session().await;

    let user = server.user.clone();
    let asking = tokio::spawn(async move { user.json(user.get(&format!("/api/v1/conversations/{}/files?query=flake", created.id))).await });

    let (request_id, cwd, query) = match link.next().await {
        ControlToNode::ListFiles { request_id, cwd, query } => (request_id, cwd, query),
        other => panic!("expected list_files, got {other:?}"),
    };
    assert_eq!((cwd.as_str(), query.as_str()), ("/work/app", "flake"));

    link.send(NodeToControl::Files { request_id, paths: vec!["flake.nix".into()] }).await;

    let (status, body) = asking.await.unwrap();
    assert_eq!(status, 200);
    assert_eq!(body, json!(["flake.nix"]));
}

async fn agent_titles(server: &Server, link: &mut NodeLink, id: Uuid, seq: i64, title: &str) {
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq, update: json!({"sessionId": "acp-1", "update": {"sessionUpdate": "session_info_update", "title": title}}) }).await;

    common::eventually("the predicted title", || async {
        let predicted = sqlx::query_scalar::<_, Option<String>>("select predicted_title from conversations where id = $1").bind(id).fetch_one(&server.pool).await.unwrap();

        (predicted.as_deref() == Some(title)).then_some(())
    })
    .await;
}

#[tokio::test]
async fn the_title_follows_the_agent_until_the_user_sets_one() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    let url = format!("/api/v1/conversations/{id}");

    agent_titles(&server, &mut link, id, 1, "Move restore copy into shared strings").await;
    let followed = server.conversation(id).await;
    assert_eq!((followed["title"].as_str(), followed["title_user_set"].as_bool()), (Some("Move restore copy into shared strings"), Some(false)));

    let (_, renamed) = server.user.json(server.user.patch(&url).json(&json!({"title": "Restore work"}))).await;
    assert_eq!((renamed["title"].as_str(), renamed["title_user_set"].as_bool()), (Some("Restore work"), Some(true)));

    agent_titles(&server, &mut link, id, 2, "Share the restore strings").await;
    assert_eq!(server.conversation(id).await["title"], "Restore work");
}

#[tokio::test]
async fn clearing_a_title_returns_to_the_latest_prediction_and_follows_the_agent_again() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    let url = format!("/api/v1/conversations/{id}");
    server.user.json(server.user.patch(&url).json(&json!({"title": "Restore work"}))).await;
    agent_titles(&server, &mut link, id, 1, "Share the restore strings").await;

    let (status, cleared) = server.user.json(server.user.patch(&url).json(&json!({"clear_title": true}))).await;
    assert_eq!((status, cleared["title"].as_str(), cleared["title_user_set"].as_bool()), (200, Some("Share the restore strings"), Some(false)));

    agent_titles(&server, &mut link, id, 2, "Share restore strings with Android").await;
    common::eventually("the title to follow", || async { (server.conversation(id).await["title"] == "Share restore strings with Android").then_some(()) }).await;
}

#[tokio::test]
async fn a_conversation_started_without_a_title_is_named_from_its_first_message() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    assert_eq!(server.conversation(id).await["title"], "New conversation");

    prompt(&server, id, "Fix the flaky restore test\nit fails on CI").await;

    let named = server.conversation(id).await;
    assert_eq!((named["title"].as_str(), named["title_user_set"].as_bool()), (Some("Fix the flaky restore test"), Some(false)));
}

#[tokio::test]
async fn a_title_given_at_creation_is_the_users_and_the_agent_does_not_replace_it() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let (_, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "title": "Release"}))).await;
    let id: Uuid = created["id"].as_str().unwrap().parse().unwrap();
    link.expect_start_session().await;
    link.start_session(id, "acp-1").await;

    agent_titles(&server, &mut link, id, 1, "Cut the release").await;

    let kept = server.conversation(id).await;
    assert_eq!((kept["title"].as_str(), kept["title_user_set"].as_bool()), (Some("Release"), Some(true)));
}

async fn start_side(server: &Server, parent: Uuid, body: serde_json::Value) -> (u16, serde_json::Value) {
    server.user.json(server.user.post(&format!("/api/v1/conversations/{parent}/side")).json(&body)).await
}

#[tokio::test]
async fn a_btw_question_opens_a_linked_thread_on_the_same_node_folder_and_agent_and_sends_the_question() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let parent = started_conversation(&server, &mut link, None).await;

    let (status, side) = start_side(&server, parent, json!({"kind": "btw", "text": "What does RESTORE_BACKOFF_MS default to?"})).await;

    assert_eq!(status, 201, "{side}");
    assert_eq!((side["parent_id"].clone(), side["side_kind"].as_str(), side["cwd"].as_str(), side["agent"].as_str()), (json!(parent), Some("btw"), Some("/work/app"), Some("claude")));
    assert_eq!(side["title"], "What does RESTORE_BACKOFF_MS default to?");
    let id: Uuid = side["id"].as_str().unwrap().parse().unwrap();
    match link.next().await {
        ControlToNode::StartSession { conversation_id, resume, fork, .. } => assert_eq!((conversation_id, resume, fork), (id, None, false)),
        other => panic!("expected start_session, got {other:?}"),
    }
    link.start_session(id, "acp-side").await;
    assert_eq!(link.expect_prompt().await.1, "What does RESTORE_BACKOFF_MS default to?");
}

#[tokio::test]
async fn a_btw_needs_a_question_but_a_side_chat_can_open_empty() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let parent = started_conversation(&server, &mut link, None).await;

    let (status, body) = start_side(&server, parent, json!({"kind": "btw"})).await;
    assert_eq!((status, body["error"].as_str()), (400, Some("text_required")));

    let (status, side) = start_side(&server, parent, json!({"kind": "side"})).await;
    assert_eq!((status, side["title"].as_str(), side["status"].as_str()), (201, Some("Side chat"), Some("done")));
}

#[tokio::test]
async fn forking_a_claude_conversation_continues_its_session_through_acp() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let parent = started_conversation(&server, &mut link, None).await;
    common::eventually("the session to be recorded", || async { (!server.conversation(parent).await["acp_session_id"].is_null()).then_some(()) }).await;

    let (status, fork) = start_side(&server, parent, json!({"kind": "fork"})).await;

    assert_eq!((status, fork["side_kind"].as_str(), fork["title"].as_str()), (201, Some("fork"), Some("New conversation (fork)")));
    match link.next().await {
        ControlToNode::StartSession { resume, fork, .. } => assert_eq!((resume.as_deref(), fork), (Some("acp-1"), true)),
        other => panic!("expected start_session, got {other:?}"),
    }
}

#[tokio::test]
async fn forking_a_conversation_the_agent_cannot_fork_starts_a_session_that_is_told_what_was_said() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let (_, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "codex", "cwd": "/work/app", "prompt": "Fix the flaky test"}))).await;
    let parent: Uuid = created["id"].as_str().unwrap().parse().unwrap();
    link.expect_start_session().await;
    link.start_session(parent, "acp-1").await;
    link.expect_prompt().await;
    link.send(NodeToControl::AcpUpdate { conversation_id: parent, seq: 1, update: json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Fixed the race in restore"}}}) }).await;
    link.send(NodeToControl::TurnEnd { conversation_id: parent, seq: 2, stop_reason: "end_turn".into(), usage: None }).await;
    common::eventually("the turn to end", || async { (status_of(&server, parent).await == "review").then_some(()) }).await;

    let (status, fork) = start_side(&server, parent, json!({"kind": "fork", "text": "Now do the Android side"})).await;
    let id: Uuid = fork["id"].as_str().unwrap().parse().unwrap();

    assert_eq!(status, 201, "{fork}");
    match link.next().await {
        ControlToNode::StartSession { resume, fork, .. } => assert_eq!((resume, fork), (None, false)),
        other => panic!("expected start_session, got {other:?}"),
    }
    link.start_session(id, "acp-fork").await;
    let (_, told) = link.expect_prompt().await;
    assert!(told.contains("User: Fix the flaky test") && told.contains("Agent: Fixed the race in restore") && told.ends_with("Now do the Android side"), "{told}");
}

#[tokio::test]
async fn a_side_chat_belongs_to_its_owner_and_its_node() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let parent = started_conversation(&server, &mut link, None).await;
    let stranger = server.second_user("other@example.com").await;

    let (status, _) = stranger.json(stranger.post(&format!("/api/v1/conversations/{parent}/side")).json(&json!({"kind": "side"}))).await;
    assert_eq!(status, 404);

    let other = server.online_node("desktop").await;
    let (status, body) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": other.id, "agent": "claude", "cwd": "/work/app", "parent_id": parent, "side_kind": "side"}))).await;
    assert_eq!((status, body["error"].as_str()), (400, Some("parent_invalid")));
}

async fn archived_conversation(server: &Server, link: &mut NodeLink, prompt_text: Option<&str>) -> Uuid {
    let id = started_conversation(server, link, prompt_text).await;
    server.user.json(server.user.patch(&format!("/api/v1/conversations/{id}")).json(&json!({"archived": true}))).await;

    id
}

async fn count_rows(server: &Server, table: &str, id: Uuid) -> i64 {
    sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!("select count(*) from {table} where conversation_id = $1"))).bind(id).fetch_one(&server.pool).await.unwrap()
}

#[tokio::test]
async fn a_conversation_that_is_not_archived_is_not_deleted() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;

    let (status, body) = server.user.json(server.user.delete(&format!("/api/v1/conversations/{id}"))).await;

    assert_eq!((status, body["error"].as_str()), (409, Some("not_archived")));
    assert_eq!(server.conversation(id).await["id"], json!(id));
}

#[tokio::test]
async fn another_person_cannot_delete_a_conversation() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = archived_conversation(&server, &mut link, None).await;
    let other = server.second_user("other@example.com").await;

    let (status, _) = other.json(other.delete(&format!("/api/v1/conversations/{id}"))).await;

    assert_eq!(status, 404);
    assert_eq!(server.conversation(id).await["id"], json!(id));
}

#[tokio::test]
async fn deleting_an_archived_conversation_removes_its_messages_usage_and_side_chats_and_closes_its_session() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let mut stream = server.user.stream().await;
    let id = started_conversation(&server, &mut link, Some("Fix the flaky restore test")).await;
    link.expect_prompt().await;
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 1, stop_reason: "end_turn".into(), usage: Some(json!({"inputTokens": 10, "outputTokens": 5})) }).await;
    let (_, side) = start_side(&server, id, json!({"kind": "btw", "text": "why?"})).await;
    let side_id: Uuid = side["id"].as_str().unwrap().parse().unwrap();
    link.expect_start_session().await;
    link.start_session(side_id, "acp-2").await;
    link.expect_prompt().await;
    let kept = started_conversation(&server, &mut link, Some("Keep me")).await;
    link.expect_prompt().await;
    link.send(NodeToControl::TurnEnd { conversation_id: kept, seq: 1, stop_reason: "end_turn".into(), usage: Some(json!({"inputTokens": 1, "outputTokens": 1})) }).await;
    common::eventually("both turns recorded", || async { (count_rows(&server, "usage_turns", id).await == 1 && count_rows(&server, "usage_turns", kept).await == 1).then_some(()) }).await;
    server.user.json(server.user.patch(&format!("/api/v1/conversations/{id}")).json(&json!({"archived": true}))).await;
    assert_eq!(link.next().await, ControlToNode::CloseSession { conversation_id: id });

    let (status, _) = server.user.json(server.user.delete(&format!("/api/v1/conversations/{id}"))).await;

    assert_eq!(status, 204);
    assert_eq!(server.user.get(&format!("/api/v1/conversations/{id}")).send().await.unwrap().status(), 404);
    assert_eq!(server.user.get(&format!("/api/v1/conversations/{side_id}")).send().await.unwrap().status(), 404);
    for table in ["events", "usage_turns", "queued_prompts", "search_entries"] {
        assert_eq!((table, count_rows(&server, table, id).await), (table, 0));
    }
    assert_eq!(count_rows(&server, "usage_turns", kept).await, 1);
    let closed: Vec<Uuid> = vec![link.next().await, link.next().await].into_iter().filter_map(|message| match message {
        ControlToNode::CloseSession { conversation_id } => Some(conversation_id),
        _ => None,
    }).collect();
    assert_eq!(closed.len(), 2);
    assert!(closed.contains(&id) && closed.contains(&side_id));
    let removed = stream.until(|message| match message {
        StreamMessage::ConversationRemoved { conversation_id } if conversation_id == id => Some(conversation_id),
        _ => None,
    })
    .await;
    assert_eq!(removed, id);
    let (_, past) = server.user.json(server.user.get("/api/v1/conversations?archived=true")).await;
    assert!(past.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn deleting_a_conversation_removes_the_attachments_nothing_else_uses_and_keeps_shared_ones() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let doomed = started_conversation(&server, &mut link, None).await;
    let kept = started_conversation(&server, &mut link, None).await;
    let upload = |conversation: Uuid, bytes: Vec<u8>| {
        let request = server.user.post(&format!("/api/v1/conversations/{conversation}/attachments")).query(&[("name", "a.txt")]).header("content-type", "text/plain").body(bytes);

        async { server.user.json(request).await.1 }
    };
    let only_here = upload(doomed, b"only here".to_vec()).await;
    let shared = upload(doomed, b"shared".to_vec()).await;
    for (conversation, attachments) in [(doomed, json!([only_here, shared])), (kept, json!([shared]))] {
        let (status, body) = server.user.json(server.user.post(&format!("/api/v1/conversations/{conversation}/prompt")).json(&json!({"text": "see", "attachments": attachments}))).await;
        assert_eq!(status, 204, "{body}");
    }
    server.user.json(server.user.patch(&format!("/api/v1/conversations/{doomed}")).json(&json!({"archived": true}))).await;

    let (status, _) = server.user.json(server.user.delete(&format!("/api/v1/conversations/{doomed}"))).await;

    let file = |attachment: &serde_json::Value| server.data_dir.join("attachments").join(attachment["sha256"].as_str().unwrap());
    assert_eq!(status, 204);
    assert!(!file(&only_here).exists());
    assert!(file(&shared).exists());
    assert_eq!(server.user.get(&format!("/api/v1/attachments/{}", only_here["sha256"].as_str().unwrap())).send().await.unwrap().status(), 404);
}

#[tokio::test]
async fn deleting_a_conversation_keeps_an_attachment_used_anywhere_else() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let doomed = started_conversation(&server, &mut link, None).await;
    let kept = started_conversation(&server, &mut link, None).await;
    let user = &server.user;
    let mut attached = Vec::new();

    for place in ["issue", "comment", "draft", "project avatar", "assistant avatar", "drawn artboard", "remote image"] {
        let (_, attachment) = user.json(user.post(&format!("/api/v1/conversations/{doomed}/attachments")).query(&[("name", "a.png")]).header("content-type", "image/png").body(format!("used as {place}"))).await;
        attached.push((place, attachment));
    }

    let sha_of = |wanted: &str| attached.iter().find(|(place, _)| *place == wanted).unwrap().1["sha256"].as_str().unwrap().to_string();
    let markdown = |place: &str| format!("See ![a.png](/api/v1/attachments/{})", sha_of(place));
    let (_, group) = user.json(user.post("/api/v1/groups").json(&json!({"name": "slop"}))).await;
    let (_, issue) = user.json(user.post("/api/v1/group-issues").json(&json!({"group_id": group["id"], "title": "Chips", "body": markdown("issue")}))).await;
    let (commented, _) = user.json(user.post(&format!("/api/v1/group-issues/{}/comments", issue["id"].as_str().unwrap())).json(&json!({"body": markdown("comment")}))).await;
    let (drafted, _) = user.json(user.put("/api/v1/group-issue-draft").json(&json!({"group_id": group["id"], "title": "Next", "body": markdown("draft")}))).await;
    let (_, artifact) = user.json(user.post("/api/v1/artifacts").json(&json!({"kind": "design", "title": "Landing"}))).await;
    let artifact = artifact["id"].as_str().unwrap().parse::<Uuid>().unwrap();
    assert!(commented < 300 && drafted < 300, "comment {commented}, draft {drafted}");
    sqlx::query("insert into projects (owner, node_id, name, path, avatar_sha256) select owner, node_id, 'Okapi', '/okapi', $2 from conversations where id = $1").bind(kept).bind(sha_of("project avatar")).execute(&server.pool).await.unwrap();
    sqlx::query("insert into assistants (owner, name, avatar_sha256) select owner, 'Atlas', $2 from conversations where id = $1").bind(kept).bind(sha_of("assistant avatar")).execute(&server.pool).await.unwrap();
    sqlx::query("insert into artboard_renders (artifact_id, version, artboard, sha256) values ($1, 1, 'a1', $2)").bind(artifact).bind(sha_of("drawn artboard")).execute(&server.pool).await.unwrap();
    sqlx::query("insert into remote_images (owner, conversation_id, url, allowed_by, sha256, media_type) select owner, id, 'https://example.com/a.png', 'click', $2, 'image/png' from conversations where id = $1").bind(kept).bind(sha_of("remote image")).execute(&server.pool).await.unwrap();
    let attachments: Vec<&serde_json::Value> = attached.iter().map(|(_, attachment)| attachment).collect();
    let (sent, _) = user.json(user.post(&format!("/api/v1/conversations/{doomed}/prompt")).json(&json!({"text": "see", "attachments": attachments}))).await;
    user.json(user.patch(&format!("/api/v1/conversations/{doomed}")).json(&json!({"archived": true}))).await;

    let (deleted, _) = user.json(user.delete(&format!("/api/v1/conversations/{doomed}"))).await;

    let mut lost = Vec::new();

    for (place, attachment) in &attached {
        if user.get(&format!("/api/v1/attachments/{}", attachment["sha256"].as_str().unwrap())).send().await.unwrap().status() != 200 {
            lost.push(*place);
        }
    }

    assert_eq!((sent, deleted), (204, 204));
    assert_eq!(lost, Vec::<&str>::new());
}

#[tokio::test]
async fn migration_0033_gives_back_the_predicted_title_only_to_titles_the_user_never_set() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let untouched = started_conversation(&server, &mut link, Some("Fix the flaky restore test\nit fails on CI")).await;
    link.expect_prompt().await;
    let renamed = started_conversation(&server, &mut link, Some("Fix the flaky restore test")).await;
    link.expect_prompt().await;
    let untitled = started_conversation(&server, &mut link, None).await;
    server.user.json(server.user.patch(&format!("/api/v1/conversations/{renamed}")).json(&json!({"title": "Restore work"}))).await;
    sqlx::query("update conversations set title = 'Untitled conversation', title_user_set = true where id = $1").bind(untitled).execute(&server.pool).await.unwrap();
    sqlx::query("update conversations set title_user_set = true where id = $1").bind(untouched).execute(&server.pool).await.unwrap();

    sqlx::query(sqlx::AssertSqlSafe(include_str!("../../migrations/0033_restore_predicted_titles.sql"))).execute(&server.pool).await.unwrap();

    let flags = (server.conversation(untouched).await["title_user_set"].as_bool(), server.conversation(renamed).await["title_user_set"].as_bool(), server.conversation(untitled).await["title_user_set"].as_bool());
    assert_eq!(flags, (Some(false), Some(true), Some(false)));
}

#[tokio::test]
async fn a_conversation_whose_idle_session_the_node_closed_resumes_it_on_the_next_message() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;

    link.send(NodeToControl::SessionClosed { conversation_id: id }).await;
    link.barrier(id, 1).await;
    prompt(&server, id, "carry on").await;

    match link.next().await {
        ControlToNode::StartSession { conversation_id, resume, .. } => assert_eq!((conversation_id, resume.as_deref()), (id, Some("acp-1"))),
        other => panic!("expected start_session, got {other:?}"),
    }
}

#[tokio::test]
async fn the_latest_commands_settings_and_mode_are_kept_for_a_conversation_whose_early_events_are_not_loaded() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;
    let updates = [
        json!({"sessionUpdate": "available_commands_update", "availableCommands": [{"name": "old", "description": "gone"}]}),
        json!({"sessionUpdate": "available_commands_update", "availableCommands": [{"name": "review", "description": "Review the diff"}]}),
        json!({"sessionUpdate": "current_mode_update", "currentModeId": "plan"}),
        json!({"sessionUpdate": "config_option_update", "configOptions": [{"id": "effort", "currentValue": "high"}]}),
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "hello"}}),
    ];

    for (index, update) in updates.into_iter().enumerate() {
        link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: index as i64 + 1, update: json!({"update": update}) }).await;
    }

    link.barrier(id, 6).await;

    let (status, kept) = server.user.json(server.user.get(&format!("/api/v1/conversations/{id}/session"))).await;
    let kinds: Vec<&str> = kept.as_array().unwrap().iter().map(|update| update["sessionUpdate"].as_str().unwrap()).collect();

    assert_eq!(status, 200, "{kept}");
    assert_eq!(kinds, ["available_commands_update", "config_option_update", "current_mode_update"]);
    assert_eq!(kept[0]["availableCommands"][0]["name"], "review");
    assert_eq!(kept[2]["currentModeId"], "plan");
}

#[tokio::test]
async fn a_conversation_that_has_had_no_session_updates_has_no_kept_state() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, None).await;

    let (status, kept) = server.user.json(server.user.get(&format!("/api/v1/conversations/{id}/session"))).await;

    assert_eq!((status, kept), (200, json!([])));
}

async fn answer_head(link: &mut NodeLink, branch: Option<&str>) -> String {
    loop {
        match link.next().await {
            ControlToNode::Git { request_id, cwd, command: mycelium_proto::link::GitCommand::Head } => {
                link.send(NodeToControl::GitResult { request_id, ok: true, output: json!({"branch": branch}), error: None }).await;

                return cwd;
            }
            _ => continue,
        }
    }
}

async fn branch_of(server: &Server, id: Uuid, wanted: Option<&str>) -> serde_json::Value {
    common::eventually("the recorded branch", || async {
        let conversation = server.conversation(id).await;

        (conversation["branch"].as_str() == wanted).then_some(conversation)
    })
    .await
}

#[tokio::test]
async fn a_turn_end_records_the_branch_the_node_reports() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", "v0.10.0").await;
    let id = started_conversation(&server, &mut link, None).await;

    let cwd = answer_head(&mut link, Some("main")).await;
    branch_of(&server, id, Some("main")).await;
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 1, stop_reason: "end_turn".into(), usage: None }).await;
    answer_head(&mut link, Some("topic")).await;

    assert_eq!(cwd, "/work/app");
    branch_of(&server, id, Some("topic")).await;
}

#[tokio::test]
async fn a_node_that_cannot_report_a_branch_is_not_asked() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", "v0.9.1").await;
    let id = started_conversation(&server, &mut link, None).await;
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 1, stop_reason: "end_turn".into(), usage: None }).await;

    common::eventually("the turn to end", || async { (status_of(&server, id).await == "review").then_some(()) }).await;

    assert_eq!(server.conversation(id).await["branch"], serde_json::Value::Null);
}

#[tokio::test]
async fn a_conversation_started_in_a_new_worktree_has_its_branch_straight_away() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", "v0.10.0").await;
    let owner = sqlx::query_scalar::<_, Uuid>("select id from users limit 1").fetch_one(&server.pool).await.unwrap();
    let project = sqlx::query_scalar::<_, Uuid>("insert into projects (owner, node_id, name, path) values ($1, $2, 'app', '/work/app') returning id").bind(owner).bind(link.id).fetch_one(&server.pool).await.unwrap();
    let user = server.user.clone();
    let node_id = link.id;
    let starting = tokio::spawn(async move { user.json(user.post("/api/v1/conversations").json(&json!({"node_id": node_id, "agent": "claude", "project_id": project, "branch": "feature/login"}))).await });

    let (request_id, cwd) = loop {
        if let ControlToNode::Git { request_id, cwd, .. } = link.next().await {
            break (request_id, cwd);
        }
    };
    link.send(NodeToControl::GitResult { request_id, ok: true, output: json!({"path": "/work/app-worktrees/feature-login", "branch": "feature/login"}), error: None }).await;
    let (status, conversation) = starting.await.unwrap();

    assert_eq!((status, cwd.as_str()), (201, "/work/app"));
    assert_eq!((conversation["cwd"].clone(), conversation["branch"].clone()), (json!("/work/app-worktrees/feature-login"), json!("feature/login")));
}

async fn fake_github() -> String {
    use axum::Json;
    use axum::routing::get;

    let pulls = || async { Json(json!([{"number": 12, "title": "Rework", "state": "open", "draft": false, "merged_at": null, "html_url": "https://forge.example/acme-org/acme-backups/pull/12", "head": {"ref": "topic", "repo": {"full_name": "acme-org/acme-backups"}}}])) };
    let router = axum::Router::new()
        .route("/api/v3/user", get(|| async { Json(json!({"login": "samexample"})) }))
        .route("/api/v3/user/orgs", get(|| async { Json(json!([])) }))
        .route("/api/v3/repos/{owner}/{name}/pulls", get(pulls));

    common::serve(router).await
}

#[tokio::test]
async fn the_branch_of_a_project_conversation_carries_its_open_pull_request() {
    let server = Server::start().await;
    let github = fake_github().await;
    let mut link = server.online_node_as("laptop", "v0.10.0").await;
    let (_, forge) = server.user.json(server.user.post("/api/v1/forges").json(&json!({"kind": "github", "base_url": github, "token": "ghp_0123456789abcdefghijklmnopqrstuvwxyz"}))).await;
    let owner = sqlx::query_scalar::<_, Uuid>("select id from users limit 1").fetch_one(&server.pool).await.unwrap();
    let forge_id: Uuid = forge["id"].as_str().unwrap().parse().unwrap();
    sqlx::query("insert into projects (owner, node_id, name, path, forge_id, repository) values ($1, $2, 'backups', '/work/app', $3, 'acme-org/acme-backups')").bind(owner).bind(link.id).bind(forge_id).execute(&server.pool).await.unwrap();
    let id = started_conversation(&server, &mut link, None).await;

    answer_head(&mut link, Some("topic")).await;
    let recorded = branch_of(&server, id, Some("topic")).await;
    assert_eq!((recorded["pull_request_label"].clone(), recorded["pull_request_url"].clone()), (json!("PR #12"), json!("https://forge.example/acme-org/acme-backups/pull/12")));
    assert_eq!((recorded["pull_request_state"].clone(), recorded["pull_request_number"].clone(), recorded["archived_at"].clone()), (json!("open"), json!(12), serde_json::Value::Null));
}

async fn fake_github_with_merged_pull_request() -> String {
    use axum::Json;
    use axum::routing::get;

    let pulls = || async { Json(json!([{"number": 12, "title": "Rework", "state": "closed", "draft": false, "merged_at": "2026-10-01T10:00:00Z", "html_url": "https://forge.example/acme-org/acme-backups/pull/12", "head": {"ref": "topic", "repo": {"full_name": "acme-org/acme-backups"}}}])) };
    let router = axum::Router::new()
        .route("/api/v3/user", get(|| async { Json(json!({"login": "samexample"})) }))
        .route("/api/v3/user/orgs", get(|| async { Json(json!([])) }))
        .route("/api/v3/repos/{owner}/{name}/pulls", get(pulls));

    common::serve(router).await
}

#[tokio::test]
async fn a_conversation_whose_pull_request_was_merged_is_archived_with_the_state_recorded() {
    let server = Server::start().await;
    let github = fake_github_with_merged_pull_request().await;
    let mut link = server.online_node_as("laptop", "v0.10.0").await;
    let (_, forge) = server.user.json(server.user.post("/api/v1/forges").json(&json!({"kind": "github", "base_url": github, "token": "ghp_0123456789abcdefghijklmnopqrstuvwxyz"}))).await;
    let owner = sqlx::query_scalar::<_, Uuid>("select id from users limit 1").fetch_one(&server.pool).await.unwrap();
    let forge_id: Uuid = forge["id"].as_str().unwrap().parse().unwrap();
    sqlx::query("insert into projects (owner, node_id, name, path, forge_id, repository) values ($1, $2, 'backups', '/work/app', $3, 'acme-org/acme-backups')").bind(owner).bind(link.id).bind(forge_id).execute(&server.pool).await.unwrap();
    let id = started_conversation(&server, &mut link, None).await;

    answer_head(&mut link, Some("topic")).await;
    let recorded = branch_of(&server, id, Some("topic")).await;

    assert_eq!(recorded["pull_request_state"], "merged");
    assert_eq!(recorded["pull_request_number"], 12);
    assert!(recorded["archived_at"].is_string(), "{recorded}");
}

#[tokio::test]
async fn archiving_a_conversation_whose_pull_request_was_merged_withdraws_its_pending_proposals() {
    let server = Server::start().await;
    let github = fake_github_with_merged_pull_request().await;
    let mut link = server.online_node_as("laptop", "v0.10.0").await;
    let (_, forge) = server.user.json(server.user.post("/api/v1/forges").json(&json!({"kind": "github", "base_url": github, "token": "ghp_0123456789abcdefghijklmnopqrstuvwxyz"}))).await;
    let owner = sqlx::query_scalar::<_, Uuid>("select id from users limit 1").fetch_one(&server.pool).await.unwrap();
    let forge_id: Uuid = forge["id"].as_str().unwrap().parse().unwrap();
    sqlx::query("insert into projects (owner, node_id, name, path, forge_id, repository) values ($1, $2, 'backups', '/work/app', $3, 'acme-org/acme-backups')").bind(owner).bind(link.id).bind(forge_id).execute(&server.pool).await.unwrap();
    let id = started_conversation(&server, &mut link, None).await;
    let target = sqlx::query_scalar::<_, Uuid>("insert into conversations (owner, node_id, agent, cwd, title, status) select owner, node_id, agent, cwd, 'Fix billing export', 'done' from conversations where id = $1 returning id").bind(id).fetch_one(&server.pool).await.unwrap();
    let proposal = sqlx::query_scalar::<_, Uuid>("insert into message_proposals (owner, conversation_id, target_id, message, reason) values ($1, $2, $3, 'The schema is ready', 'You asked for the schema') returning id").bind(owner).bind(id).bind(target).fetch_one(&server.pool).await.unwrap();

    answer_head(&mut link, Some("topic")).await;
    branch_of(&server, id, Some("topic")).await;

    common::eventually("the pending proposal to be withdrawn", || async {
        let state: String = sqlx::query_scalar("select state from message_proposals where id = $1").bind(proposal).fetch_one(&server.pool).await.unwrap();

        (state == "withdrawn").then_some(())
    })
    .await;
}

#[tokio::test]
async fn initial_settings_are_sent_before_the_first_prompt() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let (status, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({
        "node_id": link.id, "agent": "claude", "cwd": "/tmp/project.test", "prompt": "Check the build", "mode": "plan", "config": {"effort": "brief"}
    }))).await;
    assert_eq!(status, 201);
    let conversation_id = link.expect_start_session().await;
    assert_eq!(created["id"], conversation_id.to_string());
    link.send(NodeToControl::SessionStarted {
        conversation_id, acp_session_id: "s1".into(), modes: Some(json!({"currentModeId": "default", "availableModes": [{"id": "default", "name": "Default"}, {"id": "plan", "name": "Plan"}]})), models: None,
        config_options: Some(json!([{"id": "effort", "currentValue": "balanced", "options": [{"value": "brief", "name": "Brief"}, {"value": "balanced", "name": "Balanced"}]}])),
    }).await;

    match link.next().await {
        ControlToNode::SetConfig { config: Some(config), .. } => assert_eq!(config.get("effort"), Some(&json!("brief"))),
        other => panic!("expected initial settings, got {other:?}"),
    }

    match link.next().await {
        ControlToNode::SetConfig { mode: Some(mode), .. } => assert_eq!(mode, "plan"),
        other => panic!("expected chosen mode, got {other:?}"),
    }

    assert_eq!(link.expect_prompt().await.1, "Check the build");
}

fn is_unread(conversation: &serde_json::Value) -> bool {
    conversation["unread"].as_bool().unwrap_or(false)
}

async fn agent_says(link: &mut NodeLink, id: Uuid, seq: i64, text: &str) {
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq, update: json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}}) }).await;
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: seq + 1, stop_reason: "end_turn".into(), usage: None }).await;
}

async fn open(client: &common::Client, id: Uuid) -> u16 {
    client.json(client.post(&format!("/api/v1/conversations/{id}/opened"))).await.0
}

#[tokio::test]
async fn an_agent_reply_is_unread_until_the_person_opens_it_and_the_next_reply_is_unread_again() {
    let server = Server::start().await;
    let mut stream = server.user.stream().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;

    agent_says(&mut link, id, 3, "Here is the answer.").await;
    assert!(stream.conversation_with_status("review").await.unread);
    assert!(is_unread(&server.conversation(id).await));

    assert_eq!(open(&server.user, id).await, 204);
    assert!(!stream.conversation_with_status("done").await.unread);
    assert!(!is_unread(&server.conversation(id).await));

    prompt(&server, id, "second").await;
    link.expect_prompt().await;
    agent_says(&mut link, id, 5, "Another answer.").await;
    assert!(stream.conversation_with_status("review").await.unread);
}

#[tokio::test]
async fn opening_stores_the_read_position_of_the_latest_agent_reply() {
    let server = Server::start().await;
    let mut stream = server.user.stream().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;

    agent_says(&mut link, id, 3, "Here is the answer.").await;
    stream.conversation_with_status("review").await;
    open(&server.user, id).await;

    let turn_end = server.events(id).await.iter().find(|event| event["kind"] == "turn_end").unwrap()["seq"].as_i64().unwrap();
    let stored = sqlx::query_scalar::<_, i64>("select seq from conversation_reads where conversation_id = $1").bind(id).fetch_one(&server.pool).await.unwrap();
    assert_eq!(stored, turn_end);
}

#[tokio::test]
async fn a_turn_with_only_tool_calls_does_not_mark_the_conversation_unread() {
    let server = Server::start().await;
    let mut stream = server.user.stream().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 3, update: json!({"update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Read a file"}}) }).await;
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 4, stop_reason: "end_turn".into(), usage: None }).await;

    assert!(!stream.conversation_with_status("review").await.unread);
}

#[tokio::test]
async fn opening_a_conversation_waiting_on_a_question_clears_unread_and_keeps_it_waiting() {
    let server = Server::start().await;
    let mut stream = server.user.stream().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;

    agent_says(&mut link, id, 3, "Which database should I use?").await;
    assert!(stream.conversation_with_status("input").await.unread);

    assert_eq!(open(&server.user, id).await, 204);
    assert!(!is_unread(&server.conversation(id).await));
    assert_eq!(server.conversation(id).await["status"], "input");
}

#[tokio::test]
async fn one_persons_read_position_does_not_clear_unread_for_another() {
    let server = Server::start().await;
    let mut stream = server.user.stream().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;
    agent_says(&mut link, id, 3, "Here is the answer.").await;
    stream.conversation_with_status("review").await;

    let other = server.second_user("alex@example.com").await;
    assert_eq!(open(&other, id).await, 404);

    let other_id = sqlx::query_scalar::<_, Uuid>("select id from users where email = 'alex@example.com'").fetch_one(&server.pool).await.unwrap();
    sqlx::query("insert into conversation_reads (user_id, conversation_id, seq) values ($1, $2, 1000)").bind(other_id).bind(id).execute(&server.pool).await.unwrap();

    assert!(is_unread(&server.conversation(id).await));
}

const WORKTREE_READY_NODE: &str = "v0.35.0";

async fn project_with_group(server: &Server, node: Uuid) -> (Uuid, Uuid) {
    let owner = sqlx::query_scalar::<_, Uuid>("select id from users limit 1").fetch_one(&server.pool).await.unwrap();
    let group = sqlx::query_scalar::<_, Uuid>("insert into groups (owner, name) values ($1, 'Backend') returning id").bind(owner).fetch_one(&server.pool).await.unwrap();
    let project = sqlx::query_scalar::<_, Uuid>("insert into projects (owner, node_id, name, path, group_id) values ($1, $2, 'app', '/work/app', $3) returning id").bind(owner).bind(node).bind(group).fetch_one(&server.pool).await.unwrap();

    (project, group)
}

async fn answer_with_two_worktrees(link: &mut NodeLink) {
    common::answer_existing_worktrees(link, json!([
        {"path": "/work/app-worktrees/feature-login", "branch": "feature/login", "head": "aaaa111"},
        {"path": "/elsewhere/app-spike", "branch": "spike", "head": "bbbb222"},
    ])).await;
}

async fn start_in_existing_worktree(server: &Server, link: &mut NodeLink, project: Uuid, path: &str) -> (u16, serde_json::Value) {
    let user = server.user.clone();
    let body = json!({"node_id": link.id, "agent": "claude", "project_id": project, "worktree_path": path});
    let starting = tokio::spawn(async move { user.json(user.post("/api/v1/conversations").json(&body)).await });

    answer_with_two_worktrees(link).await;

    starting.await.unwrap()
}

#[tokio::test]
async fn the_existing_worktrees_of_a_project_come_from_git_on_its_node() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", WORKTREE_READY_NODE).await;
    let (project, _) = project_with_group(&server, link.id).await;
    let user = server.user.clone();
    let listing = tokio::spawn(async move { user.json(user.get(&format!("/api/v1/projects/{project}/worktrees"))).await });

    answer_with_two_worktrees(&mut link).await;
    let (status, listed) = listing.await.unwrap();

    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed[1], json!({"path": "/elsewhere/app-spike", "branch": "spike", "head": "bbbb222"}));
}

#[tokio::test]
async fn a_chat_in_an_existing_worktree_has_that_cwd_and_keeps_its_project_and_group() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", WORKTREE_READY_NODE).await;
    let (project, group) = project_with_group(&server, link.id).await;

    let (status, conversation) = start_in_existing_worktree(&server, &mut link, project, "/elsewhere/app-spike/").await;
    let started_in = common::next_matching(&mut link, |message| if let ControlToNode::StartSession { cwd, .. } = message { Some(cwd.clone()) } else { None }).await;

    assert_eq!(status, 201, "{conversation}");
    assert_eq!(started_in, "/elsewhere/app-spike");
    assert_eq!((conversation["cwd"].clone(), conversation["branch"].clone()), (json!("/elsewhere/app-spike"), json!("spike")));
    assert_eq!((conversation["project_id"].clone(), conversation["group_id"].clone()), (json!(project), json!(group)));
}

#[tokio::test]
async fn two_chats_can_share_an_existing_worktree_as_they_share_a_checkout() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", WORKTREE_READY_NODE).await;
    let (project, _) = project_with_group(&server, link.id).await;

    let (first_status, first) = start_in_existing_worktree(&server, &mut link, project, "/work/app-worktrees/feature-login").await;
    let (second_status, second) = start_in_existing_worktree(&server, &mut link, project, "/work/app-worktrees/feature-login").await;

    assert_eq!((first_status, second_status), (201, 201), "{first} {second}");
    assert_eq!(first["cwd"], second["cwd"]);
    assert_ne!(first["id"], second["id"]);
}

#[tokio::test]
async fn a_path_that_is_not_a_worktree_of_the_project_is_refused() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", WORKTREE_READY_NODE).await;
    let (project, _) = project_with_group(&server, link.id).await;

    let (status, refused) = start_in_existing_worktree(&server, &mut link, project, "/home/sam/private").await;

    assert_eq!((status, refused["error"].clone()), (400, json!("worktree_not_found")), "{refused}");
    assert!(refused["message"].as_str().unwrap().contains("/home/sam/private is not a worktree of app"), "{refused}");
    assert_eq!(sqlx::query_scalar::<_, i64>("select count(*) from conversations").fetch_one(&server.pool).await.unwrap(), 0);
}

#[tokio::test]
async fn an_existing_worktree_needs_its_project_its_node_and_no_new_branch() {
    let server = Server::start().await;
    let link = server.online_node_as("laptop", WORKTREE_READY_NODE).await;
    let (project, _) = project_with_group(&server, link.id).await;
    let path = "/work/app-worktrees/feature-login";

    let (status, without_project) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": path, "worktree_path": path}))).await;
    assert_eq!((status, without_project["error"].clone()), (400, json!("project_required")), "{without_project}");

    let (status, with_branch) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "project_id": project, "branch": "topic", "worktree_path": path}))).await;
    assert_eq!((status, with_branch["error"].clone()), (400, json!("worktree_or_branch")), "{with_branch}");

    let (status, any_node) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": mycelium_proto::routing::ANY_NODE, "agent": "claude", "project_id": project, "worktree_path": path}))).await;
    assert_eq!((status, any_node["error"].clone()), (400, json!("node_required")), "{any_node}");
}

#[tokio::test]
async fn an_outdated_node_says_it_needs_updating_for_existing_worktrees() {
    let server = Server::start().await;
    let link = server.online_node_as("laptop", "v0.34.12").await;
    let (project, _) = project_with_group(&server, link.id).await;

    let (status, refused) = server.user.json(server.user.get(&format!("/api/v1/projects/{project}/worktrees"))).await;

    assert_eq!((status, refused["error"].clone()), (409, json!("node_outdated")), "{refused}");
    assert!(refused["message"].as_str().unwrap().contains("laptop needs Mycelium v0.34.13 or newer"), "{refused}");
}

#[tokio::test]
async fn a_model_the_agent_refuses_leaves_a_notice_and_puts_the_real_model_back() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;
    sqlx::query("update conversations set model = 'opus-legacy' where id = $1").bind(id).execute(&server.pool).await.unwrap();
    let message = "The agent could not switch to the model opus-legacy: Unknown model. Pick another model.";

    link.send(NodeToControl::SessionNotice { conversation_id: id, seq: 4, setting: "model".into(), requested: "opus-legacy".into(), current: Some("sonnet".into()), message: message.into() }).await;

    common::eventually("the notice to be stored", || async { server.events(id).await.iter().any(|event| event["kind"] == "session_notice" && event["payload"]["message"] == message).then_some(()) }).await;
    common::eventually("the model to go back", || async { (server.conversation(id).await["model"] == "sonnet").then_some(()) }).await;
    assert_ne!(status_of(&server, id).await, "failed");
}

#[tokio::test]
async fn diverged_session_copies_leave_a_notice() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;

    link.send(NodeToControl::TranscriptsDiverged { conversation_id: id }).await;

    common::eventually("the notice to be stored", || async { server.events(id).await.iter().any(|event| event["kind"] == "session_notice" && event["payload"]["message"].as_str().is_some_and(|message| message.contains("two copies of its session"))).then_some(()) }).await;
}

#[tokio::test]
async fn a_resumed_session_on_another_model_is_changed_back_without_stopping_the_message_it_was_resumed_for() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "end_turn".into(), usage: None }).await;
    common::eventually("the turn to end", || async { (status_of(&server, id).await != "working").then_some(()) }).await;
    sqlx::query("update conversations set model = 'fable' where id = $1").bind(id).execute(&server.pool).await.unwrap();
    link.send(NodeToControl::SessionClosed { conversation_id: id }).await;
    common::eventually("the session to close", || async {
        let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;

        nodes.as_array().unwrap().iter().all(|node| node["sessions"].as_array().is_none_or(|sessions| !sessions.contains(&json!(id)))).then_some(())
    }).await;

    assert_eq!(prompt(&server, id, "second").await, 204);
    match link.next().await {
        ControlToNode::StartSession { model, .. } => assert_eq!(model.as_deref(), Some("fable")),
        other => panic!("expected start_session, got {other:?}"),
    }
    link.expect_prompt().await;
    let models = json!({"currentModelId": "sonnet", "availableModels": [{"modelId": "sonnet", "name": "Sonnet"}, {"modelId": "fable", "name": "Fable"}]});
    link.send(NodeToControl::SessionStarted { conversation_id: id, acp_session_id: "acp-1".into(), modes: None, models: Some(models), config_options: None }).await;

    match link.next().await {
        ControlToNode::SetConfig { model, .. } => assert_eq!(model.as_deref(), Some("fable")),
        other => panic!("expected set_config, got {other:?}"),
    }
}

#[tokio::test]
async fn an_agent_that_offers_models_as_a_setting_is_asked_again_for_the_chosen_model_when_it_starts_on_another() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let (_, created) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "model": "sonnet"}))).await;
    let id: Uuid = created["id"].as_str().unwrap().parse().unwrap();
    link.expect_start_session().await;

    let options = json!([{"id": "model", "category": "model", "currentValue": "opus", "options": [{"value": "opus", "name": "Opus"}, {"value": "sonnet", "name": "Sonnet"}]}]);
    link.send(NodeToControl::SessionStarted { conversation_id: id, acp_session_id: "acp-1".into(), modes: None, models: None, config_options: Some(options) }).await;

    match link.next().await {
        ControlToNode::SetConfig { model, .. } => assert_eq!(model.as_deref(), Some("sonnet")),
        other => panic!("expected set_config, got {other:?}"),
    }
}

#[tokio::test]
async fn a_chat_closed_to_make_room_is_told_only_when_background_work_stopped_with_it() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let building = started_conversation(&server, &mut link, Some("build it")).await;
    link.expect_prompt().await;
    let launched = json!({"update": {"sessionUpdate": "tool_call", "toolCallId": "bash-1", "title": "cargo build", "kind": "execute", "status": "in_progress", "rawInput": {"command": "cargo build", "run_in_background": true}}});
    link.send(NodeToControl::AcpUpdate { conversation_id: building, seq: 1, update: launched }).await;
    link.send(NodeToControl::TurnEnd { conversation_id: building, seq: 2, stop_reason: "end_turn".into(), usage: None }).await;
    let idle = started_conversation(&server, &mut link, None).await;

    link.send(NodeToControl::SessionEvicted { conversation_id: idle }).await;
    link.send(NodeToControl::SessionEvicted { conversation_id: building }).await;

    common::eventually("the notice to be stored", || async { server.events(building).await.iter().any(|event| event["kind"] == "session_notice" && event["payload"]["message"].as_str().is_some_and(|message| message.contains("to make room"))).then_some(()) }).await;
    assert!(server.events(idle).await.iter().all(|event| event["kind"] != "session_notice"));
}

#[tokio::test]
async fn messages_sent_while_a_permission_request_waits_say_so_once_in_the_thread() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("Delete the build folder")).await;
    link.expect_prompt().await;
    link.send(NodeToControl::PermissionRequest { conversation_id: id, seq: 5, request_id: "s1:0".into(), request: json!({"toolCall": {"title": "rm -rf build"}, "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}]}) }).await;
    common::eventually("the request to wait", || async { (status_of(&server, id).await == "input").then_some(()) }).await;

    assert_eq!(prompt(&server, id, "also clean the cache").await, 204);
    assert_eq!(prompt(&server, id, "and the logs").await, 204);

    let notices: Vec<String> = server.events(id).await.iter().filter(|event| event["kind"] == "session_notice").map(|event| event["payload"]["message"].as_str().unwrap_or_default().to_string()).collect();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("waiting for an answer to its permission request"), "{notices:?}");
    assert_eq!(queue(&server, id).await.len(), 2);
}

async fn waiting_on_a_permission(server: &Server, link: &mut NodeLink) -> Uuid {
    let id = started_conversation(server, link, Some("Delete the build folder")).await;
    link.expect_prompt().await;
    link.send(NodeToControl::PermissionRequest {
        conversation_id: id,
        seq: 5,
        request_id: "req-1".into(),
        request: json!({"toolCall": {"title": "rm -rf build"}, "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}]}),
    })
    .await;
    common::eventually("the conversation to wait on the person", || async { (server.conversation(id).await["status"] == "input").then_some(()) }).await;

    id
}

#[tokio::test]
async fn archiving_a_conversation_that_waits_on_a_permission_frees_its_session_on_the_node() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = waiting_on_a_permission(&server, &mut link).await;

    server.user.json(server.user.patch(&format!("/api/v1/conversations/{id}")).json(&json!({"archived": true}))).await;

    common::next_matching(&mut link, |message| matches!(message, ControlToNode::CloseSession { conversation_id } if *conversation_id == id).then_some(())).await;
}

#[tokio::test]
async fn a_node_that_still_runs_an_archived_conversation_is_told_to_close_it_when_it_connects() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = waiting_on_a_permission(&server, &mut link).await;
    sqlx::query("update conversations set archived_at = now() where id = $1").bind(id).execute(&server.pool).await.unwrap();
    let (node, token) = (link.id, link.token.clone());
    drop(link);

    let mut returned = server.connect_node(node, &token).await;
    returned.hello(vec![(id, 5)]).await;

    common::next_matching(&mut returned, |message| matches!(message, ControlToNode::CloseSession { conversation_id } if *conversation_id == id).then_some(())).await;
}

#[tokio::test]
async fn a_managed_chat_drains_its_queue_automatically_when_its_turn_ends() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let manager = server.create_conversation(link.id, None).await.id;
    link.expect_start_session().await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;
    sqlx::query("update conversations set managed_by = $2 where id = $1").bind(id).bind(manager).execute(&server.pool).await.unwrap();

    assert_eq!(prompt(&server, id, "second").await, 204);
    assert_eq!(queue(&server, id).await.len(), 1, "the message waits while the turn runs");

    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 3, stop_reason: "end_turn".into(), usage: None }).await;

    assert_eq!(link.expect_prompt().await.1, "second", "the queued message goes out on turn end without Send now");
    common::eventually("the queue to empty", || async { queue(&server, id).await.is_empty().then_some(()) }).await;
    assert_eq!(status_of(&server, id).await, "working");
}

#[tokio::test]
async fn after_a_session_failure_a_scheduled_wake_up_and_a_later_message_drain_in_order_exactly_once() {
    let server = Server::start_with(|config| config.scheduler_tick = std::time::Duration::from_millis(50)).await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;

    assert_eq!(prompt(&server, id, "queued while busy").await, 204);
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: "A turn is already running".into() }).await;
    common::eventually("the conversation to fail", || async { (status_of(&server, id).await == "failed").then_some(()) }).await;
    common::eventually("the unanswered message to return to the queue", || async { (queue(&server, id).await.len() == 2).then_some(()) }).await;
    let queued = queue(&server, id).await;
    let texts: Vec<&str> = queued.iter().map(|item| item["text"].as_str().unwrap()).collect();
    assert_eq!(texts, vec!["first", "queued while busy"], "{texts:?}");

    sqlx::query("update conversations set resume_at = now() + interval '1 second' where id = $1").bind(id).execute(&server.pool).await.unwrap();

    match link.next().await {
        ControlToNode::StartSession { resume, .. } => assert_eq!(resume, None, "the stale session id was retired, the wake-up starts fresh"),
        other => panic!("expected a fresh start_session from the scheduled wake-up, got {other:?}"),
    }
    link.start_session(id, "acp-2").await;
    assert_eq!(link.expect_prompt().await.1, "first", "the wake-up delivers the returned message first");
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 5, stop_reason: "end_turn".into(), usage: None }).await;
    assert_eq!(link.expect_prompt().await.1, "queued while busy", "the next queued message goes when that turn ends");
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 7, stop_reason: "end_turn".into(), usage: None }).await;
    common::eventually("the turn to end", || async { (status_of(&server, id).await == "review").then_some(()) }).await;
    common::eventually("the queue to empty", || async { queue(&server, id).await.is_empty().then_some(()) }).await;

    assert_eq!(prompt(&server, id, "after the failure").await, 204);
    assert_eq!(link.expect_prompt().await.1, "after the failure", "a message arriving after the failure goes straight away on the idle chat");

    let events = server.events(id).await;
    assert_eq!(events.iter().filter(|event| event["kind"] == "user_message").count(), 4, "first, its redelivery, queued while busy, after the failure");
    assert_eq!(events.iter().filter(|event| event["kind"] == "user_message" && !event["payload"]["redelivery_of"].is_null()).count(), 1, "only the returned message is a redelivery");
    assert!(queue(&server, id).await.is_empty());
}

#[tokio::test]
async fn a_turn_that_ends_after_its_session_was_reported_failed_leaves_the_chat_idle_and_drains_the_queue_once() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = started_conversation(&server, &mut link, Some("first")).await;
    link.expect_prompt().await;

    assert_eq!(prompt(&server, id, "queued while busy").await, 204);
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: "The agent exited with code -1.".into() }).await;
    common::eventually("the unanswered message to return to the queue", || async { (queue(&server, id).await.len() == 2).then_some(()) }).await;
    assert_eq!(status_of(&server, id).await, "failed");

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 4, update: json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Here is the answer."}}}) }).await;
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 5, stop_reason: "end_turn".into(), usage: None }).await;

    let sent = loop {
        match link.next().await {
            ControlToNode::Prompt { text, .. } => break text,
            ControlToNode::StartSession { .. } | ControlToNode::Ack { .. } => continue,
            other => panic!("expected the queued message, got {other:?}"),
        }
    };
    assert_eq!(sent, "queued while busy", "the answered message is not sent again");
    common::eventually("the queue to empty", || async { queue(&server, id).await.is_empty().then_some(()) }).await;
    assert_eq!(status_of(&server, id).await, "working");
}
