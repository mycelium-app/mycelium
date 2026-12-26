use crate::common::{NodeLink, Server, eventually};
use base64::Engine;
use mycelium_proto::link::{ControlToNode, GitCommand, NodeToControl};
use serde_json::{Value, json};
use uuid::Uuid;

const SESSION: &str = "acp-1";
const TRANSCRIPT: &str = ".claude/projects/-work-app/acp-1.jsonl";
const SUBAGENT: &str = ".claude/projects/-work-app/acp-1/subagents/agent-a1.jsonl";
const OTHER_SESSION: &str = ".claude/projects/-work-app/acp-10.jsonl";

async fn conversation_with_a_session(server: &Server, link: &mut NodeLink) -> Uuid {
    let id = server.create_conversation(link.id, None).await.id;
    link.expect_start_session().await;
    link.start_session(id, SESSION).await;
    eventually("the session to be kept", || async { (server.conversation(id).await["acp_session_id"] == SESSION).then_some(()) }).await;

    id
}

async fn copy_to_the_control_plane(server: &Server, link: &mut NodeLink, path: &str, text: &str) {
    let mut offset = 0;

    for chunk in text.as_bytes().chunks(100_000) {
        link.send(NodeToControl::Transcript { path: path.into(), offset, data: base64::engine::general_purpose::STANDARD.encode(chunk), size: Some(text.len() as i64) }).await;
        offset += chunk.len() as i64;
        assert_eq!(link.next().await, ControlToNode::TranscriptAck { path: path.into(), bytes: offset });
    }

    eventually("the copy to be complete", || async {
        sqlx::query_scalar::<_, i64>("select bytes from transcripts where path = $1").bind(path).fetch_optional(&server.pool).await.unwrap().filter(|bytes| *bytes == text.len() as i64)
    })
    .await;
}

async fn close_idle_session(link: &mut NodeLink, id: Uuid) {
    link.send(NodeToControl::SessionClosed { conversation_id: id }).await;
    link.barrier(id, 1).await;
}

async fn prompt(server: &Server, id: Uuid, text: &str) {
    let (status, body) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": text}))).await;
    assert!(matches!(status, 202 | 204), "{status}: {body}");
}

async fn answer_whether_the_transcript_is_there(link: &mut NodeLink, transcript: Option<Value>) {
    match link.next().await {
        ControlToNode::Git { request_id, command: GitCommand::Folder { session_id }, .. } => {
            assert_eq!(session_id.as_deref(), Some(SESSION));
            let mut output = json!({"path": "/work/app"});

            if let Some(transcript) = transcript {
                output["transcript"] = transcript;
            }

            link.send(NodeToControl::GitResult { request_id, ok: true, output, error: None }).await;
        }
        other => panic!("expected a question about the transcript, got {other:?}"),
    }
}

async fn expect_restored(link: &mut NodeLink, wanted: &str, text: &str) {
    let mut restored = Vec::new();

    while restored.len() < text.len() {
        match link.next().await {
            ControlToNode::RestoreTranscript { path, offset, data, size } => {
                assert_eq!((path.as_str(), offset, size), (wanted, restored.len() as i64, Some(text.len() as i64)));
                restored.extend(base64::engine::general_purpose::STANDARD.decode(data).unwrap());
            }
            other => panic!("expected {wanted}, got {other:?}"),
        }
    }

    assert!(restored == text.as_bytes(), "{wanted} came back changed");
}

async fn expect_resumed(link: &mut NodeLink, id: Uuid) {
    match link.next().await {
        ControlToNode::StartSession { conversation_id, resume, .. } => assert_eq!((conversation_id, resume.as_deref()), (id, Some(SESSION))),
        other => panic!("expected the session to resume, got {other:?}"),
    }
}

#[tokio::test]
async fn a_resumed_conversation_whose_transcript_was_deleted_gets_it_back_and_keeps_its_session() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let id = conversation_with_a_session(&server, &mut link).await;
    let long = "{\"text\":\"hello\"}\n".repeat(20_000);
    copy_to_the_control_plane(&server, &mut link, TRANSCRIPT, &long).await;
    copy_to_the_control_plane(&server, &mut link, SUBAGENT, "{\"text\":\"helper\"}\n").await;
    copy_to_the_control_plane(&server, &mut link, OTHER_SESSION, "{\"text\":\"another\"}\n").await;
    close_idle_session(&mut link, id).await;

    prompt(&server, id, "carry on").await;

    answer_whether_the_transcript_is_there(&mut link, None).await;
    expect_restored(&mut link, SUBAGENT, "{\"text\":\"helper\"}\n").await;
    expect_restored(&mut link, TRANSCRIPT, &long).await;
    expect_resumed(&mut link, id).await;
    assert_eq!(link.expect_prompt().await.1, "carry on");
    assert_eq!(server.conversation(id).await["acp_session_id"], SESSION);
}

#[tokio::test]
async fn a_conversation_whose_transcript_is_still_on_its_node_resumes_without_a_restore() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let id = conversation_with_a_session(&server, &mut link).await;
    copy_to_the_control_plane(&server, &mut link, TRANSCRIPT, "{}\n").await;
    close_idle_session(&mut link, id).await;

    prompt(&server, id, "carry on").await;

    answer_whether_the_transcript_is_there(&mut link, Some(json!({"path": TRANSCRIPT, "bytes": 3}))).await;
    expect_resumed(&mut link, id).await;
    assert_eq!(link.expect_prompt().await.1, "carry on");
}

#[tokio::test]
async fn a_conversation_with_no_stored_transcript_resumes_without_asking_its_node() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let id = conversation_with_a_session(&server, &mut link).await;
    copy_to_the_control_plane(&server, &mut link, OTHER_SESSION, "{}\n").await;
    close_idle_session(&mut link, id).await;

    prompt(&server, id, "carry on").await;

    expect_resumed(&mut link, id).await;
    assert_eq!(link.expect_prompt().await.1, "carry on");
}

#[tokio::test]
async fn a_shorter_copy_left_under_another_account_does_not_stop_the_newest_one_coming_back() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let id = conversation_with_a_session(&server, &mut link).await;
    let newest = ".local/state/mycelium/accounts/claude/sam/projects/-work-app/acp-1.jsonl";
    copy_to_the_control_plane(&server, &mut link, TRANSCRIPT, "{}\n").await;
    copy_to_the_control_plane(&server, &mut link, newest, "{}\n{}\n").await;
    close_idle_session(&mut link, id).await;

    prompt(&server, id, "carry on").await;

    answer_whether_the_transcript_is_there(&mut link, Some(json!({"path": TRANSCRIPT, "bytes": 3}))).await;
    expect_restored(&mut link, newest, "{}\n{}\n").await;
    expect_resumed(&mut link, id).await;
}

#[tokio::test]
async fn a_node_that_cannot_say_whether_it_has_the_transcript_still_resumes_the_session() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let id = conversation_with_a_session(&server, &mut link).await;
    copy_to_the_control_plane(&server, &mut link, TRANSCRIPT, "{}\n").await;
    close_idle_session(&mut link, id).await;

    prompt(&server, id, "carry on").await;

    match link.next().await {
        ControlToNode::Git { request_id, .. } => link.send(NodeToControl::GitResult { request_id, ok: false, output: Value::Null, error: Some("The folder is gone.".into()) }).await,
        other => panic!("expected a question about the transcript, got {other:?}"),
    }
    expect_resumed(&mut link, id).await;
    assert_eq!(link.expect_prompt().await.1, "carry on");
}

#[tokio::test]
async fn retrying_a_failed_conversation_restores_its_transcript_before_the_session_starts() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let id = conversation_with_a_session(&server, &mut link).await;
    copy_to_the_control_plane(&server, &mut link, TRANSCRIPT, "{}\n").await;
    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 3, message: "agent exited with code 1".into() }).await;
    eventually("the conversation to fail", || async { (server.conversation(id).await["status"] == "failed").then_some(()) }).await;

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/retry"))).await;

    assert_eq!(status, 204);
    answer_whether_the_transcript_is_there(&mut link, None).await;
    expect_restored(&mut link, TRANSCRIPT, "{}\n").await;
    expect_resumed(&mut link, id).await;
    assert_eq!(link.expect_prompt().await.1, "Continue from where you stopped.");
}

#[tokio::test]
async fn a_message_queued_while_the_node_was_away_waits_for_the_restored_transcript() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let id = conversation_with_a_session(&server, &mut link).await;
    copy_to_the_control_plane(&server, &mut link, TRANSCRIPT, "{}\n").await;
    close_idle_session(&mut link, id).await;
    let (node_id, token) = (link.id, link.token.clone());
    drop(link);
    eventually("the node to go offline", || async {
        let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;

        (nodes[0]["online"] == false).then_some(())
    })
    .await;
    prompt(&server, id, "carry on").await;

    let mut link = server.connect_node(node_id, &token).await;
    link.hello(vec![]).await;

    answer_whether_the_transcript_is_there(&mut link, None).await;
    expect_restored(&mut link, TRANSCRIPT, "{}\n").await;
    expect_resumed(&mut link, id).await;
    assert_eq!(link.expect_prompt().await.1, "carry on");
}

#[tokio::test]
async fn a_fork_of_a_conversation_whose_transcript_was_deleted_starts_from_the_restored_one() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let id = conversation_with_a_session(&server, &mut link).await;
    copy_to_the_control_plane(&server, &mut link, TRANSCRIPT, "{}\n").await;

    let user = server.user.clone();
    let node_id = link.id;
    let forking = tokio::spawn(async move { user.json(user.post("/api/v1/conversations").json(&json!({"node_id": node_id, "agent": "claude", "cwd": "/work/app", "parent_id": id, "side_kind": "fork"}))).await });

    answer_whether_the_transcript_is_there(&mut link, None).await;
    expect_restored(&mut link, TRANSCRIPT, "{}\n").await;
    match link.next().await {
        ControlToNode::StartSession { resume, fork, .. } => assert_eq!((resume.as_deref(), fork), (Some(SESSION), true)),
        other => panic!("expected the fork to start, got {other:?}"),
    }
    let (status, body) = forking.await.unwrap();
    assert_eq!(status, 201, "{body}");
}
