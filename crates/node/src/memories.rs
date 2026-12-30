use mycelium_proto::link::NodeToControl;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

const MOST_LINE_BYTES: usize = 1024 * 1024;
const MOST_LOGGED_CHARACTERS: usize = 300;
const CLOSE_GRACE: Duration = Duration::from_secs(2);

struct Session {
    input: mpsc::UnboundedSender<String>,
    _open: oneshot::Sender<()>,
}

type Sessions = Arc<Mutex<HashMap<Uuid, Session>>>;

pub struct MemoriesBridge {
    out: mpsc::UnboundedSender<NodeToControl>,
    program: PathBuf,
    sessions: Sessions,
    told: Mutex<Option<bool>>,
}

impl MemoriesBridge {
    pub fn new(out: mpsc::UnboundedSender<NodeToControl>, data_home: Option<OsString>, home: &Path) -> MemoriesBridge {
        let data_home = data_home.map(PathBuf::from).filter(|path| path.is_absolute()).unwrap_or_else(|| home.join(".local").join("share"));
        let program = data_home.join("mycelium-runtime").join("apps").join("memories").join("connect");

        MemoriesBridge { out, program, sessions: Sessions::default(), told: Mutex::new(None) }
    }

    pub fn report(&self, always: bool) {
        let found = self.program.is_file();
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);

        if !always && *told == Some(found) {
            return;
        }

        *told = Some(found);
        let _ = self.out.send(NodeToControl::MemoriesFound { found });
    }

    pub fn open(&self, session_id: Uuid) {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);

        if sessions.contains_key(&session_id) {
            let _ = self.out.send(NodeToControl::MemoriesClosed { session_id, code: None });

            return;
        }

        let started = Command::new(&self.program).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).spawn();
        let child = match started {
            Ok(child) => child,
            Err(error) => {
                tracing::warn!("could not start the program that connects to Memories: {error}");
                let _ = self.out.send(NodeToControl::MemoriesClosed { session_id, code: None });

                return;
            }
        };
        let (input, pending_input) = mpsc::unbounded_channel();
        let (open, closed) = oneshot::channel();
        sessions.insert(session_id, Session { input, _open: open });
        tokio::spawn(run(child, session_id, pending_input, closed, self.out.clone(), self.sessions.clone()));
    }

    pub fn line(&self, session_id: Uuid, line: String) {
        let sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);

        if let Some(session) = sessions.get(&session_id) {
            let _ = session.input.send(line);
        }
    }

    pub fn close(&self, session_id: Uuid) {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner).remove(&session_id);
    }

    pub fn close_all(&self) {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}

async fn read_line(reader: &mut (impl AsyncBufRead + Unpin)) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    let read = reader.take(MOST_LINE_BYTES as u64 + 1).read_until(b'\n', &mut line).await;

    if !matches!(read, Ok(count) if count > 0) {
        return None;
    }

    if line.last() == Some(&b'\n') {
        line.pop();
    }

    Some(line)
}

async fn run(mut child: Child, session_id: Uuid, mut pending_input: mpsc::UnboundedReceiver<String>, closed: oneshot::Receiver<()>, out: mpsc::UnboundedSender<NodeToControl>, sessions: Sessions) {
    let (Some(mut stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
        return;
    };

    tokio::spawn(async move {
        let mut errors = BufReader::new(stderr);

        while let Some(line) = read_line(&mut errors).await {
            let text: String = String::from_utf8_lossy(&line).chars().take(MOST_LOGGED_CHARACTERS).collect();
            tracing::info!("Memories' connect: {text}");
        }
    });

    let reading = async {
        let mut output = BufReader::new(stdout);

        while let Some(line) = read_line(&mut output).await {
            if line.len() > MOST_LINE_BYTES {
                tracing::warn!("Memories' connect wrote a line longer than {MOST_LINE_BYTES} bytes, so it is closed");

                break;
            }

            let Ok(line) = String::from_utf8(line) else {
                tracing::warn!("Memories' connect wrote a line that is not text, so it is closed");

                break;
            };
            let _ = out.send(NodeToControl::MemoriesLine { session_id, line });
        }
    };
    let writing = async move {
        while let Some(mut line) = pending_input.recv().await {
            line.push('\n');
            let written = stdin.write_all(line.as_bytes()).await;

            if written.is_err() {
                tracing::debug!("Memories' connect no longer reads");
            }
        }
    };

    tokio::select! {
        _ = reading => {}
        _ = writing => {}
        _ = closed => {}
    }

    let exited = tokio::time::timeout(CLOSE_GRACE, child.wait()).await;
    let status = match exited {
        Ok(status) => status.ok(),
        Err(_) => {
            let _ = child.start_kill();

            child.wait().await.ok()
        }
    };

    sessions.lock().unwrap_or_else(PoisonError::into_inner).remove(&session_id);
    let _ = out.send(NodeToControl::MemoriesClosed { session_id, code: status.and_then(|status| status.code()) });
}
