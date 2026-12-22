use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use crate::common::{Server, eventually, next_matching, serve};
use mycelium_proto::conversation::{AgentId, AgentInfo};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use mycelium_proto::stream::StreamMessage;
use uuid::Uuid;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Published {
    release: Mutex<String>,
    claude: Mutex<String>,
    failing: AtomicBool,
    requests: AtomicUsize,
}

type Shared = Arc<Published>;

async fn release(State(published): State<Shared>) -> impl IntoResponse {
    published.requests.fetch_add(1, Ordering::SeqCst);

    if published.failing.load(Ordering::SeqCst) {
        return (StatusCode::INTERNAL_SERVER_ERROR, String::new());
    }

    (StatusCode::OK, format!("{}\n", published.release.lock().unwrap()))
}

async fn claude(State(published): State<Shared>) -> impl IntoResponse {
    if published.failing.load(Ordering::SeqCst) {
        return (StatusCode::INTERNAL_SERVER_ERROR, String::new());
    }

    (StatusCode::OK, json!({"name": "@agentclientprotocol/claude-agent-acp", "version": *published.claude.lock().unwrap()}).to_string())
}

async fn vibe() -> impl IntoResponse {
    (StatusCode::OK, json!({"info": {"name": "mistral-vibe", "version": "3.2.7"}}).to_string())
}

async fn claude_code() -> impl IntoResponse {
    (StatusCode::OK, json!({"name": "@anthropic-ai/claude-code", "version": "2.1.333"}).to_string())
}

async fn publisher(release_tag: &str, claude_version: &str) -> (Shared, String) {
    let published = Arc::new(Published { release: Mutex::new(release_tag.into()), claude: Mutex::new(claude_version.into()), failing: AtomicBool::new(false), requests: AtomicUsize::new(0) });
    let router = Router::new()
        .route("/mycelium/latest", get(release))
        .route("/registry/@agentclientprotocol/claude-agent-acp/latest", get(claude))
        .route("/registry/@anthropic-ai/claude-code/latest", get(claude_code))
        .route("/pypi/mistral-vibe/json", get(vibe))
        .with_state(published.clone());

    (published, serve(router).await)
}

async fn server_checking(base: &str, interval: Duration) -> Server {
    let base = base.to_string();

    Server::start_with(move |config| {
        config.release_url = format!("{base}/mycelium/latest");
        config.npm_registry_url = format!("{base}/registry");
        config.pypi_url = format!("{base}/pypi");
        config.version_check_interval = interval;
    })
    .await
}

async fn first_node(server: &Server) -> Value {
    let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;

    nodes[0].clone()
}

#[tokio::test]
async fn a_node_and_an_agent_behind_the_latest_release_are_listed_with_the_newer_version() {
    let (_, base) = publisher("v0.1.16", "2.2.0").await;
    let server = server_checking(&base, Duration::from_secs(3600)).await;
    server.online_node("laptop").await;

    let node = eventually("the newer versions", || async {
        let node = first_node(&server).await;

        node["update_available"].is_string().then_some(node)
    })
    .await;

    assert_eq!(node["update_available"], "v0.1.16");
    assert_eq!(node["agents"][0]["update_available"], "2.2.0");
}

#[tokio::test]
async fn a_node_and_an_agent_that_are_not_behind_list_no_newer_version() {
    let (published, base) = publisher("v0.1.0", "2.1.308").await;
    let server = server_checking(&base, Duration::from_secs(3600)).await;
    server.online_node("laptop").await;

    eventually("the release check", || async { (published.requests.load(Ordering::SeqCst) > 0).then_some(()) }).await;
    let node = first_node(&server).await;

    assert!(node.get("update_available").is_none());
    assert!(node["agents"][0].get("update_available").is_none());
}

#[tokio::test]
async fn a_failing_version_source_keeps_the_last_known_version_and_the_nodes_still_list() {
    let (published, base) = publisher("v0.1.16", "2.2.0").await;
    let server = server_checking(&base, Duration::from_millis(50)).await;
    server.online_node("laptop").await;
    eventually("the newer versions", || async { first_node(&server).await["update_available"].is_string().then_some(()) }).await;

    published.failing.store(true, Ordering::SeqCst);
    let before = published.requests.load(Ordering::SeqCst);
    eventually("a failed check", || async { (published.requests.load(Ordering::SeqCst) > before + 1).then_some(()) }).await;

    let (status, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;

    assert_eq!(status, 200);
    assert_eq!(nodes[0]["update_available"], "v0.1.16");
    assert_eq!(nodes[0]["agents"][0]["update_available"], "2.2.0");
}

#[tokio::test]
async fn a_newer_release_published_later_is_streamed_to_clients() {
    let (published, base) = publisher("v0.1.0", "2.1.308").await;
    let server = server_checking(&base, Duration::from_millis(50)).await;
    let link = server.online_node("laptop").await;
    let mut stream = server.user.stream().await;

    *published.release.lock().unwrap() = "v0.2.0".into();

    let node = stream
        .until(|message| match message {
            mycelium_proto::stream::StreamMessage::Node(node) if node.id == link.id && node.update_available.is_some() => Some(node),
            _ => None,
        })
        .await;

    assert_eq!(node.update_available.as_deref(), Some("v0.2.0"));
}

#[tokio::test]
async fn updating_an_agent_sends_the_offered_version_to_its_node_and_streams_the_progress_to_its_owner() {
    let (_, base) = publisher("v0.1.16", "2.2.0").await;
    let server = server_checking(&base, Duration::from_secs(3600)).await;
    let mut link = server.online_node("atlas").await;
    eventually("the agent update", || async { first_node(&server).await["agents"][0]["update_available"].is_string().then_some(()) }).await;
    let mut stream = server.user.stream().await;

    let (status, started) = server.user.json(server.user.post(&format!("/api/v1/nodes/{}/agents/claude/update", link.id))).await;
    assert_eq!(status, 200);
    let update_id: Uuid = started["update_id"].as_str().unwrap().parse().unwrap();

    let version = next_matching(&mut link, |message| match message {
        ControlToNode::UpdateAgent { update_id: sent, agent: AgentId::Claude, version } if *sent == update_id => Some(version.clone()),
        _ => None,
    })
    .await;
    assert_eq!(version, "2.2.0");

    link.send(NodeToControl::AgentUpdateOutput { update_id, data: "added 1 package".into() }).await;
    link.send(NodeToControl::AgentUpdateFinished { update_id, ok: true }).await;
    link.send(NodeToControl::Agents { agents: vec![AgentInfo { agent: AgentId::Claude, version: Some("2.2.0".into()), available: true, update_available: None, cli_version: None }] }).await;

    let mut streamed = Vec::new();
    while streamed.len() < 2 {
        match stream.next().await {
            StreamMessage::AgentUpdateOutput { update_id: id, data } if id == update_id => streamed.push(data),
            StreamMessage::AgentUpdateFinished { update_id: id, ok } if id == update_id => streamed.push(format!("finished {ok}")),
            _ => {}
        }
    }
    assert_eq!(streamed, ["added 1 package", "finished true"]);
    eventually("the updated version", || async { first_node(&server).await["agents"][0]["update_available"].is_null().then_some(()) }).await;
}

#[tokio::test]
async fn an_agent_that_is_already_up_to_date_is_not_updated() {
    let (_, base) = publisher("v0.1.16", "2.1.308").await;
    let server = server_checking(&base, Duration::from_secs(3600)).await;
    let link = server.online_node("atlas").await;

    let (status, refused) = server.user.json(server.user.post(&format!("/api/v1/nodes/{}/agents/claude/update", link.id))).await;

    assert_eq!((status, refused["error"].as_str()), (409, Some("agent_current")));
}

#[tokio::test]
async fn installing_an_agent_a_node_lacks_sends_the_latest_version_to_install() {
    let (_, base) = publisher("v0.1.16", "2.2.0").await;
    let server = server_checking(&base, Duration::from_millis(50)).await;
    let mut link = server.online_node("atlas").await;
    link.send(NodeToControl::Agents { agents: vec![AgentInfo { agent: AgentId::Claude, version: None, available: false, update_available: None, cli_version: None }] }).await;
    eventually("the missing agent", || async { (first_node(&server).await["agents"][0]["available"] == false).then_some(()) }).await;
    eventually("the latest version", || async { server.user.json(server.user.get("/api/v1/nodes")).await.1[0]["update_available"].is_string().then_some(()) }).await;

    let (status, started) = server.user.json(server.user.post(&format!("/api/v1/nodes/{}/agents/claude/update", link.id))).await;
    assert_eq!(status, 200, "{started}");
    let update_id: Uuid = started["update_id"].as_str().unwrap().parse().unwrap();

    let version = next_matching(&mut link, |message| match message {
        ControlToNode::UpdateAgent { update_id: sent, agent: AgentId::Claude, version } if *sent == update_id => Some(version.clone()),
        _ => None,
    })
    .await;

    assert_eq!(version, "2.2.0");
}

#[derive(Default)]
struct Hook {
    calls: Mutex<Vec<Option<String>>>,
    failures_left: AtomicUsize,
}

async fn hooked(State(hook): State<Arc<Hook>>, headers: axum::http::HeaderMap) -> StatusCode {
    hook.calls.lock().unwrap().push(headers.get("authorization").and_then(|value| value.to_str().ok()).map(str::to_string));

    if hook.failures_left.load(Ordering::SeqCst) > 0 {
        hook.failures_left.fetch_sub(1, Ordering::SeqCst);

        return StatusCode::INTERNAL_SERVER_ERROR;
    }

    StatusCode::OK
}

async fn server_with_hook(release_tag: &str, failures: usize) -> (Server, Shared, Arc<Hook>) {
    let (published, base) = publisher(release_tag, "2.1.308").await;
    let hook = Arc::new(Hook { failures_left: AtomicUsize::new(failures), ..Hook::default() });
    let hook_base = serve(Router::new().route("/v1/update", axum::routing::post(hooked)).with_state(hook.clone())).await;
    let server = Server::start_with(move |config| {
        config.release_url = format!("{base}/mycelium/latest");
        config.npm_registry_url = format!("{base}/registry");
        config.pypi_url = format!("{base}/pypi");
        config.version_check_interval = Duration::from_millis(50);
        config.update_hook_url = Some(format!("{hook_base}/v1/update"));
        config.update_hook_token = Some("hook-token-1234".into());
    })
    .await;

    (server, published, hook)
}

async fn checks_after(published: &Shared, more: usize) {
    let before = published.requests.load(Ordering::SeqCst);

    eventually("more release checks", || async { (published.requests.load(Ordering::SeqCst) >= before + more).then_some(()) }).await;
}

#[tokio::test]
async fn a_release_newer_than_the_control_plane_asks_the_update_hook_once() {
    let (_server, published, hook) = server_with_hook("v99.0.0", 0).await;

    eventually("the update hook", || async { (!hook.calls.lock().unwrap().is_empty()).then_some(()) }).await;
    checks_after(&published, 3).await;

    assert_eq!(*hook.calls.lock().unwrap(), vec![Some("Bearer hook-token-1234".to_string())]);
}

#[tokio::test]
async fn a_release_that_is_not_newer_never_asks_the_update_hook() {
    let (_server, published, hook) = server_with_hook("v0.0.1", 0).await;

    checks_after(&published, 3).await;

    assert!(hook.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_update_hook_that_failed_is_asked_again_at_the_next_check() {
    let (_server, published, hook) = server_with_hook("v99.0.0", 1).await;

    eventually("a second call", || async { (hook.calls.lock().unwrap().len() == 2).then_some(()) }).await;
    checks_after(&published, 3).await;

    assert_eq!(hook.calls.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_node_whose_claude_command_is_behind_is_updated_without_anyone_asking_and_only_once() {
    let (_, base) = publisher("v0.1.16", "2.2.0").await;
    let server = server_checking(&base, Duration::from_millis(50)).await;
    let mut link = server.online_node("atlas").await;
    let current = AgentInfo { agent: AgentId::Claude, version: Some("2.2.0".into()), available: true, update_available: None, cli_version: Some("2.0.76 (Claude Code)".into()) };

    link.send(NodeToControl::Agents { agents: vec![current.clone()] }).await;
    let (update_id, version) = next_matching(&mut link, |message| match message {
        ControlToNode::UpdateAgent { update_id, agent: AgentId::Claude, version } => Some((*update_id, version.clone())),
        _ => None,
    })
    .await;
    link.send(NodeToControl::AgentUpdateFinished { update_id, ok: true }).await;
    link.send(NodeToControl::Agents { agents: vec![current] }).await;
    let again = tokio::time::timeout(Duration::from_millis(500), next_matching(&mut link, |message| matches!(message, ControlToNode::UpdateAgent { .. }).then_some(()))).await;

    assert_eq!(version, "2.2.0");
    assert!(again.is_err(), "the same update was offered twice");
}

fn old_hello(queues_agent_updates: bool) -> NodeToControl {
    NodeToControl::Hello {
        version: "0.0.1".into(),
        hostname: "atlas".into(),
        os: "linux".into(),
        arch: "x86_64".into(),
        agents: vec![AgentInfo { agent: AgentId::Claude, version: Some("2.1.308".into()), available: true, update_available: None, cli_version: None }],
        sessions: vec![],
        kubernetes: None,
        queues_agent_updates,
    }
}

async fn offered_version(link: &mut crate::common::NodeLink) -> Option<String> {
    let offer = next_matching(link, |message| match message {
        ControlToNode::UpdateAgent { agent: AgentId::Claude, version, .. } => Some(version.clone()),
        _ => None,
    });

    tokio::time::timeout(Duration::from_millis(700), offer).await.ok()
}

async fn newer_agent_known(server: &Server) {
    eventually("the latest versions", || async { first_node(server).await["agents"][0]["update_available"].is_string().then_some(()) }).await;
}

#[tokio::test]
async fn an_agent_update_waits_until_no_node_update_is_pending() {
    let (_, base) = publisher("v0.1.16", "2.2.0").await;
    let server = server_checking(&base, Duration::from_millis(50)).await;
    let (id, token) = server.join("node", "atlas").await;
    let mut link = server.connect_node(id, &token).await;
    link.send(old_hello(true)).await;
    newer_agent_known(&server).await;

    let while_pending = offered_version(&mut link).await;
    link.send(NodeToControl::UpdateResult { ok: false, message: "This node was installed by Nix; update it through the flake".into() }).await;
    let afterwards = offered_version(&mut link).await;

    assert_eq!((while_pending, afterwards.as_deref()), (None, Some("2.2.0")));
}

#[tokio::test]
async fn a_node_that_does_not_queue_its_updates_gets_one_only_from_the_button_and_never_while_it_updates_itself() {
    let (_, base) = publisher("v0.1.16", "2.2.0").await;
    let server = server_checking(&base, Duration::from_millis(50)).await;
    let (id, token) = server.join("node", "willow").await;
    let mut link = server.connect_node(id, &token).await;
    link.send(old_hello(false)).await;
    newer_agent_known(&server).await;
    let button = || async { server.user.json(server.user.post(&format!("/api/v1/nodes/{id}/agents/claude/update"))).await };

    let (status, refused) = button().await;
    let while_pending = offered_version(&mut link).await;
    link.send(NodeToControl::UpdateResult { ok: false, message: "No build for linux riscv64".into() }).await;
    let unasked = offered_version(&mut link).await;
    let (pressed, _) = button().await;
    let asked = offered_version(&mut link).await;

    assert_eq!((status, refused["error"].as_str()), (409, Some("node_updating")));
    assert_eq!((while_pending, unasked), (None, None));
    assert_eq!((pressed, asked.as_deref()), (200, Some("2.2.0")));
}

#[tokio::test]
async fn a_claude_command_behind_is_updated_even_when_the_adapter_reports_no_version() {
    let (_, base) = publisher("v0.1.16", "2.1.308").await;
    let server = server_checking(&base, Duration::from_millis(50)).await;
    let mut link = server.online_node("willow").await;

    link.send(NodeToControl::Agents { agents: vec![AgentInfo { agent: AgentId::Claude, version: None, available: true, update_available: None, cli_version: Some("2.0.76 (Claude Code)".into()) }] }).await;

    assert_eq!(offered_version(&mut link).await.as_deref(), Some("2.1.308"));
}

#[tokio::test]
async fn a_node_with_the_codex_cli_but_no_adapter_gets_the_adapter_installed_without_anyone_asking() {
    let (_, base) = publisher("v0.1.16", "2.2.0").await;
    let server = server_checking(&base, Duration::from_millis(50)).await;
    let mut link = server.online_node("willow").await;

    link.send(NodeToControl::Agents { agents: vec![AgentInfo { agent: AgentId::Codex, version: None, available: false, update_available: None, cli_version: Some("codex-cli 0.50.0".into()) }] }).await;
    let offer = next_matching(&mut link, |message| match message {
        ControlToNode::UpdateAgent { agent: AgentId::Codex, version, .. } => Some(version.clone()),
        _ => None,
    });

    assert_eq!(tokio::time::timeout(Duration::from_millis(700), offer).await.ok().as_deref(), Some("latest"));
}

#[tokio::test]
async fn a_missing_agent_without_its_cli_is_not_installed_without_anyone_asking() {
    let (_, base) = publisher("v0.1.16", "2.2.0").await;
    let server = server_checking(&base, Duration::from_millis(50)).await;
    let mut link = server.online_node("willow").await;

    link.send(NodeToControl::Agents { agents: vec![AgentInfo { agent: AgentId::Codex, version: None, available: false, update_available: None, cli_version: None }] }).await;
    let offer = next_matching(&mut link, |message| matches!(message, ControlToNode::UpdateAgent { agent: AgentId::Codex, .. }).then_some(()));

    assert!(tokio::time::timeout(Duration::from_millis(700), offer).await.is_err());
}

#[tokio::test]
async fn an_update_that_failed_is_offered_again_after_a_wait() {
    let (_, base) = publisher("v0.1.16", "2.2.0").await;
    let address = base.clone();
    let server = Server::start_with(move |config| {
        config.release_url = format!("{address}/mycelium/latest");
        config.npm_registry_url = format!("{address}/registry");
        config.version_check_interval = Duration::from_millis(50);
        config.agent_update_retry = Duration::from_millis(300);
    })
    .await;
    let mut link = server.online_node("atlas").await;
    let failed = next_matching(&mut link, |message| match message {
        ControlToNode::UpdateAgent { update_id, .. } => Some(*update_id),
        _ => None,
    })
    .await;

    link.send(NodeToControl::AgentUpdateFinished { update_id: failed, ok: false }).await;

    assert_eq!(offered_version(&mut link).await.as_deref(), Some("2.2.0"));
}

#[tokio::test]
async fn a_node_whose_vibe_is_behind_the_latest_release_on_pypi_is_updated_without_anyone_asking() {
    let (_, base) = publisher("v0.1.16", "2.2.0").await;
    let server = server_checking(&base, Duration::from_millis(50)).await;
    let mut link = server.online_node("atlas").await;

    link.send(NodeToControl::Agents { agents: vec![AgentInfo { agent: AgentId::Vibe, version: Some("3.1.3".into()), available: true, update_available: None, cli_version: None }] }).await;
    let version = next_matching(&mut link, |message| match message {
        ControlToNode::UpdateAgent { agent: AgentId::Vibe, version, .. } => Some(version.clone()),
        _ => None,
    })
    .await;

    assert_eq!(version, "3.2.7");
}
