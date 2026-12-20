use mycelium_keeper::{run, socket_path};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

const STUCK_KEEPER: Duration = Duration::from_secs(120);

struct Client {
    lines: Lines<BufReader<OwnedReadHalf>>,
    writer: OwnedWriteHalf,
}

impl Client {
    async fn attach(dir: &Path, after: u64) -> Client {
        let mut stream = None;
        for _ in 0..100 {
            if let Ok(connected) = UnixStream::connect(socket_path(dir)).await {
                stream = Some(connected);
                break;
            }

            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let (read, mut writer) = stream.expect("keeper socket").into_split();
        writer.write_all(format!("{}\n", json!({"attach": {"after": after}})).as_bytes()).await.unwrap();

        Client { lines: BufReader::new(read).lines(), writer }
    }

    async fn next(&mut self) -> Option<Value> {
        let line = tokio::time::timeout(STUCK_KEEPER, self.lines.next_line()).await.expect("keeper went quiet").unwrap()?;

        Some(serde_json::from_str(&line).unwrap())
    }

    async fn send(&mut self, frame: Value) {
        self.writer.write_all(format!("{}\n", json!({"send": frame})).as_bytes()).await.unwrap();
    }
}

fn start(dir: &Path, script: &str) -> tokio::task::JoinHandle<anyhow::Result<()>> {
    tokio::spawn(run(dir.to_path_buf(), vec!["sh".into(), "-c".into(), script.into()], None, None))
}

#[tokio::test]
async fn journals_both_directions_with_increasing_seq() {
    let dir = tempfile::tempdir().unwrap();
    let _keeper = start(dir.path(), "cat");

    let mut client = Client::attach(dir.path(), 0).await;
    assert_eq!(client.next().await.unwrap(), json!({"live": true}));

    client.send(json!({"id": 1})).await;

    assert_eq!(client.next().await.unwrap(), json!({"seq": 1, "dir": "out", "frame": {"id": 1}}));
    assert_eq!(client.next().await.unwrap(), json!({"seq": 2, "dir": "in", "frame": {"id": 1}}));

    let journal = std::fs::read_to_string(dir.path().join("journal.jsonl")).unwrap();
    assert_eq!(journal.lines().count(), 2);
}

#[tokio::test]
async fn reattach_replays_only_entries_after_the_given_seq_then_goes_live() {
    let dir = tempfile::tempdir().unwrap();
    let _keeper = start(dir.path(), "cat");

    let mut first = Client::attach(dir.path(), 0).await;
    first.next().await.unwrap();
    first.send(json!({"n": 1})).await;
    first.next().await.unwrap();
    first.next().await.unwrap();
    drop(first);

    let mut second = Client::attach(dir.path(), 1).await;
    assert_eq!(second.next().await.unwrap()["seq"], 2);
    assert_eq!(second.next().await.unwrap(), json!({"live": true}));

    second.send(json!({"n": 2})).await;
    assert_eq!(second.next().await.unwrap()["seq"], 3);
    assert_eq!(second.next().await.unwrap()["seq"], 4);
}

#[tokio::test]
async fn a_new_attach_replaces_the_old_client() {
    let dir = tempfile::tempdir().unwrap();
    let _keeper = start(dir.path(), "cat");

    let mut old = Client::attach(dir.path(), 0).await;
    assert_eq!(old.next().await.unwrap(), json!({"live": true}));

    let mut new = Client::attach(dir.path(), 0).await;
    assert_eq!(new.next().await.unwrap(), json!({"live": true}));

    assert!(old.next().await.is_none());
}

#[tokio::test]
async fn agent_exit_writes_exit_json_and_tells_the_client() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = start(dir.path(), "read line; echo '{\"done\":true}'; exit 3");

    let mut client = Client::attach(dir.path(), 0).await;
    client.next().await.unwrap();
    client.send(json!({"go": true})).await;

    assert_eq!(client.next().await.unwrap()["dir"], "out");
    assert_eq!(client.next().await.unwrap(), json!({"seq": 2, "dir": "in", "frame": {"done": true}}));
    assert_eq!(client.next().await.unwrap(), json!({"exit": 3}));

    keeper.await.unwrap().unwrap();
    let exit = std::fs::read_to_string(dir.path().join("exit.json")).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&exit).unwrap(), json!({"exit": 3}));
    assert!(!socket_path(dir.path()).exists());
}

#[tokio::test]
async fn lines_that_are_not_json_are_not_journaled() {
    let dir = tempfile::tempdir().unwrap();
    let _keeper = start(dir.path(), "read line; echo noise; echo '{\"ok\":1}'; cat");

    let mut client = Client::attach(dir.path(), 0).await;
    client.next().await.unwrap();
    client.send(json!({"go": true})).await;

    client.next().await.unwrap();
    assert_eq!(client.next().await.unwrap(), json!({"seq": 2, "dir": "in", "frame": {"ok": 1}}));
}

#[tokio::test]
async fn close_kills_the_agent_and_ends_the_keeper() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = start(dir.path(), "cat");

    let mut client = Client::attach(dir.path(), 0).await;
    client.next().await.unwrap();
    client.writer.write_all(format!("{}\n", json!({"close": true})).as_bytes()).await.unwrap();

    assert_eq!(client.next().await.unwrap(), json!({"exit": -1}));
    keeper.await.unwrap().unwrap();
    assert!(dir.path().join("exit.json").exists());
}

#[tokio::test]
async fn a_long_journal_replays_from_the_given_seq_in_order_then_goes_live() {
    let dir = tempfile::tempdir().unwrap();
    let _keeper = start(dir.path(), "i=1; while [ $i -le 60 ]; do echo \"{\\\"n\\\":$i}\"; i=$((i+1)); done; cat");

    let mut warm = Client::attach(dir.path(), 0).await;
    for _ in 0..60 {
        warm.next().await.unwrap();
    }
    drop(warm);

    let mut client = Client::attach(dir.path(), 40).await;
    for expected in 41..=60 {
        let entry = client.next().await.unwrap();
        assert_eq!(entry["seq"], expected);
        assert_eq!(entry["frame"]["n"], expected);
    }
    assert_eq!(client.next().await.unwrap(), json!({"live": true}));

    client.send(json!({"after": "live"})).await;
    assert_eq!(client.next().await.unwrap()["seq"], 61);
}

#[tokio::test]
async fn attaching_beyond_the_journal_replays_nothing_and_goes_live() {
    let dir = tempfile::tempdir().unwrap();
    let _keeper = start(dir.path(), "cat");

    let mut client = Client::attach(dir.path(), 50).await;
    assert_eq!(client.next().await.unwrap(), json!({"live": true}));

    client.send(json!({"n": 1})).await;
    assert_eq!(client.next().await.unwrap()["seq"], 1);
}

#[tokio::test]
async fn a_second_keeper_for_the_same_session_is_refused_and_the_first_keeps_serving() {
    let dir = tempfile::tempdir().unwrap();
    let _first = start(dir.path(), "cat");
    let mut client = Client::attach(dir.path(), 0).await;
    assert_eq!(client.next().await.unwrap(), json!({"live": true}));

    let second = start(dir.path(), "cat").await.unwrap();

    assert!(second.unwrap_err().to_string().contains("Another keeper already runs the agent"));
    client.send(json!({"id": 1})).await;
    assert_eq!(client.next().await.unwrap(), json!({"seq": 1, "dir": "out", "frame": {"id": 1}}));
}

#[cfg(target_os = "linux")]
fn running(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| stat.rsplit(')').next().is_some_and(|rest| !rest.trim_start().starts_with('Z')))
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn closing_the_agent_also_stops_the_processes_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let child_file = dir.path().join("child.pid");
    let keeper = start(dir.path(), &format!("sleep 600 & echo $! > {}; cat", child_file.display()));
    let mut client = Client::attach(dir.path(), 0).await;
    client.next().await.unwrap();
    let mut child = None;

    for _ in 0..100 {
        child = std::fs::read_to_string(&child_file).ok().and_then(|text| text.trim().parse::<u32>().ok());

        if child.is_some() {
            break;
        }

        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let child = child.expect("the agent started its child");
    client.writer.write_all(format!("{}\n", json!({"close": true})).as_bytes()).await.unwrap();
    keeper.await.unwrap().unwrap();

    assert!(!running(child), "the agent's child kept running after the agent was closed");
}


#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_journal_that_cannot_be_written_stops_the_agent_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink("/dev/full", dir.path().join("journal.jsonl")).unwrap();
    let attached = dir.path().join("attached");
    let keeper = start(dir.path(), &format!("until [ -e {} ]; do sleep 0.01; done; echo '{{\"thinking\":true}}'; sleep 60", attached.display()));

    let mut client = Client::attach(dir.path(), 0).await;
    assert_eq!(client.next().await.unwrap(), json!({"live": true}));
    std::fs::write(&attached, "").unwrap();

    let exit = tokio::time::timeout(Duration::from_secs(10), client.next()).await.expect("the agent kept running without a journal").unwrap();

    assert!(exit["reason"].as_str().unwrap().contains("could not write the session journal"), "{exit}");
    keeper.await.unwrap().unwrap();
}
