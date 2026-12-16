use mycelium_node::commands::{Process, conversations_running_commands};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const CHAT: Uuid = Uuid::from_u128(1);

fn runs_a_command(processes: &[(u32, u32, &[&str])]) -> bool {
    let processes: HashMap<u32, Process> = processes.iter().map(|(pid, parent, arguments)| (*pid, Process { parent: *parent, arguments: arguments.iter().map(|argument| argument.to_string()).collect() })).collect();
    let running = conversations_running_commands(&processes);
    assert!(running.is_subset(&HashSet::from([CHAT])), "{running:?}");

    !running.is_empty()
}

fn keeper() -> [String; 4] {
    ["mycelium".into(), "keeper".into(), "--dir".into(), format!("/s/sessions/{CHAT}")]
}

#[test]
fn a_shell_the_agent_started_is_a_running_command() {
    let keeper = keeper();
    let keeper = keeper.each_ref().map(String::as_str);

    assert!(runs_a_command(&[(10, 1, &keeper), (11, 10, &["node", "/opt/claude-agent-acp"]), (12, 11, &["/bin/bash", "-c", "cargo build"])]));
}

#[test]
fn a_shell_behind_a_tool_server_is_not_a_running_command() {
    let keeper = keeper();
    let keeper = keeper.each_ref().map(String::as_str);

    assert!(!runs_a_command(&[(10, 1, &keeper), (11, 10, &["node", "/opt/claude-agent-acp"]), (12, 11, &["npm", "exec", "some-server"]), (13, 12, &["sh", "-c", "some-server"])]));
}

#[test]
fn a_command_inside_codexs_linux_sandbox_is_a_running_command() {
    let keeper = keeper();
    let keeper = keeper.each_ref().map(String::as_str);

    assert!(runs_a_command(&[
        (10, 1, &keeper),
        (11, 10, &["node", "/opt/codex-acp"]),
        (12, 11, &["/opt/vendor/bin/codex", "app-server"]),
        (13, 12, &["/h/tmp/arg0-linux/codex-linux-sandbox", "--command-cwd", "/w", "--", "/bin/bash", "-c", "cargo build"]),
        (14, 13, &["bwrap", "--as-pid-1", "--", "codex-linux-sandbox"]),
        (15, 14, &["codex-linux-sandbox", "--", "/bin/bash", "-c", "cargo build"]),
        (16, 15, &["/bin/bash", "-c", "cargo build"]),
    ]));
}

fn on_windows(below_the_agent: &[(u32, u32, &[&str])]) -> bool {
    let directory = format!(r"C:\Users\Sam\AppData\Local\mycelium\sessions\{CHAT}");
    let adapter = r"C:\tools\codex-acp.cmd";
    let keeper = [r"C:\tools\mycelium.exe", "keeper", "--dir", &directory, "--", adapter];
    let keeper_child = [r"C:\tools\mycelium.exe", "keeper-child", "--", adapter];
    let shim = ["cmd.exe", "/d", "/c", adapter];
    let mut processes: Vec<(u32, u32, &[&str])> = vec![(10, 1, &keeper), (11, 10, &keeper_child), (12, 11, &shim), (13, 12, &["node.exe", r"C:\tools\codex-acp\index.js"]), (14, 13, &[r"C:\tools\codex.exe", "app-server"])];
    processes.extend(below_the_agent);

    runs_a_command(&processes)
}

#[test]
fn a_windows_chat_whose_agent_is_idle_runs_no_command() {
    assert!(!on_windows(&[(15, 14, &["cmd.exe", "/c", "npx", "some-server"])]));
    assert!(!on_windows(&[(15, 14, &["powershell.exe", "-NoProfile", "-File", "server.ps1"])]));
}

#[test]
fn a_powershell_or_git_bash_command_on_windows_is_a_running_command() {
    assert!(on_windows(&[(15, 14, &[r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", "-NoProfile", "-Command", "cargo build"])]));
    assert!(on_windows(&[(15, 14, &[r"C:\Program Files\PowerShell\7\pwsh.EXE", "-NoLogo", "-Command", "cargo build"])]));
    assert!(on_windows(&[(15, 14, &[r"C:\Program Files\Git\bin\bash.exe", "-c", "cargo build"])]));
}
