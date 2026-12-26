use crate::common;
use futures_util::{SinkExt, StreamExt};
use mycelium_node::agents::login_command;
use mycelium_node::config::NodeConfig;
use mycelium_node::daemon::{DaemonOptions, run_daemon};
use mycelium_node::link::{Backoff, Liveness};
use mycelium_proto::api::ModelProviderKind;
use mycelium_proto::conversation::AgentId;
use mycelium_proto::link::{AgentProvider, ControlToNode, NodeToControl};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(60);
const QUIET: Duration = Duration::from_millis(400);

enum Order {
    Send(ControlToNode),
    Drop,
}

struct Connection {
    authorization: String,
    incoming: mpsc::UnboundedReceiver<NodeToControl>,
    orders: mpsc::UnboundedSender<Order>,
}

impl Connection {
    async fn next(&mut self) -> NodeToControl {
        tokio::time::timeout(WAIT, self.incoming.recv()).await.expect("the node went quiet").expect("the node disconnected")
    }

    async fn next_matching(&mut self, wanted: impl Fn(&NodeToControl) -> bool) -> NodeToControl {
        let mut passed_over = Vec::new();
        loop {
            let message = tokio::time::timeout(WAIT, self.incoming.recv()).await.unwrap_or_else(|_| panic!("the node went quiet after these messages: {passed_over:#?}")).expect("the node disconnected");
            if wanted(&message) {
                return message;
            }

            passed_over.push(format!("{message:?}").chars().take(160).collect::<String>());
        }
    }

    async fn nothing_more(&mut self) -> Option<NodeToControl> {
        let deadline = tokio::time::Instant::now() + QUIET;
        loop {
            let message = tokio::time::timeout_at(deadline, self.incoming.recv()).await.ok().flatten()?;
            if !matches!(message, NodeToControl::EnvironmentCapability { .. } | NodeToControl::WorkingCopy { .. }) {
                return Some(message);
            }
        }
    }

    fn send(&self, message: ControlToNode) {
        let _ = self.orders.send(Order::Send(message));
    }

    fn drop_connection(&self) {
        let _ = self.orders.send(Order::Drop);
    }
}

struct ControlServer {
    url: String,
    connections: mpsc::UnboundedReceiver<Connection>,
}

impl ControlServer {
    async fn start() -> ControlServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (connections_tx, connections) = mpsc::unbounded_channel();

        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let connections_tx = connections_tx.clone();
                tokio::spawn(async move {
                    let mut authorization = String::new();
                    let callback = |request: &Request, response: Response| {
                        authorization = request.headers().get("authorization").and_then(|value| value.to_str().ok()).unwrap_or_default().to_string();

                        Ok(response)
                    };
                    let Ok(socket) = tokio_tungstenite::accept_hdr_async(stream, callback).await else {
                        return;
                    };

                    let (mut sink, mut source) = socket.split();
                    let (incoming_tx, incoming) = mpsc::unbounded_channel();
                    let (orders, mut orders_rx) = mpsc::unbounded_channel();
                    let _ = connections_tx.send(Connection { authorization, incoming, orders });

                    loop {
                        tokio::select! {
                            frame = source.next() => {
                                let Some(Ok(frame)) = frame else {
                                    return;
                                };

                                if let Message::Text(text) = frame {
                                    let message: NodeToControl = serde_json::from_str(&text).expect("a message the protocol defines");
                                    let _ = incoming_tx.send(message);
                                }
                            }
                            order = orders_rx.recv() => {
                                match order {
                                    Some(Order::Send(message)) => {
                                        sink.send(Message::text(serde_json::to_string(&message).unwrap())).await.unwrap();
                                    }
                                    Some(Order::Drop) | None => return,
                                }
                            }
                        }
                    }
                });
            }
        });

        ControlServer { url, connections }
    }

    async fn accept(&mut self) -> Connection {
        tokio::time::timeout(WAIT, self.connections.recv()).await.expect("the node never connected").unwrap()
    }
}

struct Fixture {
    root: tempfile::TempDir,
    config: NodeConfig,
    options: DaemonOptions,
}

fn fake_acp() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../node/tests/fake-acp").canonicalize().unwrap().display().to_string()
}

impl Fixture {
    fn new(control_plane: &str) -> Fixture {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("projects").join("demo")).unwrap();
        std::fs::create_dir_all(root.path().join("home")).unwrap();
        unsafe {
            std::env::set_var("XDG_DATA_HOME", root.path().join("home"));
            std::env::set_var("XDG_DATA_DIRS", root.path().join("home"));
        }

        let config = NodeConfig {
            control_plane: control_plane.to_string(),
            node_id: Uuid::from_u128(42),
            token: "secret".into(),
            state_dir: root.path().join("state"),
            projects_root: root.path().join("projects"),
            max_sessions: 4,
            kubernetes: Default::default(),
        };
        let agent = fake_acp();
        let options = DaemonOptions {
            keeper_binary: PathBuf::from(env!("CARGO_BIN_EXE_mycelium")),
            agent_commands: Arc::new(move |agent_id| if agent_id == AgentId::Claude { vec![agent.clone()] } else { vec!["/nonexistent/codex-acp".to_string()] }),
            login_commands: Arc::new(|agent, method| login_command(agent, method).map(|_| vec!["sh".into(), "-c".into(), "echo sign-in-link".into()])),
            backoff: Backoff { min: Duration::from_millis(20), max: Duration::from_millis(100) },
            liveness: Liveness::default(),
            home: root.path().join("home"),
            transcript_roots: vec![root.path().join("home").join("projects")],
            transcript_poll: Duration::from_millis(50),
            usage_endpoint: "http://127.0.0.1:9/api/oauth/usage".to_string(),
            codex_usage_endpoint: "http://127.0.0.1:9/backend-api/wham/usage".to_string(),
            vibe_billing_endpoint: "http://127.0.0.1:9/v1/billing".to_string(),
            node_releases: "http://127.0.0.1:9/dist".to_string(),
            opencode_releases: "http://127.0.0.1:9/releases".to_string(),
            codex_command: "codex-not-installed".to_string(),
        };

        Fixture { root, config, options }
    }

    fn config_file(&self) -> PathBuf {
        self.root.path().join("node.toml")
    }

    fn session_dir(&self, conversation: Uuid) -> PathBuf {
        self.config.sessions_dir().join(conversation.to_string())
    }

    fn start_daemon(&self) -> RunningDaemon {
        self.config.save(&self.config_file()).unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let (finished_tx, finished) = std::sync::mpsc::channel();

        let daemon = run_daemon(self.config.clone(), self.config_file(), self.options.clone());
        runtime.spawn(async move {
            let result = daemon.await;
            let _ = finished_tx.send(result.map_err(|error| format!("{error:#}")));
        });

        RunningDaemon { runtime: Some(runtime), finished }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        common::kill_keepers(&self.config.sessions_dir());
    }
}

struct RunningDaemon {
    runtime: Option<tokio::runtime::Runtime>,
    finished: std::sync::mpsc::Receiver<Result<(), String>>,
}

impl RunningDaemon {
    fn crash(mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }

    fn exit_result(&self) -> Result<(), String> {
        self.finished.recv_timeout(WAIT).expect("the daemon did not exit")
    }
}

impl Drop for RunningDaemon {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

fn is_hello(message: &NodeToControl) -> bool {
    matches!(message, NodeToControl::Hello { .. })
}

fn update_text(message: &NodeToControl) -> Option<String> {
    let NodeToControl::AcpUpdate { update, .. } = message else {
        return None;
    };

    update["update"]["content"]["text"].as_str().map(str::to_string)
}

fn seq_of(message: &NodeToControl) -> Option<i64> {
    match message {
        NodeToControl::AcpUpdate { seq, .. }
        | NodeToControl::PermissionRequest { seq, .. }
        | NodeToControl::TurnEnd { seq, .. }
        | NodeToControl::SessionNotice { seq, .. }
        | NodeToControl::SessionFailed { seq, .. } => Some(*seq),
        _ => None,
    }
}

async fn start_conversation(connection: &mut Connection, conversation: Uuid) {
    connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
}

fn prompt(connection: &Connection, conversation: Uuid, text: &str) {
    connection.send(ControlToNode::Prompt { conversation_id: conversation, prompt_id: Uuid::new_v4(), text: text.into(), attachments: vec![] });
}

fn journalled_prompts(fixture: &Fixture, conversation: Uuid) -> usize {
    let journal = std::fs::read_to_string(fixture.session_dir(conversation).join("journal.jsonl")).unwrap_or_default();

    journal.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).filter(|entry| entry["frame"]["method"] == "session/prompt").count()
}

async fn wait_for_file(path: &Path) {
    for _ in 0..500 {
        if path.exists() {
            return;
        }

        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    panic!("{} never appeared", path.display());
}

#[tokio::test]
async fn the_node_authenticates_and_says_hello_with_its_agents() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();

    let mut connection = control.accept().await;
    let hello = connection.next().await;

    assert_eq!(connection.authorization, "Bearer myc_node_secret");
    let NodeToControl::Hello { agents, sessions, os, .. } = hello else {
        panic!("the first message must be hello, got {hello:?}");
    };
    assert_eq!(os, std::env::consts::OS);
    assert!(sessions.is_empty());
    assert!(agents.iter().any(|agent| agent.agent == AgentId::Claude && agent.available));
    assert!(agents.iter().any(|agent| agent.agent == AgentId::Codex && !agent.available));
}

#[tokio::test]
async fn a_prompt_streams_updates_then_turn_end_and_keeps_reading_the_late_update() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(1);

    connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });
    let started = connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
    let NodeToControl::SessionStarted { acp_session_id, modes, .. } = started else {
        unreachable!();
    };
    assert_eq!(acp_session_id, "fake-session-1");
    assert!(modes.is_some());

    prompt(&connection, conversation, "hello");

    let mut texts = Vec::new();
    let mut seqs = Vec::new();
    while texts.len() < 3 {
        let message = connection.next_matching(|message| update_text(message).is_some()).await;
        texts.push(update_text(&message).unwrap());
        seqs.push(seq_of(&message).unwrap());
    }
    assert_eq!(texts, ["one", "two", "three"]);

    let turn_end = connection.next_matching(|message| matches!(message, NodeToControl::TurnEnd { .. })).await;
    assert!(matches!(&turn_end, NodeToControl::TurnEnd { stop_reason, .. } if stop_reason == "end_turn"));
    seqs.push(seq_of(&turn_end).unwrap());

    let late = connection.next_matching(|message| update_text(message).is_some()).await;
    assert_eq!(update_text(&late).unwrap(), "late");
    seqs.push(seq_of(&late).unwrap());

    assert!(seqs.windows(2).all(|pair| pair[0] < pair[1]), "seqs must increase: {seqs:?}");
}

#[tokio::test]
async fn claude_codex_and_vibe_start_with_the_firewalls_proxy_and_certificates() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let command = vec!["sh".to_string(), "-c".to_string(), format!("env > agent-environment; exec '{}'", fake_acp())];
    fixture.options.agent_commands = Arc::new(move |_| command.clone());
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let mut proxies = Vec::new();

    for (number, agent) in [AgentId::Claude, AgentId::Codex, AgentId::Vibe].into_iter().enumerate() {
        connection.send(ControlToNode::StartSession { conversation_id: Uuid::from_u128(60 + number as u128), agent, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![("HTTPS_PROXY".into(), "http://example.org:1".into())], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });
        connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;

        let printed = std::fs::read_to_string(fixture.root.path().join("projects/demo/agent-environment")).unwrap();
        let value = |name: &str| printed.lines().find_map(|line| line.strip_prefix(&format!("{name}="))).unwrap_or_else(|| panic!("{agent:?} has no {name}")).to_string();

        for name in ["HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy"] {
            assert!(value(name).starts_with("http://agent:") && value(name).contains("@127.0.0.1:"), "{agent:?} {name}");
        }

        for name in ["NODE_EXTRA_CA_CERTS", "SSL_CERT_FILE", "REQUESTS_CA_BUNDLE", "CURL_CA_BUNDLE"] {
            assert!(std::fs::read_to_string(value(name)).unwrap().contains("BEGIN CERTIFICATE"), "{agent:?} {name}");
        }

        assert!(value("NO_PROXY").contains("localhost"));
        proxies.push(value("HTTPS_PROXY"));
    }

    proxies.sort();
    proxies.dedup();
    assert_eq!(proxies.len(), 3);
}

#[tokio::test]
async fn a_permission_request_is_forwarded_and_the_answer_reaches_the_agent() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(2);
    start_conversation(&mut connection, conversation).await;

    prompt(&connection, conversation, "ask permission first");
    let request = connection.next_matching(|message| matches!(message, NodeToControl::PermissionRequest { .. })).await;
    let NodeToControl::PermissionRequest { request_id, request, .. } = request else {
        unreachable!();
    };
    assert_eq!(request["toolCall"]["title"], "Run ls");
    assert_eq!(request["options"][0]["optionId"], "allow");

    connection.send(ControlToNode::PermissionResponse { conversation_id: conversation, request_id, outcome: json!({"outcome": "selected", "optionId": "allow"}) });

    let after = connection.next_matching(|message| update_text(message).is_some_and(|text| text.starts_with("permission "))).await;
    assert_eq!(update_text(&after).unwrap(), "permission allow");
    connection.next_matching(|message| matches!(message, NodeToControl::TurnEnd { .. })).await;
}

#[tokio::test]
async fn cancel_stops_a_running_turn() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(3);
    start_conversation(&mut connection, conversation).await;

    prompt(&connection, conversation, "do something slow");
    connection.next_matching(|message| update_text(message).as_deref() == Some("working")).await;
    connection.send(ControlToNode::Cancel { conversation_id: conversation });

    let turn_end = connection.next_matching(|message| matches!(message, NodeToControl::TurnEnd { .. })).await;
    assert!(matches!(&turn_end, NodeToControl::TurnEnd { stop_reason, .. } if stop_reason == "cancelled"));
}

fn steer(connection: &Connection, conversation: Uuid, request_id: Uuid, text: &str) {
    connection.send(ControlToNode::Steer { conversation_id: conversation, request_id, text: text.into(), attachments: vec![] });
}

#[tokio::test]
async fn steering_injects_into_a_running_turn_without_cancelling_it() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(3);
    start_conversation(&mut connection, conversation).await;

    prompt(&connection, conversation, "do something slow");
    connection.next_matching(|message| update_text(message).as_deref() == Some("working")).await;
    let request_id = Uuid::from_u128(77);
    steer(&connection, conversation, request_id, "change course");

    connection.next_matching(|message| update_text(message).as_deref() == Some("steered: change course")).await;
    let answer = connection.next_matching(|message| matches!(message, NodeToControl::Steered { .. })).await;
    assert!(matches!(&answer, NodeToControl::Steered { request_id: answered, outcome, error: None } if *answered == request_id && outcome == "injected"));
    assert!(!matches!(connection.nothing_more().await, Some(NodeToControl::TurnEnd { .. })));
}

#[tokio::test]
async fn steering_an_idle_session_asks_the_host_to_send_a_normal_prompt() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(3);
    start_conversation(&mut connection, conversation).await;

    steer(&connection, conversation, Uuid::from_u128(78), "hello");

    let answer = connection.next_matching(|message| matches!(message, NodeToControl::Steered { .. })).await;
    assert!(matches!(&answer, NodeToControl::Steered { outcome, .. } if outcome == "prompt_required"));
}

#[tokio::test]
async fn steering_an_agent_without_the_extension_is_unsupported_and_leaves_the_turn_running() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let agent = fake_acp();
    fixture.options.agent_commands = Arc::new(move |_| vec![agent.clone(), "--no-steering".to_string()]);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(3);
    start_conversation(&mut connection, conversation).await;

    prompt(&connection, conversation, "do something slow");
    connection.next_matching(|message| update_text(message).as_deref() == Some("working")).await;
    steer(&connection, conversation, Uuid::from_u128(79), "change course");

    let answer = connection.next_matching(|message| matches!(message, NodeToControl::Steered { .. })).await;
    assert!(matches!(&answer, NodeToControl::Steered { outcome, .. } if outcome == "unsupported"));
    assert!(!matches!(connection.nothing_more().await, Some(NodeToControl::TurnEnd { .. })));
}

#[tokio::test]
async fn steering_a_conversation_the_node_does_not_run_is_unsupported() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    steer(&connection, Uuid::from_u128(404), Uuid::from_u128(80), "hello");

    let answer = connection.next_matching(|message| matches!(message, NodeToControl::Steered { .. })).await;
    assert!(matches!(&answer, NodeToControl::Steered { outcome, .. } if outcome == "unsupported"));
}

#[tokio::test]
async fn stopping_a_conversation_the_node_does_not_run_says_its_agent_is_not_running() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.send(ControlToNode::Cancel { conversation_id: Uuid::from_u128(405) });

    let failed = connection.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. })).await;
    assert!(matches!(&failed, NodeToControl::SessionFailed { conversation_id, message, .. } if *conversation_id == Uuid::from_u128(405) && message == "The agent for this conversation is not running on this node."));
}

#[tokio::test]
async fn stopping_a_conversation_whose_keeper_was_killed_says_its_agent_is_not_running() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let daemon = fixture.start_daemon();
    let mut first = control.accept().await;
    let conversation = Uuid::from_u128(33);
    start_conversation(&mut first, conversation).await;

    daemon.crash();
    let _restarted = fixture.start_daemon();
    let mut second = control.accept().await;
    second.next_matching(is_hello).await;
    common::kill_keepers(&fixture.config.sessions_dir());
    second.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. })).await;
    second.send(ControlToNode::Cancel { conversation_id: conversation });

    let failed = second.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. })).await;
    assert!(matches!(&failed, NodeToControl::SessionFailed { conversation_id, message, .. } if *conversation_id == conversation && message == "The agent for this conversation is not running on this node."));
}

#[tokio::test]
async fn stop_ends_a_turn_the_agent_is_not_running_so_the_conversation_stops_working() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(30);
    start_conversation(&mut connection, conversation).await;

    prompt(&connection, conversation, "stuck");
    connection.next_matching(|message| update_text(message).as_deref() == Some("stuck")).await;
    connection.send(ControlToNode::Cancel { conversation_id: conversation });

    let turn_end = connection.next_matching(|message| matches!(message, NodeToControl::TurnEnd { .. })).await;
    assert!(matches!(&turn_end, NodeToControl::TurnEnd { stop_reason, .. } if stop_reason == "cancelled"));
}

#[tokio::test]
async fn stop_ends_a_turn_whose_agent_ignores_it_and_keeps_streaming() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(31);
    start_conversation(&mut connection, conversation).await;

    prompt(&connection, conversation, "chatty");
    connection.next_matching(|message| update_text(message).as_deref() == Some("chatty")).await;
    connection.send(ControlToNode::Cancel { conversation_id: conversation });

    let turn_end = connection.next_matching(|message| matches!(message, NodeToControl::TurnEnd { .. })).await;
    assert!(matches!(&turn_end, NodeToControl::TurnEnd { stop_reason, .. } if stop_reason == "cancelled"));
}

#[tokio::test]
async fn a_prompt_sent_right_after_a_stopped_turn_is_not_ended_by_that_stops_timer() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(32);
    start_conversation(&mut connection, conversation).await;

    prompt(&connection, conversation, "slow first");
    connection.next_matching(|message| update_text(message).as_deref() == Some("working")).await;
    connection.send(ControlToNode::Cancel { conversation_id: conversation });
    connection.next_matching(|message| matches!(message, NodeToControl::TurnEnd { .. })).await;

    prompt(&connection, conversation, "slow second");
    connection.next_matching(|message| update_text(message).as_deref() == Some("working")).await;
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;

    let mut ended = false;

    while let Some(message) = connection.nothing_more().await {
        ended |= matches!(message, NodeToControl::TurnEnd { .. });
    }

    assert!(!ended, "the second turn was ended by the first turn's stop timer");
}

#[tokio::test]
async fn agent_requests_the_client_does_not_support_get_method_not_found() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(4);
    start_conversation(&mut connection, conversation).await;

    prompt(&connection, conversation, "readfile please");

    let reply = connection.next_matching(|message| update_text(message).is_some_and(|text| text.starts_with("fs "))).await;
    assert_eq!(update_text(&reply).unwrap(), "fs refused");
}

#[tokio::test]
async fn set_config_reaches_the_agent_as_session_set_mode() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(5);
    start_conversation(&mut connection, conversation).await;

    connection.send(ControlToNode::SetConfig { conversation_id: conversation, mode: Some("plan".into()), model: Some("ignored".into()), config: None });

    let journal_path = fixture.session_dir(conversation).join("journal.jsonl");
    let mut frames = Vec::new();
    for _ in 0..250 {
        let journal = std::fs::read_to_string(&journal_path).unwrap_or_default();
        frames = journal.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).filter(|entry| entry["frame"]["method"] == "session/set_mode").collect();
        if !frames.is_empty() {
            break;
        }

        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0]["frame"]["params"], json!({"sessionId": "fake-session-1", "modeId": "plan"}));
    let journal = std::fs::read_to_string(&journal_path).unwrap();
    assert!(!journal.contains("session/set_model"), "the fake agent advertises no models");
}

#[tokio::test]
async fn at_the_session_limit_the_least_recently_used_idle_session_is_closed_to_make_room() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    fixture.config.max_sessions = 2;
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let (first, second, third) = (Uuid::from_u128(30), Uuid::from_u128(31), Uuid::from_u128(32));
    start_conversation(&mut connection, first).await;
    start_conversation(&mut connection, second).await;
    prompt(&connection, first, "hello");
    connection.next_matching(|message| update_text(message).as_deref() == Some("late")).await;

    connection.send(ControlToNode::StartSession { conversation_id: third, agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });

    let closed = connection.next_matching(|message| matches!(message, NodeToControl::SessionClosed { .. })).await;
    assert!(matches!(closed, NodeToControl::SessionClosed { conversation_id } if conversation_id == second));
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { conversation_id, .. } if *conversation_id == third)).await;
    wait_for_file(&fixture.session_dir(second).join("exit.json")).await;
    assert!(!fixture.session_dir(first).join("exit.json").exists());
}

fn leave_a_command_running_in_the_first_session(fixture: &mut Fixture) {
    let tools = fixture.root.path().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    let adapter = tools.join("claude-agent-acp");
    std::os::unix::fs::symlink(fake_acp(), &adapter).unwrap();
    let script = format!("test -e {0} || {{ touch {0}; sh -c 'sleep 60; true' & }}; exec {1}", tools.join("started").display(), adapter.display());
    fixture.options.agent_commands = Arc::new(move |_| vec!["sh".into(), "-c".into(), script.clone()]);
}

#[tokio::test]
async fn a_node_says_which_session_has_a_command_running() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    leave_a_command_running_in_the_first_session(&mut fixture);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let (building, idle) = (Uuid::from_u128(38), Uuid::from_u128(39));
    start_conversation(&mut connection, building).await;
    start_conversation(&mut connection, idle).await;

    for (conversation_id, running) in [(building, true), (idle, false)] {
        let request_id = Uuid::new_v4();
        connection.send(ControlToNode::FindRunningCommand { request_id, conversation_id });

        let answer = connection.next_matching(|message| matches!(message, NodeToControl::RunningCommand { .. })).await;
        assert_eq!(answer, NodeToControl::RunningCommand { request_id, running });
    }
}

#[tokio::test]
async fn at_the_session_limit_a_session_with_a_background_command_is_kept_and_the_next_one_closes() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    fixture.config.max_sessions = 2;
    leave_a_command_running_in_the_first_session(&mut fixture);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let (building, idle, third) = (Uuid::from_u128(35), Uuid::from_u128(36), Uuid::from_u128(37));
    start_conversation(&mut connection, building).await;
    start_conversation(&mut connection, idle).await;

    connection.send(ControlToNode::StartSession { conversation_id: third, agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });

    let evicted = connection.next_matching(|message| matches!(message, NodeToControl::SessionEvicted { .. })).await;
    assert_eq!(evicted, NodeToControl::SessionEvicted { conversation_id: idle });
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { conversation_id, .. } if *conversation_id == third)).await;
    assert!(!fixture.session_dir(building).join("exit.json").exists());
}

#[tokio::test]
async fn at_the_session_limit_with_every_session_busy_the_new_one_is_refused_with_the_setting_to_raise() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    fixture.config.max_sessions = 1;
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let (busy, refused) = (Uuid::from_u128(33), Uuid::from_u128(34));
    start_conversation(&mut connection, busy).await;
    prompt(&connection, busy, "do something slow");
    connection.next_matching(|message| update_text(message).as_deref() == Some("working")).await;

    connection.send(ControlToNode::StartSession { conversation_id: refused, agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });

    let failed = connection.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. })).await;
    let NodeToControl::SessionFailed { message, .. } = failed else {
        unreachable!();
    };
    assert!(message.contains("every one of them is busy") && message.contains("raise max_sessions in") && message.contains("node.toml"), "{message}");
}

#[tokio::test]
async fn at_the_session_limit_with_every_session_busy_an_assistant_starts_over_the_limit() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    fixture.config.max_sessions = 1;
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let (busy, assistant) = (Uuid::from_u128(40), Uuid::from_u128(41));
    start_conversation(&mut connection, busy).await;
    prompt(&connection, busy, "do something slow");
    connection.next_matching(|message| update_text(message).as_deref() == Some("working")).await;

    connection.send(ControlToNode::StartSession { conversation_id: assistant, agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: true });

    let outcome = connection.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. }) || matches!(message, NodeToControl::SessionStarted { conversation_id, .. } if *conversation_id == assistant)).await;
    assert!(matches!(outcome, NodeToControl::SessionStarted { .. }), "{outcome:?}");
    assert!(!fixture.session_dir(busy).join("exit.json").exists());
}

#[tokio::test]
async fn at_the_session_limit_an_idle_assistant_is_kept_and_the_least_recently_used_other_session_closes() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    fixture.config.max_sessions = 2;
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let (assistant, other, third) = (Uuid::from_u128(42), Uuid::from_u128(43), Uuid::from_u128(44));
    connection.send(ControlToNode::StartSession { conversation_id: assistant, agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: true });
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { conversation_id, .. } if *conversation_id == assistant)).await;
    start_conversation(&mut connection, other).await;
    prompt(&connection, other, "hello");
    connection.next_matching(|message| update_text(message).as_deref() == Some("late")).await;

    connection.send(ControlToNode::StartSession { conversation_id: third, agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });

    let evicted = connection.next_matching(|message| matches!(message, NodeToControl::SessionEvicted { .. })).await;
    assert_eq!(evicted, NodeToControl::SessionEvicted { conversation_id: other });
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { conversation_id, .. } if *conversation_id == third)).await;
    assert!(!fixture.session_dir(assistant).join("exit.json").exists());
}

#[tokio::test]
async fn a_missing_folder_fails_the_session_with_a_reason() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(6);

    connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Claude, cwd: "nowhere".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });

    let failed = connection.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. })).await;
    let NodeToControl::SessionFailed { message, .. } = failed else {
        unreachable!();
    };
    assert!(message.contains("does not exist on this node"));
}

#[tokio::test]
async fn an_account_the_node_does_not_hold_fails_the_session_with_a_reason() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(8);

    connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: Some("nobody@example.com".into()), instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });

    let failed = connection.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. })).await;
    let NodeToControl::SessionFailed { message, .. } = failed else {
        unreachable!();
    };
    assert!(message.contains("nobody@example.com is not signed in on this node"));
}

#[tokio::test]
async fn a_claude_session_launches_with_the_valid_profile_for_a_duplicate_identity() {
    use std::os::unix::fs::PermissionsExt;

    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let accounts = fixture.config.state_dir.join("accounts/claude");

    for (profile, expires_at) in [("atlas", 1_i64), ("willow", 4102444800000)] {
        let dir = accounts.join(profile);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".claude.json"), r#"{"oauthAccount": {"emailAddress": "sam@example.com"}}"#).unwrap();
        let credentials = json!({"claudeAiOauth": {"accessToken": "placeholder", "expiresAt": expires_at}});
        std::fs::write(dir.join(".credentials.json"), credentials.to_string()).unwrap();
    }

    let script = fixture.root.path().join("claude-acp");
    std::fs::write(&script, r#"#!/bin/sh
if [ "$1" = --version ]; then
    echo "claude-acp 1.0.0"
    exit 0
fi
[ "${CLAUDE_CONFIG_DIR##*/}" = willow ] || exit 1
exec "$@"
"#).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let command = vec![script.display().to_string(), fake_acp()];
    fixture.options.agent_commands = Arc::new(move |agent| if agent == AgentId::Claude { command.clone() } else { Vec::new() });

    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation_id = Uuid::new_v4();
    connection.send(ControlToNode::StartSession { conversation_id, agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: Some("sam@example.com".into()), instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });

    let outcome = connection.next_matching(|message| matches!(message,
        NodeToControl::SessionStarted { conversation_id: id, .. } | NodeToControl::SessionFailed { conversation_id: id, .. } if *id == conversation_id
    )).await;
    assert!(matches!(outcome, NodeToControl::SessionStarted { .. }), "Claude did not start with the valid profile");
}

#[tokio::test]
async fn a_folder_outside_the_projects_root_is_refused() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    std::fs::create_dir_all(fixture.root.path().join("secrets")).unwrap();
    let outside_by_symlink = fixture.root.path().join("projects").join("link");
    std::os::unix::fs::symlink(fixture.root.path().join("secrets"), &outside_by_symlink).unwrap();
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let escapes = [fixture.root.path().join("secrets").display().to_string(), "../secrets".to_string(), "link".to_string()];

    for (index, cwd) in escapes.into_iter().enumerate() {
        let conversation = Uuid::from_u128(100 + index as u128);
        connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Claude, cwd: cwd.clone(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });

        let failed = connection.next_matching(|message| matches!(message, NodeToControl::SessionFailed { conversation_id, .. } if *conversation_id == conversation)).await;
        let NodeToControl::SessionFailed { message, .. } = failed else {
            unreachable!();
        };
        assert!(message.contains("is outside"), "{cwd} was not refused: {message}");
    }
}

#[tokio::test]
async fn an_agent_that_is_not_installed_fails_the_session() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.send(ControlToNode::StartSession { conversation_id: Uuid::from_u128(7), agent: AgentId::Codex, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });

    let failed = connection.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. })).await;
    let NodeToControl::SessionFailed { message, .. } = failed else {
        unreachable!();
    };
    assert_eq!(message, "codex is not installed on this node.");
}

#[tokio::test]
async fn closing_a_session_ends_the_agent_and_confirms_it_without_reporting_a_failure() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(8);
    start_conversation(&mut connection, conversation).await;

    connection.send(ControlToNode::CloseSession { conversation_id: conversation });

    wait_for_file(&fixture.session_dir(conversation).join("exit.json")).await;
    connection.next_matching(|message| matches!(message, NodeToControl::SessionClosed { conversation_id } if *conversation_id == conversation)).await;
    assert_eq!(connection.nothing_more().await, None);
}

#[tokio::test]
async fn a_session_started_while_the_previous_one_is_closing_replaces_it_and_takes_the_prompt() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(18);
    start_conversation(&mut connection, conversation).await;

    connection.send(ControlToNode::CloseSession { conversation_id: conversation });
    connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
    prompt(&connection, conversation, "hello");

    let reply = connection.next_matching(|message| update_text(message).is_some()).await;
    assert_eq!(update_text(&reply).unwrap(), "one");
}

#[tokio::test]
async fn a_start_for_a_session_that_is_already_running_is_answered_and_leaves_its_turn_running() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(28);
    start_conversation(&mut connection, conversation).await;
    prompt(&connection, conversation, "do something slow");
    connection.next_matching(|message| update_text(message).as_deref() == Some("working")).await;

    start_conversation(&mut connection, conversation).await;
    connection.send(ControlToNode::Cancel { conversation_id: conversation });

    let turn_end = connection.next_matching(|message| matches!(message, NodeToControl::TurnEnd { .. })).await;
    assert!(matches!(&turn_end, NodeToControl::TurnEnd { stop_reason, .. } if stop_reason == "cancelled"));
}

#[tokio::test]
async fn secrets_live_in_a_private_file_that_follows_changes_and_a_changed_start_replaces_the_session() {
    use std::os::unix::fs::PermissionsExt;

    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(19);
    let file = fixture.session_dir(conversation).join("secrets.env");
    let start = |token: &str| ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![("TOKEN".into(), token.into())], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false };

    connection.send(start("it's one"));
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "TOKEN='it'\\''s one'\n");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);

    connection.send(ControlToNode::SecretsChanged { conversation_id: conversation, env: vec![("TOKEN".into(), "two".into())] });
    prompt(&connection, conversation, "hello");
    connection.next_matching(|message| update_text(message).is_some()).await;
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "TOKEN='two'\n");

    connection.send(start("two"));
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "TOKEN='two'\n");
}

#[tokio::test]
async fn a_reload_start_closes_the_idle_session_and_resumes_it_with_the_same_session_id() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let agent = fake_acp();
    fixture.options.agent_commands = Arc::new(move |_| vec![agent.clone()]);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(19);
    connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: Some("old".into()), reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });
    let started = connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
    let NodeToControl::SessionStarted { acp_session_id, .. } = started else { panic!("expected a started session") };

    connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Claude, cwd: "demo".into(), resume: Some(acp_session_id.clone()), fork: false, account: None, instructions: Some("new".into()), reload: true, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });
    let resumed = connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
    let NodeToControl::SessionStarted { acp_session_id: resumed_id, .. } = resumed else { panic!("expected a resumed session") };
    prompt(&connection, conversation, "hello");
    let reply = connection.next_matching(|message| update_text(message).is_some()).await;

    assert_eq!(resumed_id, acp_session_id);
    assert_eq!(update_text(&reply).unwrap(), "one");
}

#[tokio::test]
async fn resuming_a_chat_whose_session_copies_have_diverged_says_so_once() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let agent = fake_acp();
    fixture.options.agent_commands = Arc::new(move |_| vec![agent.clone()]);
    let home = fixture.options.home.clone();
    let turn = |at: &str| format!("{{\"timestamp\":\"2026-10-23T{at}:00.000Z\"}}\n");
    let resumed = home.join(".claude/projects/demo");
    let missed = home.join("projects/demo");
    std::fs::create_dir_all(&resumed).unwrap();
    std::fs::create_dir_all(&missed).unwrap();
    std::fs::write(resumed.join("session-1.jsonl"), turn("10:00") + &turn("12:00")).unwrap();
    std::fs::write(missed.join("session-1.jsonl"), turn("10:00") + &turn("11:00")).unwrap();
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(19);
    let resume = |reload: bool| ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Claude, cwd: "demo".into(), resume: Some("session-1".into()), fork: false, account: None, instructions: None, reload, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false };
    let noticed_or_started = |message: &NodeToControl| matches!(message, NodeToControl::TranscriptsDiverged { .. } | NodeToControl::SessionStarted { .. });

    connection.send(resume(false));
    assert_eq!(connection.next_matching(noticed_or_started).await, NodeToControl::TranscriptsDiverged { conversation_id: conversation });
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;

    connection.send(resume(true));
    assert!(matches!(connection.next_matching(noticed_or_started).await, NodeToControl::SessionStarted { .. }));
}

#[tokio::test]
async fn a_session_started_for_another_agent_replaces_the_running_one() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let agent = fake_acp();
    fixture.options.agent_commands = Arc::new(move |_| vec![agent.clone()]);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(19);
    start_conversation(&mut connection, conversation).await;

    connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Codex, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
    prompt(&connection, conversation, "hello");

    let reply = connection.next_matching(|message| update_text(message).is_some() || matches!(message, NodeToControl::SessionClosed { .. } | NodeToControl::SessionFailed { .. })).await;
    assert_eq!(update_text(&reply).unwrap(), "one");
}

#[tokio::test]
async fn a_node_with_vibe_acp_reports_mistral_vibe_and_runs_a_conversation_with_it() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let agent = fake_acp();
    fixture.options.agent_commands = Arc::new(move |agent_id| if agent_id == AgentId::Vibe { vec![agent.clone()] } else { vec!["/nonexistent/agent-acp".to_string()] });
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let NodeToControl::Hello { agents, .. } = connection.next().await else {
        panic!("the first message must be hello");
    };
    assert!(agents.iter().any(|agent| agent.agent == AgentId::Vibe && agent.available));
    assert!(agents.iter().any(|agent| agent.agent == AgentId::Claude && !agent.available));
    let conversation = Uuid::from_u128(77);

    connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Vibe, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
    prompt(&connection, conversation, "hello");

    let reply = connection.next_matching(|message| update_text(message).is_some() || matches!(message, NodeToControl::SessionClosed { .. } | NodeToControl::SessionFailed { .. })).await;
    assert_eq!(update_text(&reply).unwrap(), "one");
}

#[tokio::test]
async fn a_node_signed_in_to_vibe_reports_its_models_before_any_session() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let agent = Path::new(env!("CARGO_MANIFEST_DIR")).join("../node/tests/fake-vibe-acp").canonicalize().unwrap().display().to_string();
    fixture.options.agent_commands = Arc::new(move |agent_id| if agent_id == AgentId::Vibe { vec![agent.clone()] } else { vec!["/nonexistent/agent-acp".to_string()] });
    std::fs::create_dir_all(fixture.options.home.join(".vibe")).unwrap();
    std::fs::write(fixture.options.home.join(".vibe").join(".env"), "MISTRAL_API_KEY=placeholder-key\n").unwrap();
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    let offered = connection.next_matching(|message| matches!(message, NodeToControl::HarnessOffered { .. })).await;

    let NodeToControl::HarnessOffered { agent, models, .. } = offered else { unreachable!() };
    let names: Vec<&str> = models.as_ref().and_then(|models| models["availableModels"].as_array()).unwrap().iter().filter_map(|model| model["name"].as_str()).collect();
    assert_eq!((agent, names), (AgentId::Vibe, vec!["Mistral Large 4", "Mistral Medium 3.5"]));
}

#[tokio::test]
async fn after_a_reconnect_only_unacknowledged_messages_are_replayed_once() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut first = control.accept().await;
    let conversation = Uuid::from_u128(9);
    start_conversation(&mut first, conversation).await;
    prompt(&first, conversation, "hello");

    let mut seqs = Vec::new();
    while seqs.len() < 5 {
        let message = first.next_matching(|message| seq_of(message).is_some()).await;
        seqs.push(seq_of(&message).unwrap());
    }

    let acked = seqs[1];
    first.send(ControlToNode::Ack { conversation_id: conversation, seq: acked });
    first.nothing_more().await;
    first.drop_connection();

    let mut second = control.accept().await;
    let hello = second.next().await;
    let NodeToControl::Hello { sessions, .. } = hello else {
        panic!("the reconnect must open with hello, got {hello:?}");
    };
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].last_seq, acked);

    let mut replayed = Vec::new();
    while replayed.len() < seqs.len() - 2 {
        let message = second.next_matching(|message| seq_of(message).is_some()).await;
        replayed.push(seq_of(&message).unwrap());
    }

    assert_eq!(replayed, seqs[2..]);
    assert!(second.nothing_more().await.is_none_or(|message| seq_of(&message).is_none()), "replay must not repeat messages");
}

#[tokio::test]
async fn updates_streamed_during_a_reconnect_arrive_after_the_ones_sent_again() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut first = control.accept().await;
    let conversation = Uuid::from_u128(11);
    start_conversation(&mut first, conversation).await;
    prompt(&first, conversation, "streaming");
    let opening = first.next_matching(|message| update_text(message).as_deref() == Some("part 0")).await;
    first.next_matching(|message| update_text(message).as_deref() == Some("part 5")).await;
    first.drop_connection();

    let mut second = control.accept().await;
    let mut received = Vec::new();

    loop {
        let message = second.next_matching(|message| seq_of(message).is_some()).await;
        received.push(seq_of(&message).unwrap());

        if matches!(message, NodeToControl::TurnEnd { .. }) {
            break;
        }
    }

    let from_the_opening: Vec<i64> = received.into_iter().filter(|seq| *seq >= seq_of(&opening).unwrap()).collect();

    assert_eq!(from_the_opening, (0..=100).map(|step| seq_of(&opening).unwrap() + step).collect::<Vec<_>>());
}

#[tokio::test]
async fn a_restarted_daemon_reattaches_to_the_live_keeper_and_can_cancel_the_turn() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let daemon = fixture.start_daemon();
    let mut first = control.accept().await;
    let conversation = Uuid::from_u128(10);
    start_conversation(&mut first, conversation).await;
    prompt(&first, conversation, "do something slow");
    let working = first.next_matching(|message| update_text(message).as_deref() == Some("working")).await;
    let working_seq = seq_of(&working).unwrap();
    first.send(ControlToNode::Ack { conversation_id: conversation, seq: working_seq });
    let acked_file = fixture.config.sessions_dir().join(conversation.to_string()).join("acked");
    let deadline = tokio::time::Instant::now() + WAIT;
    while std::fs::read_to_string(&acked_file).ok().and_then(|text| text.trim().parse::<i64>().ok()) != Some(working_seq) {
        assert!(tokio::time::Instant::now() < deadline, "the node never recorded the acknowledgement");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    daemon.crash();

    let _restarted = fixture.start_daemon();
    let mut second = control.accept().await;
    let hello = second.next_matching(is_hello).await;
    let NodeToControl::Hello { sessions, .. } = hello else {
        unreachable!();
    };
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].conversation_id, conversation);
    assert_eq!(sessions[0].last_seq, working_seq);

    second.send(ControlToNode::Cancel { conversation_id: conversation });

    let turn_end = second.next_matching(|message| matches!(message, NodeToControl::TurnEnd { .. })).await;
    assert!(matches!(&turn_end, NodeToControl::TurnEnd { stop_reason, seq, .. } if stop_reason == "cancelled" && *seq > working_seq));
}

#[tokio::test]
async fn a_restarted_daemon_replays_what_it_never_got_acknowledged() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let daemon = fixture.start_daemon();
    let mut first = control.accept().await;
    let conversation = Uuid::from_u128(11);
    start_conversation(&mut first, conversation).await;
    prompt(&first, conversation, "hello");
    first.next_matching(|message| matches!(message, NodeToControl::TurnEnd { .. })).await;

    daemon.crash();
    let _restarted = fixture.start_daemon();
    let mut second = control.accept().await;

    let started = second.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
    assert!(matches!(started, NodeToControl::SessionStarted { acp_session_id, .. } if acp_session_id == "fake-session-1"));
    let texts: Vec<String> = {
        let mut texts = Vec::new();
        while texts.len() < 3 {
            let message = second.next_matching(|message| update_text(message).is_some()).await;
            texts.push(update_text(&message).unwrap());
        }

        texts
    };
    assert_eq!(texts, ["one", "two", "three"]);
}

#[tokio::test]
async fn a_restarted_daemon_replays_what_it_never_got_acknowledged_from_a_session_that_has_ended() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let daemon = fixture.start_daemon();
    let mut first = control.accept().await;
    let conversation = Uuid::from_u128(33);
    start_conversation(&mut first, conversation).await;
    prompt(&first, conversation, "hello");
    first.next_matching(|message| update_text(message).as_deref() == Some("late")).await;

    daemon.crash();
    common::kill_keepers(&fixture.config.sessions_dir());
    let _restarted = fixture.start_daemon();
    let mut second = control.accept().await;
    let mut replayed = Vec::new();

    while replayed.last().map(String::as_str) != Some("late") {
        let message = second.next_matching(|message| update_text(message).is_some() || matches!(message, NodeToControl::TurnEnd { .. })).await;
        replayed.push(update_text(&message).unwrap_or_else(|| "turn end".to_string()));
    }

    assert_eq!(replayed, ["one", "two", "three", "turn end", "late"]);
}

#[tokio::test]
async fn a_daemon_restarted_while_a_session_is_idle_writes_and_acknowledges_a_new_prompt() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let daemon = fixture.start_daemon();
    let mut first = control.accept().await;
    let conversation = Uuid::from_u128(31);
    start_conversation(&mut first, conversation).await;
    prompt(&first, conversation, "hello");
    first.next_matching(|message| matches!(message, NodeToControl::TurnEnd { .. })).await;

    daemon.crash();
    let _restarted = fixture.start_daemon();
    let mut second = control.accept().await;
    second.next_matching(is_hello).await;
    let prompt_id = Uuid::new_v4();
    second.send(ControlToNode::Prompt { conversation_id: conversation, prompt_id, text: "again".into(), attachments: vec![] });

    let received = second.next_matching(|message| matches!(message, NodeToControl::PromptReceived { .. })).await;
    assert_eq!(received, NodeToControl::PromptReceived { conversation_id: conversation, prompt_id });

    for _ in 0..500 {
        if journalled_prompts(&fixture, conversation) == 2 {
            break;
        }

        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert_eq!(journalled_prompts(&fixture, conversation), 2);
}

#[tokio::test]
async fn a_reattached_keeper_that_is_killed_is_reported_as_an_ended_session() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let daemon = fixture.start_daemon();
    let mut first = control.accept().await;
    let conversation = Uuid::from_u128(32);
    start_conversation(&mut first, conversation).await;

    daemon.crash();
    let _restarted = fixture.start_daemon();
    let mut second = control.accept().await;
    second.next_matching(is_hello).await;
    common::kill_keepers(&fixture.config.sessions_dir());

    let failed = second.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. })).await;
    assert!(matches!(failed, NodeToControl::SessionFailed { conversation_id, .. } if conversation_id == conversation));
}

#[tokio::test]
async fn a_revoked_node_deletes_its_credential_and_exits_cleanly() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let daemon = fixture.start_daemon();
    let connection = control.accept().await;
    assert!(fixture.config_file().exists());

    connection.send(ControlToNode::Revoked);

    let result = tokio::task::spawn_blocking(move || daemon.exit_result()).await.unwrap();
    assert_eq!(result, Ok(()));
    assert!(!fixture.config_file().exists());
}

#[tokio::test]
async fn a_node_whose_control_plane_goes_silent_gives_up_on_the_link_and_reconnects() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut fixture = Fixture::new(&format!("http://{}", listener.local_addr().unwrap()));
    fixture.options.liveness = Liveness { ping_every: Duration::from_millis(50), dead_after: Duration::from_millis(400) };
    let _daemon = fixture.start_daemon();

    let (first, _) = tokio::time::timeout(WAIT, listener.accept()).await.expect("the node never connected").unwrap();
    let _silent = tokio_tungstenite::accept_async(first).await.unwrap();

    let (second, _) = tokio::time::timeout(WAIT, listener.accept()).await.expect("the node never reconnected after the silence").unwrap();
    tokio_tungstenite::accept_async(second).await.unwrap();
}

#[tokio::test]
async fn a_node_pings_the_control_plane_so_a_quiet_but_healthy_link_stays_up() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    fixture.options.liveness = Liveness { ping_every: Duration::from_millis(50), dead_after: Duration::from_millis(400) };
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    connection.next_matching(is_hello).await;

    tokio::time::sleep(Duration::from_millis(1200)).await;

    assert!(tokio::time::timeout(Duration::from_millis(300), control.connections.recv()).await.is_err(), "the node dropped a link that was answering its pings");
}

#[tokio::test]
async fn a_node_the_control_plane_rejects_with_401_deletes_its_credential_and_exits_cleanly() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fixture = Fixture::new(&format!("http://{}", listener.local_addr().unwrap()));
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buffer = [0u8; 4096];
            let _ = tokio::io::AsyncReadExt::read(&mut stream, &mut buffer).await;
            let _ = tokio::io::AsyncWriteExt::write_all(&mut stream, b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
        }
    });
    let daemon = fixture.start_daemon();
    assert!(fixture.config_file().exists());

    let result = tokio::task::spawn_blocking(move || daemon.exit_result()).await.unwrap();

    assert_eq!(result, Ok(()));
    assert!(!fixture.config_file().exists());
}

#[test]
fn killing_keepers_ends_their_whole_process_group() {
    use std::os::unix::process::CommandExt;

    let root = tempfile::tempdir().unwrap();
    let sessions = root.path().join("sessions");
    let mut keeper = std::process::Command::new("sh").args(["-c", "sleep 300 & wait", "keeper", "--dir"]).arg(sessions.join("a")).process_group(0).spawn().unwrap();
    let started = std::time::Instant::now();
    while common::keeper_pids(&sessions).is_empty() {
        assert!(started.elapsed() < WAIT, "the stand-in keeper never appeared");
        std::thread::sleep(Duration::from_millis(20));
    }

    common::kill_keepers(&sessions);

    assert!(!keeper.wait().unwrap().success());
    assert!(common::keeper_pids(&sessions).is_empty());
}

#[tokio::test]
async fn ping_is_answered_with_pong() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.send(ControlToNode::Ping);

    connection.next_matching(|message| matches!(message, NodeToControl::Pong)).await;
}

#[tokio::test]
async fn a_login_streams_its_output_and_reports_the_finish() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let login_id = Uuid::from_u128(12);

    connection.send(ControlToNode::StartLogin { login_id, agent: AgentId::Claude, method: "oauth_token".into(), account: None });

    let mut output = String::new();
    while !output.contains("sign-in-link") {
        let message = connection.next_matching(|message| matches!(message, NodeToControl::LoginOutput { .. })).await;
        let NodeToControl::LoginOutput { data, .. } = message else {
            unreachable!();
        };
        output.push_str(&data);
    }

    let finished = connection.next_matching(|message| matches!(message, NodeToControl::LoginFinished { .. })).await;
    assert_eq!(finished, NodeToControl::LoginFinished { login_id, ok: true });
    connection.next_matching(|message| matches!(message, NodeToControl::Logins { .. })).await;
}

#[tokio::test]
async fn a_named_sign_in_runs_its_command_outside_the_home_folder_with_only_its_own_config() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let home = fixture.options.home.clone();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude").join("settings.json"), r#"{"permissions": {"defaultMode": "auto"}}"#).unwrap();
    fixture.options.login_commands = Arc::new(|agent, method| {
        login_command(agent, method).map(|command| ["sh".to_string(), "-c".to_string(), r#"echo "argv=$*"; echo "cwd=$(pwd -P)"; echo "config=$CLAUDE_CONFIG_DIR"; if [ -e .claude/settings.json ]; then echo project-settings=present; else echo project-settings=absent; fi; echo done-reporting"#.to_string(), "claude".to_string()].into_iter().chain(command.into_iter().skip(1)).collect())
    });
    let accounts = fixture.config.state_dir.join("accounts").join("claude");
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let login_id = Uuid::from_u128(15);

    connection.send(ControlToNode::StartLogin { login_id, agent: AgentId::Claude, method: "oauth_token".into(), account: Some("alex@example.com".into()) });

    let mut output = String::new();
    while !output.contains("done-reporting") {
        let message = connection.next_matching(|message| matches!(message, NodeToControl::LoginOutput { .. })).await;
        let NodeToControl::LoginOutput { data, .. } = message else {
            unreachable!();
        };
        output.push_str(&data);
    }
    let account = accounts.join("alex@example.com").canonicalize().unwrap();
    let lines: Vec<&str> = output.lines().map(str::trim).collect();

    assert!(lines.contains(&"argv=auth login"), "{output}");
    assert!(lines.contains(&format!("cwd={}", account.display()).as_str()), "{output}");
    assert!(lines.contains(&format!("config={}", accounts.join("alex@example.com").display()).as_str()), "{output}");
    assert!(lines.contains(&"project-settings=absent"), "{output}");
}

#[tokio::test]
async fn a_claude_code_too_old_for_signing_in_is_refused_without_starting_it() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let old = fixture.root.path().join("bin").join("claude");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, "#!/bin/sh\nif [ \"$1\" = --version ]; then echo '2.0.76 (Claude Code)'; else echo interactive-session-started; fi\n").unwrap();
    std::fs::set_permissions(&old, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let program = old.display().to_string();
    fixture.options.login_commands = Arc::new(move |agent, method| login_command(agent, method).map(|command| std::iter::once(program.clone()).chain(command.into_iter().skip(1)).collect()));
    let account = fixture.config.state_dir.join("accounts").join("claude").join("alex@example.com");
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let login_id = Uuid::from_u128(16);

    connection.send(ControlToNode::StartLogin { login_id, agent: AgentId::Claude, method: "oauth_token".into(), account: Some("alex@example.com".into()) });

    let output = connection.next_matching(|message| matches!(message, NodeToControl::LoginOutput { .. })).await;
    let NodeToControl::LoginOutput { data, .. } = output else {
        unreachable!();
    };
    let finished = connection.next_matching(|message| matches!(message, NodeToControl::LoginFinished { .. })).await;

    assert_eq!(data.trim(), format!("Claude Code at {} is version 2.0.76, and signing in from Mycelium needs 2.1.126 or later. Update Claude Code on this node, then sign in again.", old.display()));
    assert_eq!(finished, NodeToControl::LoginFinished { login_id, ok: false });
    assert!(!account.exists());
}

#[tokio::test]
async fn removing_a_login_deletes_its_account_folder_but_never_the_agents_home_login() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let managed = fixture.config.state_dir.join("accounts").join("claude").join("account-1970");
    let home = fixture.options.home.join(".claude");
    std::fs::create_dir_all(&managed).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(fixture.options.home.join(".claude.json"), r#"{"oauthAccount": {"emailAddress": "sam@example.com"}}"#).unwrap();
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.send(ControlToNode::RemoveLogin { agent: AgentId::Claude, account: "account-1970".into() });
    connection.send(ControlToNode::RemoveLogin { agent: AgentId::Claude, account: "sam@example.com".into() });
    connection.send(ControlToNode::StartLogin { login_id: Uuid::from_u128(14), agent: AgentId::Claude, method: "carrier_pigeon".into(), account: None });
    connection.next_matching(|message| matches!(message, NodeToControl::LoginFinished { .. })).await;

    assert!(!managed.exists());
    assert!(home.exists());
}

#[tokio::test]
async fn a_login_with_an_unknown_method_is_refused_with_an_explanation() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let login_id = Uuid::from_u128(13);

    connection.send(ControlToNode::StartLogin { login_id, agent: AgentId::Claude, method: "carrier_pigeon".into(), account: None });

    let output = connection.next_matching(|message| matches!(message, NodeToControl::LoginOutput { .. })).await;
    let NodeToControl::LoginOutput { data, .. } = output else {
        unreachable!();
    };
    assert!(data.contains("carrier_pigeon"), "the explanation must name the method, got {data:?}");
    let finished = connection.next_matching(|message| matches!(message, NodeToControl::LoginFinished { .. })).await;
    assert_eq!(finished, NodeToControl::LoginFinished { login_id, ok: false });
}

#[tokio::test]
async fn repeated_refusals_for_one_conversation_use_increasing_seqs() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(14);

    let mut seqs = Vec::new();
    for _ in 0..3 {
        connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Claude, cwd: "nowhere".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });
        let failed = connection.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. })).await;
        seqs.push(seq_of(&failed).unwrap());
    }

    assert!(seqs.windows(2).all(|pair| pair[0] < pair[1]), "refusal seqs must increase, got {seqs:?}");
}

fn start_in(conversation_id: Uuid, cwd: &str) -> ControlToNode {
    ControlToNode::StartSession { conversation_id, agent: AgentId::Claude, cwd: cwd.into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false }
}

async fn next_failure(connection: &mut Connection) -> NodeToControl {
    connection.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. })).await
}

#[tokio::test]
async fn a_refused_start_is_sent_again_after_a_restart_until_it_is_acknowledged() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let daemon = fixture.start_daemon();
    let mut first = control.accept().await;
    let conversation = Uuid::from_u128(150);
    first.send(start_in(conversation, "nowhere"));
    let failed = next_failure(&mut first).await;

    daemon.crash();
    let restarted = fixture.start_daemon();
    let mut second = control.accept().await;
    let greeting = second.next_matching(is_hello).await;
    let again = next_failure(&mut second).await;
    second.send(ControlToNode::Ack { conversation_id: conversation, seq: seq_of(&failed).unwrap() });
    let unsent = fixture.config.sessions_dir().join(conversation.to_string()).join("unsent_failures.jsonl");

    for _ in 0..500 {
        if !unsent.exists() {
            break;
        }

        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    restarted.crash();
    let _third = fixture.start_daemon();
    let mut third = control.accept().await;
    let later = third.next_matching(is_hello).await;

    let NodeToControl::Hello { sessions, .. } = greeting else { unreachable!() };
    let NodeToControl::Hello { sessions: later, .. } = later else { unreachable!() };
    assert_eq!(again, failed);
    assert!(sessions.iter().any(|session| session.conversation_id == conversation && !session.live && session.failure_follows), "{sessions:?}");
    assert!(!unsent.exists() && later.iter().all(|session| !session.failure_follows), "{later:?}");
}

#[tokio::test]
async fn a_refused_start_in_a_chat_that_ran_before_is_sent_again_after_everything_older() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let daemon = fixture.start_daemon();
    let mut first = control.accept().await;
    let conversation = Uuid::from_u128(151);
    start_conversation(&mut first, conversation).await;
    prompt(&first, conversation, "hello");
    first.next_matching(|message| update_text(message).as_deref() == Some("late")).await;
    common::kill_keepers(&fixture.config.sessions_dir());
    let stopped = next_failure(&mut first).await;
    first.send(start_in(conversation, "nowhere"));
    let refused = next_failure(&mut first).await;

    daemon.crash();
    let _restarted = fixture.start_daemon();
    let mut second = control.accept().await;
    let mut replayed = Vec::new();

    while replayed.last() != seq_of(&refused).as_ref() {
        let message = second.next_matching(|message| seq_of(message).is_some()).await;
        replayed.push(seq_of(&message).unwrap());
    }

    assert!(seq_of(&refused) > seq_of(&stopped), "{refused:?} reuses the number of {stopped:?}");
    assert!(replayed.len() > 2 && replayed.windows(2).all(|pair| pair[0] < pair[1]), "{replayed:?}");
}

#[tokio::test]
async fn a_refused_start_is_reported_once_and_not_again_for_the_prompt_sent_with_it() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(15);

    connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Claude, cwd: "nowhere".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });
    prompt(&connection, conversation, "Build it");

    connection.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. })).await;
    let more = connection.nothing_more().await;
    assert!(!matches!(more, Some(NodeToControl::SessionFailed { .. })), "{more:?}");
}

#[tokio::test]
async fn a_session_started_after_a_refusal_continues_above_the_refusal_seq() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(15);

    connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Claude, cwd: "nowhere".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: false, docker: false, assistant: false });
    let failed = connection.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. })).await;
    let refused_at = seq_of(&failed).unwrap();

    start_conversation(&mut connection, conversation).await;
    prompt(&connection, conversation, "hello");
    let update = connection.next_matching(|message| update_text(message).is_some()).await;

    assert!(seq_of(&update).unwrap() > refused_at);
}

#[tokio::test]
async fn a_prompt_is_acknowledged_once_it_is_written_to_the_agent() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(16);
    let prompt_id = Uuid::new_v4();
    start_conversation(&mut connection, conversation).await;

    connection.send(ControlToNode::Prompt { conversation_id: conversation, prompt_id, text: "hello".into(), attachments: vec![] });

    let received = connection.next_matching(|message| matches!(message, NodeToControl::PromptReceived { .. })).await;
    assert_eq!(received, NodeToControl::PromptReceived { conversation_id: conversation, prompt_id });

    for _ in 0..500 {
        if journalled_prompts(&fixture, conversation) > 0 {
            break;
        }

        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert_eq!(journalled_prompts(&fixture, conversation), 1);
}

#[tokio::test]
async fn a_prompt_sent_twice_reaches_the_agent_once_and_is_acknowledged_twice() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(17);
    let prompt_id = Uuid::new_v4();
    start_conversation(&mut connection, conversation).await;

    for _ in 0..2 {
        connection.send(ControlToNode::Prompt { conversation_id: conversation, prompt_id, text: "hello".into(), attachments: vec![] });
        connection.next_matching(|message| matches!(message, NodeToControl::PromptReceived { .. })).await;
    }

    connection.next_matching(|message| matches!(message, NodeToControl::TurnEnd { .. })).await;
    assert_eq!(journalled_prompts(&fixture, conversation), 1);
}

#[tokio::test]
async fn a_prompt_received_before_a_daemon_restart_is_not_written_again_after_it() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let daemon = fixture.start_daemon();
    let mut first = control.accept().await;
    let conversation = Uuid::from_u128(18);
    let prompt_id = Uuid::new_v4();
    start_conversation(&mut first, conversation).await;
    first.send(ControlToNode::Prompt { conversation_id: conversation, prompt_id, text: "hello".into(), attachments: vec![] });
    first.next_matching(|message| matches!(message, NodeToControl::PromptReceived { .. })).await;

    daemon.crash();
    let _restarted = fixture.start_daemon();
    let mut second = control.accept().await;
    second.next_matching(is_hello).await;

    second.send(ControlToNode::Prompt { conversation_id: conversation, prompt_id, text: "hello".into(), attachments: vec![] });
    second.next_matching(|message| matches!(message, NodeToControl::PromptReceived { .. })).await;

    assert_eq!(journalled_prompts(&fixture, conversation), 1);
}

#[tokio::test]
async fn a_restarted_daemon_resumes_from_what_it_had_acknowledged_and_keeps_the_session_working() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let daemon = fixture.start_daemon();
    let mut first = control.accept().await;
    let conversation = Uuid::from_u128(19);
    start_conversation(&mut first, conversation).await;
    prompt(&first, conversation, "hello");

    let mut highest = 0;
    for _ in 0..5 {
        let message = first.next_matching(|message| seq_of(message).is_some()).await;
        highest = highest.max(seq_of(&message).unwrap());
    }
    first.send(ControlToNode::Ack { conversation_id: conversation, seq: highest });
    first.nothing_more().await;

    daemon.crash();
    let _restarted = fixture.start_daemon();
    let mut second = control.accept().await;
    let hello = second.next_matching(is_hello).await;
    let NodeToControl::Hello { sessions, .. } = hello else {
        unreachable!();
    };
    assert_eq!(sessions[0].last_seq, highest);

    prompt(&second, conversation, "again");
    let update = second.next_matching(|message| update_text(message).is_some()).await;

    assert!(seq_of(&update).unwrap() > highest);
    assert_eq!(update_text(&update).as_deref(), Some("one"));
}

#[tokio::test]
async fn transcripts_are_sent_from_the_acknowledged_offset() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let transcript = fixture.root.path().join("home").join("projects").join("demo").join("session.jsonl");
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::write(&transcript, "{\"a\":1}\n").unwrap();
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    let first = connection.next_matching(|message| matches!(message, NodeToControl::Transcript { .. })).await;
    let NodeToControl::Transcript { path, offset, data, size } = first else {
        unreachable!();
    };
    assert_eq!(offset, 0);
    assert_eq!(data, "eyJhIjoxfQo=");
    assert_eq!(size, Some(8));

    connection.send(ControlToNode::TranscriptAck { path: path.clone(), bytes: 8 });
    connection.nothing_more().await;
    std::fs::write(&transcript, "{\"a\":1}\n{\"b\":2}\n").unwrap();

    let next = connection.next_matching(|message| matches!(message, NodeToControl::Transcript { .. })).await;
    assert!(matches!(next, NodeToControl::Transcript { offset: 8, .. }));
}

#[tokio::test]
async fn pushed_instructions_are_written_for_an_installed_agent_and_the_held_version_is_reported() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.send(ControlToNode::Instructions { revision: "afad776".into(), global: Some("# Rules".into()), take_over: false });

    let held = connection.next_matching(|message| matches!(message, NodeToControl::InstructionsHeld { .. })).await;
    assert_eq!(held, NodeToControl::InstructionsHeld { revision: "afad776".into(), unmanaged: vec![] });
    let written = std::fs::read_to_string(fixture.root.path().join("home").join(".claude").join("CLAUDE.md")).unwrap();
    assert!(written.ends_with("# Rules\n"), "{written}");
    assert!(!fixture.root.path().join("home").join(".codex").exists(), "Codex is not installed here");
}

#[tokio::test]
async fn pushed_instructions_never_replace_a_file_the_person_wrote() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let own = fixture.root.path().join("home").join(".claude").join("CLAUDE.md");
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::write(&own, "My own rules\n").unwrap();
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.send(ControlToNode::Instructions { revision: "afad776".into(), global: Some("# Rules".into()), take_over: false });

    let held = connection.next_matching(|message| matches!(message, NodeToControl::InstructionsHeld { .. })).await;
    assert_eq!(held, NodeToControl::InstructionsHeld { revision: "afad776".into(), unmanaged: vec![format!("Claude Code: {}", own.display())] });
    assert_eq!(std::fs::read_to_string(&own).unwrap(), "My own rules\n");
}

#[tokio::test]
async fn a_pushed_api_token_is_saved_for_the_conversation_readable_only_by_its_owner() {
    use std::os::unix::fs::PermissionsExt;

    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(7);

    connection.send(ControlToNode::ApiToken { conversation_id: conversation, token: "myc_client_example".into() });
    let saved = connection.next_matching(|message| matches!(message, NodeToControl::ApiTokenSaved { .. })).await;

    let path = fixture.session_dir(conversation).join("api-token");
    assert_eq!(saved, NodeToControl::ApiTokenSaved { conversation_id: conversation, path: Some(path.display().to_string()) });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "myc_client_example");
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
}

#[tokio::test]
async fn a_pushed_ssh_token_is_saved_for_the_conversation_readable_only_by_its_owner() {
    use std::os::unix::fs::PermissionsExt;

    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(7);
    let request = Uuid::from_u128(8);

    connection.send(ControlToNode::SshToken { request_id: request, conversation_id: conversation, token: "myc_ssh_example".into() });
    let saved = connection.next_matching(|message| matches!(message, NodeToControl::SshTokenSaved { .. })).await;

    let path = fixture.session_dir(conversation).join(format!("ssh-token-{request}"));
    assert_eq!(saved, NodeToControl::SshTokenSaved { request_id: request, path: Some(path.display().to_string()) });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "myc_ssh_example");
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
}

const FAKE_NPM: &str = r#"#!/bin/sh
state="$FAKE_NPM_STATE"
prefix="$FAKE_NPM_GLOBAL"
specs=""
while [ $# -gt 0 ]; do
  case "$1" in
    --prefix) prefix="$2"; shift ;;
    -*|install) ;;
    *) specs="$specs $1" ;;
  esac
  shift
done
for spec in $specs; do
  version="${spec##*@}"
  package="${spec%@*}"
  [ -z "$package" ] && package="$spec" && version=latest
  program="${package##*/}"
  [ "$program" = claude-code ] && program=claude
  echo "start $program $version" >> "$state/log"
  if [ ! -w "$prefix" ] && [ -e "$prefix" ]; then echo "npm error code EACCES"; exit 1; fi
  modules="$prefix/lib/node_modules/$package"
  if [ -e "$(dirname "$modules")/.$program-k3dV0oNs" ]; then echo "npm error code ENOTEMPTY"; exit 1; fi
  rm -rf "$modules"
  mkdir -p "$modules" "$prefix/bin"
  touch "$state/installing"
  while [ -e "$state/hold" ]; do sleep 0.05; done
  if [ -e "$state/die" ]; then echo "npm error code EACCES"; exit 1; fi
  if [ -e "$state/mute" ]; then run=true; else run="\"$FAKE_ACP\" \"\$@\""; fi
  cat > "$modules/index.js" <<SCRIPT
#!/bin/sh
if [ -e "$state/old-node" ] && [ -z "\$WRAPPER_NODE" ]; then exit 1; fi
if [ "\$1" = --version ]; then echo "$version"; exit 0; fi
$run
exit \$?
SCRIPT
  chmod +x "$modules/index.js"
  ln -sf "../lib/node_modules/$package/index.js" "$prefix/bin/$program"
  echo "end $program $version" >> "$state/log"
done
"#;

struct FakeNpm {
    state: PathBuf,
    global: PathBuf,
}

impl FakeNpm {
    fn install(fixture: &mut Fixture) -> FakeNpm {
        let state = fixture.root.path().join("fake-npm");
        let global = fixture.root.path().join("global");
        let programs = fixture.root.path().join("programs");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(&programs).unwrap();
        write_program(&programs.join("npm"), FAKE_NPM);

        for program in ["claude-agent-acp", "codex-acp"] {
            let package = global.join("lib/node_modules/@agentclientprotocol").join(program);
            std::fs::create_dir_all(&package).unwrap();
            std::fs::create_dir_all(global.join("bin")).unwrap();
            write_program(&package.join("index.js"), "#!/bin/sh\necho 1.0.0\n");
            std::os::unix::fs::symlink(package.join("index.js"), global.join("bin").join(program)).unwrap();
        }

        unsafe {
            std::env::set_var("FAKE_ACP", fake_acp());
            std::env::set_var("FAKE_NPM_STATE", &state);
            std::env::set_var("FAKE_NPM_GLOBAL", &global);
            std::env::set_var("PATH", format!("{}:{}:/usr/bin:/bin", programs.display(), global.join("bin").display()));
        }

        fixture.options.agent_commands = Arc::new(|agent| vec![if agent == AgentId::Claude { "claude-agent-acp" } else if agent == AgentId::Codex { "codex-acp" } else { "/nonexistent/vibe-acp" }.to_string()]);
        fixture.options.login_commands = Arc::new(|_, _| None);

        FakeNpm { state, global }
    }

    fn set(&self, flag: &str) {
        std::fs::write(self.state.join(flag), "").unwrap();
    }

    fn clear(&self, flag: &str) {
        std::fs::remove_file(self.state.join(flag)).unwrap();
    }

    fn log(&self) -> Vec<String> {
        std::fs::read_to_string(self.state.join("log")).unwrap_or_default().lines().map(str::to_string).collect()
    }

    async fn installing(&self) {
        let installing = self.state.join("installing");

        tokio::time::timeout(WAIT, async {
            while !installing.exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("npm never started");
    }
}

fn write_program(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

fn update_of(id: u128, agent: AgentId, version: &str) -> ControlToNode {
    ControlToNode::UpdateAgent { update_id: Uuid::from_u128(id), agent, version: version.into() }
}

async fn update_finished(connection: &mut Connection) -> (u128, bool) {
    let message = connection.next_matching(|message| matches!(message, NodeToControl::AgentUpdateFinished { .. })).await;
    let NodeToControl::AgentUpdateFinished { update_id, ok } = message else {
        unreachable!();
    };

    (update_id.as_u128(), ok)
}

async fn reported_version(connection: &mut Connection, agent: AgentId) -> Option<String> {
    let message = connection.next_matching(|message| matches!(message, NodeToControl::Agents { .. })).await;
    let NodeToControl::Agents { agents } = message else {
        unreachable!();
    };

    agents.into_iter().find(|info| info.agent == agent).and_then(|info| info.version)
}

#[tokio::test]
async fn two_agent_updates_at_once_run_one_after_the_other() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let npm = FakeNpm::install(&mut fixture);
    npm.set("hold");
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.send(update_of(21, AgentId::Claude, "2.0.0"));
    connection.send(update_of(22, AgentId::Codex, "3.0.0"));
    npm.installing().await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let while_held = npm.log();
    npm.clear("hold");
    let finished = [update_finished(&mut connection).await, update_finished(&mut connection).await];

    assert_eq!(while_held, ["start claude-agent-acp 2.0.0"]);
    assert_eq!(std::fs::read_to_string(npm.global.join("lib/node_modules/@agentclientprotocol/claude-agent-acp/index.js")).unwrap(), "#!/bin/sh\necho 1.0.0\n");
    assert_eq!(finished, [(21, true), (22, true)]);
    assert_eq!(npm.log(), ["start claude-agent-acp 2.0.0", "end claude-agent-acp 2.0.0", "start codex-acp 3.0.0", "end codex-acp 3.0.0"]);
}

#[tokio::test]
async fn an_update_interrupted_mid_install_leaves_the_previous_adapter_and_the_retry_succeeds() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let npm = FakeNpm::install(&mut fixture);
    npm.set("die");
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.send(update_of(23, AgentId::Claude, "2.0.0"));
    let interrupted = update_finished(&mut connection).await;
    let kept = reported_version(&mut connection, AgentId::Claude).await;
    npm.clear("die");
    connection.send(update_of(24, AgentId::Claude, "2.0.0"));
    let retried = update_finished(&mut connection).await;
    let updated = reported_version(&mut connection, AgentId::Claude).await;

    assert_eq!((interrupted, kept.as_deref()), ((23, false), Some("1.0.0")));
    assert_eq!((retried, updated.as_deref()), ((24, true), Some("2.0.0")));
}

#[tokio::test]
async fn an_adapter_that_installs_but_does_not_answer_is_never_switched_to() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let npm = FakeNpm::install(&mut fixture);
    npm.set("mute");
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.send(update_of(25, AgentId::Claude, "2.0.0"));
    let finished = update_finished(&mut connection).await;

    assert_eq!(finished, (25, false));
    assert_eq!(reported_version(&mut connection, AgentId::Claude).await.as_deref(), Some("1.0.0"));
}

#[tokio::test]
async fn folders_left_by_an_interrupted_install_do_not_block_the_next_update() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let npm = FakeNpm::install(&mut fixture);
    let abandoned = fixture.config.state_dir.join("tools/agents/.installing-abandoned");
    std::fs::create_dir_all(npm.global.join("lib/node_modules/@agentclientprotocol/.claude-agent-acp-k3dV0oNs")).unwrap();
    std::fs::create_dir_all(abandoned.join("lib/node_modules/@agentclientprotocol/.claude-agent-acp-k3dV0oNs")).unwrap();
    std::fs::remove_file(npm.global.join("lib/node_modules/@agentclientprotocol/claude-agent-acp/index.js")).unwrap();
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.send(update_of(26, AgentId::Claude, "2.0.0"));
    let finished = update_finished(&mut connection).await;

    assert_eq!(finished, (26, true));
    assert_eq!(reported_version(&mut connection, AgentId::Claude).await.as_deref(), Some("2.0.0"));
    assert!(!abandoned.exists());
}

#[tokio::test]
async fn a_node_update_waits_for_the_running_agent_update_and_turns_away_the_ones_behind_it() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let npm = FakeNpm::install(&mut fixture);
    npm.set("hold");
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.send(update_of(27, AgentId::Claude, "2.0.0"));
    npm.installing().await;
    connection.send(update_of(28, AgentId::Codex, "3.0.0"));
    connection.send(ControlToNode::Update { releases_url: "http://127.0.0.1:9/releases".into(), version: "v999.0.0".into() });
    tokio::time::sleep(Duration::from_millis(400)).await;
    npm.clear("hold");

    let mut order = Vec::new();
    while order.len() < 3 {
        match connection.next_matching(|message| matches!(message, NodeToControl::AgentUpdateFinished { .. } | NodeToControl::UpdateResult { .. })).await {
            NodeToControl::AgentUpdateFinished { update_id, ok } => order.push(format!("agent {} {ok}", update_id.as_u128())),
            NodeToControl::UpdateResult { ok, .. } => order.push(format!("node {ok}")),
            _ => unreachable!(),
        }
    }

    assert_eq!(order, ["agent 27 true", "agent 28 false", "node false"]);
    assert_eq!(npm.log(), ["start claude-agent-acp 2.0.0", "end claude-agent-acp 2.0.0"]);
}

#[tokio::test]
async fn the_claude_command_is_updated_even_when_the_adapters_update_fails() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let npm = FakeNpm::install(&mut fixture);
    let claude = fixture.root.path().join("programs").join("claude");
    write_program(&claude, "#!/bin/sh\nif [ \"$1\" = --version ]; then cat \"$FAKE_NPM_STATE/claude-version\"; else echo '2.1.400 (Claude Code)' > \"$FAKE_NPM_STATE/claude-version\"; fi\n");
    std::fs::write(npm.state.join("claude-version"), "2.0.76 (Claude Code)\n").unwrap();
    fixture.options.login_commands = Arc::new(|agent, _| (agent == AgentId::Claude).then(|| vec!["claude".to_string(), "auth".to_string(), "login".to_string()]));
    npm.set("die");
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.send(update_of(29, AgentId::Claude, "2.0.0"));
    let finished = update_finished(&mut connection).await;

    assert_eq!(finished, (29, false));
    assert_eq!(std::fs::read_to_string(npm.state.join("claude-version")).unwrap(), "2.1.400 (Claude Code)\n");
}

#[tokio::test]
async fn a_replaced_version_a_chat_still_runs_from_is_kept_and_an_unused_one_before_the_previous_is_removed() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let _npm = FakeNpm::install(&mut fixture);
    let tools = fixture.config.state_dir.join("tools/agents");
    let kept = || {
        let mut versions: Vec<String> = std::fs::read_dir(&tools)
            .unwrap()
            .flatten()
            .filter_map(|entry| std::process::Command::new(entry.path().join("bin/claude-agent-acp")).arg("--version").output().ok())
            .map(|output| String::from_utf8(output.stdout).unwrap().trim().to_string())
            .collect();
        versions.sort();

        versions
    };
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(31);

    connection.send(update_of(32, AgentId::Claude, "2.0.0"));
    update_finished(&mut connection).await;
    start_conversation(&mut connection, conversation).await;
    for (id, version) in [(33, "3.0.0"), (34, "4.0.0"), (35, "5.0.0")] {
        connection.send(update_of(id, AgentId::Claude, version));
        assert_eq!(update_finished(&mut connection).await, (id, true));
    }
    prompt(&connection, conversation, "hello");
    let answered = connection.next_matching(|message| update_text(message).is_some()).await;

    assert_eq!(kept(), ["2.0.0", "4.0.0", "5.0.0"]);
    assert!(update_text(&answered).is_some());
}

#[tokio::test]
async fn an_npm_installed_claude_command_keeps_working_through_a_failed_update_and_the_retry_replaces_it() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let npm = FakeNpm::install(&mut fixture);
    let package = npm.global.join("lib/node_modules/@anthropic-ai/claude-code");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::create_dir_all(package.parent().unwrap().join(".claude-k3dV0oNs")).unwrap();
    write_program(&package.join("index.js"), "#!/bin/sh\necho '2.0.76 (Claude Code)'\n");
    std::os::unix::fs::symlink(package.join("index.js"), npm.global.join("bin/claude")).unwrap();
    fixture.options.login_commands = Arc::new(|agent, _| (agent == AgentId::Claude).then(|| vec!["claude".to_string(), "auth".to_string(), "login".to_string()]));
    npm.set("die");
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let claude = || String::from_utf8(std::process::Command::new(mycelium_node::agents::resolve_program("claude").unwrap()).arg("--version").output().unwrap().stdout).unwrap().trim().to_string();

    connection.send(update_of(36, AgentId::Claude, "1.0.0"));
    let failed = update_finished(&mut connection).await;
    let after_failure = claude();
    npm.clear("die");
    connection.send(update_of(37, AgentId::Claude, "1.0.0"));
    let retried = update_finished(&mut connection).await;

    assert_eq!((failed, after_failure.as_str()), ((36, false), "2.0.76 (Claude Code)"));
    assert_eq!((retried, claude().as_str()), ((37, true), "latest"));
}

async fn update_behind_a_wrapper(flags: &[&str]) -> ((u128, bool), Option<String>) {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let npm = FakeNpm::install(&mut fixture);
    let programs = fixture.root.path().join("programs");
    let node = fixture.root.path().join("versions/node/v22.14.0");
    let package = node.join("lib/node_modules/@agentclientprotocol/claude-agent-acp/dist");
    let wrapper = programs.join("claude-agent-acp");
    let wrapper_text = format!("#!/bin/sh\nexec \"{}/bin/node\" \"{}/index.js\" \"$@\"\n", node.display(), package.display());
    std::fs::create_dir_all(&package).unwrap();
    std::fs::create_dir_all(node.join("bin")).unwrap();
    write_program(&node.join("bin/node"), "#!/bin/sh\nWRAPPER_NODE=1 exec \"$@\"\n");
    write_program(&package.join("index.js"), "#!/bin/sh\necho 0.94.0\n");
    write_program(&wrapper, &wrapper_text);
    write_program(&programs.join("claude"), "#!/bin/sh\nif [ \"$1\" = --version ]; then cat \"$FAKE_NPM_STATE/claude-version\"; else echo '2.1.400 (Claude Code)' > \"$FAKE_NPM_STATE/claude-version\"; fi\n");
    std::fs::write(npm.state.join("claude-version"), "2.0.76 (Claude Code)\n").unwrap();
    std::fs::remove_file(npm.global.join("bin/claude-agent-acp")).unwrap();
    std::fs::set_permissions(&npm.global, std::os::unix::fs::PermissionsExt::from_mode(0o555)).unwrap();
    fixture.options.login_commands = Arc::new(|agent, _| (agent == AgentId::Claude).then(|| vec!["claude".to_string(), "auth".to_string(), "login".to_string()]));
    flags.iter().for_each(|flag| npm.set(flag));
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.send(update_of(38, AgentId::Claude, "2.0.0"));
    let finished = update_finished(&mut connection).await;
    let reported = reported_version(&mut connection, AgentId::Claude).await;
    let old = std::process::Command::new(&wrapper).arg("--version").output().unwrap();
    std::fs::set_permissions(&npm.global, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();

    assert_eq!((std::fs::read_to_string(&wrapper).unwrap(), old.stdout), (wrapper_text, b"0.94.0\n".to_vec()));
    assert_eq!(std::fs::read_to_string(npm.state.join("claude-version")).unwrap(), "2.1.400 (Claude Code)\n");

    (finished, reported)
}

#[tokio::test]
async fn adapters_behind_wrapper_scripts_update_where_npms_global_folder_is_not_writable() {
    assert_eq!(update_behind_a_wrapper(&[]).await, ((38, true), Some("2.0.0".to_string())));
}

#[tokio::test]
async fn a_new_adapter_the_path_node_cannot_run_starts_with_the_node_its_wrapper_names() {
    assert_eq!(update_behind_a_wrapper(&["old-node"]).await, ((38, true), Some("2.0.0".to_string())));
}

#[tokio::test]
async fn a_new_adapter_neither_node_can_run_leaves_the_wrapped_one_in_use() {
    assert_eq!(update_behind_a_wrapper(&["mute"]).await, ((38, false), Some("0.94.0".to_string())));
}

const PROVIDER_KEY: &str = "placeholder-provider-key-7431";

struct FakeProvider {
    address: String,
    keys: Arc<std::sync::Mutex<Vec<String>>>,
    routes: Arc<std::sync::Mutex<Vec<&'static str>>>,
}

fn responses_stream() -> String {
    let event = |sequence: u32, kind: &str, rest: serde_json::Value| {
        let mut data = serde_json::json!({"type": kind, "sequence_number": sequence});
        data.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());

        format!("event: {kind}\ndata: {data}\n\n")
    };
    let message = serde_json::json!({"id": "msg_1", "type": "message", "role": "assistant", "status": "completed", "content": [{"type": "output_text", "text": "the provider answered", "annotations": []}]});

    [
        event(0, "response.created", serde_json::json!({"response": {"id": "resp_1", "object": "response", "status": "in_progress", "model": "subq-savant-1.4", "output": []}})),
        ": keepalive\n\n".to_string(),
        event(1, "response.output_item.added", serde_json::json!({"output_index": 0, "item": {"id": "msg_1", "type": "message", "role": "assistant", "status": "in_progress", "content": []}})),
        event(2, "response.output_text.delta", serde_json::json!({"item_id": "msg_1", "output_index": 0, "content_index": 0, "delta": "the provider "})),
        event(3, "response.output_text.delta", serde_json::json!({"item_id": "msg_1", "output_index": 0, "content_index": 0, "delta": "answered"})),
        event(4, "response.output_item.done", serde_json::json!({"output_index": 0, "item": message})),
        event(5, "response.completed", serde_json::json!({"response": {"id": "resp_1", "object": "response", "status": "completed", "model": "subq-savant-1.4", "output": [message], "usage": {"input_tokens": 4, "output_tokens": 3, "total_tokens": 7}}})),
    ]
    .concat()
}

impl FakeProvider {
    async fn start() -> FakeProvider {
        let keys: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
        let routes: Arc<std::sync::Mutex<Vec<&'static str>>> = Arc::default();
        let answer = |route: &'static str, body: fn() -> axum::response::Response| {
            let (keys, routes) = (keys.clone(), routes.clone());

            axum::routing::post(move |headers: axum::http::HeaderMap, asked: String| {
                let key = headers["authorization"].to_str().unwrap().to_string();
                keys.lock().unwrap().push(key.clone());
                routes.lock().unwrap().push(route);

                async move {
                    match asked.contains("refuse this") {
                        true => axum::response::IntoResponse::into_response((axum::http::StatusCode::UNAUTHORIZED, format!("{key} is not a valid key"))),
                        false => body(),
                    }
                }
            })
        };
        let router = axum::Router::new()
            .route("/v1/chat/completions", answer("chat/completions", || axum::response::IntoResponse::into_response("the provider answered")))
            .route("/v1/responses", answer("responses", || axum::response::IntoResponse::into_response(([(axum::http::header::CONTENT_TYPE, "text/event-stream")], responses_stream()))));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/v1", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

        FakeProvider { address, keys, routes }
    }

    fn with_key(&self, key: &str) -> AgentProvider {
        AgentProvider { id: "mycelium-1".into(), name: "Example models".into(), kind: ModelProviderKind::OpenaiCompatible, address: self.address.clone(), models: vec!["small".into()], key: Some(key.into()) }
    }
}

fn fake_opencode() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../node/tests/fake-opencode").canonicalize().unwrap()
}

fn start_opencode(connection: &Connection, conversation: Uuid, provider: Option<AgentProvider>, reload: bool) {
    let resume = reload.then(|| "opencode-session-1".to_string());

    connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Opencode, cwd: "demo".into(), resume, fork: false, account: Some("Example models".into()), instructions: Some("Answer briefly.".into()), reload, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider, sandboxed: false, docker: false, assistant: false });
}

async fn opencode_turn(connection: &mut Connection, conversation: Uuid, text: &str) -> Vec<NodeToControl> {
    prompt(connection, conversation, text);
    let mut messages = Vec::new();

    loop {
        let message = connection.next().await;
        assert!(!matches!(message, NodeToControl::SessionFailed { .. }), "{message:?}");
        let ended = matches!(message, NodeToControl::TurnEnd { .. });
        messages.push(message);

        if ended {
            return messages;
        }
    }
}

fn files_holding(folder: &Path, text: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();

    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let kind = entry.file_type().unwrap();

        if kind.is_dir() {
            found.extend(files_holding(&entry.path(), text));
        } else if kind.is_file() && std::fs::read(entry.path()).unwrap().windows(text.len()).any(|bytes| bytes == text.as_bytes()) {
            found.push(entry.path());
        }
    }

    found
}

fn use_fake_opencode(fixture: &mut Fixture) {
    let agent = fake_opencode().display().to_string();
    fixture.options.agent_commands = Arc::new(move |id| if id == AgentId::Opencode { vec![agent.clone(), "acp".into()] } else { vec!["/nonexistent/agent-acp".into()] });
}

#[tokio::test]
async fn an_opencode_chat_reaches_its_provider_and_the_key_is_found_nowhere_on_the_node() {
    let mut control = ControlServer::start().await;
    let provider = FakeProvider::start().await;
    let mut fixture = Fixture::new(&control.url);
    use_fake_opencode(&mut fixture);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(145);

    start_opencode(&connection, conversation, Some(provider.with_key(PROVIDER_KEY)), false);
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
    let answered = opencode_turn(&mut connection, conversation, "hello").await;
    let refused = opencode_turn(&mut connection, conversation, "refuse this").await;

    let said = |messages: &[NodeToControl]| messages.iter().filter_map(update_text).collect::<Vec<_>>().join("\n");
    assert!(said(&answered).starts_with("the provider answered"), "{}", said(&answered));
    assert!(said(&answered).contains("MYCELIUM_RELAY_URL"), "the agent did not report its environment");
    assert!(said(&answered).contains("/[relay]"), "an event holds the chat's relay token");
    assert!(said(&refused).starts_with("Bearer [key] is not a valid key"), "{}", said(&refused));
    assert_eq!(*provider.keys.lock().unwrap(), vec![format!("Bearer {PROVIDER_KEY}"); 2]);
    assert!(!serde_json::to_string(&[answered, refused].concat()).unwrap().contains(PROVIDER_KEY), "an event holds the key");
    assert_eq!(files_holding(fixture.root.path(), PROVIDER_KEY), Vec::<PathBuf>::new());
}

#[tokio::test]
async fn a_subq_chat_streams_from_the_responses_route_with_its_key() {
    let mut control = ControlServer::start().await;
    let provider = FakeProvider::start().await;
    let mut fixture = Fixture::new(&control.url);
    use_fake_opencode(&mut fixture);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(149);
    let subq = AgentProvider { id: "subq".into(), name: "SubQ".into(), models: vec!["subq-savant-1.4".into()], ..provider.with_key(PROVIDER_KEY) };

    start_opencode(&connection, conversation, Some(subq), false);
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
    let answered = opencode_turn(&mut connection, conversation, "hello").await;

    let said = answered.iter().filter_map(update_text).collect::<Vec<_>>().join("\n");
    assert!(said.starts_with("the provider answered"), "{said}");
    assert_eq!((provider.routes.lock().unwrap().clone(), provider.keys.lock().unwrap().clone()), (vec!["responses"], vec![format!("Bearer {PROVIDER_KEY}")]));
}

#[tokio::test]
async fn an_opencode_session_travels_with_the_working_copy_and_resumes_where_opencode_never_held_it() {
    let mut control = ControlServer::start().await;
    let provider = FakeProvider::start().await;
    let mut fixture = Fixture::new(&control.url);
    use_fake_opencode(&mut fixture);
    let folder = fixture.root.path().join("projects").join("demo");
    let git = |arguments: &[&str]| assert!(std::process::Command::new("git").args(["-c", "user.name=Sam", "-c", "user.email=sam@example.com"]).args(arguments).current_dir(&folder).status().unwrap().success());
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "first"]);
    let held_by_opencode = fixture.root.path().join("home").join("opencode").join("fake-sessions");
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(147);

    start_opencode(&connection, conversation, Some(provider.with_key("first-placeholder")), false);
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
    prompt(&connection, conversation, "remember the atlas notes");
    connection.next_matching(|message| matches!(message, NodeToControl::TurnEnd { .. })).await;
    let copy = connection.next_matching(|message| matches!(message, NodeToControl::WorkingCopy { copy, .. } if copy.get("transcript").is_some())).await;
    std::fs::remove_dir_all(&held_by_opencode).unwrap();
    start_opencode(&connection, conversation, Some(provider.with_key("first-placeholder")), true);
    let started = connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. } | NodeToControl::SessionFailed { .. })).await;

    let NodeToControl::WorkingCopy { copy, .. } = copy else {
        unreachable!();
    };
    assert!(copy["transcript"]["path"].as_str().unwrap().ends_with("opencode-session-1.jsonl"), "{copy}");
    assert!(matches!(started, NodeToControl::SessionStarted { .. }), "{started:?}");
    assert!(std::fs::read_to_string(held_by_opencode.join("opencode-session-1.json")).unwrap().contains("remember the atlas notes"));
}

#[tokio::test]
async fn a_changed_provider_key_is_used_from_the_next_start() {
    let mut control = ControlServer::start().await;
    let provider = FakeProvider::start().await;
    let mut fixture = Fixture::new(&control.url);
    use_fake_opencode(&mut fixture);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(146);

    start_opencode(&connection, conversation, Some(provider.with_key("first-placeholder")), false);
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
    opencode_turn(&mut connection, conversation, "hello").await;
    start_opencode(&connection, conversation, Some(provider.with_key("second-placeholder")), true);
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;
    opencode_turn(&mut connection, conversation, "hello").await;

    assert_eq!(*provider.keys.lock().unwrap(), ["Bearer first-placeholder", "Bearer second-placeholder"]);
}

#[tokio::test]
async fn an_opencode_chat_whose_provider_is_not_chosen_is_refused_with_where_to_choose_it() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    use_fake_opencode(&mut fixture);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    start_opencode(&connection, Uuid::from_u128(147), None, false);
    let failed = connection.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. } | NodeToControl::SessionStarted { .. })).await;

    let NodeToControl::SessionFailed { message, .. } = failed else { panic!("the chat started") };
    assert_eq!(message, "Example models is not one of the providers OpenCode can use. Choose it in Settings, Accounts and nodes, then try again.");
}

#[tokio::test]
async fn the_first_opencode_chat_installs_it_and_a_failed_install_can_be_tried_again() {
    let mut control = ControlServer::start().await;
    let provider = FakeProvider::start().await;
    let mut fixture = Fixture::new(&control.url);
    let releases = fixture.root.path().join("releases");
    unsafe { std::env::set_var("PATH", "/usr/bin:/bin") };
    fixture.options.agent_commands = Arc::new(|agent| if agent == AgentId::Opencode { vec!["opencode".into(), "acp".into()] } else { vec!["/nonexistent/agent-acp".into()] });
    fixture.options.opencode_releases = format!("file://{}", releases.display());
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(148);

    start_opencode(&connection, conversation, Some(provider.with_key(PROVIDER_KEY)), false);
    prompt(&connection, conversation, "hello");
    let notice = connection.next_matching(|message| matches!(message, NodeToControl::SessionNotice { .. })).await;
    let failed = connection.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. })).await;

    let archive = mycelium_node::opencode::download(&releases.display().to_string(), "latest").unwrap();
    std::fs::create_dir_all(Path::new(&archive).parent().unwrap()).unwrap();
    std::fs::copy(fake_opencode(), fixture.root.path().join("opencode")).unwrap();
    assert!(std::process::Command::new("tar").args(["-czf", &archive, "-C"]).arg(fixture.root.path()).arg("opencode").status().unwrap().success());
    start_opencode(&connection, conversation, Some(provider.with_key(PROVIDER_KEY)), false);
    let messages = opencode_turn(&mut connection, conversation, "hello again").await;

    let NodeToControl::SessionNotice { setting, message, .. } = notice else { unreachable!() };
    assert_eq!((setting.as_str(), message.as_str()), ("installing", "Installing OpenCode on this node. Your message goes to it as soon as it is ready."));
    let NodeToControl::SessionFailed { message, .. } = failed else { unreachable!() };
    assert!(message.starts_with("OpenCode could not be installed on this node: "), "{message}");
    assert!(messages.iter().filter_map(update_text).any(|text| text.starts_with("the provider answered")));
    assert_eq!(files_holding(fixture.root.path(), PROVIDER_KEY), Vec::<PathBuf>::new());
}

#[tokio::test]
async fn a_finished_turn_sends_a_copy_of_the_working_tree_with_its_unsaved_changes() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let folder = fixture.root.path().join("projects").join("demo");
    let git = |arguments: &[&str]| assert!(std::process::Command::new("git").args(["-c", "user.name=Sam", "-c", "user.email=sam@example.com"]).args(arguments).current_dir(&folder).status().unwrap().success());
    git(&["init", "-q", "-b", "feature/sync"]);
    std::fs::write(folder.join("notes.txt"), "first\n").unwrap();
    git(&["add", "notes.txt"]);
    git(&["commit", "-q", "-m", "first"]);
    std::fs::write(folder.join("notes.txt"), "first\nsecond\n").unwrap();
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(1);
    start_conversation(&mut connection, conversation).await;

    prompt(&connection, conversation, "hello");
    let copy = connection.next_matching(|message| matches!(message, NodeToControl::WorkingCopy { .. })).await;

    let NodeToControl::WorkingCopy { conversation_id, copy } = copy else {
        unreachable!();
    };
    assert_eq!((conversation_id, copy["branch"].as_str(), copy["changed_files"].as_u64()), (conversation, Some("feature/sync"), Some(1)));
}


#[tokio::test]
async fn a_large_working_copy_is_sent_in_small_messages_that_make_up_the_whole_copy() {
    const LARGEST_MESSAGE: usize = 1024 * 1024;
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let folder = fixture.root.path().join("projects").join("demo");
    let git = |arguments: &[&str]| assert!(std::process::Command::new("git").args(["-c", "user.name=Sam", "-c", "user.email=sam@example.com"]).args(arguments).current_dir(&folder).status().unwrap().success());
    git(&["init", "-q", "-b", "feature/sync"]);
    std::fs::write(folder.join("notes.txt"), "first\n").unwrap();
    git(&["add", "notes.txt"]);
    git(&["commit", "-q", "-m", "first"]);
    let lines: String = (0..60_000).map(|_| format!("{}\n", Uuid::new_v4())).collect();
    std::fs::write(folder.join("notes.txt"), &lines).unwrap();
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(1);
    start_conversation(&mut connection, conversation).await;

    prompt(&connection, conversation, "hello");
    let mut whole = String::new();

    loop {
        let message = serde_json::to_value(connection.next().await).unwrap();

        if !message["type"].as_str().unwrap().starts_with("working_copy") {
            continue;
        }

        assert!(message.to_string().len() < LARGEST_MESSAGE, "one message of {} bytes", message.to_string().len());

        if message["first"] == true {
            whole.clear();
        }

        whole.push_str(message["data"].as_str().unwrap());

        if message["last"] == true {
            break;
        }
    }

    let copy: Value = serde_json::from_str(&whole).unwrap();
    assert!(whole.len() > LARGEST_MESSAGE);
    assert_eq!((copy["branch"].as_str(), copy["changed_files"].as_u64()), (Some("feature/sync"), Some(1)));
}

#[tokio::test]
async fn a_finished_turn_in_a_folder_that_is_not_a_repository_sends_a_copy_naming_the_folder() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let folder = fixture.root.path().join("projects").join("demo");
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(1);
    start_conversation(&mut connection, conversation).await;

    prompt(&connection, conversation, "hello");
    let copy = connection.next_matching(|message| matches!(message, NodeToControl::WorkingCopy { .. })).await;

    let NodeToControl::WorkingCopy { conversation_id, copy } = copy else {
        unreachable!();
    };
    assert_eq!((conversation_id, copy["path"].as_str(), copy.get("branch")), (conversation, Some(folder.to_str().unwrap()), None));
}
#[tokio::test]
async fn an_edit_between_turns_sends_a_new_copy_of_the_working_tree() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let folder = fixture.root.path().join("projects").join("demo");
    let git = |arguments: &[&str]| assert!(std::process::Command::new("git").args(["-c", "user.name=Sam", "-c", "user.email=sam@example.com"]).args(arguments).current_dir(&folder).status().unwrap().success());
    git(&["init", "-q", "-b", "feature/sync"]);
    std::fs::write(folder.join("notes.txt"), "first\n").unwrap();
    git(&["add", "notes.txt"]);
    git(&["commit", "-q", "-m", "first"]);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::from_u128(1);
    start_conversation(&mut connection, conversation).await;

    std::fs::write(folder.join("notes.txt"), "first\nedited by hand\n").unwrap();
    let copy = connection.next_matching(|message| matches!(message, NodeToControl::WorkingCopy { copy, .. } if copy["changed_files"] == 1)).await;

    assert!(matches!(copy, NodeToControl::WorkingCopy { conversation_id, .. } if conversation_id == conversation));
}

#[cfg(target_os = "linux")]
async fn what_the_agent_read(sandboxed: bool) -> String {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let home = fixture.root.path().join("home");
    let key = home.join(".ssh/id_ed25519");
    std::fs::create_dir_all(key.parent().unwrap()).unwrap();
    std::fs::write(&key, "made-up private key for willow").unwrap();
    let script = fixture.root.path().join("agent.sh");
    std::fs::write(&script, format!("#!/bin/sh\ncase \"$PWD\" in */projects/demo) cat '{}' > read.txt 2>&1 ;; esac\nexec '{}'\n", key.display(), fake_acp())).unwrap();
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let agent = script.display().to_string();
    fixture.options.agent_commands = Arc::new(move |_| vec![agent.clone()]);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;
    let conversation = Uuid::new_v4();

    connection.send(ControlToNode::StartSession { conversation_id: conversation, agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed, docker: false, assistant: false });
    connection.next_matching(|message| matches!(message, NodeToControl::SessionStarted { .. })).await;

    std::fs::read_to_string(fixture.root.path().join("projects/demo/read.txt")).unwrap()
}

#[tokio::test]
async fn a_sandboxed_session_does_not_start_in_a_folder_whose_remote_url_holds_a_token() {
    let mut control = ControlServer::start().await;
    let fixture = Fixture::new(&control.url);
    let folder = fixture.root.path().join("projects/demo");
    std::fs::create_dir_all(&folder).unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").args(args).current_dir(&folder).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["remote", "add", "origin", "https://oauth2:glpat-0123456789@git.example.com/acme/harbour.git"]);
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.send(ControlToNode::StartSession { conversation_id: Uuid::from_u128(174), agent: AgentId::Claude, cwd: "demo".into(), resume: None, fork: false, account: None, instructions: None, reload: false, env: vec![], model: None, mcp_token: String::new(), tool_fingerprints: None, provider: None, sandboxed: true, docker: false, assistant: false });

    let failed = connection.next_matching(|message| matches!(message, NodeToControl::SessionFailed { .. } | NodeToControl::SessionStarted { .. })).await;
    let NodeToControl::SessionFailed { message, .. } = failed else {
        panic!("the session started: {failed:?}");
    };
    assert!(message.contains("holds a token or password") && !message.contains("glpat"), "{message}");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_sandboxed_session_starts_its_agent_unable_to_read_the_nodes_ssh_keys() {
    let sandboxed = what_the_agent_read(true).await;
    assert!(sandboxed.contains("Permission denied") && !sandboxed.contains("made-up private key"), "{sandboxed}");

    let unsandboxed = what_the_agent_read(false).await;
    assert!(unsandboxed.contains("made-up private key"), "{unsandboxed}");
}

#[tokio::test]
async fn a_node_reads_an_agent_s_models_again_after_updating_it() {
    let mut control = ControlServer::start().await;
    let mut fixture = Fixture::new(&control.url);
    let agent = Path::new(env!("CARGO_MANIFEST_DIR")).join("../node/tests/fake-vibe-acp").canonicalize().unwrap().display().to_string();
    fixture.options.agent_commands = Arc::new(move |agent_id| if agent_id == AgentId::Vibe { vec![agent.clone()] } else { vec!["/nonexistent/agent-acp".to_string()] });
    std::fs::create_dir_all(fixture.options.home.join(".vibe")).unwrap();
    std::fs::write(fixture.options.home.join(".vibe").join(".env"), "MISTRAL_API_KEY=placeholder-key\n").unwrap();
    let _daemon = fixture.start_daemon();
    let mut connection = control.accept().await;

    connection.next_matching(|message| matches!(message, NodeToControl::HarnessOffered { agent: AgentId::Vibe, .. })).await;
    connection.send(update_of(31, AgentId::Vibe, "3.2.7"));
    update_finished(&mut connection).await;
    let again = tokio::time::timeout(WAIT, connection.next_matching(|message| matches!(message, NodeToControl::HarnessOffered { agent: AgentId::Vibe, .. }))).await;

    assert!(again.is_ok(), "the node never read Vibe's models again after the update");
}
