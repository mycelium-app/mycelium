use crate::common::Server;
use crate::mcp_live_tools::session_token_from_start;
use mycelium_proto::link::{ControlToNode, NodeToControl, ResourceSample};
use serde_json::json;
use uuid::Uuid;

pub fn sample(cpu_percent: f32, memory_available_bytes: u64) -> ResourceSample {
    ResourceSample {
        at_ms: chrono::Utc::now().timestamp_millis(),
        available: true,
        cpu_percent,
        cores: 4,
        load: [0.0; 3],
        memory_total_bytes: 100,
        memory_available_bytes,
        swap_total_bytes: 0,
        swap_free_bytes: 0,
        disks: vec![],
        processes: vec![],
        ports: vec![],
        docker: None,
    }
}

async fn save_preferences(server: &Server, preferences: serde_json::Value) {
    let (status, body) = server.user.json(server.user.put("/api/v1/agent-settings").json(&json!({"node_preferences": preferences}))).await;
    assert_eq!(status, 200, "{body}");
}

async fn start_on_any_node(server: &Server) -> (u16, serde_json::Value) {
    server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": Uuid::nil(), "agent": "claude", "cwd": "/work/app"}))).await
}

#[tokio::test]
async fn any_node_starts_on_the_node_with_the_most_free_cpu_and_memory_and_says_so_in_the_thread() {
    let server = Server::start().await;
    let mut atlas = server.online_node("atlas").await;
    let mut orion = server.online_node("orion").await;
    atlas.send(NodeToControl::Resources { sample: sample(90.0, 20) }).await;
    orion.send(NodeToControl::Resources { sample: sample(10.0, 80) }).await;

    let (status, conversation) = start_on_any_node(&server).await;

    assert_eq!(status, 201, "{conversation}");
    assert_eq!(conversation["node_id"], json!(orion.id));
    orion.next().await;
    orion.expect_start_session().await;
    let (_, events) = server.user.json(server.user.get(&format!("/api/v1/conversations/{}/events", conversation["id"].as_str().unwrap()))).await;
    assert!(events.as_array().unwrap().iter().any(|event| event["payload"]["kind"] == "any_node" && event["payload"]["node_name"] == "orion"));
}

#[tokio::test]
async fn a_message_sent_before_the_agent_has_started_waits_for_it_and_does_not_start_it_twice() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let (_, conversation) = start_on_any_node(&server).await;
    session_token_from_start(&mut link).await;
    let id: Uuid = serde_json::from_value(conversation["id"].clone()).unwrap();

    let (status, body) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Water the beds"}))).await;
    link.start_session(id, "acp-garden").await;

    assert_eq!(status, 204, "{body}");
    assert_eq!(link.expect_prompt().await.1, "Water the beds");
}

#[tokio::test]
async fn any_node_follows_the_node_preferences_and_never_picks_a_node_set_to_never() {
    let server = Server::start().await;
    let mut atlas = server.online_node("atlas").await;
    let mut orion = server.online_node("orion").await;
    atlas.send(NodeToControl::Resources { sample: sample(10.0, 80) }).await;
    orion.send(NodeToControl::Resources { sample: sample(10.0, 80) }).await;

    save_preferences(&server, json!({orion.id.to_string(): "preferred"})).await;
    let (_, preferred) = start_on_any_node(&server).await;
    assert_eq!(preferred["node_id"], json!(orion.id));

    save_preferences(&server, json!({orion.id.to_string(): "never"})).await;
    let (_, avoided) = start_on_any_node(&server).await;
    assert_eq!(avoided["node_id"], json!(atlas.id));
}

#[tokio::test]
async fn any_node_says_what_to_do_when_every_node_is_set_to_never() {
    let server = Server::start().await;
    let mut willow = server.online_node("willow").await;
    willow.send(NodeToControl::Resources { sample: sample(10.0, 80) }).await;
    save_preferences(&server, json!({willow.id.to_string(): "never"})).await;

    let (status, body) = start_on_any_node(&server).await;

    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"], json!("no_node_available"));
}

#[tokio::test]
async fn the_any_node_preview_names_the_node_it_would_pick_now() {
    let server = Server::start().await;
    let mut atlas = server.online_node("atlas").await;
    atlas.send(NodeToControl::Resources { sample: sample(10.0, 80) }).await;

    let (status, pick) = server.user.json(server.user.get("/api/v1/nodes/any")).await;

    assert_eq!(status, 200, "{pick}");
    assert_eq!(pick, json!({"node_id": atlas.id, "name": "atlas"}));
}

#[tokio::test]
async fn saving_agent_settings_without_node_preferences_leaves_the_stored_ones_alone() {
    let server = Server::start().await;
    let willow = server.online_node("willow").await;
    save_preferences(&server, json!({willow.id.to_string(): "avoid"})).await;

    let (status, settings) = server.user.json(server.user.put("/api/v1/agent-settings").json(&json!({"any_model": []}))).await;

    assert_eq!(status, 200, "{settings}");
    assert_eq!(settings["node_preferences"], json!({willow.id.to_string(): "avoid"}));
}

#[tokio::test]
async fn the_any_node_preview_only_picks_nodes_holding_the_selected_project() {
    let server = Server::start().await;
    let mut atlas = server.online_node("atlas").await;
    let mut orion = server.online_node("orion").await;
    let user = server.user.clone();
    let atlas_id = atlas.id;
    let creating = tokio::spawn(async move {
        user.json(user.post("/api/v1/projects").json(&json!({"node_id": atlas_id, "path": "/work/harbour"}))).await
    });
    let request_id = match atlas.next().await {
        ControlToNode::Git { request_id, .. } => request_id,
        other => panic!("expected project registration, got {other:?}"),
    };
    atlas.send(NodeToControl::GitResult { request_id, ok: true, output: json!({"path": "/work/harbour"}), error: None }).await;
    let (status, project) = creating.await.unwrap();
    assert_eq!(status, 201, "{project}");
    atlas.send(NodeToControl::Resources { sample: sample(90.0, 20) }).await;
    orion.send(NodeToControl::Resources { sample: sample(10.0, 80) }).await;

    let (status, pick) = server.user.json(server.user.get(&format!("/api/v1/nodes/any?project_id={}", project["id"].as_str().unwrap()))).await;

    assert_eq!(status, 200, "{pick}");
    assert_eq!(pick["node_id"], json!(atlas.id));
}
