use crate::common::{NodeLink, Server, eventually, next_matching, serve};
use axum::Json;
use axum::Router;
use axum::routing::get;
use mycelium_proto::conversation::{AgentId, AgentInfo};
use mycelium_proto::link::{AgentProvider, ControlToNode, NodeToControl};
use serde_json::{Value, json};
use uuid::Uuid;

const SUBQ_KEY: &str = "placeholder-subq-key-9876";
const OTHER_KEY: &str = "placeholder-other-key-4412";

async fn provider(server: &Server, name: &str, key: &str) -> Uuid {
    let router = Router::new().route("/v1/models", get(|| async { Json(json!({"data": [{"id": "subq-savant-1.4"}]})) }));
    let base = serve(router).await;
    let (status, provider) = server.user.json(server.user.post("/api/v1/model-providers").json(&json!({"kind": "openai_compatible", "name": name, "base_url": format!("{base}/v1"), "api_key": key}))).await;
    assert_eq!(status, 201, "{provider}");

    serde_json::from_value(provider["id"].clone()).unwrap()
}

async fn choose(server: &Server, providers: &[Uuid]) -> Value {
    let (status, listed) = server.user.json(server.user.put("/api/v1/opencode/providers").json(&json!({"provider_ids": providers}))).await;
    assert_eq!(status, 200, "{listed}");

    listed
}

async fn report_opencode(link: &mut NodeLink, available: bool) {
    let agent = |agent, available| AgentInfo { agent, version: None, available, update_available: None, cli_version: None };
    link.send(NodeToControl::Agents { agents: vec![agent(AgentId::Claude, true), agent(AgentId::Opencode, available)] }).await;
}

async fn node_with_opencode(server: &Server, name: &str) -> NodeLink {
    let mut link = server.online_node(name).await;
    report_opencode(&mut link, false).await;
    eventually("the node to list OpenCode", || async {
        sqlx::query_scalar::<_, bool>("select exists (select 1 from agents where node_id = $1 and agent = 'opencode')").bind(link.id).fetch_one(&server.pool).await.unwrap().then_some(())
    })
    .await;

    link
}

async fn opencode_accounts(server: &Server, node_id: Uuid) -> Vec<String> {
    let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;
    let node = nodes.as_array().unwrap().iter().find(|node| node["id"] == json!(node_id)).unwrap().clone();

    node["logins"].as_array().unwrap().iter().filter(|login| login["agent"] == "opencode").map(|login| login["account"].as_str().unwrap().to_string()).collect()
}

async fn offered(server: &Server, link: &NodeLink, names: &[&str]) {
    eventually("the node to offer the chosen providers", || async { (opencode_accounts(server, link.id).await == names).then_some(()) }).await;
}

async fn start(server: &Server, link: &NodeLink, account: Option<&str>) -> (u16, Value) {
    server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": link.id, "agent": "opencode", "cwd": "/work/app", "account": account, "prompt": "Say hello"}))).await
}

async fn provider_sent(link: &mut NodeLink) -> (Option<AgentProvider>, String, bool) {
    next_matching(link, |message| match message {
        ControlToNode::StartSession { provider, reload, .. } => Some((provider.clone(), serde_json::to_string(message).unwrap(), *reload)),
        _ => None,
    })
    .await
}

#[tokio::test]
async fn a_provider_chosen_once_is_ready_on_every_node_and_no_key_is_shown() {
    let server = Server::start().await;
    let first = node_with_opencode(&server, "atlas").await;
    let subq = provider(&server, "SubQ", SUBQ_KEY).await;
    provider(&server, "Other", OTHER_KEY).await;

    let listed = choose(&server, &[subq]).await;
    offered(&server, &first, &["SubQ"]).await;
    let second = node_with_opencode(&server, "orion").await;
    offered(&server, &second, &["SubQ"]).await;

    let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;
    let used: Vec<&Value> = listed.as_array().unwrap().iter().filter(|provider| provider["used_by_opencode"] == true).map(|provider| &provider["name"]).collect();
    assert_eq!(used, [&json!("SubQ")]);
    assert!(nodes.to_string().contains("SubQ Savant 1.4"));
    assert!(!format!("{nodes}{listed}").contains(SUBQ_KEY));
}

#[tokio::test]
async fn a_chat_sends_its_node_only_the_key_of_its_own_provider() {
    let server = Server::start().await;
    let mut link = node_with_opencode(&server, "atlas").await;
    let chosen = [provider(&server, "Other", OTHER_KEY).await, provider(&server, "SubQ", SUBQ_KEY).await];
    choose(&server, &chosen).await;
    offered(&server, &link, &["Other", "SubQ"]).await;

    let (status, created) = start(&server, &link, Some("SubQ")).await;
    let (provider, message, _) = provider_sent(&mut link).await;

    assert_eq!(status, 201, "{created}");
    assert_eq!(provider.unwrap().key.as_deref(), Some(SUBQ_KEY));
    assert!(!message.contains(OTHER_KEY));
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
    assert!(!format!("{created}{:?}", server.events(id).await).contains(SUBQ_KEY));
}

#[tokio::test]
async fn a_provider_that_is_not_chosen_is_refused() {
    let server = Server::start().await;
    let link = node_with_opencode(&server, "atlas").await;
    let subq = provider(&server, "SubQ", SUBQ_KEY).await;
    provider(&server, "Other", OTHER_KEY).await;

    let (status, none_chosen) = start(&server, &link, None).await;
    assert_eq!((status, none_chosen["message"].as_str()), (409, Some("OpenCode has no provider to use. Choose its providers in Settings, Accounts and nodes.")));

    choose(&server, &[subq]).await;
    offered(&server, &link, &["SubQ"]).await;
    let (status, refused) = start(&server, &link, Some("Other")).await;

    assert!(status >= 400 && status < 500, "{status} {refused}");
}

#[tokio::test]
async fn a_chat_takes_up_a_changed_key_at_its_next_message() {
    let server = Server::start().await;
    let mut link = node_with_opencode(&server, "atlas").await;
    let subq = provider(&server, "SubQ", SUBQ_KEY).await;
    choose(&server, &[subq]).await;
    offered(&server, &link, &["SubQ"]).await;
    let (_, created) = start(&server, &link, Some("SubQ")).await;
    let id: Uuid = serde_json::from_value(created["id"].clone()).unwrap();
    provider_sent(&mut link).await;
    link.start_session(id, "opencode-session-1").await;
    next_matching(&mut link, |message| matches!(message, ControlToNode::Prompt { .. }).then_some(())).await;
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 1, stop_reason: "end_turn".into(), usage: None }).await;
    eventually("the turn to end", || async { (server.conversation(id).await["status"] == "review").then_some(()) }).await;

    let (status, changed) = server.user.json(server.user.patch(&format!("/api/v1/model-providers/{subq}")).json(&json!({"api_key": OTHER_KEY}))).await;
    assert_eq!(status, 200, "{changed}");
    let (status, body) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Again"}))).await;
    assert!(status < 300, "{status} {body}");
    let (provider, _, reload) = provider_sent(&mut link).await;

    assert_eq!((provider.unwrap().key.as_deref(), reload), (Some(OTHER_KEY), true));
}

#[tokio::test]
async fn a_deleted_provider_is_no_longer_offered() {
    let server = Server::start().await;
    let link = node_with_opencode(&server, "atlas").await;
    let subq = provider(&server, "SubQ", SUBQ_KEY).await;
    choose(&server, &[subq]).await;
    offered(&server, &link, &["SubQ"]).await;

    server.user.send(server.user.delete(&format!("/api/v1/model-providers/{subq}"))).await;

    offered(&server, &link, &[]).await;
}

#[tokio::test]
async fn a_node_that_does_not_know_opencode_is_not_offered_it() {
    let server = Server::start().await;
    let link = server.online_node("willow").await;
    let subq = provider(&server, "SubQ", SUBQ_KEY).await;

    choose(&server, &[subq]).await;

    assert_eq!(opencode_accounts(&server, link.id).await, Vec::<String>::new());
}
