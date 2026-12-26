use super::Firewall;
use super::servers::is_mycelium;
use crate::agents::resolve_program;
use crate::config::{percent_encode, write_private_file};
use anyhow::{Context, Result};
use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{DefaultBodyLimit, Json, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderName, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, post};
use chrono::Utc;
use mycelium_proto::firewall::{EventKind, Exchange, RuleKind, Way};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use uuid::Uuid;

pub const FIREWALL_URL_ENV: &str = "MYCELIUM_FIREWALL_URL";
const PORT_FILE: &str = "port";
const UNAVAILABLE: &str = "Mycelium's firewall could not check this call, so it was held back. Try again in a moment.";
const REFUSED: i64 = -32000;
const CHECK_RETRY: Duration = Duration::from_millis(250);
const CHECK_PATIENCE: Duration = Duration::from_secs(30);
const MESSAGE_FIELDS: [&str; 3] = ["params", "result", "error"];
const NOT_FORWARDED: [HeaderName; 6] = [header::HOST, header::CONTENT_LENGTH, header::CONNECTION, header::TRANSFER_ENCODING, header::ACCEPT_ENCODING, header::PROXY_AUTHORIZATION];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asked {
    destination: String,
    request: String,
    checked: bool,
}

#[derive(Default)]
struct Exchanges {
    open: HashMap<String, Asked>,
}

impl Exchanges {
    fn about(&mut self, server: &str, way: Way, message: &Value) -> Asked {
        let id = message.get("id");
        let Some(method) = message["method"].as_str() else {
            let asked_by = match way {
                Way::Outgoing => Way::Incoming,
                Way::Incoming => Way::Outgoing,
            };

            return id.and_then(|id| self.open.remove(&exchange_key(asked_by, id))).unwrap_or_else(|| Asked { destination: server.to_string(), request: "response".to_string(), checked: true });
        };

        let named = match method {
            "tools/call" => message["params"]["name"].as_str().unwrap_or(method),
            _ => method,
        };
        let asked = Asked { destination: format!("{server} · {named}"), request: named.to_string(), checked: !only_describes(method) };

        if let Some(id) = id {
            self.open.insert(exchange_key(way, id), asked.clone());
        }

        asked
    }
}

fn exchange_key(asked_by: Way, id: &Value) -> String {
    format!("{} {id}", asked_by.as_str())
}

fn only_describes(method: &str) -> bool {
    matches!(method, "initialize" | "ping" | "server/discover" | "notifications/initialized" | "notifications/cancelled") || method.ends_with("/list") || method.ends_with("/list_changed")
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Serialize, Deserialize)]
struct CheckRequest {
    way: Way,
    asked: Asked,
    message: Value,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CheckAnswer {
    Passed(Value),
    Blocked(String),
}

#[derive(Clone)]
enum Checker {
    Here { firewall: Firewall, conversation_id: Uuid, only: Option<RuleKind> },
    There { http: reqwest::Client, url: String },
}

impl Checker {
    async fn check(&self, way: Way, asked: Asked, message: Value) -> Result<Value, String> {
        if !asked.checked {
            return Ok(message);
        }

        match self {
            Checker::Here { firewall, conversation_id, only } => check_message(firewall, *conversation_id, *only, way, &asked, message),
            Checker::There { http, url } => {
                let request = CheckRequest { way, asked, message };
                let started = Instant::now();

                loop {
                    let answer = match http.post(url).json(&request).send().await {
                        Ok(answer) if answer.status().is_success() => answer.json::<CheckAnswer>().await,
                        Ok(_) => return Err(UNAVAILABLE.to_string()),
                        Err(error) => Err(error),
                    };

                    match answer {
                        Ok(CheckAnswer::Passed(message)) => return Ok(message),
                        Ok(CheckAnswer::Blocked(reason)) => return Err(reason),
                        Err(_) if started.elapsed() < CHECK_PATIENCE => tokio::time::sleep(CHECK_RETRY).await,
                        Err(_) => return Err(UNAVAILABLE.to_string()),
                    }
                }
            }
        }
    }
}

fn check_message(firewall: &Firewall, conversation_id: Uuid, only: Option<RuleKind>, way: Way, asked: &Asked, mut message: Value) -> Result<Value, String> {
    let context = firewall.context(conversation_id).ok_or(UNAVAILABLE)?;
    let exchange = Exchange { at: Utc::now(), way, kind: EventKind::Mcp, destination: &asked.destination, request: &asked.request };

    if message.is_string() {
        return firewall.filter(&context, &exchange, only, &message);
    }

    for field in MESSAGE_FIELDS {
        if let Some(content) = message.get(field) {
            let filtered = firewall.filter(&context, &exchange, only, content)?;
            message[field] = filtered;
        }
    }

    Ok(message)
}

#[derive(Default)]
struct Sorted {
    on: Option<Value>,
    back: Option<Value>,
}

async fn sort(checker: &Checker, exchanges: &Mutex<Exchanges>, server: &str, way: Way, message: Value) -> Sorted {
    let batch = message.is_array();
    let messages = match message {
        Value::Array(messages) => messages,
        message => vec![message],
    };
    let (mut on, mut back) = (Vec::new(), Vec::new());

    for message in messages {
        let asked = held(exchanges).about(server, way, &message);
        let id = message.get("id").filter(|id| !id.is_null()).cloned();
        let is_response = message.get("method").is_none();

        match checker.check(way, asked, message).await {
            Ok(passed) => on.push(passed),
            Err(reason) => match id {
                Some(id) if is_response => on.push(refusal(&id, &reason)),
                Some(id) => back.push(refusal(&id, &reason)),
                None => {}
            },
        }
    }

    let together = |mut messages: Vec<Value>| match (messages.len(), batch) {
        (0, _) => None,
        (_, true) => Some(Value::Array(messages)),
        (_, false) => messages.pop(),
    };

    Sorted { on: together(on), back: together(back) }
}

fn refusal(id: &Value, reason: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": REFUSED, "message": reason}})
}

pub async fn run_stdio(server: String, command: Vec<String>) -> Result<i32> {
    let url = std::env::var(FIREWALL_URL_ENV).with_context(|| format!("Mycelium starts this command itself, with {FIREWALL_URL_ENV} set."))?;
    let http = reqwest::Client::builder().no_proxy().build().context("prepare the firewall relay")?;
    let (program, args) = command.split_first().context("Give the server's command after --.")?;
    let found = resolve_program(program).unwrap_or_else(|| program.into());
    let mut child = tokio::process::Command::new(found)
        .args(args)
        .env_remove(FIREWALL_URL_ENV)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("start {program}"))?;
    let server_in = child.stdin.take().context("the server's input")?;
    let server_out = child.stdout.take().context("the server's output")?;
    let checker = Checker::There { http, url: format!("{url}/check") };

    #[cfg(unix)]
    pass_on_termination(child.id());
    bridge(checker, server, tokio::io::stdin(), tokio::io::stdout(), server_in, server_out).await;

    let status = child.wait().await?;

    Ok(status.code().unwrap_or(1))
}

#[cfg(unix)]
fn pass_on_termination(child: Option<u32>) {
    use tokio::signal::unix::{SignalKind, signal};

    for (kind, number) in [(SignalKind::terminate(), libc::SIGTERM), (SignalKind::interrupt(), libc::SIGINT)] {
        let (Some(pid), Ok(mut signals)) = (child, signal(kind)) else {
            continue;
        };

        tokio::spawn(async move {
            while signals.recv().await.is_some() {
                unsafe { libc::kill(pid as libc::pid_t, number) };
            }
        });
    }
}

async fn bridge<AgentIn, AgentOut, ServerIn, ServerOut>(checker: Checker, server: String, agent_in: AgentIn, agent_out: AgentOut, server_in: ServerIn, server_out: ServerOut)
where
    AgentIn: AsyncRead + Send + Unpin + 'static,
    AgentOut: AsyncWrite + Send + Unpin + 'static,
    ServerIn: AsyncWrite + Send + Unpin + 'static,
    ServerOut: AsyncRead + Send + Unpin + 'static,
{
    let exchanges = Arc::new(Mutex::new(Exchanges::default()));
    let (to_agent, agent_lines) = mpsc::unbounded_channel();
    let (to_server, server_lines) = mpsc::unbounded_channel();
    let agent_writer = tokio::spawn(write_lines(agent_lines, agent_out));
    tokio::spawn(write_lines(server_lines, server_in));

    let outgoing = {
        let (checker, exchanges, server, to_agent, to_server) = (checker.clone(), exchanges.clone(), server.clone(), to_agent.clone(), to_server.clone());

        tokio::spawn(async move {
            pump(&checker, &exchanges, &server, Way::Outgoing, agent_in, &to_server, &to_agent).await;
            let _ = to_server.send(None);
        })
    };

    pump(&checker, &exchanges, &server, Way::Incoming, server_out, &to_agent, &to_server).await;
    outgoing.abort();
    let _ = to_agent.send(None);
    let _ = agent_writer.await;
}

type Lines = mpsc::UnboundedSender<Option<String>>;

async fn pump(checker: &Checker, exchanges: &Mutex<Exchanges>, server: &str, way: Way, input: impl AsyncRead + Unpin, on: &Lines, back: &Lines) {
    let mut input = BufReader::new(input);
    let mut line = Vec::new();

    loop {
        line.clear();

        if !matches!(input.read_until(b'\n', &mut line).await, Ok(read) if read > 0) {
            return;
        }

        let Ok(message) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let sorted = sort(checker, exchanges, server, way, message.clone()).await;

        if let Some(passed) = sorted.on {
            let written = match passed == message {
                true => String::from_utf8_lossy(&line).trim_end().to_string(),
                false => passed.to_string(),
            };
            let _ = on.send(Some(written));
        }

        if let Some(refused) = sorted.back {
            let _ = back.send(Some(refused.to_string()));
        }
    }
}

async fn write_lines(mut lines: mpsc::UnboundedReceiver<Option<String>>, mut output: impl AsyncWrite + Unpin) {
    while let Some(Some(line)) = lines.recv().await {
        if output.write_all(format!("{line}\n").as_bytes()).await.is_err() || output.flush().await.is_err() {
            return;
        }
    }

    let _ = output.shutdown().await;
}

struct Connection {
    exchanges: Mutex<Exchanges>,
    answers: mpsc::UnboundedSender<String>,
}

type Connections = Arc<Mutex<HashMap<String, Arc<Connection>>>>;

struct Serving {
    firewall: Firewall,
    http: reqwest::Client,
    connections: Connections,
}

pub async fn serve(firewall: Firewall) -> Result<u16> {
    let port_file = firewall.dir().join(PORT_FILE);
    let earlier = std::fs::read_to_string(&port_file).ok().and_then(|port| port.trim().parse::<u16>().ok()).unwrap_or(0);
    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", earlier)).await {
        Ok(listener) => listener,
        Err(_) => tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.context("open the firewall relay")?,
    };
    let port = listener.local_addr()?.port();
    let kept = write_private_file(&port_file, port.to_string().as_bytes());

    if let Err(error) = kept {
        tracing::warn!("could not keep the firewall relay's port: {error:#}");
    }

    let same_origin = reqwest::redirect::Policy::custom(|attempt| {
        let stays = attempt.previous().last().is_some_and(|from| from.origin() == attempt.url().origin());

        if stays && attempt.previous().len() < 5 { attempt.follow() } else { attempt.stop() }
    });
    let http = reqwest::Client::builder().redirect(same_origin).build().context("prepare the firewall relay")?;
    let serving = Arc::new(Serving { firewall, http, connections: Connections::default() });
    let router = Router::new().route("/{token}/check", post(answer_check)).route("/{token}/http/{server}", any(forward)).layer(DefaultBodyLimit::disable()).with_state(serving);

    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, router).await {
            tracing::error!("the firewall relay stopped: {error}");
        }
    });

    Ok(port)
}

async fn answer_check(State(serving): State<Arc<Serving>>, Path(token): Path<String>, Json(request): Json<CheckRequest>) -> Response {
    let Some(conversation_id) = serving.firewall.conversation_of(&token) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let answer = match check_message(&serving.firewall, conversation_id, None, request.way, &request.asked, request.message) {
        Ok(message) => CheckAnswer::Passed(message),
        Err(reason) => CheckAnswer::Blocked(reason),
    };

    Json(answer).into_response()
}

#[derive(Deserialize)]
struct Onward {
    to: Option<String>,
    connection: Option<String>,
}

fn passed_on(headers: &HeaderMap) -> HeaderMap {
    headers.iter().filter(|(name, _)| !NOT_FORWARDED.contains(name)).map(|(name, value)| (name.clone(), value.clone())).collect()
}

fn onward_url(address: &str, to: Option<&str>) -> Option<reqwest::Url> {
    let base = reqwest::Url::parse(address).ok()?;
    let Some(to) = to else {
        return Some(base);
    };
    let asked = base.join(to).ok()?;

    (asked.origin() == base.origin()).then_some(asked)
}

async fn forward(State(serving): State<Arc<Serving>>, Path((token, server)): Path<(String, String)>, Query(onward): Query<Onward>, request: Request) -> Response {
    let Some(conversation_id) = serving.firewall.conversation_of(&token) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(url) = serving.firewall.server_address(conversation_id, &server).and_then(|address| onward_url(&address, onward.to.as_deref())) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let checker = Checker::Here { firewall: serving.firewall.clone(), conversation_id, only: is_mycelium(&server).then_some(RuleKind::EnvValues) };
    let earlier = onward.connection.as_ref().and_then(|id| held(&serving.connections).get(id).cloned());
    let answers_elsewhere = earlier.is_some();
    let (answers, injected) = mpsc::unbounded_channel();
    let connection = earlier.unwrap_or_else(|| Arc::new(Connection { exchanges: Mutex::default(), answers }));

    let body = match body.is_empty() {
        true => body,
        false => {
            let Ok(message) = serde_json::from_slice::<Value>(&body) else {
                return (StatusCode::BAD_REQUEST, "Mycelium's firewall passes on JSON-RPC messages only.").into_response();
            };
            let mut sorted = sort(&checker, &connection.exchanges, &server, Way::Outgoing, message.clone()).await;

            if message.is_array() && sorted.back.is_some() {
                let reason = sorted.back.as_ref().and_then(|refused| refused[0]["error"]["message"].as_str()).unwrap_or(UNAVAILABLE).to_string();
                let asked = message.as_array().into_iter().flatten().filter(|message| message.get("method").is_some()).filter_map(|message| message.get("id"));
                sorted = Sorted { on: None, back: Some(asked.map(|id| refusal(id, &reason)).collect()) };
            }

            match (sorted.on, sorted.back) {
                (Some(passed), _) if passed == message => body,
                (Some(passed), _) => Bytes::from(passed.to_string()),
                (None, Some(refused)) if answers_elsewhere => {
                    let _ = connection.answers.send(format!("event: message\ndata: {refused}\n\n"));

                    return StatusCode::ACCEPTED.into_response();
                }
                (None, Some(refused)) => return Json(refused).into_response(),
                (None, None) => return StatusCode::ACCEPTED.into_response(),
            }
        }
    };

    let sent = serving.http.request(parts.method, url).headers(passed_on(&parts.headers)).body(body).send().await;
    let answer = match sent {
        Ok(answer) => answer,
        Err(error) => {
            let reason = if error.is_timeout() { "did not answer in time" } else { "could not be reached from this node" };

            return (StatusCode::BAD_GATEWAY, format!("The MCP server {server} {reason}.")).into_response();
        }
    };

    if answer.headers().contains_key(header::CONTENT_ENCODING) {
        return (StatusCode::BAD_GATEWAY, format!("The MCP server {server} sent a compressed answer, which Mycelium's firewall cannot check.")).into_response();
    }

    let status = answer.status();
    let headers = passed_on(answer.headers());
    let streams = headers.get(header::CONTENT_TYPE).and_then(|kind| kind.to_str().ok()).is_some_and(|kind| kind.starts_with("text/event-stream"));

    if streams {
        let stream = Stream { answer, held: Vec::new(), searched: 0, injected, passage: Passage { checker, token, server, connection, open: Open { id: Uuid::new_v4().simple().to_string(), connections: serving.connections.clone() } } };
        let pieces = futures_util::stream::unfold(stream, |mut stream| async move { stream.next().await.map(|piece| (piece, stream)) });

        return (status, headers, Body::from_stream(pieces)).into_response();
    }

    let Ok(said) = answer.bytes().await else {
        return (StatusCode::BAD_GATEWAY, format!("The MCP server {server} stopped before its answer was complete.")).into_response();
    };

    if said.is_empty() {
        return (status, headers).into_response();
    }

    (status, headers, checked_answer(&checker, &connection.exchanges, &server, &said).await.unwrap_or_default()).into_response()
}

async fn checked_answer(checker: &Checker, exchanges: &Mutex<Exchanges>, server: &str, said: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(said).into_owned();
    let message = match serde_json::from_str::<Value>(&text) {
        Ok(message) if message.is_object() || message.is_array() => message,
        _ => {
            let asked = Asked { destination: server.to_string(), request: "response".to_string(), checked: true };

            return Some(match checker.check(Way::Incoming, asked, Value::String(text)).await {
                Ok(passed) => passed.as_str().unwrap_or_default().to_string(),
                Err(reason) => reason,
            });
        }
    };
    let plain_error = message.is_object() && message.get("jsonrpc").is_none();

    if plain_error {
        let asked = Asked { destination: server.to_string(), request: "response".to_string(), checked: true };
        let wrapped = json!({"result": message});

        return Some(match checker.check(Way::Incoming, asked, wrapped).await {
            Ok(passed) => passed["result"].to_string(),
            Err(reason) => json!({"error": reason}).to_string(),
        });
    }

    let passed = sort(checker, exchanges, server, Way::Incoming, message.clone()).await.on?;

    Some(if passed == message { text } else { passed.to_string() })
}

struct Open {
    id: String,
    connections: Connections,
}

impl Drop for Open {
    fn drop(&mut self) {
        held(&self.connections).remove(&self.id);
    }
}

struct Stream {
    answer: reqwest::Response,
    held: Vec<u8>,
    searched: usize,
    injected: mpsc::UnboundedReceiver<String>,
    passage: Passage,
}

struct Passage {
    checker: Checker,
    token: String,
    server: String,
    connection: Arc<Connection>,
    open: Open,
}

impl Stream {
    async fn next(&mut self) -> Option<Result<Bytes, reqwest::Error>> {
        loop {
            let mut said = String::new();

            while let Some(event) = take_event(&mut self.held, &mut self.searched) {
                said.push_str(&self.passage.pass(&event).await);
            }

            if !said.is_empty() {
                return Some(Ok(Bytes::from(said)));
            }

            tokio::select! {
                Some(answer) = self.injected.recv() => return Some(Ok(Bytes::from(answer))),
                piece = self.answer.chunk() => match piece {
                    Ok(Some(piece)) => self.held.extend_from_slice(&piece),
                    Ok(None) => return None,
                    Err(error) => return Some(Err(error)),
                },
            }
        }
    }
}

impl Passage {
    async fn pass(&self, event: &str) -> String {
        let lines: Vec<&str> = event.lines().map(|line| line.trim_end_matches('\r')).filter(|line| !line.is_empty()).collect();
        let field = |line: &str, name: &str| line.strip_prefix(name).and_then(|rest| rest.strip_prefix(':')).map(|rest| rest.strip_prefix(' ').unwrap_or(rest).to_string());
        let data: Vec<String> = lines.iter().filter_map(|line| field(line, "data")).collect();
        let data = data.join("\n");
        let others: String = lines.iter().filter(|line| field(line, "data").is_none()).map(|line| format!("{line}\n")).collect();

        if data.is_empty() {
            return format!("{others}\n");
        }

        if lines.iter().any(|line| field(line, "event").as_deref() == Some("endpoint")) {
            held(&self.open.connections).insert(self.open.id.clone(), self.connection.clone());

            return format!("{others}data: /{}/http/{}?connection={}&to={}\n\n", self.token, percent_encode(&self.server), self.open.id, percent_encode(&data));
        }

        match checked_answer(&self.checker, &self.connection.exchanges, &self.server, data.as_bytes()).await {
            Some(passed) => {
                let passed: String = passed.lines().map(|line| format!("data: {line}\n")).collect();

                format!("{others}{passed}\n")
            }
            None => lines.iter().filter(|line| line.starts_with("id:")).map(|line| format!("{line}\n\n")).collect(),
        }
    }
}

fn take_event(held: &mut Vec<u8>, searched: &mut usize) -> Option<String> {
    let from = searched.saturating_sub(2);
    let ends = [b"\n\n".as_slice(), b"\n\r\n".as_slice()];
    let end = ends.iter().filter_map(|end| held[from..].windows(end.len()).position(|part| part == *end).map(|at| from + at + end.len())).min();
    *searched = if end.is_some() { 0 } else { held.len() };
    let event: Vec<u8> = held.drain(..end?).collect();

    Some(String::from_utf8_lossy(&event).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mycelium_proto::firewall::{FirewallAction, FirewallRule, MASK, RuleScope, RuleSet};
    use mycelium_proto::link::NodeToControl;
    use tokio::io::{DuplexStream, Lines, ReadHalf, WriteHalf, duplex, split};

    const SECRET: &str = "ghp_0123456789abcdef";
    const HELD_BACK: &str = "Mycelium's firewall held back this call: A rule.";

    struct Node {
        firewall: Firewall,
        events: mpsc::UnboundedReceiver<NodeToControl>,
        conversation_id: Uuid,
        token: String,
        _state: tempfile::TempDir,
    }

    fn rule(kind: RuleKind, way: Way, action: FirewallAction, pattern: Option<&str>) -> FirewallRule {
        FirewallRule { id: Uuid::new_v4(), kind, name: "A rule".into(), way, network_action: action, mcp_action: action, patterns: pattern.map(String::from).into_iter().collect(), scope: RuleScope::All, enabled: true, never_masked: Vec::new(), not_applied_to: Vec::new() }
    }

    fn node() -> Node {
        let state = tempfile::tempdir().unwrap();
        let (out, events) = mpsc::unbounded_channel();
        let firewall = Firewall::open(state.path(), out);
        let (owner, conversation_id) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let rules = vec![
            rule(RuleKind::AgentSecrets, Way::Outgoing, FirewallAction::Block, None),
            rule(RuleKind::Custom, Way::Incoming, FirewallAction::Block, Some("internal-only")),
            rule(RuleKind::Custom, Way::Incoming, FirewallAction::Redact, Some("orion")),
        ];
        firewall.update(owner, RuleSet { rules, ..RuleSet::default() });
        firewall.set_agent(conversation_id, owner, None, None, vec!["HUB_SECRET".into()]);
        let token = firewall.start_session(conversation_id, vec![("HUB_SECRET".into(), SECRET.into())], None);

        Node { firewall, events, conversation_id, token, _state: state }
    }

    impl Node {
        fn reported(&mut self) -> Vec<(String, FirewallAction)> {
            std::iter::from_fn(|| self.events.try_recv().ok())
                .filter_map(|message| match message {
                    NodeToControl::FirewallEvent(event) => Some((event.destination, event.action)),
                    _ => None,
                })
                .collect()
        }
    }

    struct Side {
        lines: Lines<BufReader<ReadHalf<DuplexStream>>>,
        input: WriteHalf<DuplexStream>,
    }

    impl Side {
        async fn say(&mut self, message: Value) {
            self.input.write_all(format!("{message}\n").as_bytes()).await.unwrap();
        }

        async fn hear(&mut self) -> Value {
            serde_json::from_str(&self.lines.next_line().await.unwrap().unwrap()).unwrap()
        }
    }

    fn side(stream: DuplexStream) -> Side {
        let (read, write) = split(stream);

        Side { lines: BufReader::new(read).lines(), input: write }
    }

    fn stdio(checker: Checker) -> (Side, Side) {
        let (agent, relay_to_agent) = duplex(64 * 1024);
        let (server, relay_to_server) = duplex(64 * 1024);
        let (agent_in, agent_out) = split(relay_to_agent);
        let (server_out, server_in) = split(relay_to_server);
        tokio::spawn(bridge(checker, "Atlas".to_string(), agent_in, agent_out, server_in, server_out));

        (side(agent), side(server))
    }

    fn call(id: u32, query: &str) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": "search", "arguments": {"query": query}}})
    }

    fn result(id: u32, text: &str) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": text}]}})
    }

    #[tokio::test]
    async fn a_blocked_tool_call_is_answered_with_an_error_and_never_sent_to_the_server() {
        let mut node = node();
        let (mut agent, mut server) = stdio(Checker::Here { firewall: node.firewall.clone(), conversation_id: node.conversation_id, only: None });

        agent.say(call(1, &format!("find {SECRET}"))).await;
        assert_eq!(agent.hear().await, json!({"jsonrpc": "2.0", "id": 1, "error": {"code": REFUSED, "message": HELD_BACK}}));

        agent.say(call(2, "willow")).await;
        assert_eq!(server.hear().await, call(2, "willow"));
        assert_eq!(node.reported(), [("Atlas · search".to_string(), FirewallAction::Block)]);
    }

    #[tokio::test]
    async fn a_tool_result_with_a_blocked_keyword_never_reaches_the_agent() {
        let mut node = node();
        let (mut agent, mut server) = stdio(Checker::Here { firewall: node.firewall.clone(), conversation_id: node.conversation_id, only: None });

        agent.say(call(1, "plans")).await;
        server.hear().await;
        server.say(result(1, "these plans are internal-only")).await;

        assert_eq!(agent.hear().await, json!({"jsonrpc": "2.0", "id": 1, "error": {"code": REFUSED, "message": HELD_BACK}}));
        assert_eq!(node.reported(), [("Atlas · search".to_string(), FirewallAction::Block)]);
    }

    #[tokio::test]
    async fn a_redacted_result_loses_only_the_match_and_a_list_of_tools_is_left_alone() {
        let node = node();
        let (mut agent, mut server) = stdio(Checker::Here { firewall: node.firewall.clone(), conversation_id: node.conversation_id, only: None });
        let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
        let tools = json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": [{"name": "search", "description": "Finds internal-only pages"}]}});

        agent.say(list.clone()).await;
        assert_eq!(server.hear().await, list);
        server.say(tools.clone()).await;
        assert_eq!(agent.hear().await, tools);

        agent.say(call(2, "stars")).await;
        server.hear().await;
        server.say(result(2, "sirius, orion and vega")).await;
        assert_eq!(agent.hear().await, result(2, &format!("sirius, {MASK} and vega")));
    }

    #[tokio::test]
    async fn the_server_is_told_when_the_agent_has_closed_its_input() {
        let node = node();
        let (mut agent, mut server) = stdio(Checker::Here { firewall: node.firewall.clone(), conversation_id: node.conversation_id, only: None });

        agent.say(call(1, "willow")).await;
        drop(agent);

        assert_eq!(server.hear().await, call(1, "willow"));
        assert_eq!(server.lines.next_line().await.unwrap(), None);
    }

    #[tokio::test]
    async fn the_relay_process_asks_the_node_and_holds_calls_back_once_the_session_is_over() {
        let node = node();
        let port = serve(node.firewall.clone()).await.unwrap();
        let checker = Checker::There { http: reqwest::Client::builder().no_proxy().build().unwrap(), url: format!("http://127.0.0.1:{port}/{}/check", node.token) };
        let (mut agent, mut server) = stdio(checker);

        agent.say(call(1, SECRET)).await;
        assert_eq!(agent.hear().await["error"]["message"], HELD_BACK);
        agent.say(call(2, "willow")).await;
        assert_eq!(server.hear().await, call(2, "willow"));

        node.firewall.end_session(node.conversation_id);
        agent.say(call(3, "willow")).await;
        assert_eq!(agent.hear().await["error"]["message"], UNAVAILABLE);
    }

    async fn upstream(received: mpsc::UnboundedSender<Value>) -> String {
        let answer = move |headers: HeaderMap, Json(message): Json<Value>| {
            let received = received.clone();

            async move {
                assert_eq!(headers["x-key"], "placeholder");
                let _ = received.send(message.clone());
                let said = message["params"]["arguments"]["query"].as_str().unwrap_or_default().to_string();
                let answer = result(message["id"].as_u64().unwrap() as u32, &said);

                match said.starts_with("stream") {
                    true => ([(header::CONTENT_TYPE, "text/event-stream")], format!("id: 7\nevent: message\ndata: {answer}\n\n")).into_response(),
                    false => Json(answer).into_response(),
                }
            }
        };
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = format!("http://{}/mcp", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, Router::new().route("/mcp", post(answer))).await });

        address
    }

    #[tokio::test]
    async fn an_http_server_is_filtered_both_ways_in_json_and_in_event_streams() {
        let node = node();
        let (received, mut at_server) = mpsc::unbounded_channel();
        let address = upstream(received).await;
        node.firewall.set_servers(node.conversation_id, HashMap::from([("Atlas".to_string(), address)]));
        let port = serve(node.firewall.clone()).await.unwrap();
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let send = |message: Value| http.post(format!("http://127.0.0.1:{port}/{}/http/Atlas", node.token)).header("x-key", "placeholder").json(&message).send();

        let refused: Value = send(call(1, SECRET)).await.unwrap().json().await.unwrap();
        assert_eq!(refused["error"]["message"], HELD_BACK);
        assert!(at_server.try_recv().is_err());

        let redacted: Value = send(call(2, "orion")).await.unwrap().json().await.unwrap();
        assert_eq!(redacted, result(2, MASK));

        let streamed = send(call(3, "stream orion")).await.unwrap().text().await.unwrap();
        assert_eq!(streamed, format!("id: 7\nevent: message\ndata: {}\n\n", result(3, &format!("stream {MASK}"))));

        let held_back = send(call(4, "stream internal-only")).await.unwrap().text().await.unwrap();
        assert!(held_back.contains(HELD_BACK) && !held_back.contains("internal-only"), "{held_back}");
    }

    #[tokio::test]
    async fn a_mycelium_tool_call_with_a_project_env_value_stops_at_the_node_and_only_that_rule_applies_there() {
        const ENV_VALUE: &str = "atlas-9876543210-willow";

        let mut node = node();
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join(".env"), format!("HUB_SESSION={ENV_VALUE}\n")).unwrap();
        let token = node.firewall.start_session(node.conversation_id, vec![("HUB_SECRET".into(), SECRET.into())], Some(project.path()));
        let rules = vec![
            rule(RuleKind::EnvValues, Way::Outgoing, FirewallAction::Block, None),
            rule(RuleKind::AgentSecrets, Way::Outgoing, FirewallAction::Block, None),
            rule(RuleKind::Custom, Way::Incoming, FirewallAction::Block, Some("internal-only")),
            rule(RuleKind::Custom, Way::Outgoing, FirewallAction::Block, Some("sirius")),
        ];
        node.firewall.update(Uuid::from_u128(1), RuleSet { rules, ..RuleSet::default() });

        let (received, mut at_control) = mpsc::unbounded_channel();
        let port = serve(node.firewall.clone()).await.unwrap();
        let mut servers = vec![json!({"type": "http", "name": "mycelium", "url": upstream(received).await})];
        let addresses = crate::firewall::servers::relay_mycelium(&format!("http://127.0.0.1:{port}/{token}"), &mut servers);
        node.firewall.set_servers(node.conversation_id, addresses);
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let send = |message: Value| http.post(servers[0]["url"].as_str().unwrap()).header("x-key", "placeholder").json(&message).send();

        let refused: Value = send(call(1, &format!("keep {ENV_VALUE} near sirius"))).await.unwrap().json().await.unwrap();
        assert_eq!(refused["error"]["message"], HELD_BACK);
        assert!(at_control.try_recv().is_err());

        let Ok(NodeToControl::FirewallEvent(event)) = node.events.try_recv() else {
            panic!("the node reports the call it held back");
        };
        assert_eq!((event.destination.as_str(), event.label.as_str()), ("mycelium · search", ".env value HUB_SESSION"));
        let shown = format!("{} {} {} {}", event.destination, event.label, event.request, event.excerpt);
        assert!(!ENV_VALUE.as_bytes().windows(4).any(|part| shown.contains(std::str::from_utf8(part).unwrap())), "{shown}");
        assert!(!shown.contains("sirius"), "{shown}");

        let left_to_control = call(2, &format!("{SECRET} internal-only sirius"));
        let answer: Value = send(left_to_control.clone()).await.unwrap().json().await.unwrap();
        assert_eq!(at_control.try_recv().unwrap(), left_to_control);
        assert_eq!(answer, result(2, &format!("{SECRET} internal-only sirius")));
        assert!(node.events.try_recv().is_err());
    }

    #[tokio::test]
    async fn the_relay_answers_only_a_running_session_and_only_for_its_own_servers() {
        let node = node();
        let port = serve(node.firewall.clone()).await.unwrap();
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let status = |path: String| {
            let request = http.post(format!("http://127.0.0.1:{port}/{path}")).json(&call(1, "willow"));

            async move { request.send().await.unwrap().status() }
        };

        assert_eq!(status("made-up/http/Atlas".to_string()).await, StatusCode::NOT_FOUND);
        assert_eq!(status(format!("{}/http/Atlas", node.token)).await, StatusCode::NOT_FOUND);
    }

    #[test]
    fn a_server_cannot_send_the_agent_on_to_another_address() {
        assert_eq!(onward_url("https://example.com/sse", Some("/messages?session=1")).unwrap().as_str(), "https://example.com/messages?session=1");
        assert_eq!(onward_url("https://example.com/sse", Some("https://example.org/messages")), None);
    }

    #[test]
    fn an_event_is_taken_only_once_all_of_it_has_arrived() {
        let mut held = b"data: one\r\n\r".to_vec();
        let mut searched = 0;

        assert_eq!(take_event(&mut held, &mut searched), None);
        held.extend_from_slice(b"\ndata: two\n\ndata: th");
        assert_eq!(take_event(&mut held, &mut searched).as_deref(), Some("data: one\r\n\r\n"));
        assert_eq!(take_event(&mut held, &mut searched).as_deref(), Some("data: two\n\n"));
        assert_eq!(take_event(&mut held, &mut searched), None);
    }
}
