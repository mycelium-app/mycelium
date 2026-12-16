use std::collections::{HashMap, HashSet};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use uuid::Uuid;

const AGENT_PROGRAMS: &[&str] = &["claude-agent-acp", "codex-acp", "vibe-acp", "claude", "codex", "vibe", "opencode"];
const KEEPER_COMMANDS: &[&str] = &["keeper", "keeper-child"];
const SANDBOXES: &[&str] = &["codex-linux-sandbox", "bwrap", "codex-command-runner"];
const SHELLS: &[&str] = &["bash", "sh", "zsh", "dash", "fish"];
const POWERSHELLS: &[&str] = &["powershell", "pwsh"];
const POWERSHELL_COMMAND_FLAGS: &[&str] = &["-command", "-c", "-encodedcommand"];

pub struct Process {
    pub parent: u32,
    pub arguments: Vec<String>,
}

pub fn running_processes() -> HashMap<u32, Process> {
    let mut system = match System::new() {
        Ok(system) => system,
        Err(error) => {
            tracing::warn!("could not read the running processes: {error}");

            return HashMap::new();
        }
    };

    system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().without_tasks().with_cmd(UpdateKind::Always));

    system
        .processes()
        .iter()
        .map(|(pid, process)| {
            let arguments = process.cmd().iter().map(|argument| argument.to_string_lossy().into_owned()).filter(|argument| !argument.is_empty()).collect();

            (pid.as_u32(), Process { parent: process.parent().map_or(0, |parent| parent.as_u32()), arguments })
        })
        .collect()
}

pub fn conversations_running_commands(processes: &HashMap<u32, Process>) -> HashSet<Uuid> {
    processes.values().filter(|process| runs_command(&process.arguments) && started_by_agent(processes, process)).filter_map(|process| conversation_of(processes, process)).collect()
}

pub fn keeper_conversation<T: AsRef<str>>(arguments: &[T]) -> Option<Uuid> {
    let keeper = arguments.iter().position(|argument| argument.as_ref() == "keeper")?;
    let directory = arguments.get(keeper..)?.windows(2).find(|pair| pair[0].as_ref() == "--dir")?[1].as_ref();

    Uuid::parse_str(file_name(directory)).ok()
}

pub fn is_agent<T: AsRef<str>>(arguments: &[T]) -> bool {
    AGENT_PROGRAMS.contains(&program(arguments).as_str()) || arguments.iter().map(AsRef::as_ref).any(|argument| argument.contains("claude-agent-acp") || argument.contains("codex-acp") || argument.contains("vibe-acp"))
}

fn file_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default()
}

fn program<T: AsRef<str>>(arguments: &[T]) -> String {
    let name = arguments.first().map(|first| file_name(first.as_ref()).to_lowercase()).unwrap_or_default();

    name.strip_suffix(".exe").map(str::to_string).unwrap_or(name)
}

fn runs_command(arguments: &[String]) -> bool {
    let program = program(arguments);

    if POWERSHELLS.contains(&program.as_str()) {
        return arguments.iter().skip(1).any(|argument| POWERSHELL_COMMAND_FLAGS.contains(&argument.to_lowercase().as_str()));
    }

    SHELLS.contains(&program.as_str()) && arguments.get(1).is_some_and(|flag| flag.starts_with('-') && !flag.starts_with("--") && flag.ends_with('c'))
}

fn ancestors<'a>(processes: &'a HashMap<u32, Process>, process: &'a Process) -> impl Iterator<Item = &'a Process> {
    std::iter::successors(processes.get(&process.parent), |current| processes.get(&current.parent)).take(64)
}

fn started_by_agent(processes: &HashMap<u32, Process>, process: &Process) -> bool {
    let starter = ancestors(processes, process).find(|ancestor| !SANDBOXES.contains(&program(&ancestor.arguments).as_str()));

    starter.is_some_and(|starter| is_agent(&starter.arguments) && !starter.arguments.get(1).is_some_and(|command| KEEPER_COMMANDS.contains(&command.as_str())))
}

fn conversation_of(processes: &HashMap<u32, Process>, process: &Process) -> Option<Uuid> {
    ancestors(processes, process).find_map(|ancestor| keeper_conversation(&ancestor.arguments))
}
