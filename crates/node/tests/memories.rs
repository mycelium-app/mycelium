#![cfg(unix)]

use mycelium_node::memories::MemoriesBridge;
use mycelium_proto::link::NodeToControl;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;
use tokio::sync::mpsc;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(30);

fn install(home: &Path, script: &str) {
    let folder = home.join(".local/share/mycelium-runtime/apps/memories");
    std::fs::create_dir_all(&folder).unwrap();
    let program = folder.join("connect");
    std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn bridge(home: &Path) -> (MemoriesBridge, mpsc::UnboundedReceiver<NodeToControl>) {
    let (out, sent) = mpsc::unbounded_channel();

    (MemoriesBridge::new(out, None, home), sent)
}

async fn next(sent: &mut mpsc::UnboundedReceiver<NodeToControl>) -> NodeToControl {
    tokio::time::timeout(WAIT, sent.recv()).await.unwrap().unwrap()
}

#[tokio::test]
async fn lines_go_both_ways_and_close_ends_the_program_from_a_path_with_a_space() {
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path().join("Sam and Alex");
    install(&home, "while read -r line; do printf 'heard %s\\n' \"$line\"; done");
    let (bridge, mut sent) = bridge(&home);
    let session_id = Uuid::new_v4();

    bridge.open(session_id);
    bridge.line(session_id, "atlas".to_string());
    assert_eq!(next(&mut sent).await, NodeToControl::MemoriesLine { session_id, line: "heard atlas".to_string() });
    bridge.line(session_id, "orion".to_string());
    assert_eq!(next(&mut sent).await, NodeToControl::MemoriesLine { session_id, line: "heard orion".to_string() });

    bridge.close(session_id);
    assert_eq!(next(&mut sent).await, NodeToControl::MemoriesClosed { session_id, code: Some(0) });
}

#[tokio::test]
async fn the_exit_code_arrives_after_the_last_line() {
    let directory = tempfile::tempdir().unwrap();
    install(directory.path(), "echo atlas\nexit 64");
    let (bridge, mut sent) = bridge(directory.path());
    let session_id = Uuid::new_v4();

    bridge.open(session_id);

    assert_eq!(next(&mut sent).await, NodeToControl::MemoriesLine { session_id, line: "atlas".to_string() });
    assert_eq!(next(&mut sent).await, NodeToControl::MemoriesClosed { session_id, code: Some(64) });
}

#[tokio::test]
async fn a_missing_program_is_reported_as_not_found_and_an_installed_one_as_found() {
    let directory = tempfile::tempdir().unwrap();
    let (bridge, mut sent) = bridge(directory.path());
    let session_id = Uuid::new_v4();

    bridge.report(true);
    assert_eq!(next(&mut sent).await, NodeToControl::MemoriesFound { found: false });
    bridge.open(session_id);
    assert_eq!(next(&mut sent).await, NodeToControl::MemoriesClosed { session_id, code: None });

    install(directory.path(), "exit 0");
    bridge.report(false);
    assert_eq!(next(&mut sent).await, NodeToControl::MemoriesFound { found: true });
}
