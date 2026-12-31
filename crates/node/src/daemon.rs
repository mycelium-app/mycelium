use crate::acp::Command;
use crate::agent_updates::{AgentUpdate, UpdateQueue, UpdateStep, agent_programs, agent_tools, new_install_folder, pinned};
use crate::commands::{conversations_running_commands, running_processes};
use crate::agents::{CLAUDE_CODE_LATEST, cli_update_command, npm_install_into, sign_in_cli, wrapper_node, install_command, Tools, account_env, account_homes, accounts_dir, detect_agents, find_account, mark_rejected, login_command, login_minimum, login_state, new_account, report_version, resolve_program, sign_out, too_old_to_sign_in, update_command};
use crate::usage::{CODEX_USAGE_ENDPOINT, USAGE_ENDPOINT, USAGE_MIN_AGE, UsageCache, VIBE_BILLING_ENDPOINT};
use crate::instructions::deliver;
use crate::config::{NodeConfig, agent_command, codex_command, agent_env, config_path, with_developer_instructions};
use crate::firewall::Firewall;
use crate::firewall::authority::{Authority, extra_certificates};
use crate::firewall::proxy::Proxy;
use crate::join::hostname;
use crate::link::{Backoff, Liveness, run_link};
use crate::login::LoginManager;
#[cfg(unix)]
use crate::resources::Watcher;
use crate::ssh::SshServer;
#[cfg(unix)]
use crate::memories::MemoriesBridge;
#[cfg(unix)]
use crate::environment::EnvironmentManager;
use crate::terminal::{TerminalManager, user_shell};
#[cfg(unix)]
use crate::pod::PodRuntime;
#[cfg(unix)]
use crate::agents::pod_agents;
use crate::session::{Launch, SessionHandle, SessionSpec, forget_failures, keep_failure, next_failure_seq, spawn_session, unsent_failures};
use crate::transcripts::TranscriptFollower;
use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use mycelium_proto::api::KubernetesNode;
use mycelium_proto::conversation::{AgentId, AgentInfo, LoginInfo, LoginState, SessionPosition};
use mycelium_proto::firewall::RuleSet;
use mycelium_proto::link::{AgentProvider, ControlToNode, NodeToControl, ToolFingerprints};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use uuid::Uuid;

pub const VERSION: &str = match option_env!("MYCELIUM_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

const DIVERGED_NOTE: &str = "Your session was moved, and its earlier copy had turns that yours lacks. You may not remember everything said in this chat. Read the earlier messages with read_earlier_turns before relying on what you remember.";
const FILE_CHUNK_CHARS: usize = 1024 * 1024;
const UPDATE_EXIT_DELAY: Duration = Duration::from_millis(500);
const UPDATE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
#[cfg(unix)]
const RESOURCE_INTERVAL: Duration = Duration::from_secs(3);
#[cfg(unix)]
const POD_INTERVAL: Duration = Duration::from_secs(3);
const WORKING_COPY_INTERVAL: Duration = Duration::from_secs(2);
const BRANCH_COMMITS_INTERVAL: Duration = Duration::from_secs(30);
#[cfg(windows)]
const WINDOWS_ENVIRONMENT_UNAVAILABLE: &str = "Desktop environments are unavailable on this node.";
const USAGE_INTERVAL: Duration = Duration::from_secs(310);
const STARTING_REPORT_INTERVAL: Duration = Duration::from_secs(30);

type CommandSource = Arc<dyn Fn(AgentId) -> Vec<String> + Send + Sync>;
type LoginCommandSource = Arc<dyn Fn(AgentId, &str) -> Option<Vec<String>> + Send + Sync>;

#[derive(Clone)]
pub struct DaemonOptions {
    pub keeper_binary: PathBuf,
    pub agent_commands: CommandSource,
    pub login_commands: LoginCommandSource,
    pub backoff: Backoff,
    pub liveness: Liveness,
    pub home: PathBuf,
    pub transcript_roots: Vec<PathBuf>,
    pub transcript_poll: Duration,
    pub usage_endpoint: String,
    pub codex_usage_endpoint: String,
    pub vibe_billing_endpoint: String,
    pub node_releases: String,
    pub opencode_releases: String,
    pub codex_command: String,
}

impl DaemonOptions {
    pub fn from_environment() -> Result<DaemonOptions> {
        let home = dirs::home_dir().context("This machine has no home directory.")?;

        Ok(DaemonOptions {
            keeper_binary: std::env::current_exe().context("find the mycelium binary")?,
            agent_commands: Arc::new(agent_command),
            login_commands: Arc::new(login_command),
            backoff: Backoff::default(),
            liveness: Liveness::default(),
            transcript_roots: vec![home.join(".claude").join("projects"), home.join(".codex").join("sessions")],
            transcript_poll: Duration::from_secs(2),
            usage_endpoint: USAGE_ENDPOINT.to_string(),
            codex_usage_endpoint: CODEX_USAGE_ENDPOINT.to_string(),
            vibe_billing_endpoint: VIBE_BILLING_ENDPOINT.to_string(),
            node_releases: NODE_RELEASES.to_string(),
            opencode_releases: crate::opencode::RELEASES.to_string(),
            codex_command: codex_command(),
            home,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct StatusFile {
    pub pid: u32,
    pub connected: bool,
}

pub fn status_file_path(state_dir: &Path) -> PathBuf {
    state_dir.join("status.json")
}

pub struct Daemon {
    config: NodeConfig,
    config_file: PathBuf,
    options: DaemonOptions,
    out: mpsc::UnboundedSender<NodeToControl>,
    working_copy_marks: Mutex<HashMap<Uuid, String>>,
    sessions: Mutex<HashMap<Uuid, SessionHandle>>,
    sync_settings: Mutex<HashMap<Uuid, mycelium_proto::link::SyncSettings>>,
    launched_secrets: Mutex<HashMap<Uuid, Vec<(String, String)>>>,
    firewall: Firewall,
    relay_port: u16,
    proxy: Arc<Proxy>,
    refused_starts: Mutex<std::collections::HashSet<Uuid>>,
    assistants: Mutex<std::collections::HashSet<Uuid>>,
    waiting_for_install: Mutex<HashMap<Uuid, Vec<ControlToNode>>>,
    logins: LoginManager,
    agent_updates: crate::login::Running,
    update_queue: UpdateQueue,
    usage: Arc<UsageCache>,
    usage_wanted: Arc<tokio::sync::Notify>,
    probed: Mutex<std::collections::HashSet<AgentId>>,
    terminals: TerminalManager,
    #[cfg(unix)]
    environments: EnvironmentManager,
    ssh: SshServer,
    #[cfg(unix)]
    memories: MemoriesBridge,
    #[cfg(unix)]
    watcher: Watcher,
    transcripts: Mutex<TranscriptFollower>,
    connected: AtomicBool,
    #[cfg(unix)]
    pods: Option<PodRuntime>,
}

async fn update_steps(options: &DaemonOptions, state_dir: &Path, tools: &Path, agent: AgentId, version: &str) -> Vec<Result<UpdateStep, String>> {
    let program = (options.agent_commands)(agent).into_iter().next().unwrap_or_default();
    let adapter = PathBuf::from(&program).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let cli = sign_in_cli(&*options.login_commands, agent);
    let Some(installed) = resolve_program(&program) else {
        return vec![first_install(options, state_dir, tools, agent, version, adapter).await];
    };
    let mut steps = Vec::new();
    let current = report_version(&installed).await.is_some_and(|reported| reported.split_whitespace().next_back() == Some(version) || reported.ends_with(&format!("v{version}")));

    if !current && agent == AgentId::Opencode {
        let from_nix = std::fs::canonicalize(&installed).is_ok_and(|real| real.starts_with("/nix/store"));

        steps.push(match from_nix || Path::new(&program).components().count() > 1 {
            true => Err(format!("OpenCode on this node is set to run {}, so Mycelium cannot switch it to another version. Update it there.", installed.display())),
            false => first_install(options, state_dir, tools, agent, version, adapter).await,
        });
    } else if !current {
        let folder = new_install_folder(tools);

        steps.push(update_command(agent, version, &installed, &folder).and_then(|command| {
            let programs = if command.contains(&"--prefix".to_string()) { vec![adapter] } else { Vec::new() };

            if !programs.is_empty() && Path::new(&program).components().count() > 1 {
                return Err(format!("{} on this node is set to run {program}, so Mycelium cannot switch it to another version. Update it there.", agent.display_name()));
            }

            Ok(UpdateStep { command, folder, programs, node: wrapper_node(&installed), otherwise: None })
        }));
    }

    if let Some(cli) = cli {
        let folder = new_install_folder(tools);
        let managed = |folder: PathBuf| UpdateStep { command: npm_install_into(&folder, CLAUDE_CODE_LATEST), folder, programs: vec!["claude".to_string()], node: None, otherwise: None };

        steps.extend(cli_update_command(agent, &cli, &folder).map(|command| {
            command.map(|command| match command.first().is_some_and(|program| program == "npm") {
                true => managed(folder.clone()),
                false => UpdateStep { command, folder: folder.clone(), programs: Vec::new(), node: None, otherwise: Some(Box::new(managed(new_install_folder(tools)))) },
            })
        }));
    }

    steps
}

async fn first_install(options: &DaemonOptions, state_dir: &Path, tools: &Path, agent: AgentId, version: &str, adapter: String) -> Result<UpdateStep, String> {
    let npm = resolve_program("npm");
    let uv = resolve_program("uv");
    let download = match (&npm, agent) {
        (None, AgentId::Claude | AgentId::Codex) => node_download(&options.node_releases).await,
        _ => None,
    };
    let folder = new_install_folder(tools);
    let command = install_command(agent, version, &Tools { npm: npm.as_deref(), uv: uv.as_deref(), node_download: download.as_deref(), node_folder: &node_tools(state_dir), opencode_releases: &options.opencode_releases, prefix: &folder })?;
    let missing_cli = match agent {
        AgentId::Claude => Some("claude"),
        AgentId::Codex => Some("codex"),
        AgentId::Vibe | AgentId::Opencode => None,
    };
    let programs = match agent {
        AgentId::Vibe => Vec::new(),
        _ => std::iter::once(adapter).chain(missing_cli.filter(|cli| resolve_program(cli).is_none()).map(str::to_string)).collect(),
    };

    Ok(UpdateStep { command, folder, programs, node: None, otherwise: None })
}

pub fn node_tools(state_dir: &Path) -> PathBuf {
    state_dir.join("tools").join("node")
}

#[cfg(unix)]
fn node_programs(state_dir: &Path) -> PathBuf {
    node_tools(state_dir).join("bin")
}

#[cfg(windows)]
fn node_programs(state_dir: &Path) -> PathBuf {
    node_tools(state_dir)
}

async fn node_download(releases: &str) -> Option<String> {
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("macos", "x86_64") => "darwin-x64",
        ("macos", "aarch64") => "darwin-arm64",
        ("windows", "x86_64") => "win-x64",
        ("windows", "aarch64") => "win-arm64",
        _ => return None,
    };
    let archive = match std::env::consts::OS {
        "windows" => "zip",
        _ => "tar.gz",
    };
    let base = releases.trim_end_matches('/');
    let index: serde_json::Value = reqwest::get(format!("{base}/index.json")).await.ok()?.json().await.ok()?;
    let version = index.as_array()?.iter().find(|release| release["lts"].is_string())?["version"].as_str()?.to_string();

    Some(format!("{base}/{version}/node-{version}-{platform}.{archive}"))
}

const NODE_RELEASES: &str = "https://nodejs.org/dist";

fn with_installed_tools(state_dir: &Path, home: &Path) {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let managed = agent_programs(state_dir);
    let mut folders: Vec<PathBuf> = std::iter::once(managed.clone()).chain(std::env::split_paths(&current).filter(|folder| *folder != managed)).collect();

    for folder in [node_programs(state_dir), home.join(".local").join("bin")] {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }

    if let Ok(joined) = std::env::join_paths(folders) {
        unsafe { std::env::set_var("PATH", joined) };
    }
}

pub async fn run_daemon(config: NodeConfig, config_file: PathBuf, options: DaemonOptions) -> Result<()> {
    with_installed_tools(&config.state_dir, &options.home);
    crate::config::create_private_directory(&config.sessions_dir())?;

    let (out, out_rx) = mpsc::unbounded_channel();
    #[cfg(unix)]
    let pods = match config.kubernetes.enabled {
        true => Some(PodRuntime::connect(config.kubernetes.clone(), config.node_id).await?),
        false => None,
    };
    #[cfg(unix)]
    let agents = match &pods {
        Some(_) => pod_agents(),
        None => detect_agents(|agent| (options.agent_commands)(agent), |agent| sign_in_cli(&*options.login_commands, agent)).await,
    };
    #[cfg(windows)]
    if config.kubernetes.enabled {
        anyhow::bail!("Kubernetes outposts are unavailable on this node.");
    }

    #[cfg(windows)]
    let agents = detect_agents(|agent| (options.agent_commands)(agent), |agent| sign_in_cli(&*options.login_commands, agent)).await;
    let logins_home = options.home.clone();
    let logins_accounts = accounts_dir(&config.state_dir);
    let usage = Arc::new(UsageCache::new(&options.usage_endpoint, &options.codex_usage_endpoint, &options.codex_command, USAGE_MIN_AGE).with_vibe_endpoint(&options.vibe_billing_endpoint));
    let logins_usage = usage.clone();
    let usage_wanted = Arc::new(tokio::sync::Notify::new());
    let wake_usage = usage_wanted.clone();
    let login_report = Arc::new(move || {
        wake_usage.notify_one();

        NodeToControl::Logins { logins: login_state(&logins_home, &logins_accounts, &agents, &logins_usage) }
    });
    let transcripts = TranscriptFollower::new(options.home.clone(), options.transcript_roots.clone(), config.state_dir.join("transcripts.json"), out.clone());

    let firewall = Firewall::open(&config.state_dir, out.clone());
    let relay_port = crate::firewall::relay::serve(firewall.clone()).await?;
    let extra = extra_certificates();
    let trusted = extra.as_ref().and_then(|text| reqwest::Certificate::from_pem_bundle(text.as_bytes()).ok()).unwrap_or_default();
    let authority = Authority::open(&config.state_dir, extra.as_deref())?;
    let reachable_from_pods = config.kubernetes.enabled && config.kubernetes.proxy_host.is_some();
    let proxy = Proxy::start(firewall.clone(), authority, reqwest::Client::builder().tls_certs_merge(trusted), &config.control_plane, reachable_from_pods).await?;
    let tmux_dir = cfg!(unix).then(|| config.state_dir.join("tmux"));
    let daemon = Arc::new(Daemon {
        logins: LoginManager::new(out.clone(), login_report),
        agent_updates: Default::default(),
        update_queue: UpdateQueue::start(),
        usage,
        usage_wanted,
        probed: Mutex::default(),
        terminals: TerminalManager::new(out.clone(), user_shell(), tmux_dir.as_deref()),
        #[cfg(unix)]
        environments: EnvironmentManager::new(out.clone(), std::env::var_os("PATH").unwrap_or_default()),
        ssh: SshServer::new(out.clone(), config.ssh_host_key_path(), options.home.clone(), user_shell()),
        #[cfg(unix)]
        memories: MemoriesBridge::new(out.clone(), std::env::var_os("XDG_DATA_HOME"), &options.home),
        #[cfg(unix)]
        watcher: Watcher::new(out.clone(), PathBuf::from("/proc"), watched_disks(&config.projects_root), RESOURCE_INTERVAL),
        transcripts: Mutex::new(transcripts),
        sessions: Mutex::new(HashMap::new()),
        sync_settings: Mutex::new(HashMap::new()),
        working_copy_marks: Mutex::default(),
        launched_secrets: Mutex::new(HashMap::new()),
        relay_port,
        proxy,
        firewall,
        refused_starts: Mutex::new(std::collections::HashSet::new()),
        assistants: Mutex::new(std::collections::HashSet::new()),
        waiting_for_install: Mutex::default(),
        connected: AtomicBool::new(false),
        #[cfg(unix)]
        pods,
        config,
        config_file,
        options,
        out,
    });

    daemon.reattach_sessions();
    daemon.write_status();
    tokio::spawn(follow_transcripts(daemon.clone()));
    tokio::spawn(follow_usage(daemon.clone()));
    tokio::spawn(follow_working_copies(daemon.clone()));
    tokio::spawn(report_starting_sessions(daemon.clone()));

    #[cfg(unix)]
    if daemon.pods.is_some() {
        tokio::spawn(follow_pods(daemon.clone()));
    }

    let shutdown = async {
        #[cfg(unix)]
        {
            let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
            tokio::select! {
                _ = terminate.recv() => Ok(()),
                result = tokio::signal::ctrl_c() => result,
            }
        }

        #[cfg(windows)]
        tokio::signal::ctrl_c().await
    };
    let linked = run_link(daemon.clone(), out_rx);

    tokio::select! {
        result = linked => result,
        result = shutdown => {
            result?;
            #[cfg(unix)]
            daemon.environments.stop_all().await;

            Ok(())
        }
    }
}

#[cfg(unix)]
fn watched_disks(projects_root: &Path) -> Vec<PathBuf> {
    use std::os::unix::fs::MetadataExt;

    let root = PathBuf::from("/");
    let on_root = |path: &Path| std::fs::metadata(path).ok().zip(std::fs::metadata("/").ok()).is_some_and(|(left, right)| left.dev() == right.dev());

    if projects_root.exists() && !on_root(projects_root) {
        return vec![root, projects_root.to_path_buf()];
    }

    vec![root]
}

async fn follow_transcripts(daemon: Arc<Daemon>) {
    let mut ticker = tokio::time::interval(daemon.options.transcript_poll);

    loop {
        ticker.tick().await;

        let connected = daemon.connected.load(Ordering::SeqCst);
        let Ok(mut transcripts) = daemon.transcripts.lock() else {
            return;
        };

        transcripts.roots = crate::agents::transcript_roots(&daemon.options.home, &accounts_dir(&daemon.config.state_dir), &daemon.options.transcript_roots);
        transcripts.poll(connected, |acp_session_id| daemon.conversation_for_session(acp_session_id));
    }
}

async fn report_starting_sessions(daemon: Arc<Daemon>) {
    let mut ticker = tokio::time::interval(STARTING_REPORT_INTERVAL);

    loop {
        ticker.tick().await;

        if !daemon.connected.load(Ordering::SeqCst) {
            continue;
        }

        let conversation_ids: Vec<Uuid> = daemon.session_handles().into_iter().filter(|(_, handle)| handle.running() && handle.acp_session_id().is_none()).map(|(id, _)| id).collect();

        #[cfg(unix)]
        daemon.memories.report(false);

        if !conversation_ids.is_empty() {
            let _ = daemon.out.send(NodeToControl::SessionsStarting { conversation_ids });
        }
    }
}

async fn follow_working_copies(daemon: Arc<Daemon>) {
    let mut ticker = tokio::time::interval(WORKING_COPY_INTERVAL);
    let mut commits: HashMap<Uuid, crate::git::BranchCommits> = HashMap::new();
    let mut commits_read_at: Option<Instant> = None;

    loop {
        ticker.tick().await;

        if !daemon.connected.load(Ordering::SeqCst) {
            continue;
        }

        let folders: Vec<(Uuid, PathBuf)> = daemon.session_handles().into_iter().filter(|(_, handle)| handle.running()).filter_map(|(conversation_id, handle)| handle.working_folder().map(|(cwd, _)| (conversation_id, cwd))).collect();

        if commits_read_at.is_none_or(|read_at| read_at.elapsed() >= BRANCH_COMMITS_INTERVAL) {
            let counted = folders.clone();
            commits = tokio::task::spawn_blocking(move || counted.into_iter().map(|(conversation_id, cwd)| (conversation_id, crate::git::branch_commits(&cwd))).collect()).await.unwrap_or_default();
            commits_read_at = Some(Instant::now());
        }

        let fingerprints = tokio::task::spawn_blocking(move || folders.into_iter().filter_map(|(conversation_id, cwd)| crate::git::working_tree_fingerprint(&cwd).ok().map(|fingerprint| (conversation_id, fingerprint))).collect::<Vec<_>>()).await.unwrap_or_default();

        for (conversation_id, mut fingerprint) in fingerprints {
            if let Some(commits) = commits.get(&conversation_id) {
                fingerprint.push_str(&format!("\n{commits:?}"));
            }

            let changed = daemon.working_copy_marks.lock().is_ok_and(|mut marks| marks.insert(conversation_id, fingerprint.clone()).as_ref() != Some(&fingerprint));

            if changed {
                daemon.keep_working_copy(conversation_id);
            }
        }
    }
}

#[cfg(unix)]
async fn follow_pods(daemon: Arc<Daemon>) {
    let mut ticker = tokio::time::interval(POD_INTERVAL);
    let mut sent = None;

    loop {
        ticker.tick().await;

        if !daemon.connected.load(Ordering::SeqCst) {
            sent = None;

            continue;
        }

        let report = daemon.kubernetes_report().await;

        if report != sent {
            sent = report.clone();

            let _ = daemon.out.send(NodeToControl::NodeStatus { kubernetes: report });
        }
    }
}

async fn follow_usage(daemon: Arc<Daemon>) {
    let mut ticker = tokio::time::interval(USAGE_INTERVAL);

    loop {
        tokio::select! {
            _ = ticker.tick() => {}
            _ = daemon.usage_wanted.notified() => {}
        }

        let accounts = accounts_dir(&daemon.config.state_dir);
        let folders: Vec<PathBuf> = AgentId::ALL.into_iter().flat_map(|agent| account_homes(&daemon.options.home, &accounts, agent)).map(|account| account.dir).collect();

        daemon.usage.refresh(&folders).await;

        if daemon.connected.load(Ordering::SeqCst) {
            let report = daemon.logins_report().await;

            daemon.probe_offered_models(&report);
            let _ = daemon.out.send(report);
        }
    }
}

impl Daemon {
    pub fn config(&self) -> &NodeConfig {
        &self.config
    }

    pub fn backoff(&self) -> &Backoff {
        &self.options.backoff
    }

    pub fn liveness(&self) -> &Liveness {
        &self.options.liveness
    }

    pub fn out(&self) -> &mpsc::UnboundedSender<NodeToControl> {
        &self.out
    }

    pub async fn hello(&self) -> NodeToControl {
        let agents = self.agents().await;
        let mut waiting = self.conversations_with_unsent_failures();
        let mut sessions: Vec<SessionPosition> = self.session_handles().into_iter().map(|(conversation_id, handle)| SessionPosition { conversation_id, last_seq: handle.acked(), live: !handle.ended(), failure_follows: waiting.remove(&conversation_id) }).collect();
        sessions.extend(waiting.into_iter().map(|conversation_id| SessionPosition { conversation_id, last_seq: 0, live: false, failure_follows: true }));
        let kubernetes = self.kubernetes_report().await;

        NodeToControl::Hello { version: VERSION.to_string(), hostname: hostname(), os: std::env::consts::OS.to_string(), arch: std::env::consts::ARCH.to_string(), agents, sessions, kubernetes, queues_agent_updates: true }
    }

    pub async fn logins_report(&self) -> NodeToControl {
        let agents = self.agents().await;

        NodeToControl::Logins { logins: self.logins_for(&agents) }
    }

    pub fn terminals_report(&self) -> NodeToControl {
        NodeToControl::TerminalList { terminals: self.terminals.list() }
    }

    pub async fn kubernetes_report(&self) -> Option<KubernetesNode> {
        #[cfg(unix)]
        {
            let pods = self.pods.as_ref()?;
            let conversations: Vec<Uuid> = self.session_handles().into_iter().map(|(conversation_id, _)| conversation_id).collect();

            Some(pods.report(&conversations).await)
        }

        #[cfg(windows)]
        None
    }

    fn use_reset(&self, request_id: Uuid, agent: AgentId, account: Option<String>, idempotency_key: String) {
        let accounts = accounts_dir(&self.config.state_dir);
        let found = match &account {
            Some(label) => find_account(&self.options.home, &accounts, agent, label),
            None => account_homes(&self.options.home, &accounts, agent).into_iter().find(|home| home.profile.is_none()),
        };
        let out = self.out.clone();
        let usage = self.usage.clone();
        let report = self.logins.report_state();
        let codex = self.options.codex_command.clone();

        tokio::spawn(async move {
            let (Some(found), AgentId::Codex) = (found, agent) else {
                let _ = out.send(NodeToControl::ResetUsed { request_id, outcome: None, error: Some("That account is not signed in to Codex on this node.".to_string()) });

                return;
            };

            let used = crate::codex_app_server::use_reset(&codex, &found.dir, &idempotency_key).await;
            usage.invalidate(&found.dir);
            usage.refresh(std::slice::from_ref(&found.dir)).await;
            let _ = out.send(report());
            let (outcome, error) = match used {
                Ok(outcome) => (Some(outcome), None),
                Err(error) => (None, Some(error.to_string())),
            };
            let _ = out.send(NodeToControl::ResetUsed { request_id, outcome, error });
        });
    }

    pub fn on_connected(&self) {
        self.connected.store(true, Ordering::SeqCst);
        self.usage_wanted.notify_one();
        self.write_status();
        #[cfg(unix)]
        self.environments.report();
        #[cfg(unix)]
        self.memories.report(true);
        #[cfg(windows)]
        self.report_environment_unavailable();

        if let Ok(mut transcripts) = self.transcripts.lock() {
            transcripts.on_connect();
        }

        let handles: HashMap<Uuid, SessionHandle> = self.session_handles().into_iter().collect();

        for conversation_id in self.conversations_with_unsent_failures().into_iter().filter(|id| !handles.contains_key(id)) {
            for (_, failure) in unsent_failures(&self.session_dir(conversation_id)) {
                let _ = self.out.send(failure);
            }
        }

        for handle in handles.values() {
            handle.replay();
        }
    }

    fn probe_offered_models(self: &Arc<Self>, report: &NodeToControl) {
        let NodeToControl::Logins { logins } = report else {
            return;
        };

        #[cfg(unix)]
        if self.pods.is_some() {
            return;
        }

        for login in logins.iter().filter(|login| !login.managed) {
            let Ok(mut probed) = self.probed.lock() else {
                return;
            };
            let first = login.state == LoginState::SignedIn && probed.insert(login.agent);

            if login.state != LoginState::SignedIn {
                probed.remove(&login.agent);
            }

            drop(probed);

            if !first {
                continue;
            }

            let daemon = self.clone();
            let agent = login.agent;

            tokio::spawn(async move {
                let command = (daemon.options.agent_commands)(agent);
                let folder = daemon.config.state_dir.join("model-probe").join(agent.as_str());

                match crate::model_probe::offered(agent, &command, &folder).await {
                    Ok(offered) => {
                        let _ = daemon.out.send(offered);
                    }
                    Err(_) => {
                        if let Ok(mut probed) = daemon.probed.lock() {
                            probed.remove(&agent);
                        }
                    }
                }
            });
        }
    }

    #[cfg(windows)]
    fn report_environment_unavailable(&self) {
        let capability = mycelium_proto::api::EnvironmentCapability {
            available: false,
            missing: Vec::new(),
            versions: Default::default(),
            note: Some(WINDOWS_ENVIRONMENT_UNAVAILABLE.to_string()),
            running: Vec::new(),
            apps: Vec::new(),
        };
        let _ = self.out.send(NodeToControl::EnvironmentCapability { capability });
    }

    pub fn on_disconnected(&self) {
        self.connected.store(false, Ordering::SeqCst);
        self.ssh.close_all();
        #[cfg(unix)]
        self.memories.close_all();

        if let Ok(mut marks) = self.working_copy_marks.lock() {
            marks.clear();
        }

        self.write_status();
    }

    pub fn forget_credential(&self) {
        if let Err(error) = std::fs::remove_file(&self.config_file) {
            tracing::warn!("could not delete the node credential: {error}");
        }
    }

    pub fn handle(self: &Arc<Self>, message: ControlToNode) {
        let Some(message) = self.hold_while_installing(message) else {
            return;
        };

        match message {
            ControlToNode::StartSession { conversation_id, agent: AgentId::Opencode, provider: Some(_), .. } if self.installs_before_starting(AgentId::Opencode) => self.install_then_start(conversation_id, AgentId::Opencode, message),
            ControlToNode::Ack { conversation_id, seq } => {
                forget_failures(&self.session_dir(conversation_id), seq);

                if let Some((_, session)) = self.session_handles().into_iter().find(|(id, _)| *id == conversation_id) {
                    session.ack(seq);
                }
            }
            ControlToNode::StartSession { conversation_id, agent, cwd, resume, fork, account, model, instructions, reload, env, mcp_token, tool_fingerprints, provider, sandboxed, docker, assistant } => self.start_session(conversation_id, agent, &cwd, resume, fork, account, model, instructions, reload, env, mcp_token, tool_fingerprints, provider, sandboxed, docker, assistant),
            ControlToNode::SyncSettings { conversation_id, sync } => {
                if let Ok(mut settings) = self.sync_settings.lock() {
                    settings.insert(conversation_id, sync);
                }
            }
            ControlToNode::SecretsChanged { conversation_id, env } => {
                self.firewall.add_environment(conversation_id, &env);
                self.rewrite_secrets(conversation_id, &env);
            }
            ControlToNode::FirewallRules { owner, rules, mycelium_key_prefixes, control_host, allowances } => self.firewall.update(owner, RuleSet { rules, mycelium_key_prefixes, control_host, allowances }),
            ControlToNode::FirewallAgent { conversation_id, owner, assistant_id, group_id, secret_names } => self.firewall.set_agent(conversation_id, owner, assistant_id, group_id, secret_names),
            ControlToNode::Instructions { revision, global, take_over } => self.hold_instructions(revision, global, take_over),
            ControlToNode::ErrorReporting { dsn, environment } => mycelium_reporting::bind(dsn.map(|dsn| mycelium_reporting::Reporting { dsn, release: VERSION.into(), environment }).as_ref()),
            ControlToNode::Prompt { conversation_id, prompt_id, text, attachments } => self.to_running_session(conversation_id, Command::Prompt { prompt_id, text, attachments }),
            ControlToNode::Steer { conversation_id, request_id, text, attachments } => self.steer(conversation_id, request_id, text, attachments),
            ControlToNode::Cancel { conversation_id } => self.to_running_session(conversation_id, Command::Cancel),
            ControlToNode::PermissionResponse { conversation_id, request_id, outcome } => self.with_session(conversation_id, |session| session.command(Command::PermissionResponse { request_id, outcome })),
            ControlToNode::SetConfig { conversation_id, mode, model, config } => self.with_session(conversation_id, |session| session.command(Command::SetConfig { mode, model, config })),
            ControlToNode::CloseSession { conversation_id } => self.close_session(conversation_id),
            ControlToNode::StartLogin { login_id, agent, method, account } => match (self.options.login_commands)(agent, &method) {
                Some(command) => self.start_login(login_id, agent, login_minimum(agent, &method), command, account),
                None => self.logins.refuse(login_id, format!("{} cannot sign in with {method} from here. Use the method this node lists for it, or sign in on the node itself.", agent.as_str())),
            },
            ControlToNode::LoginInput { login_id, text } => self.logins.input(login_id, &text),
            ControlToNode::StopLogin { login_id } => self.logins.stop(login_id),
            ControlToNode::RemoveLogin { agent, account } => self.remove_login(agent, &account),
            ControlToNode::SignOutLogin { agent, account } => self.sign_out_login(agent, &account),
            ControlToNode::LoginRejected { agent, account } => self.reject_login(agent, account.as_deref()),
            ControlToNode::UpdateAgent { update_id, agent, version } => self.update_agent(update_id, agent, &version),
            ControlToNode::StartTerminal { terminal_id, conversation_id, cwd, cols, rows, command } => self.terminals.start(terminal_id, conversation_id, &cwd, cols, rows, command.as_deref()),
            ControlToNode::TerminalInput { terminal_id, data } => self.terminals.input(terminal_id, &data),
            ControlToNode::ResizeTerminal { terminal_id, cols, rows } => self.terminals.resize(terminal_id, cols, rows),
            ControlToNode::StopTerminal { terminal_id } => self.terminals.stop(terminal_id),
            ControlToNode::ReadTerminal { request_id, terminal_id, from } => {
                let buffer = match self.terminals.read(terminal_id, from) {
                    Some((data, offset, total)) => NodeToControl::TerminalBuffer { request_id, found: true, data: STANDARD.encode(data), offset, total },
                    None => NodeToControl::TerminalBuffer { request_id, found: false, data: String::new(), offset: 0, total: 0 },
                };
                let _ = self.out.send(buffer);
            }
            #[cfg(unix)]
            ControlToNode::StartEnvironment { conversation_id, width, height, apps } => self.environments.start(conversation_id, width, height, apps),
            #[cfg(unix)]
            ControlToNode::EnvironmentLaunch { request_id, conversation_id, app, file } => self.environments.launch(request_id, conversation_id, app, file),
            #[cfg(unix)]
            ControlToNode::EnvironmentFocus { request_id, conversation_id, window } => self.environments.focus(request_id, conversation_id, window),
            #[cfg(unix)]
            ControlToNode::StopEnvironment { conversation_id } => self.environments.stop(conversation_id),
            #[cfg(unix)]
            ControlToNode::CheckEnvironment => self.environments.report(),
            #[cfg(unix)]
            ControlToNode::EnvironmentInput { request_id, conversation_id, action } => self.environments.input(request_id, conversation_id, action),
            #[cfg(unix)]
            ControlToNode::EnvironmentScreenshot { request_id, conversation_id } => self.environments.screenshot(request_id, conversation_id),
            #[cfg(unix)]
            ControlToNode::EnvironmentBrowserRead { request_id, conversation_id } => self.environments.browser_read(request_id, conversation_id),
            #[cfg(unix)]
            ControlToNode::EnvironmentBrowserAct { request_id, conversation_id, action } => self.environments.browser_act(request_id, conversation_id, action),
            #[cfg(unix)]
            ControlToNode::OpenEnvironmentStream { stream_id, conversation_id } => self.environments.open_stream(stream_id, conversation_id),
            #[cfg(unix)]
            ControlToNode::EnvironmentStreamInput { stream_id, data } => self.environments.stream_input(stream_id, &data),
            #[cfg(unix)]
            ControlToNode::CloseEnvironmentStream { stream_id } => self.environments.close_stream(stream_id),
            #[cfg(windows)]
            ControlToNode::StartEnvironment { conversation_id, .. } => {
                let _ = self.out.send(NodeToControl::EnvironmentChanged { conversation_id, state: mycelium_proto::api::EnvironmentState::Failed, failure: Some(WINDOWS_ENVIRONMENT_UNAVAILABLE.to_string()), browser: None });
            }
            #[cfg(windows)]
            ControlToNode::CheckEnvironment => self.report_environment_unavailable(),
            #[cfg(windows)]
            ControlToNode::EnvironmentLaunch { request_id, .. } => {
                let _ = self.out.send(NodeToControl::EnvironmentLaunched { request_id, window: None, error: Some(WINDOWS_ENVIRONMENT_UNAVAILABLE.to_string()) });
            }
            #[cfg(windows)]
            ControlToNode::EnvironmentFocus { request_id, .. } | ControlToNode::EnvironmentInput { request_id, .. } => {
                let _ = self.out.send(NodeToControl::EnvironmentInputDone { request_id, error: Some(WINDOWS_ENVIRONMENT_UNAVAILABLE.to_string()) });
            }
            #[cfg(windows)]
            ControlToNode::EnvironmentScreenshot { request_id, .. } => {
                let _ = self.out.send(NodeToControl::EnvironmentScreenshotTaken { request_id, png: None, error: Some(WINDOWS_ENVIRONMENT_UNAVAILABLE.to_string()) });
            }
            #[cfg(windows)]
            ControlToNode::EnvironmentBrowserRead { request_id, .. } => {
                let _ = self.out.send(NodeToControl::EnvironmentBrowserControls { request_id, page: String::new(), controls: Vec::new(), error: Some(WINDOWS_ENVIRONMENT_UNAVAILABLE.to_string()) });
            }
            #[cfg(windows)]
            ControlToNode::EnvironmentBrowserAct { request_id, .. } => {
                let _ = self.out.send(NodeToControl::EnvironmentBrowserActed { request_id, error: Some(WINDOWS_ENVIRONMENT_UNAVAILABLE.to_string()) });
            }
            #[cfg(windows)]
            ControlToNode::OpenEnvironmentStream { stream_id, .. } => {
                let _ = self.out.send(NodeToControl::EnvironmentStreamClosed { stream_id });
            }
            #[cfg(windows)]
            ControlToNode::StopEnvironment { .. } | ControlToNode::EnvironmentStreamInput { .. } | ControlToNode::CloseEnvironmentStream { .. } => {}
            ControlToNode::TranscriptAck { path, bytes } => {
                if let Ok(mut transcripts) = self.transcripts.lock() {
                    transcripts.ack(&path, bytes);
                }
            }
            ControlToNode::RestoreTranscript { path, offset, data, size } => {
                let roots = crate::agents::transcript_roots(&self.options.home, &accounts_dir(&self.config.state_dir), &self.options.transcript_roots);
                let Ok(mut transcripts) = self.transcripts.lock() else {
                    return;
                };

                if let Err(error) = transcripts.restore(&roots, &path, offset, &data, size) {
                    tracing::warn!("could not restore a transcript: {error}");
                }
            }
            ControlToNode::KeepStandby { conversation_id, offset, data } => {
                if let Err(error) = crate::transcripts::keep_standby(&self.standby_file(conversation_id), offset, &data) {
                    tracing::warn!(conversation = %conversation_id, "could not keep a ready copy: {error}");
                }
            }
            ControlToNode::UseStandby { conversation_id, path } => {
                let roots = crate::agents::transcript_roots(&self.options.home, &accounts_dir(&self.config.state_dir), &self.options.transcript_roots);

                if let Err(error) = crate::transcripts::use_standby(&self.options.home, &roots, &path, &self.standby_file(conversation_id)) {
                    tracing::warn!(conversation = %conversation_id, "could not use the ready copy: {error}");
                }
            }
            ControlToNode::SetAside { conversation_id, branch } => {
                let folder = self.sessions.lock().ok().and_then(|sessions| sessions.get(&conversation_id).and_then(SessionHandle::working_folder));
                self.close_session(conversation_id);
                let Some((cwd, _)) = folder else {
                    return;
                };
                let out = self.out.clone();

                tokio::task::spawn_blocking(move || match crate::git::set_aside(&cwd, &branch) {
                    Ok(Some(left)) => {
                        let patch = Some(base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &left.patch));
                        let _ = out.send(NodeToControl::LeftBehind { conversation_id, branch, changed_files: left.changed_files, base: Some(left.base), patch });
                    }
                    Ok(None) => {}
                    Err(error) => tracing::warn!(conversation = %conversation_id, "could not set the changes left on this node aside: {error:#}"),
                });
            }
            ControlToNode::ContinueSequence { conversation_id, after } => crate::session::continue_sequence(&self.session_dir(conversation_id), after),
            ControlToNode::ListFiles { request_id, cwd, query } => {
                let out = self.out.clone();
                let root = self.config.projects_root.clone();

                tokio::task::spawn_blocking(move || {
                    let paths = crate::files::matching_files(&root, &cwd, &query);
                    let _ = out.send(NodeToControl::Files { request_id, paths });
                });
            }
            ControlToNode::WriteFolder { root, files, replace } => {
                if let Err(error) = crate::assistant_folder::write(&self.config.projects_root, &root, &files, replace) {
                    tracing::warn!("could not write the assistant folder {root}: {error}");
                }
            }
            ControlToNode::DeleteFolder { root } => {
                if let Err(error) = crate::assistant_folder::remove(&self.config.projects_root, &root) {
                    tracing::warn!("could not delete the folder {root}: {error}");
                }
            }
            ControlToNode::ReadFolder { request_id, root } => {
                let out = self.out.clone();
                let projects_root = self.config.projects_root.clone();

                tokio::task::spawn_blocking(move || {
                    let message = match crate::assistant_folder::read(&projects_root, &root) {
                        Ok(read) => NodeToControl::FolderFiles { request_id, files: read.files, truncated: read.truncated, error: None },
                        Err(error) => NodeToControl::FolderFiles { request_id, files: Vec::new(), truncated: false, error: Some(error.to_string()) },
                    };
                    let _ = out.send(message);
                });
            }
            ControlToNode::Git { request_id, cwd, command } => {
                let out = self.out.clone();
                let root = self.config.projects_root.clone();
                let home = self.options.home.clone();
                let transcript_roots = crate::agents::transcript_roots(&self.options.home, &accounts_dir(&self.config.state_dir), &self.options.transcript_roots);
                let received = Instant::now();

                tokio::task::spawn_blocking(move || {
                    let session_id = match &command {
                        mycelium_proto::link::GitCommand::Snapshot { session_id, .. } | mycelium_proto::link::GitCommand::Folder { session_id } => session_id.clone(),
                        _ => None,
                    };
                    let reads_file = matches!(command, mycelium_proto::link::GitCommand::ReadFile { .. });
                    let message = match crate::git::run_in(&root, &cwd, command) {
                        Ok(mut output) => {
                            if reads_file && let Some(serde_json::Value::String(data)) = output.as_object_mut().and_then(|fields| fields.remove("data")) {
                                let pieces: Vec<&str> = data.as_bytes().chunks(FILE_CHUNK_CHARS).map(|piece| std::str::from_utf8(piece).unwrap_or_default()).collect();

                                for (seq, piece) in pieces.iter().enumerate() {
                                    let _ = out.send(NodeToControl::GitChunk { request_id, seq: seq as u32, data: (*piece).to_string() });
                                }

                                output["chunks"] = serde_json::json!(pieces.len());
                            }

                            if let Some(transcript) = session_id.and_then(|session_id| crate::transcripts::describe(&home, &transcript_roots, &session_id)) {
                                output["transcript"] = transcript;
                            }

                            if let Some(fields) = output.as_object_mut() {
                                fields.insert("node_ms".into(), serde_json::json!(received.elapsed().as_millis() as u64));
                            }

                            NodeToControl::GitResult { request_id, ok: true, output, error: None }
                        }
                        Err(error) => NodeToControl::GitResult { request_id, ok: false, output: serde_json::Value::Null, error: Some(error.to_string()) },
                    };
                    let _ = out.send(message);
                });
            }
            #[cfg(unix)]
            ControlToNode::Watch { seconds } => {
                self.watcher.extend(Duration::from_secs(seconds.into()));
            }
            ControlToNode::FindRunningCommand { request_id, conversation_id } => {
                let out = self.out.clone();

                tokio::task::spawn_blocking(move || {
                    let running = conversations_running_commands(&running_processes()).contains(&conversation_id);
                    let _ = out.send(NodeToControl::RunningCommand { request_id, running });
                });
            }
            #[cfg(unix)]
            ControlToNode::StopProcess { request_id, pid, name } => {
                let out = self.out.clone();
                let proc_root = self.watcher.proc_root().to_path_buf();

                tokio::task::spawn_blocking(move || {
                    let stopped = crate::resources::Sampler::new(proc_root, Vec::new()).stop(pid, &name);
                    let _ = out.send(NodeToControl::ProcessStopped { request_id, ok: stopped.is_ok(), error: stopped.err().map(|error| error.to_string()) });
                });
            }
            #[cfg(windows)]
            ControlToNode::Watch { .. } => {}
            #[cfg(windows)]
            ControlToNode::StopProcess { request_id, .. } => {
                let _ = self.out.send(NodeToControl::ProcessStopped { request_id, ok: false, error: Some("Process monitoring is unavailable on this node.".to_string()) });
            }
            ControlToNode::UseReset { request_id, agent, account, idempotency_key } => self.use_reset(request_id, agent, account, idempotency_key),
            ControlToNode::ApiToken { conversation_id, token } => {
                let saved = self.config.save_api_token(conversation_id, &token);

                if let Err(error) = &saved {
                    tracing::warn!("could not save an API token for a conversation: {error}");
                }

                let path = saved.ok().map(|path| path.display().to_string());
                let _ = self.out.send(NodeToControl::ApiTokenSaved { conversation_id, path });
            }
            ControlToNode::SshToken { request_id, conversation_id, token } => {
                let saved = self.config.save_ssh_token(request_id, conversation_id, &token);

                if let Err(error) = &saved {
                    tracing::warn!("could not save an SSH token for a conversation: {error}");
                }

                let path = saved.ok().map(|path| path.display().to_string());
                let _ = self.out.send(NodeToControl::SshTokenSaved { request_id, path });
            }
            ControlToNode::SshOpen { session_id } => self.ssh.open(session_id),
            ControlToNode::SshData { session_id, data } => self.ssh.data(session_id, &data),
            ControlToNode::SshClose { session_id } => self.ssh.close(session_id),
            #[cfg(unix)]
            ControlToNode::MemoriesOpen { session_id } => self.memories.open(session_id),
            #[cfg(unix)]
            ControlToNode::MemoriesLine { session_id, line } => self.memories.line(session_id, line),
            #[cfg(unix)]
            ControlToNode::MemoriesClose { session_id } => self.memories.close(session_id),
            #[cfg(windows)]
            ControlToNode::MemoriesOpen { session_id } => {
                let _ = self.out.send(NodeToControl::MemoriesClosed { session_id, code: None });
            }
            #[cfg(windows)]
            ControlToNode::MemoriesLine { .. } | ControlToNode::MemoriesClose { .. } => {}
            ControlToNode::Ping => {
                let _ = self.out.send(NodeToControl::Pong);
            }
            ControlToNode::Update { releases_url, version } => self.update(releases_url, version),
            ControlToNode::Revoked => {}
        }
    }

    fn update(&self, releases_url: String, version: String) {
        if crate::update::is_current(VERSION, &version) {
            return;
        }

        let out = self.out.clone();

        #[cfg(unix)]
        let environments = self.environments.clone();
        tracing::info!("updating this node to {version} once no agent update is running");

        self.update_queue.add_node_update(async move {
            let asset = crate::update::asset_name(std::env::consts::OS, std::env::consts::ARCH);
            let installed = match (asset, crate::update::running_binary()) {
                (Ok(asset), Ok(target)) => match tokio::time::timeout(UPDATE_TIMEOUT, crate::update::install(&reqwest::Client::new(), &releases_url, &version, &asset, &target)).await {
                    Ok(installed) => installed.map(|()| target),
                    Err(_) => Err(anyhow::anyhow!("Downloading {version} took longer than {} minutes, so it was stopped.", UPDATE_TIMEOUT.as_secs() / 60)),
                },
                (Err(message), _) | (_, Err(message)) => Err(message),
            };

            let ok = installed.is_ok();
            let message = installed.as_ref().err().map_or_else(|| format!("Updated to {version}"), ToString::to_string);
            let _ = out.send(NodeToControl::UpdateResult { ok, message });

            if let Ok(target) = installed {
                tokio::time::sleep(UPDATE_EXIT_DELAY).await;
                #[cfg(unix)]
                environments.stop_all().await;
                tracing::info!("updated to {version}, starting it");
                if let Err(error) = crate::update::relaunch(&target) {
                    tracing::error!("{error:#}");
                }

                std::process::exit(0);
            }
        });
    }

    async fn agents(&self) -> Vec<AgentInfo> {
        #[cfg(unix)]
        if self.pods.is_some() {
            return pod_agents();
        }

        detect_agents(|agent| (self.options.agent_commands)(agent), |agent| sign_in_cli(&*self.options.login_commands, agent)).await
    }

    fn logins_for(&self, agents: &[AgentInfo]) -> Vec<LoginInfo> {
        login_state(&self.options.home, &accounts_dir(&self.config.state_dir), agents, &self.usage)
    }

    fn session_handles(&self) -> Vec<(Uuid, SessionHandle)> {
        let Ok(sessions) = self.sessions.lock() else {
            return Vec::new();
        };

        sessions.iter().map(|(id, handle)| (*id, handle.clone())).collect()
    }

    pub fn keep_working_copy(&self, conversation_id: Uuid) {
        let found = self.sessions.lock().ok().and_then(|sessions| sessions.get(&conversation_id).and_then(|handle| handle.working_folder().map(|folder| (folder, handle.agent()))));
        let Some(((cwd, session_id), agent)) = found else {
            return;
        };
        let sync = self.sync_settings.lock().ok().and_then(|settings| settings.get(&conversation_id).cloned()).unwrap_or_default();
        let opencode_export = session_id.as_deref().filter(|_| agent == Some(AgentId::Opencode)).and_then(|session_id| {
            let program = (self.options.agent_commands)(AgentId::Opencode).first().and_then(|program| resolve_program(program))?;

            Some((program, session_id.to_string(), self.opencode_session_file(session_id)))
        });
        let out = self.out.clone();
        let home = self.options.home.clone();
        let transcript_roots = crate::agents::transcript_roots(&self.options.home, &accounts_dir(&self.config.state_dir), &self.options.transcript_roots);

        tokio::task::spawn_blocking(move || {
            if let Some((program, session_id, kept)) = opencode_export
                && let Err(error) = crate::opencode::keep_export(&program, &session_id, &kept)
            {
                tracing::debug!(conversation = %conversation_id, "kept no copy of the OpenCode session: {error:#}");
            }

            let command = match crate::git::git(&cwd, &["rev-parse", "--git-dir"], &[]).is_ok() {
                true => mycelium_proto::link::GitCommand::Snapshot { session_id: session_id.clone(), sync },
                false => mycelium_proto::link::GitCommand::Folder { session_id: session_id.clone() },
            };

            match crate::git::run(&cwd, command) {
                Ok(mut copy) => {
                    if let Some(transcript) = session_id.and_then(|session_id| crate::transcripts::describe(&home, &transcript_roots, &session_id)) {
                        copy["transcript"] = transcript;
                    }

                    let _ = out.send(NodeToControl::WorkingCopy { conversation_id, copy });
                }
                Err(error) => tracing::debug!(conversation = %conversation_id, "kept no working copy: {error:#}"),
            }
        });
    }

    fn opencode_session_file(&self, session_id: &str) -> PathBuf {
        let default_home = crate::agents::account_homes(&self.options.home, &accounts_dir(&self.config.state_dir), AgentId::Opencode).remove(0);

        crate::agents::transcript_root(AgentId::Opencode, &default_home).join(format!("{session_id}.jsonl"))
    }

    fn close_session(&self, conversation_id: Uuid) {
        self.firewall.end_session(conversation_id);
        let handle = self.sessions.lock().ok().and_then(|sessions| sessions.get(&conversation_id).cloned()).filter(|handle| !handle.ended());

        match handle {
            Some(handle) => handle.close(),
            None => {
                let _ = self.out.send(NodeToControl::SessionClosed { conversation_id });
            }
        }
    }

    fn with_session(&self, conversation_id: Uuid, action: impl FnOnce(&SessionHandle)) {
        let handle = self.sessions.lock().ok().and_then(|sessions| sessions.get(&conversation_id).cloned());

        match handle {
            Some(handle) => action(&handle),
            None => tracing::warn!(conversation = %conversation_id, "the control plane addressed a conversation this node does not run"),
        }
    }

    fn to_running_session(&self, conversation_id: Uuid, command: Command) {
        let handle = self.sessions.lock().ok().and_then(|sessions| sessions.get(&conversation_id).cloned());

        match handle {
            Some(handle) if !handle.ended() => handle.command(command),
            _ => {
                let start_refused = self.refused_starts.lock().is_ok_and(|mut refused| refused.remove(&conversation_id));

                if !start_refused {
                    self.fail_session(conversation_id, "The agent for this conversation is not running on this node.".to_string());
                }
            }
        }
    }

    fn steer(&self, conversation_id: Uuid, request_id: Uuid, text: String, attachments: Vec<mycelium_proto::link::PromptAttachment>) {
        let handle = self.sessions.lock().ok().and_then(|sessions| sessions.get(&conversation_id).cloned());

        match handle {
            Some(handle) if !handle.ended() => handle.command(Command::Steer { request_id, text, attachments }),
            _ => {
                let _ = self.out.send(NodeToControl::Steered { request_id, outcome: "unsupported".into(), error: None });
            }
        }
    }

    fn conversation_for_session(&self, acp_session_id: &str) -> Option<Uuid> {
        self.session_handles().into_iter().find(|(_, handle)| handle.acp_session_id().as_deref() == Some(acp_session_id)).map(|(id, _)| id)
    }

    fn secrets_differ_from_launch(&self, conversation_id: Uuid, secrets: &[(String, String)]) -> bool {
        self.launched_secrets.lock().is_ok_and(|launched| launched.get(&conversation_id).is_some_and(|held| held != secrets))
    }

    fn rewrite_secrets(&self, conversation_id: Uuid, secrets: &[(String, String)]) {
        if let Err(error) = crate::secrets_file::write(&self.session_dir(conversation_id), secrets) {
            tracing::warn!(conversation = %conversation_id, "could not rewrite the secrets file: {error}");
        }
    }

    fn session_dir(&self, conversation_id: Uuid) -> PathBuf {
        self.config.sessions_dir().join(conversation_id.to_string())
    }

    fn standby_file(&self, conversation_id: Uuid) -> PathBuf {
        self.config.state_dir.join("standby").join(conversation_id.to_string())
    }

    fn conversations_with_unsent_failures(&self) -> HashSet<Uuid> {
        let Ok(entries) = std::fs::read_dir(self.config.sessions_dir()) else {
            return HashSet::new();
        };

        entries.flatten().filter(|entry| !unsent_failures(&entry.path()).is_empty()).filter_map(|entry| Uuid::parse_str(entry.file_name().to_str()?).ok()).collect()
    }

    fn reattach_sessions(&self) {
        let Ok(entries) = std::fs::read_dir(self.config.sessions_dir()) else {
            return;
        };

        for entry in entries.flatten() {
            let Some(conversation_id) = entry.file_name().to_str().and_then(|name| Uuid::parse_str(name).ok()) else {
                continue;
            };

            if !entry.path().join("journal.jsonl").exists() {
                continue;
            }

            let spec = SessionSpec { conversation_id, dir: entry.path(), launch: None, #[cfg(unix)] pods: self.pods.clone() };
            let handle = spawn_session(spec, self.out.clone());

            if handle.ended() {
                self.firewall.end_session(conversation_id);
            }

            if let Ok(mut sessions) = self.sessions.lock() {
                sessions.insert(conversation_id, handle);
            }
        }
    }

    fn start_login(&self, login_id: Uuid, agent: AgentId, minimum: Option<&'static str>, command: Vec<String>, account: Option<String>) {
        let (env, cwd, discard_on_failure) = match account {
            None => (Vec::new(), self.config.state_dir.clone(), None),
            Some(label) => {
                let accounts = accounts_dir(&self.config.state_dir);
                let found = find_account(&self.options.home, &accounts, agent, &label);
                let created = found.is_none();

                match found.map(Ok).unwrap_or_else(|| new_account(&accounts, agent, &label)) {
                    Ok(account) => (account_env(agent, &account), account.dir.clone(), created.then(|| account.dir.clone())),
                    Err(error) => return self.logins.refuse(login_id, format!("Could not create a place for {label} on this node: {error}.")),
                }
            }
        };
        let logins = self.logins.clone();

        tokio::spawn(async move {
            let program = command.first().and_then(|program| resolve_program(program));

            if let (Some(minimum), Some(program)) = (minimum, program) {
                let refusal = match report_version(&program).await {
                    Some(reported) => too_old_to_sign_in(agent, &program, &reported, minimum),
                    None => None,
                };

                if let Some(refusal) = refusal {
                    crate::login::discard(discard_on_failure);

                    return logins.refuse(login_id, refusal);
                }
            }

            logins.start(login_id, command, env, &cwd, discard_on_failure);
        });
    }

    fn remove_login(&self, agent: AgentId, label: &str) {
        let found = find_account(&self.options.home, &accounts_dir(&self.config.state_dir), agent, label);
        let Some(account) = found.filter(|account| account.profile.is_some()) else {
            return;
        };

        if let Err(error) = std::fs::remove_dir_all(&account.dir) {
            tracing::warn!("could not remove the {} login {label}: {error}", agent.as_str());
        }
    }

    fn hold_while_installing(&self, message: ControlToNode) -> Option<ControlToNode> {
        let conversation_id = match &message {
            ControlToNode::StartSession { conversation_id, .. }
            | ControlToNode::Prompt { conversation_id, .. }
            | ControlToNode::Steer { conversation_id, .. }
            | ControlToNode::SetConfig { conversation_id, .. }
            | ControlToNode::Cancel { conversation_id }
            | ControlToNode::CloseSession { conversation_id } => *conversation_id,
            _ => return Some(message),
        };
        let Ok(mut waiting) = self.waiting_for_install.lock() else {
            return Some(message);
        };

        if !waiting.contains_key(&conversation_id) {
            return Some(message);
        }

        match message {
            ControlToNode::StartSession { .. } | ControlToNode::CloseSession { .. } => {
                waiting.remove(&conversation_id);

                Some(message)
            }
            ControlToNode::Cancel { .. } => {
                waiting.remove(&conversation_id);
                drop(waiting);
                self.fail_session(conversation_id, "You stopped this chat while its agent was being installed. The install carries on.".to_string());

                None
            }
            message => {
                waiting.entry(conversation_id).or_default().push(message);

                None
            }
        }
    }

    fn installs_before_starting(&self, agent: AgentId) -> bool {
        #[cfg(unix)]
        if self.pods.is_some() {
            return false;
        }

        (self.options.agent_commands)(agent).first().and_then(|program| resolve_program(program)).is_none()
    }

    fn install_then_start(self: &Arc<Self>, conversation_id: Uuid, agent: AgentId, start: ControlToNode) {
        let Ok(mut waiting) = self.waiting_for_install.lock() else {
            return;
        };
        let installing = !waiting.is_empty();
        waiting.insert(conversation_id, vec![start]);
        drop(waiting);

        let name = agent.display_name();
        let seq = next_failure_seq(&self.session_dir(conversation_id));
        let message = format!("Installing {name} on this node. Your message goes to it as soon as it is ready.");
        let _ = self.out.send(NodeToControl::SessionNotice { conversation_id, seq, setting: mycelium_proto::link::INSTALLING_NOTICE.to_string(), requested: agent.as_str().to_string(), current: None, message });

        if installing {
            return;
        }

        let daemon = self.clone();

        self.update_queue.add(async move {
            let installed = match daemon.installs_before_starting(agent) {
                true => daemon.run_agent_update(Uuid::new_v4(), agent, "latest").await,
                false => Ok(()),
            };
            let waiting = daemon.waiting_for_install.lock().map(|mut waiting| std::mem::take(&mut *waiting)).unwrap_or_default();

            for (conversation_id, messages) in waiting {
                match &installed {
                    Ok(()) => messages.into_iter().for_each(|message| daemon.handle(message)),
                    Err(reason) => daemon.fail_session(conversation_id, format!("{name} could not be installed on this node: {reason}")),
                }
            }

            daemon.report_agents().await;
        });
    }

    fn update_agent(self: &Arc<Self>, update_id: Uuid, agent: AgentId, version: &str) {
        let out = self.out.clone();
        let refuse = move |message: String| {
            tracing::warn!(agent = agent.as_str(), update = %update_id, "an agent update was refused: {message}");
            let _ = out.send(NodeToControl::AgentUpdateOutput { update_id, data: format!("{message}\r\n") });
            let _ = out.send(NodeToControl::AgentUpdateFinished { update_id, ok: false });
        };

        #[cfg(unix)]
        if self.pods.is_some() {
            return refuse(format!("{} runs in this node's agent image, so it updates with the image.", agent.display_name()));
        }

        let version = version.to_string();
        let daemon = self.clone();
        tracing::info!(agent = agent.as_str(), version, update = %update_id, "an agent update was asked for");

        self.update_queue.add(async move {
            if daemon.update_queue.node_update_waits() {
                return refuse(format!("This node is about to update itself, so {} was not updated. The control plane offers it again afterwards.", agent.display_name()));
            }

            let ok = daemon.run_agent_update(update_id, agent, &version).await.is_ok();
            let _ = daemon.out.send(NodeToControl::AgentUpdateFinished { update_id, ok });

            if let Ok(mut probed) = daemon.probed.lock() {
                probed.remove(&agent);
            }

            daemon.usage_wanted.notify_one();
            daemon.report_agents().await;
        });
    }

    async fn run_agent_update(&self, update_id: Uuid, agent: AgentId, version: &str) -> Result<(), String> {
        let tools = agent_tools(&self.config.state_dir);
        let steps = update_steps(&self.options, &self.config.state_dir, &tools, agent, version).await;
        let update = AgentUpdate { update_id, agent, tools, work_dir: self.config.state_dir.clone(), running: self.agent_updates.clone(), out: self.out.clone() };
        let done = update.run(steps).await;

        tracing::info!(agent = agent.as_str(), version, update = %update_id, ok = done.is_ok(), "the agent update ended");

        done
    }

    async fn report_agents(&self) {
        let agents = detect_agents(|agent| (self.options.agent_commands)(agent), |agent| sign_in_cli(&*self.options.login_commands, agent)).await;
        let _ = self.out.send(NodeToControl::Agents { agents });
    }

    fn sign_out_login(&self, agent: AgentId, label: &str) {
        let Some(account) = find_account(&self.options.home, &accounts_dir(&self.config.state_dir), agent, label) else {
            return;
        };

        if let Err(error) = sign_out(&self.options.home, agent, &account) {
            tracing::warn!("could not sign out the {} login {label}: {error}", agent.as_str());
        }

        let report = self.logins.report_state();
        let _ = self.out.send(report());
    }

    fn reject_login(&self, agent: AgentId, label: Option<&str>) {
        let accounts = accounts_dir(&self.config.state_dir);
        let found = match label {
            Some(label) => find_account(&self.options.home, &accounts, agent, label),
            None => account_homes(&self.options.home, &accounts, agent).into_iter().find(|home| home.profile.is_none()),
        };
        let Some(account) = found else {
            return;
        };

        if let Err(error) = mark_rejected(&self.options.home, agent, &account) {
            tracing::warn!("could not mark the {} login {} as expired: {error}", agent.as_str(), label.unwrap_or("default"));
        }

        let report = self.logins.report_state();
        let _ = self.out.send(report());
    }

    fn start_session(&self, conversation_id: Uuid, agent: AgentId, cwd: &str, resume: Option<String>, fork: bool, account: Option<String>, model: Option<String>, instructions: Option<String>, reload: bool, secrets: Vec<(String, String)>, mcp_token: String, tool_fingerprints: Option<ToolFingerprints>, provider: Option<AgentProvider>, sandboxed: bool, docker: bool, assistant: bool) {
        if let Ok(mut refused) = self.refused_starts.lock() {
            refused.remove(&conversation_id);
        }

        let existing = self.session_handles();
        let running_here = existing.iter().find(|(id, handle)| *id == conversation_id && handle.running());
        if let Some((_, handle)) = running_here {
            if !reload && handle.launched_as(agent, &account) && !self.secrets_differ_from_launch(conversation_id, &secrets) {
                handle.replay();

                return;
            }

            handle.close();
        }

        if let Ok(mut settings) = self.sync_settings.lock() {
            settings.remove(&conversation_id);
        }

        let assistants = match self.assistants.lock() {
            Ok(mut assistants) => {
                match assistant {
                    true => assistants.insert(conversation_id),
                    false => assistants.remove(&conversation_id),
                };

                assistants.clone()
            }
            Err(_) => std::collections::HashSet::new(),
        };

        let running = existing.iter().filter(|(_, handle)| handle.running()).count();
        if running >= self.config.max_sessions {
            let working = conversations_running_commands(&running_processes());
            let least_recently_used = existing.iter().filter(|(id, handle)| handle.idle() && !working.contains(id) && !assistants.contains(id)).min_by_key(|(_, handle)| handle.last_active());

            match least_recently_used {
                Some((closed, idle)) => {
                    tracing::info!(conversation = %closed, started = %conversation_id, "closing the least recently used session, because the node is at its limit of {} sessions", self.config.max_sessions);
                    let _ = self.out.send(NodeToControl::SessionEvicted { conversation_id: *closed });
                    self.firewall.end_session(*closed);
                    idle.close();
                }
                None if assistant => tracing::info!(started = %conversation_id, "starting an assistant over the node's limit of {} sessions, because every other session is busy", self.config.max_sessions),
                None => {
                    self.refuse(conversation_id, format!("{} {running} conversations, its limit, and every one of them is busy. Wait for one to finish or stop one, or raise max_sessions in {} on this node and restart it.", mycelium_proto::link::NODE_AT_SESSION_LIMIT, self.config_file.display()));

                    return;
                }
            }
        }

        let mut agent_command = (self.options.agent_commands)(agent);

        if agent == AgentId::Opencode && provider.is_none() {
            let named = account.as_deref().unwrap_or("A provider");
            self.refuse(conversation_id, format!("{named} is not one of the providers OpenCode can use. Choose it in Settings, Accounts and nodes, then try again."));

            return;
        }

        #[cfg(unix)]
        let pod_folder = self.pods.as_ref().map(|_| Path::new(crate::pod::WORKSPACE_PATH).join(cwd.trim_start_matches('/')));
        #[cfg(windows)]
        let pod_folder: Option<PathBuf> = None;
        let uses_pods = pod_folder.is_some();
        let mut first_note = None;
        let mut relayed_servers = Vec::new();
        let mut relay = None;
        let mut claude_settings = None;
        let (env, folder, requested_account, sandbox) = if let Some(folder) = pod_folder {
            let mut env = agent_env(agent);

            if let (AgentId::Codex, Some(text)) = (agent, &instructions) {
                env = with_developer_instructions(env, text);
            }

            #[cfg(unix)]
            {
                let token = self.firewall.start_session(conversation_id, secrets, None);

                match &self.config.kubernetes.proxy_host {
                    Some(host) => {
                        env.extend(self.proxy.pod_environment(host, crate::pod::CERTIFICATES_PATH, &token));
                        env.push((crate::pod::FIREWALL_CERTIFICATE_ENV.to_string(), self.proxy.certificate().to_string()));
                    }
                    None => tracing::warn!(conversation = %conversation_id, "this outpost has no proxy_host, so the firewall does not see what its pods send. Apply its manifests again."),
                }
            }

            (env, folder, account, None)
        } else {
            let Some(program) = agent_command.first().and_then(|program| resolve_program(program)) else {
                self.refuse(conversation_id, format!("{} is not installed on this node.", agent.as_str()));

                return;
            };

            #[cfg(windows)]
            {
                agent_command[0] = program.to_string_lossy().into_owned();
            }

            let mut env = agent_env(agent);
            match crate::secrets_file::write(&self.session_dir(conversation_id), &secrets) {
                Ok(path) => env.push((crate::secrets_file::SECRETS_FILE_ENV.to_string(), path.to_string_lossy().into_owned())),
                Err(error) => tracing::warn!(conversation = %conversation_id, "could not write the secrets file: {error}"),
            }

            if let Ok(mut launched) = self.launched_secrets.lock() {
                launched.insert(conversation_id, secrets.clone());
            }

            let environment = secrets.clone();
            env.extend(secrets);

            if let (AgentId::Codex, Some(text)) = (agent, &instructions) {
                env = with_developer_instructions(env, text);
            }

            if agent == AgentId::Codex {
                match crate::config::codex_wrapper(&self.session_dir(conversation_id), &program) {
                    Ok(path) => env.push(("CODEX_PATH".to_string(), path.to_string_lossy().into_owned())),
                    Err(error) => tracing::warn!(conversation = %conversation_id, "Codex starts without its process-wide telemetry switched off: {error:#}"),
                }
            }

            if let (AgentId::Opencode, Some(provider)) = (agent, &provider) {
                let file = match &instructions {
                    Some(text) => crate::opencode::write_instructions(&self.session_dir(conversation_id), text).map(Some),
                    None => Ok(None),
                };
                let file = file.unwrap_or_else(|error| {
                    tracing::warn!(conversation = %conversation_id, "could not write the conversation's instructions for OpenCode: {error}");

                    None
                });

                env.extend(crate::opencode::env(provider, model.as_deref(), file.as_deref()));
            }

            let requested_account = account.clone();
            let accounts = accounts_dir(&self.config.state_dir);
            let mut chosen = None;

            if let Some(label) = account.filter(|_| agent != AgentId::Opencode) {
                let Some(found) = find_account(&self.options.home, &accounts, agent, &label) else {
                    self.refuse(conversation_id, format!("{label} is not signed in on this node. Sign in to it there, or start the conversation with another account."));

                    return;
                };

                env.extend(account_env(agent, &found));
                chosen = Some((label, found));
            }

            let account_dir = chosen.as_ref().map_or_else(|| crate::agents::account_homes(&self.options.home, &accounts, agent).remove(0).dir, |(_, found)| found.dir.clone());

            if let Some(session_id) = &resume {
                let (label, home) = match chosen {
                    Some((label, found)) => (label, found),
                    None => ("the default account".to_string(), crate::agents::account_homes(&self.options.home, &accounts, agent).remove(0)),
                };
                let roots = crate::agents::transcript_roots(&self.options.home, &accounts, &self.options.transcript_roots);
                let target = crate::agents::transcript_root(agent, &home);

                match crate::transcripts::adopt(&roots, &target, session_id) {
                    Ok(adopted) => {
                        if adopted.diverged {
                            let _ = self.out.send(NodeToControl::TranscriptsDiverged { conversation_id });
                            first_note = Some(DIVERGED_NOTE.to_string());
                        }
                    }
                    Err(error) => {
                        self.refuse(conversation_id, format!("The conversation's transcript could not be copied to {label}: {error}"));

                        return;
                    }
                }
            }

            let requested = self.config.projects_root.join(cwd);
            let (Ok(folder), Ok(root)) = (requested.canonicalize(), self.config.projects_root.canonicalize()) else {
                self.refuse(conversation_id, format!("The folder {} does not exist on this node.", requested.display()));

                return;
            };

            if !folder.is_dir() {
                self.refuse(conversation_id, format!("The folder {} does not exist on this node.", requested.display()));

                return;
            }

            if !folder.starts_with(&root) {
                self.refuse(conversation_id, format!("The folder {} is outside {}. Choose a folder inside it.", requested.display(), self.config.projects_root.display()));

                return;
            }

            if let (AgentId::Opencode, Some(session_id)) = (agent, &resume) {
                let kept = self.opencode_session_file(session_id);

                if kept.is_file()
                    && let Err(error) = crate::opencode::import(&program, &kept, &folder, &self.session_dir(conversation_id), &env)
                {
                    tracing::warn!(conversation = %conversation_id, "could not hand OpenCode its copy of the session: {error:#}");
                }
            }

            if sandboxed && crate::git::credentials_in_urls(&folder) {
                self.refuse(conversation_id, "A team agent does not start in a folder whose git remote URL holds a token or password. Remove it from the URL, then try again.".into());

                return;
            }

            let session_dir = self.session_dir(conversation_id);
            let places = crate::sandbox::Places { home: &self.options.home, state_dir: &self.config.state_dir, config_file: &config_path(), workspace: &folder, session_dir: &session_dir, account_dir: &account_dir };
            let sandbox = sandboxed.then(|| crate::sandbox::rules(&places, docker));

            let token = self.firewall.start_session(conversation_id, environment, Some(&folder));
            let url = format!("http://127.0.0.1:{}/{token}", self.relay_port);
            let places = crate::firewall::servers::Places { agent, home: &self.options.home, account_dir: &account_dir, folder: &folder, binary: &self.options.keeper_binary, url: &url };
            let relayed = crate::firewall::servers::relayed(&places, &env);
            relayed_servers = relayed.in_plan;
            env = crate::firewall::servers::into_environment(agent, env, relayed.in_config);
            relay = Some((url, relayed.addresses));

            let through_proxy = self.proxy.environment(&token);
            self.firewall.trust_provider(conversation_id, provider.as_ref().map(|provider| (provider.address.as_str(), provider.key.as_deref())));

            let proxy_file = match crate::secrets_file::write_named(&session_dir, "firewall.env", &through_proxy) {
                Ok(file) => file,
                Err(error) => {
                    self.refuse(conversation_id, format!("The node could not save the conversation's firewall settings: {error}"));

                    return;
                }
            };

            if agent == AgentId::Claude {
                let variables: serde_json::Map<String, serde_json::Value> = through_proxy.iter().map(|(name, value)| (name.clone(), value.clone().into())).collect();
                let file = session_dir.join("claude-settings.json");

                if let Err(error) = crate::config::write_private_file(&file, serde_json::json!({"env": variables}).to_string().as_bytes()) {
                    self.refuse(conversation_id, format!("The node could not save the conversation's firewall settings: {error:#}"));

                    return;
                }

                claude_settings = Some(file);
            }

            env.extend(through_proxy);
            agent_command = [crate::direnv::exec_prefix(&folder, Some(&proxy_file)), pinned(&agent_tools(&self.config.state_dir), agent_command)].concat();

            (env, folder, requested_account, sandbox)
        };

        let mcp_in_claude_options = agent == AgentId::Claude && !uses_pods;
        let mut mcp_headers_file = None;
        let mut mcp_servers = if mcp_in_claude_options {
            match self.config.save_mcp_headers(conversation_id, Uuid::new_v4(), &mcp_token) {
                Ok(headers_file) => {
                    let server = self.config.mcp_servers_reading(&headers_file);
                    mcp_headers_file = Some(headers_file);

                    server
                }
                Err(error) => {
                    self.refuse(conversation_id, format!("The node could not save the conversation's Mycelium credentials: {error:#}"));

                    return;
                }
            }
        } else {
            self.config.mcp_servers(&mcp_token, tool_fingerprints.as_ref())
        };

        if let Some((url, mut addresses)) = relay {
            addresses.extend(crate::firewall::servers::relay_mycelium(&url, &mut mcp_servers));
            self.firewall.set_servers(conversation_id, addresses);
        }

        relayed_servers.extend(mcp_servers);

        let launch = Launch {
            agent,
            account: requested_account,
            keeper_binary: self.options.keeper_binary.clone(),
            agent_command,
            agent_env: env,
            relay: provider.map(crate::opencode::relay),
            mcp_servers: relayed_servers,
            mcp_in_claude_options,
            claude_settings,
            mcp_headers_file,
            instructions: instructions.filter(|_| agent == AgentId::Claude),
            cwd: folder,
            resume,
            fork,
            model,
            first_note,
            sandbox,
        };
        let spec = SessionSpec { conversation_id, dir: self.session_dir(conversation_id), launch: Some(launch), #[cfg(unix)] pods: self.pods.clone() };
        let handle = spawn_session(spec, self.out.clone());
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.insert(conversation_id, handle);
        }
    }

    fn hold_instructions(&self, revision: String, global: Option<String>, take_over: bool) {
        let installed: Vec<AgentId> = AgentId::ALL.into_iter().filter(|agent| (self.options.agent_commands)(*agent).first().and_then(|program| resolve_program(program)).is_some()).collect();
        let unmanaged = match global {
            Some(global) => deliver(&self.options.home, &accounts_dir(&self.config.state_dir), &installed, &global, take_over),
            None => Vec::new(),
        };

        let _ = self.out.send(NodeToControl::InstructionsHeld { revision, unmanaged });
    }

    fn refuse(&self, conversation_id: Uuid, message: String) {
        if let Ok(mut refused) = self.refused_starts.lock() {
            refused.insert(conversation_id);
        }

        self.fail_session(conversation_id, message);
    }

    fn fail_session(&self, conversation_id: Uuid, message: String) {
        let dir = self.session_dir(conversation_id);
        let seq = next_failure_seq(&dir);
        let failure = NodeToControl::SessionFailed { conversation_id, seq, message };
        keep_failure(&dir, &failure);

        match self.session_handles().into_iter().find(|(id, _)| *id == conversation_id) {
            Some((_, session)) => session.fail(seq, failure),
            None => {
                let _ = self.out.send(failure);
            }
        }
    }

    fn write_status(&self) {
        let status = StatusFile { pid: std::process::id(), connected: self.connected.load(Ordering::SeqCst) };
        let Ok(text) = serde_json::to_string(&status) else {
            return;
        };

        if let Err(error) = std::fs::create_dir_all(&self.config.state_dir).and_then(|_| std::fs::write(status_file_path(&self.config.state_dir), text)) {
            tracing::warn!("could not write the status file: {error}");
        }
    }
}

pub async fn run() -> Result<()> {
    {
        use tracing_subscriber::Layer as _;
        use tracing_subscriber::layer::SubscriberExt;
        use tracing_subscriber::util::SubscriberInitExt;

        let logs = tracing_subscriber::fmt::layer().with_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")));
        let _ = tracing_subscriber::registry().with(logs).with(mycelium_reporting::errors()).try_init();
        mycelium_reporting::bind(None);
    }

    #[cfg(target_os = "linux")]
    {
        let inherited = crate::update::inherited_children();

        tokio::spawn(async move {
            if let Err(error) = crate::update::collect_when_finished(inherited).await {
                tracing::warn!("could not collect the processes the previous version started: {error:#}");
            }
        });
    }

    let path = config_path();
    let config = NodeConfig::load(&path)?;
    let options = DaemonOptions::from_environment()?;

    run_daemon(config, path, options).await
}
