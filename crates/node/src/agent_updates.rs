use crate::agents::{report_version, resolve_program};
use crate::login::{Running, run_streamed, stop_running};
use anyhow::{Context, Result, anyhow, bail};
use mycelium_proto::conversation::AgentId;
use mycelium_proto::link::NodeToControl;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

const STEP_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const INSTALLING: &str = ".installing-";
const PROGRAMS: &str = "bin";
const SUPERSEDED: &str = "superseded";
const REASON_CHARS: usize = 600;

pub fn agent_tools(state_dir: &Path) -> PathBuf {
    state_dir.join("tools").join("agents")
}

pub fn agent_programs(state_dir: &Path) -> PathBuf {
    agent_tools(state_dir).join(PROGRAMS)
}

pub fn new_install_folder(tools: &Path) -> PathBuf {
    tools.join(format!("{INSTALLING}{}", Uuid::new_v4().simple()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpdateStep {
    pub command: Vec<String>,
    pub folder: PathBuf,
    pub programs: Vec<String>,
    pub node: Option<PathBuf>,
    pub otherwise: Option<Box<UpdateStep>>,
}

type Job = Pin<Box<dyn Future<Output = ()> + Send>>;

#[derive(Clone)]
pub struct UpdateQueue {
    jobs: mpsc::UnboundedSender<Job>,
    node_updates: Arc<AtomicUsize>,
}

impl UpdateQueue {
    pub fn start() -> UpdateQueue {
        let (jobs, mut waiting) = mpsc::unbounded_channel::<Job>();

        tokio::spawn(async move {
            while let Some(job) = waiting.recv().await {
                if let Err(error) = tokio::spawn(job).await {
                    tracing::error!("an update on this node stopped unexpectedly: {error}");
                }
            }
        });

        UpdateQueue { jobs, node_updates: Arc::default() }
    }

    pub fn add(&self, job: impl Future<Output = ()> + Send + 'static) {
        let _ = self.jobs.send(Box::pin(job));
    }

    pub fn add_node_update(&self, job: impl Future<Output = ()> + Send + 'static) {
        let node_updates = self.node_updates.clone();
        node_updates.fetch_add(1, Ordering::SeqCst);

        self.add(async move {
            job.await;
            node_updates.fetch_sub(1, Ordering::SeqCst);
        });
    }

    pub fn node_update_waits(&self) -> bool {
        self.node_updates.load(Ordering::SeqCst) > 0
    }
}

pub struct AgentUpdate {
    pub update_id: Uuid,
    pub agent: AgentId,
    pub tools: PathBuf,
    pub work_dir: PathBuf,
    pub running: Running,
    pub out: mpsc::UnboundedSender<NodeToControl>,
}

impl AgentUpdate {
    pub async fn run(&self, steps: Vec<Result<UpdateStep, String>>) -> Result<(), String> {
        if let Err(error) = clear_leftovers(&self.tools) {
            tracing::warn!("could not clear what an interrupted agent update left in {}: {error}", self.tools.display());
        }

        let mut failures = Vec::new();

        for step in steps {
            let outcome = match step {
                Ok(step) => self.step_or_otherwise(step).await,
                Err(reason) => Err(anyhow!(reason)),
            };

            if let Err(error) = outcome {
                tracing::warn!(agent = self.agent.as_str(), update = %self.update_id, "an agent update step failed: {error:#}");
                self.say(&format!("{error:#}"));
                failures.push(error.root_cause().to_string());
            }
        }

        if failures.is_empty() { Ok(()) } else { Err(failures.join("; ")) }
    }

    async fn step_or_otherwise(&self, step: UpdateStep) -> Result<()> {
        let Err(error) = self.step(&step).await else {
            return Ok(());
        };
        let Some(otherwise) = &step.otherwise else {
            return Err(error);
        };

        tracing::warn!(agent = self.agent.as_str(), update = %self.update_id, "an agent update step failed, trying the other way: {error:#}");

        self.step(otherwise).await
    }

    async fn step(&self, step: &UpdateStep) -> Result<()> {
        let command = step.command.join(" ");
        tracing::info!(agent = self.agent.as_str(), update = %self.update_id, command, "agent update step started");

        let done = self.stream(&step.command).await;
        let placed = match (done, step.programs.is_empty()) {
            (Ok(()), false) => self.place(step).await,
            (done, _) => done,
        };
        let _ = std::fs::remove_dir_all(&step.folder);

        if placed.is_ok() {
            tracing::info!(agent = self.agent.as_str(), update = %self.update_id, command, "agent update step finished");
        }

        placed.with_context(|| format!("{command} did not update {}", self.agent.display_name()))
    }

    async fn stream(&self, command: &[String]) -> Result<()> {
        let said = Arc::new(Mutex::new(String::new()));
        let heard = said.clone();
        let out = self.out.clone();
        let update_id = self.update_id;
        let (finished, finish) = oneshot::channel();

        run_streamed(
            &self.running,
            update_id,
            command,
            &[],
            &self.work_dir,
            move |data| {
                if let Ok(mut heard) = heard.lock() {
                    heard.push_str(&data);
                }

                let _ = out.send(NodeToControl::AgentUpdateOutput { update_id, data });
            },
            move |ok| {
                let _ = finished.send(ok);
            },
        )?;

        match tokio::time::timeout(STEP_TIMEOUT, finish).await {
            Ok(Ok(true)) => Ok(()),
            Ok(_) => {
                let said = said.lock().map(|said| said.trim().to_string()).unwrap_or_default();
                let reason: String = said.chars().skip(said.chars().count().saturating_sub(REASON_CHARS)).collect();

                bail!("it failed, and the last thing it said was: {reason}")
            }
            Err(_) => {
                stop_running(&self.running, update_id);

                bail!("it was stopped after {} minutes", STEP_TIMEOUT.as_secs() / 60)
            }
        }
    }

    async fn place(&self, step: &UpdateStep) -> Result<()> {
        let mut named = Vec::new();

        for program in &step.programs {
            let installed = installed_program(&step.folder, program);

            if resolve_program(&installed.display().to_string()).is_none() {
                bail!("{program} was not in what it installed");
            }

            match program.as_str() {
                "opencode" if report_version(&installed).await.is_none() && Path::new("/etc/NIXOS").exists() => bail!("the OpenCode download does not run on NixOS. Add opencode to the node's packages in its Nix configuration"),
                "claude" | "codex" | "opencode" => report_version(&installed).await.map(drop).ok_or_else(|| anyhow!("the new {program} did not report a version"))?,
                _ => self.check_adapter(step, &installed).await.with_context(|| format!("the new {program} did not answer"))?,
            }

            named.push(program.as_str());
        }

        let folder_name = format!("{}-{}", named.join("-"), Uuid::new_v4().simple());
        std::fs::rename(&step.folder, self.tools.join(&folder_name))?;

        for program in named {
            switch(&self.tools, program, &folder_name)?;
        }

        mark_superseded(&self.tools)?;
        clear_leftovers(&self.tools)?;

        Ok(())
    }

    async fn check_adapter(&self, step: &UpdateStep, installed: &Path) -> Result<()> {
        let command = [installed.display().to_string()];
        let Err(error) = crate::model_probe::answers(self.agent, &command, &step.folder).await else {
            return Ok(());
        };
        let Some(node) = &step.node else {
            return Err(error);
        };

        tracing::warn!(agent = self.agent.as_str(), update = %self.update_id, "the new adapter did not answer with the node on this node's PATH, trying {}: {error:#}", node.display());
        run_with(node, installed)?;

        crate::model_probe::answers(self.agent, &command, &step.folder).await.with_context(|| format!("it did not answer with {} either, after: {error:#}", node.display()))
    }

    fn say(&self, text: &str) {
        let _ = self.out.send(NodeToControl::AgentUpdateOutput { update_id: self.update_id, data: format!("{text}\r\n") });
    }
}

#[cfg(unix)]
fn run_with(node: &Path, installed: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let script = std::fs::read_link(installed)?;
    let script = script.to_str().filter(|script| !script.contains(['"', '$', '`', '\\'])).ok_or_else(|| anyhow!("its script has a name that cannot be quoted"))?;
    let quoted_node = node.display().to_string().replace('\'', "'\\''");
    let staged = installed.with_extension("starter");
    std::fs::write(&staged, format!("#!/bin/sh\nexec '{quoted_node}' \"$(dirname \"$(readlink -f \"$0\")\")/{script}\" \"$@\"\n"))?;
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;

    Ok(std::fs::rename(staged, installed)?)
}

#[cfg(windows)]
fn run_with(_node: &Path, _installed: &Path) -> Result<()> {
    bail!("another node cannot be chosen on Windows")
}

#[cfg(unix)]
fn installed_program(folder: &Path, program: &str) -> PathBuf {
    folder.join("bin").join(program)
}

#[cfg(windows)]
fn installed_program(folder: &Path, program: &str) -> PathBuf {
    folder.join(format!("{program}.cmd"))
}

#[cfg(unix)]
fn switch(tools: &Path, program: &str, folder_name: &str) -> std::io::Result<()> {
    let programs = tools.join(PROGRAMS);
    let staged = programs.join(format!("{INSTALLING}{program}"));
    std::fs::create_dir_all(&programs)?;
    let _ = std::fs::remove_file(&staged);
    std::os::unix::fs::symlink(Path::new("..").join(folder_name).join("bin").join(program), &staged)?;

    std::fs::rename(staged, programs.join(program))
}

#[cfg(windows)]
fn switch(tools: &Path, program: &str, folder_name: &str) -> std::io::Result<()> {
    let programs = tools.join(PROGRAMS);
    let staged = programs.join(format!("{INSTALLING}{program}"));
    std::fs::create_dir_all(&programs)?;
    let shim = std::fs::read_to_string(installed_program(&tools.join(folder_name), program))?;
    let package = shim.lines().find(|line| line.contains("node_modules")).unwrap_or_default();
    std::fs::write(&staged, format!("@rem {package}\r\n@\"%~dp0..\\{folder_name}\\{program}.cmd\" %*\r\n"))?;

    std::fs::rename(staged, programs.join(format!("{program}.cmd")))
}

fn linked(tools: &Path) -> String {
    let entries = std::fs::read_dir(tools.join(PROGRAMS)).into_iter().flatten().flatten();

    entries.map(|entry| std::fs::read_link(entry.path()).map(|target| target.display().to_string()).or_else(|_| std::fs::read_to_string(entry.path())).unwrap_or_default()).collect::<Vec<_>>().join("\n")
}

fn unlinked_folders(tools: &Path) -> Vec<PathBuf> {
    let linked = linked(tools);
    let entries = std::fs::read_dir(tools).into_iter().flatten().flatten();

    entries.filter(|entry| entry.file_name() != PROGRAMS && !linked.contains(&*entry.file_name().to_string_lossy())).map(|entry| entry.path()).collect()
}

fn mark_superseded(tools: &Path) -> std::io::Result<()> {
    for folder in unlinked_folders(tools) {
        if !folder.join(SUPERSEDED).exists() {
            std::fs::write(folder.join(SUPERSEDED), "")?;
        }
    }

    Ok(())
}

fn programs_in(folder: &Path) -> Vec<String> {
    let programs = if cfg!(windows) { folder.to_path_buf() } else { folder.join("bin") };
    let entries = std::fs::read_dir(programs).into_iter().flatten().flatten();

    entries.map(|entry| entry.file_name().to_string_lossy().into_owned()).collect()
}

fn previous_versions(folders: &[PathBuf]) -> HashSet<PathBuf> {
    let mut newest: HashMap<String, (SystemTime, PathBuf)> = HashMap::new();

    for folder in folders {
        let since = std::fs::metadata(folder.join(SUPERSEDED)).and_then(|marker| marker.modified()).unwrap_or(SystemTime::now());

        for program in programs_in(folder) {
            if newest.get(&program).is_none_or(|(known, _)| *known < since) {
                newest.insert(program, (since, folder.clone()));
            }
        }
    }

    newest.into_values().map(|(_, folder)| folder).collect()
}

#[cfg(target_os = "linux")]
fn runs_as_this_user(process: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    std::fs::metadata(process).is_ok_and(|entry| entry.uid() == unsafe { libc::geteuid() })
}

#[cfg(target_os = "linux")]
fn may_be_in_use(tools: &Path, folder: &Path) -> bool {
    use std::io::ErrorKind;
    use std::os::unix::ffi::OsStrExt;

    let Ok(processes) = std::fs::read_dir("/proc") else {
        return true;
    };
    let mentions = |text: &[u8], path: &Path| text.windows(path.as_os_str().len()).any(|part| part == path.as_os_str().as_bytes());
    let programs = tools.join(PROGRAMS);

    processes.flatten().filter(|entry| entry.file_name().to_string_lossy().bytes().all(|byte| byte.is_ascii_digit())).any(|process| {
        let command = match std::fs::read(process.path().join("cmdline")) {
            Ok(command) => command,
            Err(error) => return !matches!(error.kind(), ErrorKind::NotFound) && error.raw_os_error() != Some(libc::ESRCH),
        };

        if command.is_empty() {
            return false;
        }

        if mentions(&command, folder) || mentions(&command, &programs) {
            return true;
        }

        match std::fs::read_link(process.path().join("exe")) {
            Ok(program) => program.starts_with(folder),
            Err(error) if error.kind() == ErrorKind::PermissionDenied && runs_as_this_user(&process.path()) => ["claude", "codex", "node"].iter().any(|name| String::from_utf8_lossy(&command).contains(name)),
            Err(_) => false,
        }
    })
}

#[cfg(not(target_os = "linux"))]
fn may_be_in_use(_tools: &Path, _folder: &Path) -> bool {
    true
}

fn clear_leftovers(tools: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(tools)?;
    let (interrupted, replaced): (Vec<PathBuf>, Vec<PathBuf>) = unlinked_folders(tools).into_iter().partition(|folder| folder.file_name().is_some_and(|name| name.to_string_lossy().starts_with(INSTALLING)));
    let previous = previous_versions(&replaced);

    for folder in interrupted {
        std::fs::remove_dir_all(folder)?;
    }

    for folder in replaced {
        if !previous.contains(&folder) && !may_be_in_use(tools, &folder) {
            tracing::info!("removing the replaced agent version in {}, which nothing uses", folder.display());
            std::fs::remove_dir_all(folder)?;
        }
    }

    Ok(())
}

pub fn pinned(tools: &Path, mut command: Vec<String>) -> Vec<String> {
    let versioned = command.first().and_then(|program| resolve_program(program)).filter(|program| program.starts_with(tools)).and_then(|program| {
        let target = std::fs::read_link(&program).ok()?;

        Some(tools.join(target.strip_prefix("..").ok()?))
    });

    if let Some(versioned) = versioned {
        command[0] = versioned.display().to_string();
    }

    command
}
