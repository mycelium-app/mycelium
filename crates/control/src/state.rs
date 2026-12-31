use crate::config::Config;
use crate::error::ApiResult;
use crate::forge_cache::ForgeCache;
use crate::rate_limit::RateLimiter;
use crate::store::publish_node;
use crate::versions::LatestVersions;
use mycelium_proto::api::{CpuPoint, MoveProgress, MoveState, NodeResources, OAuthSignInState, OAuthSignInStatus};
use mycelium_proto::link::{ControlToNode, FolderFile, ResourceSample};
use mycelium_proto::conversation::ConversationStatus;
use serde_json::Value;
use mycelium_proto::stream::StreamMessage;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct Streamed {
    pub owner: Option<Uuid>,
    pub message: StreamMessage,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Readiness {
    Migrating,
    Ready,
    Failed,
}

struct NodeConnection {
    connection_id: Uuid,
    sender: mpsc::UnboundedSender<ControlToNode>,
    sessions: HashSet<Uuid>,
    greeted: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct LoginOwner {
    pub node_id: Uuid,
    pub user_id: Uuid,
}

struct TerminalSession {
    owner: LoginOwner,
    conversation_id: Uuid,
    total: u64,
    capture: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct UnacknowledgedPrompt {
    pub node_id: Uuid,
    pub conversation_id: Uuid,
    pub prompt_id: Uuid,
    pub text: String,
    pub attachments: Vec<mycelium_proto::conversation::Attachment>,
}

const TERMINAL_CAPTURE_BYTES: usize = 64 * 1024;
const RESOURCE_HISTORY: usize = 200;

#[derive(Default)]
struct WatchedResources {
    latest: Option<ResourceSample>,
    history: VecDeque<CpuPoint>,
}

pub struct GitAnswer {
    pub ok: bool,
    pub output: Value,
    pub error: Option<String>,
    pub node_ms: Option<u64>,
}

pub struct SteerAnswer {
    pub outcome: String,
}

const OAUTH_SIGN_IN_LIFETIME: std::time::Duration = std::time::Duration::from_secs(600);

#[derive(Clone)]
pub enum OAuthOutcome {
    Waiting,
    Held(crate::mcp_oauth::Tokens),
    Connected,
    Failed(String),
}

#[derive(Clone)]
pub struct PendingOAuth {
    pub owner: Uuid,
    pub name: String,
    pub url: String,
    pub settings: Value,
    pub client: crate::mcp_oauth::ClientCredentials,
    pub token_endpoint: String,
    pub verifier: String,
    pub forge_id: Option<Uuid>,
    pub server: Option<Uuid>,
    pub issuer: String,
    pub issuer_identified: bool,
    pub host: String,
    pub artefacts: bool,
    pub outcome: OAuthOutcome,
    pub created: std::time::Instant,
}

pub struct PendingLastFm {
    pub owner: Uuid,
    pub server: Uuid,
    pub created: std::time::Instant,
}

pub struct PendingFreeAgent {
    pub owner: Uuid,
    pub server: Uuid,
    pub created: std::time::Instant,
}

pub struct RunningCommandAnswer {
    pub running: bool,
}

pub struct ProcessAnswer {
    pub ok: bool,
    pub error: Option<String>,
}

pub struct FolderAnswer {
    pub files: Vec<FolderFile>,
    pub truncated: bool,
    pub error: Option<String>,
}

pub struct TerminalBufferAnswer {
    pub found: bool,
    pub data: String,
    pub total: u64,
}

pub struct ResetAnswer {
    pub outcome: Option<String>,
    pub error: Option<String>,
}

pub struct EnvironmentInputAnswer {
    pub error: Option<String>,
}

pub struct EnvironmentLaunchAnswer {
    pub window: Option<i64>,
    pub error: Option<String>,
}

pub struct EnvironmentScreenshotAnswer {
    pub png: Option<String>,
    pub error: Option<String>,
}

pub struct BrowserControlsAnswer {
    pub page: String,
    pub controls: Vec<mycelium_proto::link::BrowserControl>,
    pub error: Option<String>,
}

pub struct BrowserActedAnswer {
    pub error: Option<String>,
}

pub struct PendingResponse {
    pub held: crate::response_editor::Held,
    pub answer: oneshot::Sender<Option<serde_json::Value>>,
}

pub struct PendingRequests<A> {
    waiting: Mutex<HashMap<Uuid, (Uuid, oneshot::Sender<A>)>>,
}

impl<A> Default for PendingRequests<A> {
    fn default() -> Self {
        PendingRequests { waiting: Mutex::new(HashMap::new()) }
    }
}

impl<A> PendingRequests<A> {
    pub fn register(&self, node_id: Uuid) -> (Uuid, oneshot::Receiver<A>) {
        let request_id = Uuid::new_v4();
        let (answer, answered) = oneshot::channel();

        if let Ok(mut waiting) = self.waiting.lock() {
            waiting.insert(request_id, (node_id, answer));
        }

        (request_id, answered)
    }

    pub fn answer(&self, node_id: Uuid, request_id: Uuid, answer: A) {
        let waiting = self.waiting.lock().ok().and_then(|mut waiting| match waiting.get(&request_id) {
            Some((owner, _)) if *owner == node_id => waiting.remove(&request_id),
            _ => None,
        });

        if let Some((_, waiter)) = waiting {
            let _ = waiter.send(answer);
        }
    }

    pub fn forget(&self, request_id: Uuid) {
        if let Ok(mut waiting) = self.waiting.lock() {
            waiting.remove(&request_id);
        }
    }
}

pub trait NodeAnswer: Sized {
    fn pending(hub: &Hub) -> &PendingRequests<Self>;

    fn node_ms(&self) -> Option<u64> {
        None
    }
}

macro_rules! node_answers {
    ($($answer:ty => $field:ident),* $(,)?) => {
        $(
            impl NodeAnswer for $answer {
                fn pending(hub: &Hub) -> &PendingRequests<Self> {
                    &hub.$field
                }
            }
        )*
    };
}

impl NodeAnswer for GitAnswer {
    fn pending(hub: &Hub) -> &PendingRequests<Self> {
        &hub.git_requests
    }

    fn node_ms(&self) -> Option<u64> {
        self.node_ms
    }
}

node_answers! {
    Vec<String> => file_requests,
    SteerAnswer => steer_requests,
    RunningCommandAnswer => running_command_requests,
    ProcessAnswer => stop_requests,
    FolderAnswer => folder_requests,
    ResetAnswer => reset_requests,
    TerminalBufferAnswer => terminal_buffer_requests,
    EnvironmentInputAnswer => environment_input_requests,
    EnvironmentScreenshotAnswer => environment_screenshot_requests,
    BrowserControlsAnswer => browser_controls_requests,
    BrowserActedAnswer => browser_acted_requests,
    EnvironmentLaunchAnswer => environment_launch_requests,
}

pub struct SteerClaim {
    hub: Arc<Hub>,
    conversation_id: Uuid,
}

impl Drop for SteerClaim {
    fn drop(&mut self) {
        if let Ok(mut steering) = self.hub.steering.lock() {
            steering.remove(&self.conversation_id);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum MovedTo {
    Artefacts,
    Memories,
}

#[derive(Default)]
pub struct Hub {
    nodes: Mutex<HashMap<Uuid, NodeConnection>>,
    logins: Mutex<HashMap<Uuid, LoginOwner>>,
    agent_updates: Mutex<HashMap<Uuid, LoginOwner>>,
    terminals: Mutex<HashMap<Uuid, TerminalSession>>,
    send_now: Mutex<HashMap<Uuid, Uuid>>,
    steering: Mutex<HashSet<Uuid>>,
    stale_secrets: Mutex<HashSet<Uuid>>,
    stale_providers: Mutex<HashSet<Uuid>>,
    unacknowledged: Mutex<Vec<UnacknowledgedPrompt>>,
    file_requests: PendingRequests<Vec<String>>,
    git_requests: PendingRequests<GitAnswer>,
    git_chunks: Mutex<HashMap<Uuid, (Uuid, Vec<(u32, String)>)>>,
    steer_requests: PendingRequests<SteerAnswer>,
    running_command_requests: PendingRequests<RunningCommandAnswer>,
    stop_requests: PendingRequests<ProcessAnswer>,
    folder_requests: PendingRequests<FolderAnswer>,
    workspace_asks: Mutex<std::collections::HashSet<Uuid>>,
    backups: Mutex<std::collections::HashMap<Uuid, bool>>,
    oauth_sign_ins: Mutex<HashMap<String, PendingOAuth>>,
    app_moves: Mutex<HashMap<(MovedTo, Uuid), Arc<std::sync::atomic::AtomicBool>>>,
    pub(crate) artefacts_feeds: Mutex<HashMap<Uuid, crate::artefacts_cards::CardFeed>>,
    pub(crate) artefacts_instruction_feeds: Mutex<HashMap<Uuid, tokio::task::AbortHandle>>,
    pub(crate) memories_feeds: Mutex<HashMap<Uuid, tokio::task::AbortHandle>>,
    pub(crate) memories_resends: Mutex<HashMap<Uuid, tokio::task::AbortHandle>>,
    memories_sessions: Mutex<HashMap<Uuid, crate::memories_link::Session>>,
    memories_machines: Mutex<HashSet<Uuid>>,
    lastfm_sign_ins: Mutex<HashMap<String, PendingLastFm>>,
    freeagent_sign_ins: Mutex<HashMap<String, PendingFreeAgent>>,
    reset_requests: PendingRequests<ResetAnswer>,
    terminal_buffer_requests: PendingRequests<TerminalBufferAnswer>,
    environment_input_requests: PendingRequests<EnvironmentInputAnswer>,
    environment_screenshot_requests: PendingRequests<EnvironmentScreenshotAnswer>,
    browser_controls_requests: PendingRequests<BrowserControlsAnswer>,
    browser_acted_requests: PendingRequests<BrowserActedAnswer>,
    environment_launch_requests: PendingRequests<EnvironmentLaunchAnswer>,
    pub(crate) environments: crate::environments::EnvironmentRegistry,
    resources: Mutex<HashMap<Uuid, WatchedResources>>,
    moves: Mutex<HashMap<Uuid, MoveProgress>>,
    chat_turns: Mutex<HashMap<Uuid, tokio::task::AbortHandle>>,
    chat_approvals: Mutex<HashMap<(Uuid, String), oneshot::Sender<String>>>,
    responses: Mutex<HashMap<(Uuid, String), PendingResponse>>,
    tool_streams: Mutex<HashMap<Uuid, broadcast::Sender<()>>>,
    current_tool_lists: Mutex<HashMap<(crate::mcp::Surface, Vec<u8>), Uuid>>,
    client_tool_streams: Mutex<HashMap<Uuid, broadcast::Sender<crate::client_tools::Notice>>>,
    client_tool_waiters: Mutex<HashMap<(Uuid, String), oneshot::Sender<crate::client_tools::Answer>>>,
    session_starts: Mutex<HashMap<Uuid, (Uuid, std::time::Instant)>>,
    pub(crate) mcp_sessions: Arc<crate::mcp_client::McpSessions>,
    pub(crate) last_call_purge: std::sync::atomic::AtomicI64,
}

impl Hub {
    pub fn subscribe_tools(&self, user: Uuid) -> broadcast::Receiver<()> {
        let mut streams = self.tool_streams.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

        streams.entry(user).or_insert_with(|| broadcast::channel(16).0).subscribe()
    }

    pub fn has_current_tools(&self, surface: crate::mcp::Surface, token_hash: &[u8]) -> bool {
        self.current_tool_lists.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains_key(&(surface, token_hash.to_vec()))
    }

    pub fn tools_current(&self, user: Uuid, surface: crate::mcp::Surface, token_hash: Vec<u8>) {
        self.current_tool_lists.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert((surface, token_hash), user);
    }

    pub fn tools_changed(&self, user: Uuid) {
        self.current_tool_lists.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|_, owner| *owner != user);

        if let Ok(streams) = self.tool_streams.lock()
            && let Some(sender) = streams.get(&user)
        {
            let _ = sender.send(());
        }
    }

    pub fn subscribe_client_tools(&self, conversation_id: Uuid) -> broadcast::Receiver<crate::client_tools::Notice> {
        let mut streams = self.client_tool_streams.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

        streams.entry(conversation_id).or_insert_with(|| broadcast::channel(16).0).subscribe()
    }

    pub fn tell_client_tools(&self, notice: crate::client_tools::Notice) {
        if let Ok(mut streams) = self.client_tool_streams.lock()
            && let Some(sender) = streams.get(&notice.conversation_id)
        {
            let conversation_id = notice.conversation_id;

            if sender.send(notice).is_err() {
                streams.remove(&conversation_id);
            }
        }
    }

    pub fn await_client_tool(&self, conversation_id: Uuid, call_id: &str) -> oneshot::Receiver<crate::client_tools::Answer> {
        let (sender, receiver) = oneshot::channel();

        if let Ok(mut waiters) = self.client_tool_waiters.lock() {
            waiters.insert((conversation_id, call_id.to_string()), sender);
        }

        receiver
    }

    pub fn is_awaiting_client_tool(&self, conversation_id: Uuid, call_id: &str) -> bool {
        self.client_tool_waiters.lock().is_ok_and(|waiters| waiters.contains_key(&(conversation_id, call_id.to_string())))
    }

    pub fn answer_client_tool(&self, conversation_id: Uuid, call_id: &str, answer: crate::client_tools::Answer) {
        let sender = self.client_tool_waiters.lock().ok().and_then(|mut waiters| waiters.remove(&(conversation_id, call_id.to_string())));

        if let Some(sender) = sender {
            let _ = sender.send(answer);
        }
    }

    pub fn forget_client_tool(&self, conversation_id: Uuid, call_id: &str) {
        if let Ok(mut waiters) = self.client_tool_waiters.lock() {
            waiters.remove(&(conversation_id, call_id.to_string()));
        }
    }

    pub fn track_chat_turn(&self, conversation_id: Uuid, turn: tokio::task::AbortHandle) {
        if let Ok(mut turns) = self.chat_turns.lock() {
            turns.insert(conversation_id, turn);
        }
    }

    pub fn forget_chat_turn(&self, conversation_id: Uuid) {
        if let Ok(mut turns) = self.chat_turns.lock() {
            turns.remove(&conversation_id);
        }

        self.drop_chat_approvals(conversation_id);
    }

    pub fn abort_chat_turn(&self, conversation_id: Uuid) -> bool {
        let turn = self.chat_turns.lock().ok().and_then(|mut turns| turns.remove(&conversation_id));
        self.drop_chat_approvals(conversation_id);

        turn.is_some_and(|turn| {
            turn.abort();

            true
        })
    }

    pub fn await_chat_approval(&self, conversation_id: Uuid, request_id: &str) -> oneshot::Receiver<String> {
        let (sender, receiver) = oneshot::channel();

        if let Ok(mut approvals) = self.chat_approvals.lock() {
            approvals.insert((conversation_id, request_id.to_string()), sender);
        }

        receiver
    }

    pub fn answer_chat_approval(&self, conversation_id: Uuid, request_id: &str, option_id: String) -> bool {
        let sender = self.chat_approvals.lock().ok().and_then(|mut approvals| approvals.remove(&(conversation_id, request_id.to_string())));

        sender.is_some_and(|sender| sender.send(option_id).is_ok())
    }

    fn drop_chat_approvals(&self, conversation_id: Uuid) {
        if let Ok(mut approvals) = self.chat_approvals.lock() {
            approvals.retain(|(conversation, _), _| *conversation != conversation_id);
        }

        if let Ok(mut responses) = self.responses.lock() {
            responses.retain(|(conversation, _), _| *conversation != conversation_id);
        }
    }

    pub fn await_response(&self, conversation_id: Uuid, request_id: &str, held: crate::response_editor::Held) -> oneshot::Receiver<Option<serde_json::Value>> {
        let (answer, receiver) = oneshot::channel();

        if let Ok(mut responses) = self.responses.lock() {
            responses.insert((conversation_id, request_id.to_string()), PendingResponse { held, answer });
        }

        receiver
    }

    pub fn held_response(&self, conversation_id: Uuid, request_id: &str) -> Option<crate::response_editor::Held> {
        self.responses.lock().ok().and_then(|responses| responses.get(&(conversation_id, request_id.to_string())).map(|pending| pending.held.clone()))
    }

    pub fn answer_response(&self, conversation_id: Uuid, request_id: &str, send: Option<serde_json::Value>) -> bool {
        let pending = self.responses.lock().ok().and_then(|mut responses| responses.remove(&(conversation_id, request_id.to_string())));

        pending.is_some_and(|pending| pending.answer.send(send).is_ok())
    }

    pub(crate) fn open_memories(&self, session_id: Uuid, session: crate::memories_link::Session) {
        self.memories_sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(session_id, session);
    }

    pub(crate) fn hear_memories(&self, node_id: Uuid, session_id: Uuid, heard: crate::memories_link::Heard) {
        let sessions = self.memories_sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

        if let Some(session) = sessions.get(&session_id).filter(|session| session.node_id == node_id) {
            let _ = session.heard.send(heard);
        }
    }

    pub(crate) fn ask_memories(&self, owner: Uuid, heard: crate::memories_link::Heard) -> bool {
        let sessions = self.memories_sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

        sessions.values().find(|session| session.owner == owner).is_some_and(|session| session.heard.send(heard).is_ok())
    }

    pub(crate) fn complete_memories(&self, session_id: Uuid) {
        if let Some(session) = self.memories_sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_mut(&session_id) {
            session.is_complete = true;
        }
    }

    pub(crate) fn is_memories_complete(&self, owner: Uuid) -> bool {
        self.memories_sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner).values().any(|session| session.owner == owner && session.is_complete)
    }

    pub(crate) fn close_memories(&self, session_id: Uuid) {
        self.memories_sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&session_id);
    }

    pub(crate) fn note_memories(&self, node_id: Uuid, found: bool) {
        let mut machines = self.memories_machines.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

        if found {
            machines.insert(node_id);
        } else {
            machines.remove(&node_id);
        }
    }

    pub(crate) fn has_memories(&self, node_id: Uuid) -> bool {
        self.memories_machines.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(&node_id)
    }

    fn forget_memories_of(&self, node_id: Uuid) {
        self.note_memories(node_id, false);
        self.memories_sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|_, session| session.node_id != node_id);
    }

    pub fn register(&self, node_id: Uuid, sender: mpsc::UnboundedSender<ControlToNode>) -> Uuid {
        let connection_id = Uuid::new_v4();
        self.forget_send_now_on(node_id);
        self.forget_memories_of(node_id);

        let replaced = self.nodes.lock().ok().and_then(|mut nodes| nodes.insert(node_id, NodeConnection { connection_id, sender, sessions: HashSet::new(), greeted: false }));

        if replaced.is_some() {
            tracing::warn!("node {node_id} connected again, so its earlier connection is closed. If this repeats, two processes are running with the same node credential.");
        }

        connection_id
    }

    pub fn unregister(&self, node_id: Uuid, connection_id: Uuid) -> bool {
        let Ok(mut nodes) = self.nodes.lock() else {
            return false;
        };

        if nodes.get(&node_id).is_some_and(|connection| connection.connection_id == connection_id) {
            nodes.remove(&node_id);
            drop(nodes);
            self.forget_send_now_on(node_id);
            self.forget_resources_of(node_id);
            self.forget_git_chunks_of(node_id);
            self.forget_memories_of(node_id);

            return true;
        }

        false
    }

    pub fn disconnect(&self, node_id: Uuid) {
        if let Ok(mut nodes) = self.nodes.lock() {
            nodes.remove(&node_id);
        }

        self.forget_send_now_on(node_id);
        self.forget_resources_of(node_id);
        self.forget_git_chunks_of(node_id);
        self.forget_memories_of(node_id);
    }

    pub fn begin_request<A: NodeAnswer>(&self, node_id: Uuid, message: impl FnOnce(Uuid) -> ControlToNode) -> Option<(Uuid, oneshot::Receiver<A>)> {
        let pending = A::pending(self);
        let (request_id, answered) = pending.register(node_id);

        if self.send(node_id, message(request_id)) {
            Some((request_id, answered))
        } else {
            pending.forget(request_id);
            None
        }
    }

    pub fn forget_request<A: NodeAnswer>(&self, request_id: Uuid) {
        A::pending(self).forget(request_id);
    }

    pub fn answer<A: NodeAnswer>(&self, node_id: Uuid, request_id: Uuid, answer: A) {
        A::pending(self).answer(node_id, request_id, answer);
    }

    pub fn hold_git_chunk(&self, node_id: Uuid, request_id: Uuid, seq: u32, data: String) {
        if let Ok(mut held) = self.git_chunks.lock() {
            let (owner, pieces) = held.entry(request_id).or_insert_with(|| (node_id, Vec::new()));

            if *owner == node_id {
                pieces.push((seq, data));
            }
        }
    }

    pub fn take_git_chunks(&self, node_id: Uuid, request_id: Uuid) -> Vec<(u32, String)> {
        let taken = self.git_chunks.lock().ok().and_then(|mut held| match held.get(&request_id) {
            Some((owner, _)) if *owner != node_id => None,
            _ => held.remove(&request_id),
        });

        taken.map(|(_, pieces)| pieces).unwrap_or_default()
    }

    fn forget_git_chunks_of(&self, node_id: Uuid) {
        if let Ok(mut held) = self.git_chunks.lock() {
            held.retain(|_, (owner, _)| *owner != node_id);
        }
    }

    pub fn begin_backup(&self, assistant_id: Uuid) -> bool {
        let Ok(mut running) = self.backups.lock() else {
            return false;
        };

        match running.get_mut(&assistant_id) {
            Some(again) => {
                *again = true;
                false
            }
            None => {
                running.insert(assistant_id, false);
                true
            }
        }
    }

    pub fn end_backup(&self, assistant_id: Uuid) -> bool {
        let Ok(mut running) = self.backups.lock() else {
            return false;
        };

        match running.get_mut(&assistant_id) {
            Some(again) if *again => {
                *again = false;
                true
            }
            _ => {
                running.remove(&assistant_id);
                false
            }
        }
    }

    pub fn ask_workspace(&self, conversation_id: Uuid) {
        if let Ok(mut asks) = self.workspace_asks.lock() {
            asks.insert(conversation_id);
        }
    }

    pub fn take_workspace_ask(&self, conversation_id: Uuid) -> bool {
        self.workspace_asks.lock().is_ok_and(|mut asks| asks.remove(&conversation_id))
    }

    pub fn record_resources(&self, node_id: Uuid, sample: ResourceSample) {
        let Ok(mut resources) = self.resources.lock() else {
            return;
        };
        let watched = resources.entry(node_id).or_default();

        watched.history.push_back(CpuPoint { at_ms: sample.at_ms, cpu_percent: sample.cpu_percent });

        while watched.history.len() > RESOURCE_HISTORY {
            watched.history.pop_front();
        }

        watched.latest = Some(sample);
    }

    pub fn resources_of(&self, node_id: Uuid) -> NodeResources {
        let Ok(resources) = self.resources.lock() else {
            return NodeResources { latest: None, history: Vec::new() };
        };

        match resources.get(&node_id) {
            Some(watched) => NodeResources { latest: watched.latest.clone(), history: watched.history.iter().cloned().collect() },
            None => NodeResources { latest: None, history: Vec::new() },
        }
    }

    fn forget_resources_of(&self, node_id: Uuid) {
        if let Ok(mut resources) = self.resources.lock() {
            resources.remove(&node_id);
        }
    }

    pub fn begin_move(&self, progress: MoveProgress) -> bool {
        let Ok(mut moves) = self.moves.lock() else {
            return false;
        };

        if moves.get(&progress.conversation_id).is_some_and(|current| matches!(current.state, MoveState::Waiting | MoveState::Moving)) {
            return false;
        }

        moves.insert(progress.conversation_id, progress);

        true
    }

    pub fn set_move(&self, progress: MoveProgress) {
        if let Ok(mut moves) = self.moves.lock() {
            moves.insert(progress.conversation_id, progress);
        }
    }

    pub fn move_of(&self, conversation_id: Uuid) -> Option<MoveProgress> {
        self.moves.lock().ok().and_then(|moves| moves.get(&conversation_id).cloned())
    }

    pub fn is_moving(&self, conversation_id: Uuid) -> bool {
        self.move_of(conversation_id).is_some_and(|progress| progress.state == MoveState::Moving)
    }

    pub fn is_replaced(&self, node_id: Uuid, connection_id: Uuid) -> bool {
        self.nodes.lock().ok().and_then(|nodes| nodes.get(&node_id).map(|connection| connection.connection_id != connection_id)).unwrap_or(false)
    }

    pub fn is_online(&self, node_id: Uuid) -> bool {
        self.nodes.lock().is_ok_and(|nodes| nodes.get(&node_id).is_some_and(|connection| connection.greeted))
    }

    pub fn send(&self, node_id: Uuid, message: ControlToNode) -> bool {
        let Ok(nodes) = self.nodes.lock() else {
            return false;
        };

        nodes.get(&node_id).is_some_and(|connection| connection.sender.send(message).is_ok())
    }

    pub fn start_session(&self, node_id: Uuid, start: ControlToNode) -> bool {
        if let ControlToNode::StartSession { conversation_id, .. } = &start
            && let Ok(mut starts) = self.session_starts.lock()
        {
            starts.insert(*conversation_id, (node_id, std::time::Instant::now()));
        }

        self.send(node_id, start)
    }

    pub fn session_still_starting(&self, node_id: Uuid, conversation_id: Uuid) {
        if let Ok(mut starts) = self.session_starts.lock()
            && let Some((starting_on, heard)) = starts.get_mut(&conversation_id)
            && *starting_on == node_id
        {
            *heard = std::time::Instant::now();
        }
    }

    pub fn forget_session_start(&self, conversation_id: Uuid) {
        if let Ok(mut starts) = self.session_starts.lock() {
            starts.remove(&conversation_id);
        }
    }

    pub fn session_starting(&self, conversation_id: Uuid) -> bool {
        self.session_starts.lock().is_ok_and(|starts| starts.contains_key(&conversation_id))
    }

    pub fn session_start_overdue(&self, conversation_id: Uuid, grace: Duration) -> bool {
        self.session_starts.lock().is_ok_and(|starts| starts.get(&conversation_id).is_some_and(|(_, heard)| heard.elapsed() > grace))
    }

    pub fn set_sessions(&self, node_id: Uuid, sessions: HashSet<Uuid>) {
        if let Ok(mut nodes) = self.nodes.lock()
            && let Some(connection) = nodes.get_mut(&node_id)
        {
            connection.sessions = sessions;
            connection.greeted = true;
        }
    }

    pub fn add_session(&self, node_id: Uuid, conversation_id: Uuid) -> bool {
        let Ok(mut nodes) = self.nodes.lock() else {
            return false;
        };

        nodes.get_mut(&node_id).is_some_and(|connection| connection.sessions.insert(conversation_id))
    }

    pub fn sessions_of(&self, node_id: Uuid) -> Vec<Uuid> {
        let mut sessions: Vec<Uuid> = self.nodes.lock().ok().and_then(|nodes| nodes.get(&node_id).map(|connection| connection.sessions.iter().copied().collect())).unwrap_or_default();

        sessions.sort();

        sessions
    }

    pub fn has_session(&self, node_id: Uuid, conversation_id: Uuid) -> bool {
        self.nodes.lock().is_ok_and(|nodes| nodes.get(&node_id).is_some_and(|connection| connection.sessions.contains(&conversation_id)))
    }

    pub fn remove_session(&self, node_id: Uuid, conversation_id: Uuid) -> bool {
        self.forget_session_start(conversation_id);

        let Ok(mut nodes) = self.nodes.lock() else {
            return false;
        };

        nodes.get_mut(&node_id).is_some_and(|connection| connection.sessions.remove(&conversation_id))
    }

    pub fn track_oauth(&self, sign_in: String, pending: PendingOAuth) {
        if let Ok(mut sign_ins) = self.oauth_sign_ins.lock() {
            sign_ins.retain(|_, held| held.created.elapsed() < OAUTH_SIGN_IN_LIFETIME);
            sign_ins.insert(sign_in, pending);
        }
    }

    pub fn take_oauth(&self, sign_in: &str, artefacts: bool) -> Option<PendingOAuth> {
        let mut sign_ins = self.oauth_sign_ins.lock().ok()?;
        let waiting = sign_ins.get(sign_in).is_some_and(|pending| pending.artefacts == artefacts && matches!(pending.outcome, OAuthOutcome::Waiting) && pending.created.elapsed() < OAUTH_SIGN_IN_LIFETIME);

        if !waiting {
            return None;
        }

        sign_ins.remove(sign_in)
    }

    pub fn settle_oauth(&self, sign_in: String, mut pending: PendingOAuth, outcome: OAuthOutcome) {
        pending.outcome = outcome;

        if let Ok(mut sign_ins) = self.oauth_sign_ins.lock() {
            sign_ins.insert(sign_in, pending);
        }
    }

    pub fn oauth_status(&self, sign_in: &str, owner: Uuid) -> Option<OAuthSignInStatus> {
        let sign_ins = self.oauth_sign_ins.lock().ok()?;
        let pending = sign_ins.get(sign_in).filter(|pending| pending.owner == owner && pending.created.elapsed() < OAUTH_SIGN_IN_LIFETIME)?;

        Some(match &pending.outcome {
            OAuthOutcome::Waiting => OAuthSignInStatus { state: OAuthSignInState::Waiting, reason: None, server: None },
            OAuthOutcome::Held(_) => OAuthSignInStatus { state: OAuthSignInState::Connected, reason: None, server: None },
            OAuthOutcome::Connected => OAuthSignInStatus { state: OAuthSignInState::Connected, reason: None, server: pending.server },
            OAuthOutcome::Failed(reason) => OAuthSignInStatus { state: OAuthSignInState::Failed, reason: Some(reason.clone()), server: None },
        })
    }

    pub fn held_oauth(&self, sign_in: &str, owner: Uuid) -> Option<(PendingOAuth, crate::mcp_oauth::Tokens)> {
        let sign_ins = self.oauth_sign_ins.lock().ok()?;
        let pending = sign_ins.get(sign_in).filter(|pending| pending.owner == owner && pending.created.elapsed() < OAUTH_SIGN_IN_LIFETIME)?;

        match &pending.outcome {
            OAuthOutcome::Held(tokens) => Some((pending.clone(), tokens.clone())),
            _ => None,
        }
    }

    pub fn cancel_oauth(&self, sign_in: &str, owner: Uuid) {
        if let Ok(mut sign_ins) = self.oauth_sign_ins.lock()
            && sign_ins.get(sign_in).is_some_and(|pending| pending.owner == owner)
        {
            sign_ins.remove(sign_in);
        }
    }

    pub(crate) fn track_move(&self, app: MovedTo, owner: Uuid) -> Arc<std::sync::atomic::AtomicBool> {
        let cancel = Arc::<std::sync::atomic::AtomicBool>::default();
        self.app_moves.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert((app, owner), cancel.clone());

        cancel
    }

    pub(crate) fn cancel_move(&self, app: MovedTo, owner: Uuid) {
        if let Some(cancel) = self.app_moves.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&(app, owner)) {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub fn track_lastfm(&self, sign_in: String, pending: PendingLastFm) {
        if let Ok(mut sign_ins) = self.lastfm_sign_ins.lock() {
            sign_ins.retain(|_, held| held.created.elapsed() < OAUTH_SIGN_IN_LIFETIME);
            sign_ins.insert(sign_in, pending);
        }
    }

    pub fn take_lastfm(&self, sign_in: &str) -> Option<PendingLastFm> {
        let pending = self.lastfm_sign_ins.lock().ok()?.remove(sign_in)?;

        (pending.created.elapsed() < OAUTH_SIGN_IN_LIFETIME).then_some(pending)
    }

    pub fn track_freeagent(&self, sign_in: String, pending: PendingFreeAgent) {
        if let Ok(mut sign_ins) = self.freeagent_sign_ins.lock() {
            sign_ins.retain(|_, held| held.created.elapsed() < OAUTH_SIGN_IN_LIFETIME);
            sign_ins.insert(sign_in, pending);
        }
    }

    pub fn take_freeagent(&self, sign_in: &str) -> Option<PendingFreeAgent> {
        let pending = self.freeagent_sign_ins.lock().ok()?.remove(sign_in)?;

        (pending.created.elapsed() < OAUTH_SIGN_IN_LIFETIME).then_some(pending)
    }

    pub fn track_login(&self, login_id: Uuid, node_id: Uuid, user_id: Uuid) {
        if let Ok(mut logins) = self.logins.lock() {
            logins.insert(login_id, LoginOwner { node_id, user_id });
        }
    }

    pub fn login_owner(&self, login_id: Uuid) -> Option<LoginOwner> {
        self.logins.lock().ok().and_then(|logins| logins.get(&login_id).copied())
    }

    pub fn finish_login(&self, login_id: Uuid) {
        if let Ok(mut logins) = self.logins.lock() {
            logins.remove(&login_id);
        }
    }

    pub fn track_agent_update(&self, update_id: Uuid, node_id: Uuid, user_id: Uuid) {
        if let Ok(mut updates) = self.agent_updates.lock() {
            updates.insert(update_id, LoginOwner { node_id, user_id });
        }
    }

    pub fn agent_update_owner(&self, update_id: Uuid) -> Option<LoginOwner> {
        self.agent_updates.lock().ok().and_then(|updates| updates.get(&update_id).copied())
    }

    pub fn finish_agent_update(&self, update_id: Uuid) {
        if let Ok(mut updates) = self.agent_updates.lock() {
            updates.remove(&update_id);
        }
    }

    pub fn finish_logins_of(&self, node_id: Uuid) -> Vec<(Uuid, LoginOwner)> {
        let Ok(mut logins) = self.logins.lock() else {
            return Vec::new();
        };
        let finished: Vec<(Uuid, LoginOwner)> = logins.iter().filter(|(_, owner)| owner.node_id == node_id).map(|(login_id, owner)| (*login_id, *owner)).collect();

        logins.retain(|_, owner| owner.node_id != node_id);

        finished
    }

    pub fn track_terminal(&self, terminal_id: Uuid, node_id: Uuid, user_id: Uuid, conversation_id: Uuid, total: u64) {
        if let Ok(mut terminals) = self.terminals.lock() {
            terminals.insert(terminal_id, TerminalSession { owner: LoginOwner { node_id, user_id }, conversation_id, total, capture: None });
        }
    }

    pub fn terminal_owner(&self, terminal_id: Uuid) -> Option<LoginOwner> {
        self.terminals.lock().ok().and_then(|terminals| terminals.get(&terminal_id).map(|session| session.owner))
    }

    pub fn terminal_total(&self, terminal_id: Uuid) -> Option<u64> {
        self.terminals.lock().ok().and_then(|terminals| terminals.get(&terminal_id).map(|session| session.total))
    }

    pub fn terminals_of_conversation(&self, conversation_id: Uuid) -> Vec<Uuid> {
        let Ok(terminals) = self.terminals.lock() else {
            return Vec::new();
        };
        let mut found: Vec<Uuid> = terminals.iter().filter(|(_, session)| session.conversation_id == conversation_id).map(|(terminal_id, _)| *terminal_id).collect();
        found.sort();

        found
    }

    pub fn append_terminal_output(&self, terminal_id: Uuid, bytes: &[u8]) -> Option<u64> {
        let mut terminals = self.terminals.lock().ok()?;
        let session = terminals.get_mut(&terminal_id)?;
        let start = session.total;

        session.total += bytes.len() as u64;

        if let Some(capture) = &mut session.capture {
            capture.extend_from_slice(bytes);

            let excess = capture.len().saturating_sub(TERMINAL_CAPTURE_BYTES);
            capture.drain(..excess);
        }

        Some(start)
    }

    pub fn capture_terminal_output(&self, terminal_id: Uuid) {
        if let Ok(mut terminals) = self.terminals.lock() {
            if let Some(session) = terminals.get_mut(&terminal_id) {
                session.capture = Some(Vec::new());
            }
        }
    }

    pub fn captured_terminal_output(&self, terminal_id: Uuid) -> Option<Vec<u8>> {
        self.terminals.lock().ok()?.get(&terminal_id)?.capture.clone()
    }

    pub fn finish_terminal(&self, terminal_id: Uuid) {
        if let Ok(mut terminals) = self.terminals.lock() {
            terminals.remove(&terminal_id);
        }
    }

    pub fn finish_terminals_of(&self, node_id: Uuid, live: &HashSet<Uuid>) -> Vec<(Uuid, LoginOwner, Option<Vec<u8>>)> {
        let Ok(mut terminals) = self.terminals.lock() else {
            return Vec::new();
        };
        let finished: Vec<(Uuid, LoginOwner, Option<Vec<u8>>)> = terminals.iter().filter(|(terminal_id, session)| session.owner.node_id == node_id && !live.contains(terminal_id)).map(|(terminal_id, session)| (*terminal_id, session.owner, session.capture.clone())).collect();

        terminals.retain(|terminal_id, session| session.owner.node_id != node_id || live.contains(terminal_id));

        finished
    }

    pub fn mark_secrets_stale(&self, conversation_id: Uuid) {
        if let Ok(mut stale) = self.stale_secrets.lock() {
            stale.insert(conversation_id);
        }
    }

    pub fn secrets_stale(&self, conversation_id: Uuid) -> bool {
        self.stale_secrets.lock().is_ok_and(|stale| stale.contains(&conversation_id))
    }

    pub fn secrets_fresh(&self, conversation_id: Uuid) {
        if let Ok(mut stale) = self.stale_secrets.lock() {
            stale.remove(&conversation_id);
        }
    }

    pub fn mark_provider_stale(&self, conversation_id: Uuid) {
        if let Ok(mut stale) = self.stale_providers.lock() {
            stale.insert(conversation_id);
        }
    }

    pub fn provider_stale(&self, conversation_id: Uuid) -> bool {
        self.stale_providers.lock().is_ok_and(|stale| stale.contains(&conversation_id))
    }

    pub fn provider_fresh(&self, conversation_id: Uuid) {
        if let Ok(mut stale) = self.stale_providers.lock() {
            stale.remove(&conversation_id);
        }
    }

    pub fn expect_send_now(&self, conversation_id: Uuid, node_id: Uuid) {
        if let Ok(mut send_now) = self.send_now.lock() {
            send_now.insert(conversation_id, node_id);
        }
    }

    pub fn take_send_now(&self, conversation_id: Uuid) -> bool {
        self.send_now.lock().is_ok_and(|mut send_now| send_now.remove(&conversation_id).is_some())
    }

    pub fn claim_steer(self: &Arc<Self>, conversation_id: Uuid) -> Option<SteerClaim> {
        let claimed = self.steering.lock().is_ok_and(|mut steering| steering.insert(conversation_id));

        claimed.then(|| SteerClaim { hub: self.clone(), conversation_id })
    }

    fn forget_send_now_on(&self, node_id: Uuid) {
        if let Ok(mut send_now) = self.send_now.lock() {
            send_now.retain(|_, node| *node != node_id);
        }
    }

    pub fn await_prompt_acknowledgement(&self, prompt: UnacknowledgedPrompt) {
        if let Ok(mut unacknowledged) = self.unacknowledged.lock() {
            unacknowledged.push(prompt);
        }
    }

    pub fn acknowledge_prompt(&self, node_id: Uuid, conversation_id: Uuid, prompt_id: Uuid) {
        if let Ok(mut unacknowledged) = self.unacknowledged.lock() {
            unacknowledged.retain(|prompt| !(prompt.node_id == node_id && prompt.conversation_id == conversation_id && prompt.prompt_id == prompt_id));
        }
    }

    pub fn forget_prompts_of(&self, conversation_id: Uuid) {
        if let Ok(mut unacknowledged) = self.unacknowledged.lock() {
            unacknowledged.retain(|prompt| prompt.conversation_id != conversation_id);
        }
    }

    pub fn unacknowledged_prompts_of(&self, conversation_id: Uuid) -> Vec<UnacknowledgedPrompt> {
        self.unacknowledged.lock().map(|unacknowledged| unacknowledged.iter().filter(|prompt| prompt.conversation_id == conversation_id).cloned().collect()).unwrap_or_default()
    }

    pub fn unacknowledged_prompts_on(&self, node_id: Uuid, live: &HashSet<Uuid>) -> Vec<UnacknowledgedPrompt> {
        let Ok(mut unacknowledged) = self.unacknowledged.lock() else {
            return Vec::new();
        };

        unacknowledged.retain(|prompt| prompt.node_id != node_id || live.contains(&prompt.conversation_id));

        unacknowledged.iter().filter(|prompt| prompt.node_id == node_id).cloned().collect()
    }
}

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: Arc<Config>,
    pub hub: Arc<Hub>,
    pub stream: broadcast::Sender<Streamed>,
    pub rate_limiter: Arc<RateLimiter>,
    pub latest: Arc<LatestVersions>,
    pub readiness: Arc<Mutex<Readiness>>,
    pub http: reqwest::Client,
    pub http_public: reqwest::Client,
    pub forge_cache: Arc<ForgeCache>,
    pub apps_refreshes: Arc<Mutex<HashMap<Uuid, crate::coolify::AppsRefresh>>>,
    pub issue_replies: Arc<Mutex<HashMap<Uuid, crate::group_issues::IssueReply>>>,
    pub database_waits: Arc<Mutex<Option<crate::database_waits::Sample>>>,
}

impl AppState {
    pub async fn ask_node<A: NodeAnswer>(&self, node_id: Uuid, timeout: Duration, message: impl FnOnce(Uuid) -> ControlToNode) -> Option<A> {
        let (request_id, answered) = self.hub.begin_request::<A>(node_id, message)?;
        let span = tracing::info_span!("node", answer = std::any::type_name::<A>().rsplit("::").next().unwrap_or_default(), node = %node_id, node_ms = tracing::field::Empty);
        let answer = tracing::Instrument::instrument(tokio::time::timeout(timeout, answered), span.clone()).await.ok().and_then(Result::ok);
        span.record("node_ms", answer.as_ref().and_then(NodeAnswer::node_ms));
        self.hub.forget_request::<A>(request_id);

        answer
    }

    pub fn publish(&self, owner: Option<Uuid>, message: StreamMessage) {
        if let StreamMessage::Conversation(conversation) = &message
            && conversation.status != ConversationStatus::Working
            && !conversation.agent_active
        {
            crate::group_issues::end_reply(self, conversation.id, None);
        }

        let _ = self.stream.send(Streamed { owner, message });
    }

    pub async fn add_session(&self, node_id: Uuid, conversation_id: Uuid) -> ApiResult<()> {
        if self.hub.add_session(node_id, conversation_id) {
            publish_node(self, node_id).await?;
        }

        Ok(())
    }

    pub async fn remove_session(&self, node_id: Uuid, conversation_id: Uuid) -> ApiResult<()> {
        if self.hub.remove_session(node_id, conversation_id) {
            publish_node(self, node_id).await?;
        }

        Ok(())
    }

    pub fn finish_logins_of_node(&self, node_id: Uuid) {
        for (login_id, owner) in self.hub.finish_logins_of(node_id) {
            self.publish(Some(owner.user_id), StreamMessage::LoginFinished { login_id, ok: false });
        }

        crate::environments::finish_environments_of_node(self, node_id);
    }

    pub fn finish_terminals_of_node(&self, node_id: Uuid, live: &HashSet<Uuid>) {
        for (terminal_id, owner, captured) in self.hub.finish_terminals_of(node_id, live) {
            self.publish(Some(owner.user_id), StreamMessage::TerminalExited { terminal_id, exit_code: None });
            crate::action_items::run_ended_in_background(self, terminal_id, crate::action_items::RunEnd::Lost, captured);
        }
    }

    pub fn stop_terminals_of_conversation(&self, conversation_id: Uuid) {
        for terminal_id in self.hub.terminals_of_conversation(conversation_id) {
            let Some(owner) = self.hub.terminal_owner(terminal_id) else {
                continue;
            };

            let captured = self.hub.captured_terminal_output(terminal_id);

            self.hub.send(owner.node_id, ControlToNode::StopTerminal { terminal_id });
            self.hub.finish_terminal(terminal_id);
            self.publish(Some(owner.user_id), StreamMessage::TerminalExited { terminal_id, exit_code: None });
            crate::action_items::run_ended_in_background(self, terminal_id, crate::action_items::RunEnd::Stopped, captured);
        }
    }
}

pub fn new_token() -> String {
    use base64::Engine;

    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

pub fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}
