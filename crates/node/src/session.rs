use crate::attachments;
#[cfg(unix)]
use crate::pod::{PodLaunch, PodRuntime};
use crate::acp::{Action, Command, Direction, SessionSnapshot, SessionState, StartPlan};
use anyhow::{Context, Result, bail};
use mycelium_keeper::relay::Relay;
use mycelium_keeper::{Client, connect as connect_keeper, lock_path, socket_path};
use mycelium_proto::conversation::AgentId;
use mycelium_proto::link::NodeToControl;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, Write as _};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::io::WriteHalf;
use tokio::sync::mpsc;
use uuid::Uuid;

const KEEPER_SOCKET_ATTEMPTS: usize = 250;
const KEEPER_SOCKET_RETRY: Duration = Duration::from_millis(20);
const PREVIOUS_KEEPER_ATTEMPTS: usize = 750;
const CLOSE_PREVIOUS_KEEPER_AFTER: usize = 250;
const CANCEL_GRACE: Duration = Duration::from_secs(3);
const FULL_DISK_BYTES: u64 = 64 * 1024 * 1024;

#[cfg(unix)]
const LONGEST_SOCKET_PATH: usize = if cfg!(target_os = "linux") { 107 } else { 103 };

#[derive(Debug, Clone)]
pub struct Launch {
    pub agent: AgentId,
    pub account: Option<String>,
    pub keeper_binary: PathBuf,
    pub agent_command: Vec<String>,
    pub agent_env: Vec<(String, String)>,
    pub relay: Option<Relay>,
    pub mcp_servers: Vec<Value>,
    pub mcp_in_claude_options: bool,
    pub claude_settings: Option<PathBuf>,
    pub mcp_headers_file: Option<PathBuf>,
    pub instructions: Option<String>,
    pub cwd: PathBuf,
    pub resume: Option<String>,
    pub fork: bool,
    pub model: Option<String>,
    pub first_note: Option<String>,
    pub sandbox: Option<mycelium_keeper::sandbox::Rules>,
}

pub struct SessionSpec {
    pub conversation_id: Uuid,
    pub dir: PathBuf,
    pub launch: Option<Launch>,
    #[cfg(unix)]
    pub pods: Option<PodRuntime>,
}

enum Message {
    Command(Command),
    Ack(i64),
    Replay,
    Failure(i64, NodeToControl),
    CancelGrace(String),
}

#[derive(Clone)]
pub struct SessionHandle {
    messages: mpsc::UnboundedSender<Message>,
    acked: Arc<AtomicI64>,
    ended: Arc<AtomicBool>,
    acp_session_id: Arc<Mutex<Option<String>>>,
    busy: Arc<AtomicBool>,
    closing: Arc<AtomicBool>,
    launched_as: Option<(AgentId, Option<String>)>,
    last_active: Arc<AtomicU64>,
    cwd: Arc<Mutex<Option<PathBuf>>>,
}

fn now_millis() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as u64)
}

impl SessionHandle {
    pub fn running(&self) -> bool {
        !self.ended() && !self.closing.load(Ordering::SeqCst)
    }

    pub fn agent(&self) -> Option<AgentId> {
        self.launched_as.as_ref().map(|(agent, _)| *agent)
    }

    pub fn launched_as(&self, agent: AgentId, account: &Option<String>) -> bool {
        self.launched_as.as_ref().is_none_or(|(launched_agent, launched_account)| *launched_agent == agent && launched_account == account)
    }

    pub fn idle(&self) -> bool {
        self.running() && !self.busy.load(Ordering::SeqCst)
    }

    pub fn last_active(&self) -> u64 {
        self.last_active.load(Ordering::SeqCst)
    }

    pub fn working_folder(&self) -> Option<(PathBuf, Option<String>)> {
        let cwd = self.cwd.lock().ok()?.clone()?;
        let session_id = self.acp_session_id.lock().ok().and_then(|slot| slot.clone());

        Some((cwd, session_id))
    }

    pub fn close(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.command(Command::Close);
    }

    fn record_activity(&self, state: &SessionState) {
        self.busy.store(state.is_busy(), Ordering::SeqCst);
        self.last_active.store(now_millis(), Ordering::SeqCst);
    }

    pub fn acked(&self) -> i64 {
        self.acked.load(Ordering::SeqCst)
    }

    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    pub fn acp_session_id(&self) -> Option<String> {
        self.acp_session_id.lock().ok().and_then(|id| id.clone())
    }

    pub fn command(&self, command: Command) {
        let _ = self.messages.send(Message::Command(command));
    }

    pub fn ack(&self, seq: i64) {
        let _ = self.messages.send(Message::Ack(seq));
    }

    pub fn replay(&self) {
        let _ = self.messages.send(Message::Replay);
    }

    pub fn fail(&self, seq: i64, message: NodeToControl) {
        let _ = self.messages.send(Message::Failure(seq, message));
    }
}

fn acked_path(dir: &Path) -> PathBuf {
    dir.join("acked")
}

fn read_acked(dir: &Path) -> i64 {
    std::fs::read_to_string(acked_path(dir)).ok().and_then(|text| text.trim().parse().ok()).unwrap_or(0)
}

#[derive(Serialize, Deserialize)]
struct SavedState {
    state: SessionSnapshot,
    started: Option<NodeToControl>,
}

fn mcp_headers_run_path(dir: &Path) -> PathBuf {
    dir.join("mcp_headers_run")
}

fn snapshot_path(dir: &Path) -> PathBuf {
    dir.join("state.json")
}

fn load_snapshot(dir: &Path, base: i64) -> Option<SavedState> {
    let saved = std::fs::read_to_string(snapshot_path(dir)).ok().and_then(|text| serde_json::from_str::<SavedState>(&text).ok())?;

    (saved.state.position() >= base).then_some(saved)
}

fn written_prompts_path(dir: &Path) -> PathBuf {
    dir.join("prompts_written")
}

fn read_written_prompts(dir: &Path) -> HashSet<Uuid> {
    std::fs::read_to_string(written_prompts_path(dir)).map(|text| text.lines().filter_map(|line| Uuid::parse_str(line.trim()).ok()).collect()).unwrap_or_default()
}

fn closed_path(dir: &Path) -> PathBuf {
    dir.join("closed")
}

fn base_path(dir: &Path) -> PathBuf {
    dir.join("seq_base")
}

fn read_base(dir: &Path) -> i64 {
    std::fs::read_to_string(base_path(dir)).ok().and_then(|text| text.trim().parse().ok()).unwrap_or(0)
}

fn failure_seq_path(dir: &Path) -> PathBuf {
    dir.join("failure_seq")
}

fn read_failure_seq(dir: &Path) -> i64 {
    std::fs::read_to_string(failure_seq_path(dir)).ok().and_then(|text| text.trim().parse().ok()).unwrap_or(0)
}

pub fn next_failure_seq(dir: &Path) -> i64 {
    let seq = journal_head(dir).max(read_failure_seq(dir)) + 1;

    if let Err(error) = std::fs::create_dir_all(dir).and_then(|_| std::fs::write(failure_seq_path(dir), seq.to_string())) {
        tracing::warn!("could not record the failure seq: {error}");
    }

    seq
}

fn unsent_failures_path(dir: &Path) -> PathBuf {
    dir.join("unsent_failures.jsonl")
}

pub fn keep_failure(dir: &Path, message: &NodeToControl) {
    let line = serde_json::to_string(message).map_err(std::io::Error::other);
    let kept = line.and_then(|line| std::fs::OpenOptions::new().create(true).append(true).open(unsent_failures_path(dir)).and_then(|mut file| writeln!(file, "{line}")));

    if let Err(error) = kept {
        tracing::warn!("could not keep why the session failed: {error}");
    }
}

pub fn unsent_failures(dir: &Path) -> Vec<(i64, NodeToControl)> {
    let lines = std::fs::read_to_string(unsent_failures_path(dir)).unwrap_or_default();

    lines
        .lines()
        .filter_map(|line| match serde_json::from_str::<NodeToControl>(line).ok()? {
            NodeToControl::SessionFailed { conversation_id, seq, message } => Some((seq, NodeToControl::SessionFailed { conversation_id, seq, message })),
            _ => None,
        })
        .collect()
}

pub fn forget_failures(dir: &Path, acknowledged: i64) {
    let kept = unsent_failures(dir);

    if kept.is_empty() {
        return;
    }

    let left: Vec<String> = kept.iter().filter(|(seq, _)| *seq > acknowledged).filter_map(|(_, message)| serde_json::to_string(message).ok()).collect();
    let path = unsent_failures_path(dir);
    let written = if left.is_empty() { std::fs::remove_file(path) } else { std::fs::write(path, left.join("\n") + "\n") };

    if let Err(error) = written {
        tracing::warn!("could not forget an acknowledged failure: {error}");
    }
}

pub fn continue_sequence(dir: &Path, after: i64) {
    let seq = journal_head(dir).max(read_failure_seq(dir)).max(after);

    if let Err(error) = std::fs::create_dir_all(dir).and_then(|_| std::fs::write(failure_seq_path(dir), seq.to_string())) {
        tracing::warn!("could not record where the conversation's numbering continues: {error}");
    }
}

pub fn journal_head(dir: &Path) -> i64 {
    let entries = std::fs::read_to_string(dir.join("journal.jsonl")).map(|journal| journal.lines().count() as i64).unwrap_or(0);

    read_base(dir) + entries
}

pub fn spawn_session(spec: SessionSpec, out: mpsc::UnboundedSender<NodeToControl>) -> SessionHandle {
    let (messages, inbox) = mpsc::unbounded_channel();
    let acked = Arc::new(AtomicI64::new(read_acked(&spec.dir)));
    #[cfg(unix)]
    let local = spec.pods.is_none();
    #[cfg(windows)]
    let local = true;
    let already_ended = spec.launch.is_none() && (spec.dir.join("exit.json").exists() || (local && !socket_path(&spec.dir).exists()));
    let handle = SessionHandle { messages, acked: acked.clone(), ended: Arc::new(AtomicBool::new(already_ended)), acp_session_id: Arc::new(Mutex::new(None)), busy: Arc::new(AtomicBool::new(true)), closing: Arc::new(AtomicBool::new(false)), launched_as: spec.launch.as_ref().map(|launch| (launch.agent, launch.account.clone())), last_active: Arc::new(AtomicU64::new(now_millis())), cwd: Arc::new(Mutex::new(None)) };

    let base = if spec.launch.is_some() { start_new_journal_epoch(&spec.dir) } else { read_base(&spec.dir) };
    let saved = if spec.launch.is_none() { load_snapshot(&spec.dir, base) } else { None };
    let attach_after = saved.as_ref().map_or(0, |saved| (saved.state.position() - base) as usize);
    let started = saved.as_ref().and_then(|saved| saved.started.clone());
    if let Some(NodeToControl::SessionStarted { acp_session_id, .. }) = &started
        && let Ok(mut slot) = handle.acp_session_id.lock()
    {
        *slot = Some(acp_session_id.clone());
    }

    let mcp_headers_file = match &spec.launch {
        Some(launch) => {
            if let Some(file) = launch.mcp_headers_file.as_ref().and_then(|file| file.file_name()) {
                let _ = std::fs::write(mcp_headers_run_path(&spec.dir), file.as_encoded_bytes());
            }

            launch.mcp_headers_file.clone()
        }
        None => {
            let recorded = std::fs::read_to_string(mcp_headers_run_path(&spec.dir)).unwrap_or_else(|_| crate::config::MCP_HEADERS_FILE.to_string());
            let current = (!already_ended).then_some(recorded);
            let leftovers = std::fs::read_dir(&spec.dir).into_iter().flatten().flatten().filter(|entry| entry.file_name().to_str().is_some_and(|name| name.starts_with(crate::config::MCP_HEADERS_PREFIX) && Some(name) != current.as_deref()));
            for leftover in leftovers {
                let _ = std::fs::remove_file(leftover.path());
            }

            current.map(|name| spec.dir.join(name))
        }
    };

    let acked_now = acked.load(Ordering::SeqCst);
    let mut state = match saved {
        Some(saved) => SessionState::restore(spec.conversation_id, saved.state, acked_now),
        None => {
            let plan = spec.launch.as_ref().map(|launch| StartPlan { cwd: launch.cwd.display().to_string(), resume: launch.resume.clone(), fork: launch.fork, model: launch.model.clone(), first_note: launch.first_note.clone(), mcp_servers: launch.mcp_servers.clone(), mcp_in_claude_options: launch.mcp_in_claude_options, claude_settings: launch.claude_settings.as_ref().map(|file| file.display().to_string()), instructions: launch.instructions.clone() });

            SessionState::new(spec.conversation_id, plan, acked_now)
        }
    };
    if spec.launch.is_none() && closed_path(&spec.dir).exists() {
        state.mark_closing();
    }

    if let Ok(mut cwd) = handle.cwd.lock() {
        *cwd = state.cwd().map(PathBuf::from);
    }

    handle.record_activity(&state);

    let actor = Actor {
        conversation_id: spec.conversation_id,
        dir: spec.dir.clone(),
        base,
        attach_after,
        mcp_headers_file,
        out,
        handle: handle.clone(),
        outbox: VecDeque::new(),
        started,
        received_prompts: HashSet::new(),
        written_prompts: read_written_prompts(&spec.dir),
    };
    tokio::spawn(actor.run(spec, state, inbox));

    handle
}

fn start_new_journal_epoch(dir: &Path) -> i64 {
    let base = journal_head(dir).max(read_failure_seq(dir));

    if let Err(error) = std::fs::create_dir_all(dir).and_then(|_| std::fs::write(base_path(dir), base.to_string())) {
        tracing::warn!("could not record the journal base: {error}");
    }

    base
}

enum Writer {
    Keeper(WriteHalf<Client>),
    #[cfg(unix)]
    Pod(mpsc::UnboundedSender<Value>),
}

struct Connection {
    entries: mpsc::UnboundedReceiver<Value>,
    writer: Option<Writer>,
}

struct Actor {
    conversation_id: Uuid,
    dir: PathBuf,
    base: i64,
    attach_after: usize,
    mcp_headers_file: Option<PathBuf>,
    out: mpsc::UnboundedSender<NodeToControl>,
    handle: SessionHandle,
    outbox: VecDeque<(i64, NodeToControl)>,
    started: Option<NodeToControl>,
    received_prompts: HashSet<Uuid>,
    written_prompts: HashSet<Uuid>,
}

impl Actor {
    async fn run(mut self, spec: SessionSpec, mut state: SessionState, mut inbox: mpsc::UnboundedReceiver<Message>) {
        let before_this_session = unsent_failures(&self.dir).into_iter().filter(|(seq, _)| *seq <= self.base);
        self.outbox.extend(before_this_session);

        let connection = connect(&spec, self.attach_after).await;
        let mut connection = match connection {
            Ok(connection) => connection,
            Err(error) => {
                tracing::error!(conversation = %self.conversation_id, "keeper unavailable: {error:#}");
                self.handle.ended.store(true, Ordering::SeqCst);
                self.forget_mcp_headers();
                let seq = next_failure_seq(&self.dir);
                let message = NodeToControl::SessionFailed { conversation_id: self.conversation_id, seq, message: format!("{error:#}") };
                keep_failure(&self.dir, &message);
                self.emit_unsent_failures();
                self.serve_commands_only(inbox).await;

                return;
            }
        };

        let mut stream_open = true;
        loop {
            tokio::select! {
                entry = connection.entries.recv(), if stream_open => {
                    let Some(entry) = entry else {
                        stream_open = false;

                        if !self.handle.ended() {
                            self.handle.ended.store(true, Ordering::SeqCst);
                            let actions = state.on_keeper_lost();
                            self.perform(actions, &mut connection).await;
                        }

                        self.emit_unsent_failures();

                        if state.is_closing() {
                            let _ = self.out.send(NodeToControl::SessionClosed { conversation_id: self.conversation_id });
                        }

                        continue;
                    };

                    let actions = self.interpret(&mut state, entry);
                    self.perform(actions, &mut connection).await;
                    self.handle.record_activity(&state);
                }
                message = inbox.recv() => {
                    let Some(message) = message else {
                        return;
                    };

                    match message {
                        Message::Command(command) => {
                            if matches!(command, Command::Close) {
                                self.record_close_request();
                            }

                            if let Command::Prompt { prompt_id, .. } = &command
                                && self.is_duplicate_prompt(*prompt_id)
                            {
                                continue;
                            }

                            let cancelling = matches!(command, Command::Cancel);
                            let actions = state.on_command(command);
                            self.perform(actions, &mut connection).await;
                            self.handle.record_activity(&state);

                            if let Some(turn) = state.open_turn().filter(|_| cancelling) {
                                self.expect_agent_to_answer_cancel(turn);
                            }
                        }
                        Message::Ack(seq) => self.acknowledge(seq, &mut state),
                        Message::Replay => self.replay(),
                        Message::Failure(seq, message) if !stream_open => self.emit(seq, message),
                        Message::Failure(..) => {}
                        Message::CancelGrace(turn) => {
                            if state.open_turn().as_deref() != Some(turn.as_str()) {
                                continue;
                            }

                            let actions = state.end_turn_unanswered();
                            self.perform(actions, &mut connection).await;
                            self.handle.record_activity(&state);
                        }
                    }
                }
            }
        }
    }

    async fn serve_commands_only(&mut self, mut inbox: mpsc::UnboundedReceiver<Message>) {
        while let Some(message) = inbox.recv().await {
            match message {
                Message::Ack(seq) => {
                    self.outbox.retain(|(entry_seq, _)| *entry_seq > seq);
                }
                Message::Replay => self.replay(),
                Message::Failure(seq, message) => self.emit(seq, message),
                Message::Command(_) | Message::CancelGrace(_) => {}
            }
        }
    }

    fn forget_mcp_headers(&self) {
        if let Some(file) = &self.mcp_headers_file {
            let _ = std::fs::remove_file(file);
        }
    }

    fn interpret(&mut self, state: &mut SessionState, entry: Value) -> Vec<Action> {
        if entry.get("live").is_some() {
            let mut actions = state.on_live();

            if !self.handle.ended() {
                actions.extend(state.end_if_never_started());
            }

            return actions;
        }

        if let Some(code) = entry.get("exit") {
            self.handle.ended.store(true, Ordering::SeqCst);
            self.forget_mcp_headers();

            return state.on_exit(code.as_i64().unwrap_or(-1), entry.get("reason").and_then(Value::as_str));
        }

        let Some(seq) = entry.get("seq").and_then(Value::as_i64) else {
            return Vec::new();
        };
        let direction = if entry.get("dir").and_then(Value::as_str) == Some("out") { Direction::Out } else { Direction::In };

        state.on_entry(self.base + seq, direction, entry.get("frame").cloned().unwrap_or(Value::Null))
    }

    async fn perform(&mut self, actions: Vec<Action>, connection: &mut Connection) {
        for action in actions {
            match action {
                Action::Emit(seq, message) => self.emit(seq, message),
                Action::Started(message) => {
                    self.started = Some(message.clone());

                    if !self.handle.ended() {
                        let _ = self.out.send(message);
                    }
                }
                Action::Reply(message) => {
                    let _ = self.out.send(message);
                }
                Action::Send(frame) => write_to_keeper(connection, json!({"send": frame})).await,
                Action::PromptWritten(prompt_id) => {
                    if connection.writer.is_some() && !self.handle.ended() {
                        self.record_written_prompt(prompt_id);
                    }
                }
                Action::SaveAttachments { cwd, files } => {
                    if let Err(error) = attachments::save(std::path::Path::new(&cwd), &files) {
                        tracing::warn!(conversation = %self.conversation_id, "could not save the attachments: {error}");
                    }
                }
                Action::CloseKeeper => write_to_keeper(connection, json!({"close": true})).await,
            }
        }

        if let Ok(mut slot) = self.handle.acp_session_id.lock()
            && slot.is_none()
            && let Some(NodeToControl::SessionStarted { acp_session_id, .. }) = &self.started
        {
            *slot = Some(acp_session_id.clone());
        }
    }

    fn expect_agent_to_answer_cancel(&self, turn: String) {
        let messages = self.handle.messages.clone();

        tokio::spawn(async move {
            tokio::time::sleep(CANCEL_GRACE).await;
            let _ = messages.send(Message::CancelGrace(turn));
        });
    }

    fn is_duplicate_prompt(&mut self, prompt_id: Uuid) -> bool {
        if self.written_prompts.contains(&prompt_id) {
            let _ = self.out.send(NodeToControl::PromptReceived { conversation_id: self.conversation_id, prompt_id });

            return true;
        }

        !self.received_prompts.insert(prompt_id)
    }

    fn record_written_prompt(&mut self, prompt_id: Uuid) {
        self.written_prompts.insert(prompt_id);

        let appended = std::fs::OpenOptions::new().create(true).append(true).open(written_prompts_path(&self.dir)).and_then(|mut file| writeln!(file, "{prompt_id}"));
        if let Err(error) = appended {
            tracing::warn!(conversation = %self.conversation_id, "could not record the prompt: {error}");
        }

        let _ = self.out.send(NodeToControl::PromptReceived { conversation_id: self.conversation_id, prompt_id });
    }

    fn emit_unsent_failures(&mut self) {
        for (seq, message) in unsent_failures(&self.dir) {
            if !self.outbox.iter().any(|(sent, _)| *sent == seq) {
                self.emit(seq, message);
            }
        }
    }

    fn emit(&mut self, seq: i64, message: NodeToControl) {
        if matches!(message, NodeToControl::SessionFailed { .. }) {
            continue_sequence(&self.dir, seq);
        }

        self.outbox.push_back((seq, message.clone()));
        let _ = self.out.send(message);
    }

    fn acknowledge(&mut self, seq: i64, state: &mut SessionState) {
        if seq <= self.handle.acked.load(Ordering::SeqCst) {
            return;
        }

        self.handle.acked.store(seq, Ordering::SeqCst);
        state.set_acked(seq);
        self.outbox.retain(|(entry_seq, _)| *entry_seq > seq);

        if let Err(error) = std::fs::write(acked_path(&self.dir), seq.to_string()) {
            tracing::warn!(conversation = %self.conversation_id, "could not record acked seq: {error}");
        }

        if state.head() == seq {
            self.save_snapshot(state);
        }
    }

    fn save_snapshot(&self, state: &SessionState) {
        let saved = SavedState { state: state.snapshot(), started: self.started.clone() };
        let written = serde_json::to_string(&saved).map_err(std::io::Error::other).and_then(|text| std::fs::write(snapshot_path(&self.dir), text));
        if let Err(error) = written {
            tracing::warn!(conversation = %self.conversation_id, "could not record the session state: {error}");
        }
    }

    fn record_close_request(&self) {
        if let Err(error) = std::fs::write(closed_path(&self.dir), "") {
            tracing::warn!(conversation = %self.conversation_id, "could not record the close request: {error}");
        }
    }

    fn replay(&self) {
        if let Some(started) = &self.started
            && !self.handle.ended()
        {
            let _ = self.out.send(started.clone());
        }

        for (_, message) in &self.outbox {
            let _ = self.out.send(message.clone());
        }
    }
}

async fn write_to_keeper(connection: &mut Connection, message: Value) {
    let Some(writer) = connection.writer.as_mut() else {
        return;
    };

    match writer {
        Writer::Keeper(half) => {
            let line = format!("{message}\n");
            if let Err(error) = half.write_all(line.as_bytes()).await {
                tracing::warn!("keeper write failed: {error}");
            }
        }
        #[cfg(unix)]
        Writer::Pod(frames) => {
            let _ = frames.send(message);
        }
    }
}

async fn connect(spec: &SessionSpec, after: usize) -> Result<Connection> {
    #[cfg(unix)]
    if let Some(pods) = &spec.pods {
        return connect_pod(pods.clone(), spec, after).await;
    }

    if let Some(launch) = &spec.launch {
        let stream = start_keeper(&spec.dir, launch).await?;

        return attach(stream, 0).await;
    }

    match connect_keeper(&spec.dir).await {
        Ok(stream) => attach(stream, after).await,
        Err(_) => replay_ended_journal(&spec.dir, after),
    }
}

async fn attach(stream: Client, after: usize) -> Result<Connection> {
    let (read_half, mut write_half) = tokio::io::split(stream);
    let (entries_tx, entries) = mpsc::unbounded_channel();

    let attach = format!("{}\n", json!({"attach": {"after": after}}));
    write_half.write_all(attach.as_bytes()).await?;

    tokio::spawn(async move {
        let mut lines = BufReader::new(read_half).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(entry) = serde_json::from_str::<Value>(&line) else {
                continue;
            };

            if entries_tx.send(entry).is_err() {
                break;
            }
        }
    });

    Ok(Connection { entries, writer: Some(Writer::Keeper(write_half)) })
}

#[cfg(unix)]
async fn connect_pod(pods: PodRuntime, spec: &SessionSpec, after: usize) -> Result<Connection> {
    let (entries_tx, entries) = mpsc::unbounded_channel();
    let (frames_tx, frames) = mpsc::unbounded_channel();
    let launch = spec.launch.as_ref().map(|launch| PodLaunch { agent_command: launch.agent_command.clone(), agent_env: launch.agent_env.clone(), cwd: launch.cwd.display().to_string() });

    if launch.is_some() {
        clear_session_files(&spec.dir)?;
    } else if spec.dir.join("exit.json").exists() || pods.find(spec.conversation_id).await?.is_none() {
        return replay_ended_journal(&spec.dir, after);
    }

    let conversation_id = spec.conversation_id;
    let dir = spec.dir.clone();
    let lost = entries_tx.clone();
    tokio::spawn(async move {
        let bridged = pods.bridge(conversation_id, &dir, launch, after, entries_tx, frames).await;
        if let Err(error) = bridged {
            tracing::error!(conversation = %conversation_id, "the session's pod failed: {error:#}");
            let _ = lost.send(json!({"exit": -1}));
        }
    });

    Ok(Connection { entries, writer: Some(Writer::Pod(frames_tx)) })
}

fn clear_session_files(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let _ = std::fs::remove_file(acked_path(dir));
    let _ = std::fs::remove_file(snapshot_path(dir));
    let _ = std::fs::remove_file(closed_path(dir));
    let _ = std::fs::remove_file(socket_path(dir));
    let _ = std::fs::remove_file(dir.join("exit.json"));

    Ok(())
}

fn replay_ended_journal(dir: &Path, after: usize) -> Result<Connection> {
    let journal = std::fs::File::open(dir.join("journal.jsonl")).with_context(|| format!("The agent session at {} is gone.", dir.display()))?;
    let (entries_tx, entries) = mpsc::unbounded_channel();
    let exit = std::fs::read_to_string(dir.join("exit.json")).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()).filter(|exit| exit["exit"].is_i64()).unwrap_or_else(|| json!({"exit": -1}));

    std::thread::spawn(move || {
        for line in std::io::BufReader::new(journal).lines().skip(after).map_while(|line| line.ok()) {
            if let Ok(entry) = serde_json::from_str::<Value>(&line) {
                let _ = entries_tx.send(entry);
            }
        }

        let _ = entries_tx.send(json!({"live": true}));
        let _ = entries_tx.send(exit);
    });

    Ok(Connection { entries, writer: None })
}

async fn start_keeper(dir: &Path, launch: &Launch) -> Result<Client> {
    let mut keeper = launch_keeper(dir, launch).await?;
    let connected = connect_socket(dir).await;

    if connected.is_err() {
        let _ = keeper.kill().await;
    }

    tokio::spawn(async move {
        let _ = keeper.wait().await;
    });

    connected
}

async fn connect_socket(dir: &Path) -> Result<Client> {
    for _ in 0..KEEPER_SOCKET_ATTEMPTS {
        if let Ok(stream) = connect_keeper(dir).await {
            return Ok(stream);
        }

        tokio::time::sleep(KEEPER_SOCKET_RETRY).await;
    }

    bail!(keeper_did_not_start(dir, free_bytes(dir)));
}

fn free_bytes(path: &Path) -> Option<u64> {
    let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;

    disks.iter().filter(|disk| path.starts_with(disk.mount_point())).max_by_key(|disk| disk.mount_point().as_os_str().len()).map(|disk| disk.available_space())
}

fn keeper_did_not_start(dir: &Path, free: Option<u64>) -> String {
    match free {
        Some(free) if free < FULL_DISK_BYTES => {
            let shown = if free < 1024 * 1024 { format!("{free} bytes") } else { format!("{} MB", free / (1024 * 1024)) };

            format!("The keeper for this conversation did not start because the disk holding {} is full: {shown} free. Free some space on it, then retry.", dir.display())
        }
        _ => format!("The keeper for this conversation did not start. Check {}.", dir.join("stderr.log").display()),
    }
}

async fn wait_for_the_previous_keeper(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(lock_path(dir))?;
    let mut asked_to_close = None;

    for attempt in 0..PREVIOUS_KEEPER_ATTEMPTS {
        if attempt == CLOSE_PREVIOUS_KEEPER_AFTER {
            asked_to_close = ask_keeper_to_close(dir).await.ok();
        }

        match lock.try_lock() {
            Ok(()) => {
                drop(asked_to_close);
                lock.unlock()?;

                return Ok(());
            }
            Err(std::fs::TryLockError::WouldBlock) => tokio::time::sleep(KEEPER_SOCKET_RETRY).await,
            Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
        }
    }

    bail!("The previous keeper for this conversation is still running and did not stop. Stop it, then send the message again.");
}

async fn ask_keeper_to_close(dir: &Path) -> Result<Client> {
    let mut keeper = connect_keeper(dir).await?;
    keeper.write_all(format!("{}\n{}\n", json!({"attach": {"after": u64::MAX}}), json!({"close": true})).as_bytes()).await?;

    Ok(keeper)
}

async fn launch_keeper(dir: &Path, launch: &Launch) -> Result<tokio::process::Child> {
    #[cfg(unix)]
    let socket = socket_path(dir);

    #[cfg(unix)]
    if socket.as_os_str().len() > LONGEST_SOCKET_PATH {
        bail!(
            "The keeper's socket path {} is {} bytes, and Unix sockets allow {LONGEST_SOCKET_PATH}. Set state_dir in node.toml to a shorter directory, such as ~/.local/state/mycelium.",
            socket.display(),
            socket.as_os_str().len()
        );
    }

    wait_for_the_previous_keeper(dir).await?;
    clear_session_files(dir)?;

    let stderr = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("stderr.log"))?;

    let mut command = tokio::process::Command::new(&launch.keeper_binary);
    command.arg("keeper").arg("--dir").arg(dir);

    if launch.relay.is_some() {
        command.arg("--relay");
    }

    if let Some(rules) = &launch.sandbox {
        command.arg("--sandbox").arg(serde_json::to_string(rules)?);
    }

    command
        .arg("--")
        .args(&launch.agent_command)
        .envs(launch.agent_env.iter().map(|(name, value)| (name, value)))
        .stdin(if launch.relay.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::null())
        .stderr(stderr);
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP | windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    if launch.cwd.is_dir() {
        command.current_dir(&launch.cwd);
    }

    let mut child = command.spawn().with_context(|| format!("start the keeper {}", launch.keeper_binary.display()))?;

    if let (Some(relay), Some(mut stdin)) = (&launch.relay, child.stdin.take()) {
        stdin.write_all(&serde_json::to_vec(relay)?).await.context("give the keeper its model provider")?;
    }

    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keeper_that_did_not_start_on_a_full_disk_says_the_disk_is_full_and_how_much_is_free() {
        let dir = Path::new("/state/sessions/c1");

        assert_eq!(keeper_did_not_start(dir, Some(3 * 1024 * 1024)), "The keeper for this conversation did not start because the disk holding /state/sessions/c1 is full: 3 MB free. Free some space on it, then retry.");
        assert_eq!(keeper_did_not_start(dir, Some(512)), "The keeper for this conversation did not start because the disk holding /state/sessions/c1 is full: 512 bytes free. Free some space on it, then retry.");
        assert_eq!(keeper_did_not_start(dir, Some(40 * 1024 * 1024 * 1024)), format!("The keeper for this conversation did not start. Check {}.", dir.join("stderr.log").display()));
        assert_eq!(keeper_did_not_start(dir, None), format!("The keeper for this conversation did not start. Check {}.", dir.join("stderr.log").display()));
    }

    #[cfg(unix)]
    fn fake_keeper(dir: &Path, script: &str) -> Launch {
        use std::os::unix::fs::PermissionsExt as _;

        let binary = dir.join("fake-keeper");
        std::fs::write(&binary, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();

        Launch { agent: AgentId::Claude, account: None, keeper_binary: binary, agent_command: vec![], agent_env: vec![], relay: None, mcp_servers: vec![], mcp_in_claude_options: false, claude_settings: None, mcp_headers_file: None, instructions: None, cwd: PathBuf::from("/"), resume: None, fork: false, model: None, first_note: None, sandbox: None }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_new_keeper_starts_only_once_the_previous_keeper_has_let_go_of_the_session() {
        let tools = tempfile::tempdir().unwrap();
        let session = tempfile::tempdir().unwrap();
        let started = session.path().join("started");
        let launch = fake_keeper(tools.path(), &format!("touch {}", started.display()));
        let previous = std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(lock_path(session.path())).unwrap();
        previous.try_lock().unwrap();
        let watched = started.clone();
        let previous_keeper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let started_too_early = watched.exists();
            drop(previous);

            started_too_early
        });

        launch_keeper(session.path(), &launch).await.unwrap();

        assert!(!previous_keeper.join().unwrap(), "the new keeper started while the previous one still held the session");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_previous_keeper_nobody_is_attached_to_is_closed_so_the_session_can_start() {
        let tools = tempfile::tempdir().unwrap();
        let session = tempfile::tempdir().unwrap();
        let abandoned = tokio::spawn(mycelium_keeper::run(session.path().to_path_buf(), vec!["cat".into()], None, None));
        connect_socket(session.path()).await.unwrap();

        launch_keeper(session.path(), &fake_keeper(tools.path(), "true")).await.unwrap();

        tokio::time::timeout(Duration::from_secs(5), abandoned).await.expect("the abandoned keeper still runs").unwrap().unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_running_agent_that_never_got_a_session_is_closed_when_the_node_restarts_so_the_next_message_starts_a_new_one() {
        let session = tempfile::tempdir().unwrap();
        let agent = r#"read request; echo '{"jsonrpc": "2.0", "id": 1, "result": {}}'; exec sleep 600"#;
        let abandoned = tokio::spawn(mycelium_keeper::run(session.path().to_path_buf(), vec!["sh".into(), "-c".into(), agent.into()], None, None));
        connect_socket(session.path()).await.unwrap();
        let (out, mut sent) = mpsc::unbounded_channel();

        let handle = spawn_session(SessionSpec { conversation_id: Uuid::from_u128(7), dir: session.path().to_path_buf(), launch: None, pods: None }, out);

        let failure = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(NodeToControl::SessionFailed { message, .. }) = sent.recv().await {
                    return message;
                }
            }
        });
        assert_eq!(failure.await.expect("the session waits for an agent that never starts"), "Mycelium restarted on this node before the agent had started. Send the message again.");
        tokio::time::timeout(Duration::from_secs(5), abandoned).await.expect("the agent still runs").unwrap().unwrap();
        drop(handle);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_keeper_that_did_not_start_in_time_is_stopped_so_it_cannot_hold_the_session_later() {
        let tools = tempfile::tempdir().unwrap();
        let session = tempfile::tempdir().unwrap();
        let pid_file = tools.path().join("pid");
        let launch = fake_keeper(tools.path(), &format!("echo $$ > {}\nexec sleep 600", pid_file.display()));

        start_keeper(session.path(), &launch).await.unwrap_err();

        let pid: i32 = std::fs::read_to_string(pid_file).unwrap().trim().parse().unwrap();
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "the keeper still runs");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn why_a_keeper_could_not_start_is_kept_in_the_session_s_stderr_log() {
        let tools = tempfile::tempdir().unwrap();
        let session = tempfile::tempdir().unwrap();
        let launch = fake_keeper(tools.path(), "echo 'Error: Another keeper already runs the agent' >&2");

        launch_keeper(session.path(), &launch).await.unwrap();
        let error = connect_socket(session.path()).await.unwrap_err().to_string();
        let log = std::fs::read_to_string(session.path().join("stderr.log")).unwrap();

        assert!(error.contains("stderr.log"), "{error}");
        assert!(log.contains("Another keeper already runs the agent"), "{log}");
    }

    #[tokio::test]
    async fn a_state_directory_too_deep_for_a_unix_socket_is_refused_with_the_fix() {
        let dir = PathBuf::from("/tmp").join("d".repeat(120));
        let launch = Launch { agent: AgentId::Claude, account: None, keeper_binary: PathBuf::from("/bin/true"), agent_command: vec![], agent_env: vec![], relay: None, mcp_servers: vec![], mcp_in_claude_options: false, claude_settings: None, mcp_headers_file: None, instructions: None, cwd: PathBuf::from("/"), resume: None, fork: false, model: None, first_note: None, sandbox: None };

        let error = launch_keeper(&dir, &launch).await.unwrap_err().to_string();

        assert!(error.contains("Set state_dir in node.toml to a shorter directory"), "{error}");
        assert!(!dir.exists());
    }

    #[test]
    fn a_session_directory_told_where_numbering_continues_starts_its_next_journal_after_it() {
        let dir = tempfile::tempdir().unwrap();

        continue_sequence(dir.path(), 41);
        let base = start_new_journal_epoch(dir.path());
        continue_sequence(dir.path(), 5);

        assert_eq!((base, journal_head(dir.path()), next_failure_seq(dir.path())), (41, 41, 42));
    }

    fn actor_for_run(dir: &Path, headers_file: &Path) -> Actor {
        let (messages, _inbox) = mpsc::unbounded_channel();
        let (out, _replies) = mpsc::unbounded_channel();
        let handle = SessionHandle { messages, acked: Arc::new(AtomicI64::new(0)), ended: Arc::new(AtomicBool::new(false)), acp_session_id: Arc::new(Mutex::new(None)), busy: Arc::new(AtomicBool::new(false)), closing: Arc::new(AtomicBool::new(false)), launched_as: None, last_active: Arc::new(AtomicU64::new(0)), cwd: Arc::new(Mutex::new(None)) };

        Actor { conversation_id: Uuid::from_u128(1), dir: dir.to_path_buf(), base: 0, attach_after: 0, mcp_headers_file: Some(headers_file.to_path_buf()), out, handle, outbox: VecDeque::new(), started: None, received_prompts: HashSet::new(), written_prompts: HashSet::new() }
    }

    fn headers_helper_prints(config: &crate::config::NodeConfig, headers_file: &Path) -> Value {
        let server = config.mcp_servers_reading(headers_file);
        let printed = std::process::Command::new("sh").arg("-c").arg(server[0]["headersHelper"].as_str().unwrap()).output().unwrap();

        serde_json::from_slice(&printed.stdout).unwrap_or(Value::Null)
    }

    fn config_in(dir: &Path) -> crate::config::NodeConfig {
        crate::config::NodeConfig {
            control_plane: "https://mycelium.example/".into(),
            node_id: Uuid::nil(),
            token: "abc".into(),
            state_dir: dir.to_path_buf(),
            projects_root: dir.to_path_buf(),
            max_sessions: 8,
            kubernetes: crate::config::KubernetesConfig::default(),
        }
    }

    #[test]
    fn a_previous_runs_exit_leaves_the_headers_file_the_new_run_reads() {
        let dir = tempfile::tempdir().unwrap();
        let config = config_in(dir.path());
        let conversation_dir = config.sessions_dir().join(Uuid::from_u128(1).to_string());
        let previous_file = config.save_mcp_headers(Uuid::from_u128(1), Uuid::from_u128(10), "myc_session_previous").unwrap();
        let mut previous = actor_for_run(&conversation_dir, &previous_file);
        let current_file = config.save_mcp_headers(Uuid::from_u128(1), Uuid::from_u128(11), "myc_session_current").unwrap();
        let mut state = SessionState::new(Uuid::from_u128(1), None, 0);

        previous.interpret(&mut state, json!({"exit": 0}));

        assert!(!previous_file.exists());
        assert_eq!(headers_helper_prints(&config, &current_file), json!({"Authorization": "Bearer myc_session_current"}));
    }

    #[test]
    fn a_runs_own_exit_removes_its_headers_file() {
        let dir = tempfile::tempdir().unwrap();
        let config = config_in(dir.path());
        let conversation_dir = config.sessions_dir().join(Uuid::from_u128(1).to_string());
        let headers_file = config.save_mcp_headers(Uuid::from_u128(1), Uuid::from_u128(10), "myc_session_example").unwrap();
        let mut actor = actor_for_run(&conversation_dir, &headers_file);
        let mut state = SessionState::new(Uuid::from_u128(1), None, 0);

        actor.interpret(&mut state, json!({"exit": 0}));

        assert!(!headers_file.exists());
    }

    #[tokio::test]
    async fn reattaching_to_a_live_run_keeps_its_headers_file_and_removes_the_files_of_dead_runs() {
        let dir = tempfile::tempdir().unwrap();
        let config = config_in(dir.path());
        let conversation_dir = config.sessions_dir().join(Uuid::from_u128(1).to_string());
        let dead_file = config.save_mcp_headers(Uuid::from_u128(1), Uuid::from_u128(10), "myc_session_dead").unwrap();
        let live_file = config.save_mcp_headers(Uuid::from_u128(1), Uuid::from_u128(11), "myc_session_live").unwrap();
        std::fs::write(mcp_headers_run_path(&conversation_dir), live_file.file_name().unwrap().as_encoded_bytes()).unwrap();
        std::fs::write(conversation_dir.join("journal.jsonl"), "").unwrap();
        let _keeper = tokio::net::UnixListener::bind(socket_path(&conversation_dir)).unwrap();
        let (out, _replies) = mpsc::unbounded_channel();

        let handle = spawn_session(SessionSpec { conversation_id: Uuid::from_u128(1), dir: conversation_dir.clone(), launch: None, pods: None }, out);

        assert!(!handle.ended());
        assert!(!dead_file.exists());
        assert_eq!(headers_helper_prints(&config, &live_file), json!({"Authorization": "Bearer myc_session_live"}));
    }

    #[tokio::test]
    async fn reattaching_to_an_ended_run_removes_every_headers_file() {
        let dir = tempfile::tempdir().unwrap();
        let config = config_in(dir.path());
        let conversation_dir = config.sessions_dir().join(Uuid::from_u128(1).to_string());
        let ended_file = config.save_mcp_headers(Uuid::from_u128(1), Uuid::from_u128(10), "myc_session_ended").unwrap();
        std::fs::write(mcp_headers_run_path(&conversation_dir), ended_file.file_name().unwrap().as_encoded_bytes()).unwrap();
        std::fs::write(conversation_dir.join("journal.jsonl"), "").unwrap();
        let (out, _replies) = mpsc::unbounded_channel();

        let handle = spawn_session(SessionSpec { conversation_id: Uuid::from_u128(1), dir: conversation_dir.clone(), launch: None, pods: None }, out);

        assert!(handle.ended());
        assert!(!ended_file.exists());
    }
}
