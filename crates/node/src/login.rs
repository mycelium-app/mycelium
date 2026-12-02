use anyhow::{Context, Result};
use mycelium_proto::link::NodeToControl;
use portable_pty::{ChildKiller, CommandBuilder, PtySize, native_pty_system};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use uuid::Uuid;

const CURSOR_QUERY: &[u8] = b"\x1b[6n";
const CURSOR_AT_ORIGIN: &[u8] = b"\x1b[1;1R";

type StateReport = Arc<dyn Fn() -> NodeToControl + Send + Sync>;

pub struct LoginProcess {
    writer: Box<dyn Write + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

#[derive(Clone)]
pub struct LoginManager {
    out: mpsc::UnboundedSender<NodeToControl>,
    report_state: StateReport,
    running: Running,
}

impl LoginManager {
    pub fn new(out: mpsc::UnboundedSender<NodeToControl>, report_state: StateReport) -> LoginManager {
        LoginManager { out, report_state, running: Arc::new(Mutex::new(HashMap::new())) }
    }

    pub fn report_state(&self) -> StateReport {
        self.report_state.clone()
    }

    pub fn start(&self, login_id: Uuid, command: Vec<String>, env: Vec<(String, String)>, cwd: &Path, discard_on_failure: Option<PathBuf>) {
        if let Err(error) = self.try_start(login_id, &command, &env, cwd, discard_on_failure.clone()) {
            discard(discard_on_failure);
            self.refuse(login_id, format!("{error:#}"));
        }
    }

    pub fn refuse(&self, login_id: Uuid, explanation: String) {
        let _ = self.out.send(NodeToControl::LoginOutput { login_id, data: format!("{explanation}\r\n") });
        let _ = self.out.send(NodeToControl::LoginFinished { login_id, ok: false });
    }

    pub fn input(&self, login_id: Uuid, text: &str) {
        let Ok(mut running) = self.running.lock() else {
            return;
        };

        if let Some(process) = running.get_mut(&login_id) {
            let _ = process.writer.write_all(text.as_bytes());
            let _ = process.writer.flush();
        }
    }

    pub fn stop(&self, login_id: Uuid) {
        stop_running(&self.running, login_id);
    }

    fn try_start(&self, login_id: Uuid, command: &[String], env: &[(String, String)], cwd: &Path, discard_on_failure: Option<PathBuf>) -> Result<()> {
        let output = self.out.clone();
        let finished = self.out.clone();
        let report_state = self.report_state.clone();

        run_streamed(
            &self.running,
            login_id,
            command,
            env,
            cwd,
            move |data| {
                let _ = output.send(NodeToControl::LoginOutput { login_id, data });
            },
            move |ok| {
                if !ok {
                    discard(discard_on_failure);
                }

                let _ = finished.send(NodeToControl::LoginFinished { login_id, ok });
                let _ = finished.send(report_state());
            },
        )
    }
}

pub type Running = Arc<Mutex<HashMap<Uuid, LoginProcess>>>;

pub fn stop_running(running: &Running, id: Uuid) {
    let Ok(mut running) = running.lock() else {
        return;
    };

    if let Some(process) = running.get_mut(&id) {
        let _ = process.killer.kill();
    }
}

pub fn run_streamed(running: &Running, id: Uuid, command: &[String], env: &[(String, String)], cwd: &Path, on_output: impl Fn(String) + Send + 'static, on_finished: impl FnOnce(bool) + Send + 'static) -> Result<()> {
    let Some((program, args)) = command.split_first() else {
        anyhow::bail!("There is no command to run.");
    };

    let pair = native_pty_system().openpty(PtySize { rows: 24, cols: 100, pixel_width: 0, pixel_height: 0 }).context("open a terminal for the command")?;
    let mut builder = pty_command(program);
    builder.args(args);
    builder.cwd(cwd);

    for (name, value) in env {
        builder.env(name, value);
    }

    let mut child = pair.slave.spawn_command(builder).with_context(|| format!("Could not start {program}. Check that it is installed on this node."))?;
    drop(pair.slave);

    let mut reader = pair.master.try_clone_reader()?;
    let writer = pair.master.take_writer()?;
    let killer = child.clone_killer();
    running.lock().map_err(|_| anyhow::anyhow!("process table poisoned"))?.insert(id, LoginProcess { writer, killer });

    let (exited, exit) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let ok = child.wait().map(|status| status.success()).unwrap_or(false);
        drop(pair.master);
        let _ = exited.send(ok);
    });

    let running = running.clone();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        let mut carry: Vec<u8> = Vec::new();

        while let Ok(read) = reader.read(&mut buffer) {
            if read == 0 {
                break;
            }

            if buffer[..read].windows(CURSOR_QUERY.len()).any(|window| window == CURSOR_QUERY) {
                if let Some(process) = running.lock().ok().as_mut().and_then(|running| running.get_mut(&id)) {
                    let _ = process.writer.write_all(CURSOR_AT_ORIGIN);
                    let _ = process.writer.flush();
                }
            }

            carry.extend_from_slice(&buffer[..read]);
            let data = take_valid_utf8(&mut carry);
            if !data.is_empty() {
                on_output(data);
            }
        }

        let ok = exit.recv().unwrap_or(false);
        if let Ok(mut running) = running.lock() {
            running.remove(&id);
        }

        on_finished(ok);
    });

    Ok(())
}

pub fn pty_command(program: &str) -> CommandBuilder {
    #[cfg(not(windows))]
    return CommandBuilder::new(program);

    #[cfg(windows)]
    {
        let resolved = crate::agents::resolve_program(program).unwrap_or_else(|| PathBuf::from(program));
        let batch = resolved.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat"));
        let mut builder = if batch {
            let mut builder = CommandBuilder::new(std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into()));
            builder.args(["/d", "/c"]);
            builder.arg(resolved);

            builder
        } else {
            CommandBuilder::new(resolved)
        };

        for (name, value) in std::env::vars_os() {
            builder.env(name, value);
        }

        builder
    }
}

pub(crate) fn discard(dir: Option<PathBuf>) {
    if let Some(dir) = dir {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn take_valid_utf8(carry: &mut Vec<u8>) -> String {
    match std::str::from_utf8(carry) {
        Ok(text) => {
            let text = text.to_string();
            carry.clear();

            text
        }
        Err(error) if error.error_len().is_none() => {
            let valid = error.valid_up_to();
            let text = String::from_utf8_lossy(&carry[..valid]).into_owned();
            carry.drain(..valid);

            text
        }
        Err(_) => {
            let text = String::from_utf8_lossy(carry).into_owned();
            carry.clear();

            text
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn an_incomplete_character_waits_for_its_remaining_bytes() {
        let mut carry = vec![b'o', b'k', 0xE2, 0x82];

        assert_eq!(take_valid_utf8(&mut carry), "ok");
        carry.push(0xAC);

        assert_eq!(take_valid_utf8(&mut carry), "\u{20AC}");
        assert!(carry.is_empty());
    }

    async fn next_message(messages: &mut mpsc::UnboundedReceiver<NodeToControl>) -> NodeToControl {
        tokio::time::timeout(Duration::from_secs(10), messages.recv()).await.expect("login went quiet").expect("channel closed")
    }

    #[tokio::test]
    async fn output_streams_input_is_written_and_the_finish_is_reported() {
        let (out, mut messages) = mpsc::unbounded_channel();
        let manager = LoginManager::new(out, Arc::new(|| NodeToControl::Pong));
        let login_id = Uuid::from_u128(1);

        manager.start(login_id, vec!["sh".into(), "-c".into(), "echo visit-the-link; read answer; echo got-$answer".into()], vec![], &std::env::temp_dir(), None);

        let mut seen = String::new();
        while !seen.contains("visit-the-link") {
            if let NodeToControl::LoginOutput { data, .. } = next_message(&mut messages).await {
                seen.push_str(&data);
            }
        }

        manager.input(login_id, "1234\n");

        while !seen.contains("got-1234") {
            if let NodeToControl::LoginOutput { data, .. } = next_message(&mut messages).await {
                seen.push_str(&data);
            }
        }

        let mut next = next_message(&mut messages).await;
        while matches!(next, NodeToControl::LoginOutput { .. }) {
            next = next_message(&mut messages).await;
        }

        assert_eq!(next, NodeToControl::LoginFinished { login_id, ok: true });
        assert_eq!(next_message(&mut messages).await, NodeToControl::Pong);
    }

    #[tokio::test]
    async fn a_cursor_position_query_is_answered_so_the_sign_in_can_go_on() {
        let (out, mut messages) = mpsc::unbounded_channel();
        let manager = LoginManager::new(out, Arc::new(|| NodeToControl::Pong));
        let login_id = Uuid::from_u128(4);

        manager.start(login_id, vec!["sh".into(), "-c".into(), r#"stty -icanon -echo min 6; printf '\033[6n'; reply=$(dd bs=6 count=1 2>/dev/null | od -An -c | tr -d ' \n'); echo "answered $reply""#.into()], vec![], &std::env::temp_dir(), None);

        let mut seen = String::new();
        let mut next = next_message(&mut messages).await;
        while let NodeToControl::LoginOutput { data, .. } = &next {
            seen.push_str(data);
            next = next_message(&mut messages).await;
        }

        assert!(seen.contains("answered 033[1;1R"), "{seen}");
        assert_eq!(next, NodeToControl::LoginFinished { login_id, ok: true });
    }

    #[tokio::test]
    async fn stopping_a_login_finishes_it_unsuccessfully() {
        let (out, mut messages) = mpsc::unbounded_channel();
        let manager = LoginManager::new(out, Arc::new(|| NodeToControl::Pong));
        let login_id = Uuid::from_u128(2);

        manager.start(login_id, vec!["sh".into(), "-c".into(), "echo ready; sleep 30".into()], vec![], &std::env::temp_dir(), None);
        while !matches!(next_message(&mut messages).await, NodeToControl::LoginOutput { .. }) {}

        manager.stop(login_id);

        let mut next = next_message(&mut messages).await;
        while matches!(next, NodeToControl::LoginOutput { .. }) {
            next = next_message(&mut messages).await;
        }

        assert_eq!(next, NodeToControl::LoginFinished { login_id, ok: false });
    }

    #[tokio::test]
    async fn a_failed_login_removes_the_account_folder_made_for_it_and_a_successful_one_keeps_it() {
        let (out, mut messages) = mpsc::unbounded_channel();
        let manager = LoginManager::new(out, Arc::new(|| NodeToControl::Pong));
        let accounts = tempfile::tempdir().unwrap();
        let failed = accounts.path().join("failed");
        let kept = accounts.path().join("kept");
        std::fs::create_dir_all(&failed).unwrap();
        std::fs::create_dir_all(&kept).unwrap();

        manager.start(Uuid::from_u128(4), vec!["sh".into(), "-c".into(), "exit 1".into()], vec![], accounts.path(), Some(failed.clone()));
        while !matches!(next_message(&mut messages).await, NodeToControl::LoginFinished { .. }) {}
        manager.start(Uuid::from_u128(5), vec!["sh".into(), "-c".into(), "true".into()], vec![], accounts.path(), Some(kept.clone()));
        while !matches!(next_message(&mut messages).await, NodeToControl::LoginFinished { .. }) {}

        assert!(!failed.exists());
        assert!(kept.exists());
    }

    #[tokio::test]
    async fn a_missing_command_is_reported_as_a_failed_login() {
        let (out, mut messages) = mpsc::unbounded_channel();
        let manager = LoginManager::new(out, Arc::new(|| NodeToControl::Pong));
        let login_id = Uuid::from_u128(3);

        manager.start(login_id, vec!["/nonexistent/agent".into(), "login".into()], vec![], &std::env::temp_dir(), None);

        let NodeToControl::LoginOutput { data, .. } = next_message(&mut messages).await else {
            panic!("expected an explanation first");
        };
        assert!(data.contains("Could not start"));
        assert_eq!(next_message(&mut messages).await, NodeToControl::LoginFinished { login_id, ok: false });
    }
}
