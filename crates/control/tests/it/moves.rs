use axum::Json;
use axum::Router;
use axum::routing::get;
use base64::Engine;
use crate::common::{NodeLink, Server, eventually, next_matching, serve};
use crate::continue_elsewhere;
use mycelium_proto::link::{ControlToNode, FolderFile, GitCommand, ListeningPort, NodeToControl, ProcessUsage, ResourceSample, SyncSettings};
use serde_json::{Value, json};
use uuid::Uuid;

const TOKEN: &str = "ghp_0123456789abcdefghijklmnopqrstuvwxyz";
const SESSION: &str = "acp-1";
const SOURCE_PATH: &str = "/w/acme-org/app";
const TARGET_PATH: &str = "/b/acme-org/app";
const TRANSCRIPT: &str = ".claude/projects/-w-acme-org-app/acp-1.jsonl";
const ASSISTANT_NODE_VERSION: &str = "0.31.0";

struct Moving {
    server: Server,
    source: NodeLink,
    target: NodeLink,
    forge_id: Uuid,
    conversation: Uuid,
}

async fn next_command(link: &mut NodeLink) -> ControlToNode {
    loop {
        let message = link.next().await;

        if !matches!(message, ControlToNode::TranscriptAck { .. } | ControlToNode::Watch { .. }) {
            return message;
        }
    }
}

async fn answer_next(link: &mut NodeLink, outcome: Result<Value, &str>) -> (String, GitCommand) {
    let (request_id, cwd, command) = match next_command(link).await {
        ControlToNode::Git { request_id, cwd, command } => (request_id, cwd, command),
        other => panic!("expected git, got {other:?}"),
    };
    let message = match outcome {
        Ok(output) => NodeToControl::GitResult { request_id, ok: true, output, error: None },
        Err(error) => NodeToControl::GitResult { request_id, ok: false, output: Value::Null, error: Some(error.to_string()) },
    };

    link.send(message).await;

    (cwd, command)
}

async fn create_project(server: &Server, link: &mut NodeLink, forge_id: Uuid, path: &str) -> Value {
    let user = server.user.clone();
    let body = json!({"node_id": link.id, "forge_id": forge_id, "repository": "acme-org/app"});
    let asking = tokio::spawn(async move { user.json(user.post("/api/v1/projects").json(&body)).await });
    answer_next(link, Ok(json!({"path": path}))).await;
    let (status, project) = asking.await.unwrap();
    assert!(status == 201 || status == 200, "{project}");

    project
}

async fn start(target_has_project: bool, working: bool) -> Moving {
    start_as("claude", target_has_project, working).await
}

async fn start_as(agent: &str, target_has_project: bool, working: bool) -> Moving {
    let server = Server::start().await;
    let forge = serve(Router::new().route("/api/v3/user", get(|| async { Json(json!({"login": "sam"})) })).route("/api/v3/user/orgs", get(|| async { Json(json!([])) }))).await;
    let (status, connected) = server.user.json(server.user.post("/api/v1/forges").json(&json!({"kind": "github", "base_url": forge, "token": TOKEN}))).await;
    assert_eq!(status, 201, "{connected}");
    let forge_id: Uuid = connected["id"].as_str().unwrap().parse().unwrap();
    let mut source = server.online_node("laptop").await;
    let mut target = server.online_node("build").await;
    let project = create_project(&server, &mut source, forge_id, SOURCE_PATH).await;

    if target_has_project {
        create_project(&server, &mut target, forge_id, TARGET_PATH).await;
    }

    let (status, conversation) = server.user.json(server.user.post("/api/v1/conversations").json(&json!({"node_id": source.id, "agent": agent, "project_id": project["id"], "prompt": "go"}))).await;
    assert_eq!(status, 201, "{conversation}");
    let conversation: Uuid = conversation["id"].as_str().unwrap().parse().unwrap();
    source.expect_start_session().await;
    source.start_session(conversation, SESSION).await;
    source.expect_prompt().await;

    let user = server.user.clone();
    eventually("the session id", || async { (user.json(user.get(&format!("/api/v1/conversations/{conversation}"))).await.1["acp_session_id"] == json!(SESSION)).then_some(()) }).await;

    source.send(NodeToControl::AcpUpdate { conversation_id: conversation, seq: 1, update: json!({"sessionUpdate": "agent_message_chunk"}) }).await;

    if !working {
        source.send(NodeToControl::TurnEnd { conversation_id: conversation, seq: 2, stop_reason: "end_turn".into(), usage: None }).await;
        source.barrier(conversation, 3).await;
    }

    Moving { server, source, target, forge_id, conversation }
}

fn snapshot() -> Value {
    let engine = base64::engine::general_purpose::STANDARD;

    json!({
        "branch": "feature/moves",
        "head": "0123456789abcdef0123456789abcdef01234567",
        "changed_files": 3,
        "patch": engine.encode("diff --git a/a.txt b/a.txt\n"),
        "bundle": engine.encode("bundle bytes"),
        "transcript": {"path": TRANSCRIPT, "bytes": 11},
        "ignored_files": [".env"],
    })
}

async fn mirror_transcript(moving: &mut Moving) {
    let engine = base64::engine::general_purpose::STANDARD;
    moving.source.send(NodeToControl::Transcript { path: TRANSCRIPT.into(), offset: 0, data: engine.encode("one\ntwo\nxyz"), size: None }).await;
}

async fn request_move(moving: &Moving, fork: bool) -> (u16, Value) {
    moving.server.user.json(moving.server.user.post(&format!("/api/v1/conversations/{}/move", moving.conversation)).json(&json!({"node_id": moving.target.id, "fork": fork}))).await
}

async fn progress(moving: &Moving, wanted: &str) -> Value {
    let user = moving.server.user.clone();
    let path = format!("/api/v1/conversations/{}/move", moving.conversation);
    let wanted = wanted.to_string();

    eventually("the move to reach its state", || async {
        let (_, current) = user.json(user.get(&path)).await;

        (current["state"] == json!(wanted)).then_some(current)
    })
    .await
}

async fn sessions_of(moving: &Moving, node_id: Uuid) -> Vec<Value> {
    let (_, nodes) = moving.server.user.json(moving.server.user.get("/api/v1/nodes")).await;

    nodes.as_array().unwrap().iter().find(|node| node["id"] == json!(node_id)).unwrap()["sessions"].as_array().unwrap().clone()
}

fn sample(conversation: Uuid) -> ResourceSample {
    let port = |port: u16, owner: Option<Uuid>, cwd: Option<&str>| ListeningPort { port, address: "127.0.0.1".into(), pid: Some(7), process: Some("vite".into()), conversation_id: owner, cwd: cwd.map(str::to_string) };
    let process = |name: &str, agent: bool, cwd: Option<&str>| ProcessUsage { pid: 9, name: name.into(), command: name.into(), cpu_percent: 1.0, memory_bytes: 1, agent, stoppable: false, conversation_id: None, cwd: cwd.map(str::to_string) };

    ResourceSample {
        at_ms: 1,
        available: true,
        cpu_percent: 1.0,
        cores: 4,
        load: [0.0; 3],
        memory_total_bytes: 1,
        memory_available_bytes: 1,
        swap_total_bytes: 0,
        swap_free_bytes: 0,
        disks: vec![],
        processes: vec![process("node", false, Some("/w/acme-org/app/web")), process("claude", true, Some(SOURCE_PATH)), process("postgres", false, Some("/var/lib"))],
        ports: vec![port(5173, Some(conversation), Some(SOURCE_PATH)), port(3000, None, Some("/w/acme-org/app/web")), port(22, None, None)],
        docker: None,
    }
}

#[tokio::test]
async fn the_plan_names_what_goes_with_the_conversation_and_what_stays_on_its_node() {
    let mut moving = start(true, false).await;
    moving.source.send(NodeToControl::Resources { sample: sample(moving.conversation) }).await;
    let user = moving.server.user.clone();
    let path = format!("/api/v1/conversations/{}/move-plan?node_id={}", moving.conversation, moving.target.id);
    let asking = tokio::spawn(async move { user.json(user.get(&path)).await });

    let (cwd, command) = answer_next(&mut moving.source, Ok(json!({"branch": "feature/moves", "head": "abc", "changed_files": 3}))).await;
    let (status, plan) = asking.await.unwrap();

    assert_eq!((cwd.as_str(), command), (SOURCE_PATH, GitCommand::MovePlan));
    assert_eq!(status, 200, "{plan}");
    assert_eq!(
        plan,
        json!({"movable": true, "branch": "feature/moves", "changed_files": 3, "project_on_target": true, "clones_project": false, "agent_session": true, "stays_ports": [3000, 5173], "stays_processes": ["node"]})
    );
}

#[tokio::test]
async fn the_plan_says_the_project_will_be_cloned_when_the_other_node_lacks_it() {
    let mut moving = start(false, false).await;
    moving.source.send(NodeToControl::Resources { sample: sample(moving.conversation) }).await;
    let user = moving.server.user.clone();
    let path = format!("/api/v1/conversations/{}/move-plan?node_id={}", moving.conversation, moving.target.id);
    let asking = tokio::spawn(async move { user.json(user.get(&path)).await });

    answer_next(&mut moving.source, Ok(json!({"branch": "main", "head": "abc", "changed_files": 0}))).await;
    let (_, plan) = asking.await.unwrap();

    assert_eq!((plan["project_on_target"].clone(), plan["clones_project"].clone(), plan["movable"].clone()), (json!(false), json!(true), json!(true)));
}

#[tokio::test]
async fn a_folder_that_is_not_a_forge_repository_cannot_be_moved_and_the_plan_says_why() {
    let server = Server::start().await;
    let mut source = server.online_node("laptop").await;
    let target = server.online_node("build").await;
    let conversation = server.create_conversation(source.id, None).await;
    source.expect_start_session().await;

    let (status, plan) = server.user.json(server.user.get(&format!("/api/v1/conversations/{}/move-plan?node_id={}", conversation.id, target.id))).await;

    assert_eq!(status, 200, "{plan}");
    assert_eq!(plan["movable"], false);
    assert!(plan["reason"].as_str().unwrap().contains("not a forge repository"), "{plan}");
}

fn stored_file(path: &str, content: &str) -> FolderFile {
    FolderFile { path: path.into(), data_base64: base64::engine::general_purpose::STANDARD.encode(content) }
}

async fn answer_read_folder(link: &mut NodeLink, files: Vec<FolderFile>) {
    let request_id = next_matching(link, |message| match message {
        ControlToNode::ReadFolder { request_id, .. } => Some(*request_id),
        _ => None,
    })
    .await;

    link.send(NodeToControl::FolderFiles { request_id, files, truncated: false, error: None }).await;
}

async fn start_assistant(source_version: &str) -> (Moving, String) {
    let server = Server::start().await;
    let mut source = server.online_node_as("laptop", source_version).await;
    let mut target = server.online_node_as("build", ASSISTANT_NODE_VERSION).await;
    continue_elsewhere::allow_any_model_on(&server, &mut source).await;
    continue_elsewhere::report_accounts(&server, &mut target, vec![continue_elsewhere::with_usage("sam@example.com", 80)]).await;
    let (status, assistant) = server.user.json(server.user.post("/api/v1/assistants").json(&json!({"name": "War room", "instructions": "Run the war room."}))).await;
    assert_eq!(status, 201, "{assistant}");
    let id = assistant["id"].as_str().unwrap().to_string();
    server.user.json(server.user.put(&format!("/api/v1/assistants/{id}/files/notes/old.md")).body("old")).await;
    let (status, saved) = server.user.json(server.user.put(&format!("/api/v1/assistants/{id}/secrets/GITHUB_TOKEN")).json(&json!({"value": TOKEN}))).await;
    assert_eq!(status, 200, "{saved}");
    let (status, started) = server.user.json(server.user.post(&format!("/api/v1/assistants/{id}/prompt")).json(&json!({"text": "Open the war room", "model": {"agent": "claude"}, "node_id": source.id}))).await;
    assert_eq!(status, 200, "{started}");
    let conversation: Uuid = started["id"].as_str().unwrap().parse().unwrap();

    next_matching(&mut source, |message| matches!(message, ControlToNode::StartSession { .. }).then_some(())).await;
    source.start_session(conversation, SESSION).await;
    next_matching(&mut source, |message| matches!(message, ControlToNode::Prompt { .. }).then_some(())).await;

    let user = server.user.clone();
    eventually("the session id", || async { (user.json(user.get(&format!("/api/v1/conversations/{conversation}"))).await.1["acp_session_id"] == json!(SESSION)).then_some(()) }).await;

    source.send(NodeToControl::AcpUpdate { conversation_id: conversation, seq: 1, update: json!({"sessionUpdate": "agent_message_chunk"}) }).await;
    source.send(NodeToControl::TurnEnd { conversation_id: conversation, seq: 2, stop_reason: "end_turn".into(), usage: None }).await;
    answer_read_folder(&mut source, vec![stored_file("AGENTS.md", "Run the war room."), stored_file("notes/old.md", "old")]).await;
    source.barrier(conversation, 3).await;

    (Moving { server, source, target, forge_id: Uuid::nil(), conversation }, id)
}

async fn assistant_folder_reaches_the_target(moving: &mut Moving, id: &str) -> (String, String) {
    let root = format!(".mycelium-assistants/{id}");
    let source_transcript = format!(".claude/projects/-w--mycelium-assistants-{id}/acp-1.jsonl");
    let engine = base64::engine::general_purpose::STANDARD;
    moving.source.send(NodeToControl::Transcript { path: source_transcript.clone(), offset: 0, data: engine.encode("one\ntwo\nxyz"), size: None }).await;

    let (cwd, command) = answer_next(&mut moving.source, Ok(json!({"path": format!("/w/{root}"), "transcript": {"path": source_transcript, "bytes": 11}}))).await;
    assert_eq!((cwd.as_str(), command), (root.as_str(), GitCommand::Folder { session_id: Some(SESSION.into()) }));
    answer_read_folder(&mut moving.source, vec![stored_file("AGENTS.md", "Run the war room."), stored_file("notes/old.md", "old"), stored_file("notes/between-turns.md", "fresh")]).await;

    let (written_root, written, replace) = next_matching(&mut moving.target, |message| match message {
        ControlToNode::WriteFolder { root, files, replace } => Some((root.clone(), files.clone(), *replace)),
        _ => None,
    })
    .await;
    assert_eq!((written_root.as_str(), replace), (root.as_str(), true));
    assert_eq!(written.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(), vec!["AGENTS.md", "notes/between-turns.md", "notes/old.md"]);

    let (cwd, command) = answer_next(&mut moving.target, Ok(json!({"path": format!("/b/{root}")}))).await;
    assert_eq!((cwd.as_str(), command), (root.as_str(), GitCommand::Folder { session_id: None }));

    match next_command(&mut moving.target).await {
        ControlToNode::RestoreTranscript { path, offset, data, .. } => assert_eq!((path, offset, data), (format!(".claude/projects/-b--mycelium-assistants-{id}/acp-1.jsonl"), 0, engine.encode("one\ntwo\nxyz"))),
        other => panic!("expected the transcript, got {other:?}"),
    }

    (root, TOKEN.to_string())
}

#[tokio::test]
async fn the_plan_for_an_assistants_conversation_has_no_refusal() {
    let (mut moving, _) = start_assistant(ASSISTANT_NODE_VERSION).await;
    moving.source.send(NodeToControl::Resources { sample: sample(moving.conversation) }).await;

    let (status, plan) = moving.server.user.json(moving.server.user.get(&format!("/api/v1/conversations/{}/move-plan?node_id={}", moving.conversation, moving.target.id))).await;

    assert_eq!(status, 200, "{plan}");
    assert_eq!((plan["movable"].clone(), plan["clones_project"].clone(), plan["agent_session"].clone()), (json!(true), json!(false), json!(true)), "{plan}");
    assert!(plan.get("reason").is_none(), "{plan}");
}

#[tokio::test]
async fn an_assistants_conversation_moves_with_its_storage_transcript_and_secrets() {
    let (mut moving, id) = start_assistant(ASSISTANT_NODE_VERSION).await;

    let (status, accepted) = request_move(&moving, false).await;
    assert_eq!((status, accepted["state"].clone()), (202, json!("moving")), "{accepted}");

    let (root, secret) = assistant_folder_reaches_the_target(&mut moving, &id).await;
    assert_eq!(next_command(&mut moving.target).await, ControlToNode::ContinueSequence { conversation_id: moving.conversation, after: 3 });

    match next_command(&mut moving.target).await {
        ControlToNode::StartSession { conversation_id, cwd, resume, fork, env, .. } => {
            assert_eq!((conversation_id, cwd.as_str(), resume.as_deref(), fork), (moving.conversation, root.as_str(), Some(SESSION), false));
            assert_eq!(env, vec![("GITHUB_TOKEN".to_string(), secret)]);
        }
        other => panic!("expected start_session, got {other:?}"),
    }

    moving.target.start_session(moving.conversation, SESSION).await;
    let done = progress(&moving, "done").await;

    assert_eq!(done["result_id"], json!(moving.conversation));
    assert_eq!(next_command(&mut moving.source).await, ControlToNode::CloseSession { conversation_id: moving.conversation });
    let conversation = moving.server.conversation(moving.conversation).await;
    assert_eq!((conversation["node_id"].clone(), conversation["cwd"].clone(), conversation["assistant_id"].clone()), (json!(moving.target.id), json!(root), json!(id)));

    let (_, listed) = moving.server.user.json(moving.server.user.get(&format!("/api/v1/assistants/{id}/files"))).await;
    assert!(listed.as_array().unwrap().iter().any(|file| file["path"] == "notes/between-turns.md"), "{listed}");
}


#[tokio::test]
async fn an_assistants_conversation_whose_node_went_offline_moves_from_the_copy_on_a_node_with_the_agent_signed_in() {
    let (mut moving, id) = start_assistant(ASSISTANT_NODE_VERSION).await;
    let root = format!(".mycelium-assistants/{id}");
    let source_transcript = format!(".claude/projects/-w--mycelium-assistants-{id}/acp-1.jsonl");
    let engine = base64::engine::general_purpose::STANDARD;
    moving.source.send(NodeToControl::Transcript { path: source_transcript.clone(), offset: 0, data: engine.encode("one\ntwo\nxyz"), size: None }).await;
    moving.source.send(NodeToControl::WorkingCopy { conversation_id: moving.conversation, copy: json!({"path": format!("/w/{root}"), "transcript": {"path": source_transcript, "bytes": 11}}) }).await;
    assert!(matches!(next_command(&mut moving.target).await, ControlToNode::KeepStandby { .. }));
    let Moving { server, source, mut target, conversation, .. } = moving;
    let user = server.user.clone();
    let source_id = source.id;
    drop(source);
    eventually("the node to go offline", || async {
        let (_, nodes) = user.json(user.get("/api/v1/nodes")).await;

        (nodes.as_array().unwrap().iter().find(|node| node["id"] == json!(source_id)).unwrap()["online"] == json!(false)).then_some(())
    })
    .await;

    let (status, accepted) = user.json(user.post(&format!("/api/v1/conversations/{conversation}/move")).json(&json!({"node_id": target.id}))).await;
    assert_eq!((status, accepted["state"].clone()), (202, json!("moving")), "{accepted}");
    let written = next_matching(&mut target, |message| match message {
        ControlToNode::WriteFolder { root, files, .. } => Some((root.clone(), files.iter().map(|file| file.path.clone()).collect::<Vec<_>>())),
        _ => None,
    })
    .await;
    let (cwd, command) = answer_next(&mut target, Ok(json!({"path": format!("/b/{root}")}))).await;
    next_matching(&mut target, |message| matches!(message, ControlToNode::StartSession { .. }).then_some(())).await;
    target.start_session(conversation, SESSION).await;
    eventually("the move to finish", || async { (user.json(user.get(&format!("/api/v1/conversations/{conversation}/move"))).await.1["state"] == json!("done")).then_some(()) }).await;

    assert_eq!(written, (root.clone(), vec!["AGENTS.md".to_string(), "notes/old.md".to_string()]));
    assert_eq!((cwd.as_str(), command), (root.as_str(), GitCommand::Folder { session_id: None }));
    assert_eq!(server.conversation(conversation).await["node_id"], json!(target.id));
}
#[tokio::test]
async fn forking_an_assistants_conversation_keeps_the_fork_with_the_assistant() {
    let (mut moving, id) = start_assistant(ASSISTANT_NODE_VERSION).await;
    request_move(&moving, true).await;

    let (root, secret) = assistant_folder_reaches_the_target(&mut moving, &id).await;
    let (forked, env, resume, fork) = next_matching(&mut moving.target, |message| match message {
        ControlToNode::StartSession { conversation_id, env, resume, fork, .. } => Some((*conversation_id, env.clone(), resume.clone(), *fork)),
        _ => None,
    })
    .await;

    assert_eq!((resume.as_deref(), fork, env), (Some(SESSION), true, vec![("GITHUB_TOKEN".to_string(), secret)]));
    moving.target.start_session(forked, "acp-2").await;
    progress(&moving, "done").await;

    let fork = moving.server.conversation(forked).await;
    assert_eq!((fork["cwd"].clone(), fork["assistant_id"].clone()), (json!(root), json!(id)));
    assert_eq!(moving.server.conversation(moving.conversation).await["node_id"], json!(moving.source.id));
}

#[tokio::test]
async fn an_assistants_conversation_on_a_node_too_old_to_move_says_which_node_to_update() {
    let (moving, _) = start_assistant("0.30.0").await;

    let (status, refused) = moving.server.user.json(moving.server.user.get(&format!("/api/v1/conversations/{}/move-plan?node_id={}", moving.conversation, moving.target.id))).await;

    assert_eq!((status, refused["error"].clone()), (409, json!("node_outdated")), "{refused}");
    assert!(refused["message"].as_str().unwrap().contains("laptop"), "{refused}");
}

#[tokio::test]
async fn moving_an_ordinary_folder_with_no_forge_is_refused_and_leaves_the_conversation_where_it_is() {
    let server = Server::start().await;
    let mut source = server.online_node("laptop").await;
    let target = server.online_node("build").await;
    let conversation = server.create_conversation(source.id, None).await;
    source.expect_start_session().await;
    source.start_session(conversation.id, SESSION).await;
    source.send(NodeToControl::TurnEnd { conversation_id: conversation.id, seq: 1, stop_reason: "end_turn".into(), usage: None }).await;
    source.barrier(conversation.id, 2).await;
    let moving = Moving { server, source, target, forge_id: Uuid::nil(), conversation: conversation.id };

    let (status, accepted) = request_move(&moving, false).await;
    assert_eq!(status, 202, "{accepted}");
    let failed = progress(&moving, "failed").await;

    assert!(failed["message"].as_str().unwrap().contains("not a forge repository"), "{failed}");
    assert_eq!(moving.server.conversation(moving.conversation).await["node_id"], json!(moving.source.id));
}

#[tokio::test]
async fn a_plan_that_the_source_node_cannot_make_is_unmovable_with_the_nodes_reason() {
    let mut moving = start(true, false).await;
    moving.source.send(NodeToControl::Resources { sample: sample(moving.conversation) }).await;
    let user = moving.server.user.clone();
    let path = format!("/api/v1/conversations/{}/move-plan?node_id={}", moving.conversation, moving.target.id);
    let asking = tokio::spawn(async move { user.json(user.get(&path)).await });

    answer_next(&mut moving.source, Err("This folder is not on a branch. Check one out on this node, then try again.")).await;
    let (_, plan) = asking.await.unwrap();

    assert_eq!((plan["movable"].clone(), plan["reason"].clone()), (json!(false), json!("This folder is not on a branch. Check one out on this node, then try again.")));
}

#[tokio::test]
async fn an_idle_conversation_moves_with_its_branch_unsaved_work_and_transcript_and_continues_on_the_other_node() {
    let mut moving = start(true, false).await;
    mirror_transcript(&mut moving).await;

    let (status, accepted) = request_move(&moving, false).await;
    assert_eq!((status, accepted["state"].clone()), (202, json!("moving")), "{accepted}");

    let (cwd, command) = answer_next(&mut moving.source, Ok(snapshot())).await;
    assert_eq!((cwd.as_str(), command), (SOURCE_PATH, GitCommand::Snapshot { session_id: Some(SESSION.into()), sync: SyncSettings::default() }));

    let (cwd, command) = answer_next(&mut moving.target, Ok(json!({"branch": "feature/moves", "applied_files": 1}))).await;
    let engine = base64::engine::general_purpose::STANDARD;
    match command {
        GitCommand::Apply { branch, head, patch, bundle, credentials, approved_urls } => {
            assert_eq!((cwd.as_str(), branch.as_str(), head.as_str()), (TARGET_PATH, "feature/moves", "0123456789abcdef0123456789abcdef01234567"));
            assert_eq!((patch, bundle), (engine.encode("diff --git a/a.txt b/a.txt\n"), Some(engine.encode("bundle bytes"))));
            assert_eq!(credentials.map(|credentials| credentials.username).as_deref(), Some("x-access-token"));
            assert!(approved_urls.iter().any(|url| url.ends_with("/acme-org/app.git")), "{approved_urls:?}");
        }
        other => panic!("expected apply, got {other:?}"),
    }

    match next_command(&mut moving.target).await {
        ControlToNode::RestoreTranscript { path, offset, data, .. } => {
            assert_eq!((path.as_str(), offset, data), (".claude/projects/-b-acme-org-app/acp-1.jsonl", 0, engine.encode("one\ntwo\nxyz")));
        }
        other => panic!("expected the transcript, got {other:?}"),
    }
    assert_eq!(next_command(&mut moving.target).await, ControlToNode::ContinueSequence { conversation_id: moving.conversation, after: 3 });
    match next_command(&mut moving.target).await {
        ControlToNode::StartSession { conversation_id, cwd, resume, fork, .. } => assert_eq!((conversation_id, cwd.as_str(), resume.as_deref(), fork), (moving.conversation, TARGET_PATH, Some(SESSION), false)),
        other => panic!("expected start_session, got {other:?}"),
    }

    moving.target.start_session(moving.conversation, SESSION).await;
    let done = progress(&moving, "done").await;

    assert_eq!(done["result_id"], json!(moving.conversation));
    assert_eq!(next_command(&mut moving.source).await, ControlToNode::CloseSession { conversation_id: moving.conversation });
    let conversation = moving.server.conversation(moving.conversation).await;
    assert_eq!((conversation["node_id"].clone(), conversation["cwd"].clone()), (json!(moving.target.id), json!(TARGET_PATH)));

    moving.target.send(NodeToControl::AcpUpdate { conversation_id: moving.conversation, seq: 4, update: json!({"sessionUpdate": "agent_message_chunk"}) }).await;
    let server = &moving.server;
    let conversation_id = moving.conversation;
    eventually("an event from the new node", || async { (server.events(conversation_id).await.len() >= 5).then_some(()) }).await;
    assert!(!sessions_of(&moving, moving.source.id).await.contains(&json!(moving.conversation)));
    assert!(sessions_of(&moving, moving.target.id).await.contains(&json!(moving.conversation)));
}

#[tokio::test]
async fn the_project_is_cloned_on_the_other_node_when_it_is_missing_there() {
    let mut moving = start(false, false).await;
    mirror_transcript(&mut moving).await;
    request_move(&moving, false).await;

    answer_next(&mut moving.source, Ok(snapshot())).await;
    let (cwd, command) = answer_next(&mut moving.target, Ok(json!({"path": TARGET_PATH}))).await;

    assert_eq!(cwd, "projects/acme-org/app");
    assert!(matches!(command, GitCommand::Clone { ref url, .. } if url.ends_with("/acme-org/app.git")));
    let (cwd, command) = answer_next(&mut moving.target, Ok(json!({"branch": "feature/moves", "applied_files": 1}))).await;
    assert_eq!(cwd, TARGET_PATH);
    assert!(matches!(command, GitCommand::Apply { .. }));

    let (_, projects) = moving.server.user.json(moving.server.user.get("/api/v1/projects")).await;
    let project = projects.as_array().unwrap().iter().find(|project| project["checkouts"].as_array().unwrap().iter().any(|checkout| checkout["node_id"] == json!(moving.target.id))).unwrap();
    let on_target = project["checkouts"].as_array().unwrap().iter().find(|checkout| checkout["node_id"] == json!(moving.target.id)).unwrap();
    assert_eq!((on_target["path"].clone(), project["repository"].clone(), project["forge_id"].clone()), (json!(TARGET_PATH), json!("acme-org/app"), json!(moving.forge_id)));
    assert_eq!(projects.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn cloning_onto_a_folder_another_account_registered_leaves_their_project_alone() {
    let mut moving = start(false, false).await;
    mirror_transcript(&mut moving).await;
    moving.server.second_user("alex@example.com").await;
    let alex = sqlx::query_scalar::<_, Uuid>("select id from users where email = 'alex@example.com'").fetch_one(&moving.server.pool).await.unwrap();
    sqlx::query("insert into projects (owner, node_id, name, path) values ($1, $2, 'app', $3)").bind(alex).bind(moving.target.id).bind(TARGET_PATH).execute(&moving.server.pool).await.unwrap();
    request_move(&moving, false).await;

    answer_next(&mut moving.source, Ok(snapshot())).await;
    answer_next(&mut moving.target, Ok(json!({"path": TARGET_PATH}))).await;
    let failed = progress(&moving, "failed").await;

    assert!(failed["message"].as_str().unwrap().contains("already a project"), "{failed}");
    let (owner, forge_id) = sqlx::query_as::<_, (Uuid, Option<Uuid>)>("select owner, forge_id from projects where node_id = $1 and path = $2").bind(moving.target.id).bind(TARGET_PATH).fetch_one(&moving.server.pool).await.unwrap();
    assert_eq!((owner, forge_id), (alex, None));
}

#[tokio::test]
async fn a_failed_conversation_is_between_turns_and_moves() {
    let mut moving = start(true, false).await;
    mirror_transcript(&mut moving).await;
    sqlx::query("update conversations set status = 'failed' where id = $1").bind(moving.conversation).execute(&moving.server.pool).await.unwrap();
    request_move(&moving, false).await;

    answer_next(&mut moving.source, Ok(snapshot())).await;
    answer_next(&mut moving.target, Ok(json!({"applied_files": 0}))).await;
    next_command(&mut moving.target).await;
    next_command(&mut moving.target).await;

    assert!(matches!(next_command(&mut moving.target).await, ControlToNode::StartSession { .. }));
}

#[tokio::test]
async fn a_conversation_whose_finished_turn_asks_the_person_a_question_moves_straight_away() {
    let mut moving = start(true, false).await;
    mirror_transcript(&mut moving).await;
    sqlx::query("update conversations set status = 'input' where id = $1").bind(moving.conversation).execute(&moving.server.pool).await.unwrap();

    let (status, accepted) = request_move(&moving, false).await;
    assert_eq!((status, accepted["state"].clone()), (202, json!("moving")), "{accepted}");

    let (_, command) = answer_next(&mut moving.source, Ok(snapshot())).await;
    assert!(matches!(command, GitCommand::Snapshot { .. }));
}

#[tokio::test]
async fn a_transcript_kept_in_a_signed_in_accounts_folder_is_restored_under_the_target_folder_for_the_agent_to_adopt() {
    let mut moving = start(true, false).await;
    let account_transcript = ".local/state/mycelium/accounts/claude/sam@example.com/projects/-w-acme-org-app/acp-1.jsonl";
    let engine = base64::engine::general_purpose::STANDARD;
    moving.source.send(NodeToControl::Transcript { path: account_transcript.into(), offset: 0, data: engine.encode("one\ntwo\nxyz"), size: None }).await;
    let mut kept_in_the_account = snapshot();
    kept_in_the_account["transcript"] = json!({"path": account_transcript, "bytes": 11});
    request_move(&moving, false).await;

    answer_next(&mut moving.source, Ok(kept_in_the_account)).await;
    answer_next(&mut moving.target, Ok(json!({"applied_files": 0}))).await;

    match next_command(&mut moving.target).await {
        ControlToNode::RestoreTranscript { path, .. } => assert_eq!(path, ".claude/projects/-b-acme-org-app/acp-1.jsonl"),
        other => panic!("expected the transcript, got {other:?}"),
    }
}

#[tokio::test]
async fn a_codex_transcript_kept_in_a_signed_in_accounts_folder_is_restored_under_the_default_sessions_folder_for_the_agent_to_adopt() {
    let mut moving = start(true, false).await;
    sqlx::query("update conversations set agent = 'codex' where id = $1").bind(moving.conversation).execute(&moving.server.pool).await.unwrap();
    let account_transcript = ".local/state/mycelium/accounts/codex/sam@example.com/sessions/2026/11/09/rollout-2026-11-09T10-00-00-acp-1.jsonl";
    let engine = base64::engine::general_purpose::STANDARD;
    moving.source.send(NodeToControl::Transcript { path: account_transcript.into(), offset: 0, data: engine.encode("one\ntwo\nxyz"), size: None }).await;
    let mut kept_in_the_account = snapshot();
    kept_in_the_account["transcript"] = json!({"path": account_transcript, "bytes": 11});
    request_move(&moving, false).await;

    answer_next(&mut moving.source, Ok(kept_in_the_account)).await;
    answer_next(&mut moving.target, Ok(json!({"applied_files": 0}))).await;

    match next_command(&mut moving.target).await {
        ControlToNode::RestoreTranscript { path, .. } => assert_eq!(path, ".codex/sessions/2026/11/09/rollout-2026-11-09T10-00-00-acp-1.jsonl"),
        other => panic!("expected the transcript, got {other:?}"),
    }
}

#[tokio::test]
async fn a_conversation_in_a_subfolder_of_the_project_continues_in_the_same_subfolder() {
    let mut moving = start(true, false).await;
    mirror_transcript(&mut moving).await;
    sqlx::query("update conversations set cwd = $2 where id = $1").bind(moving.conversation).bind(format!("{SOURCE_PATH}/web")).execute(&moving.server.pool).await.unwrap();
    request_move(&moving, false).await;

    answer_next(&mut moving.source, Ok(snapshot())).await;
    answer_next(&mut moving.target, Ok(json!({"applied_files": 0}))).await;
    next_command(&mut moving.target).await;
    next_command(&mut moving.target).await;

    match next_command(&mut moving.target).await {
        ControlToNode::StartSession { cwd, .. } => assert_eq!(cwd, format!("{TARGET_PATH}/web")),
        other => panic!("expected start_session, got {other:?}"),
    }
}

#[tokio::test]
async fn a_move_requested_mid_turn_interrupts_the_turn_and_moves_once_it_has_stopped() {
    let mut moving = start(true, true).await;
    mirror_transcript(&mut moving).await;

    let (status, accepted) = request_move(&moving, false).await;
    assert_eq!((status, accepted["state"].clone()), (202, json!("waiting")), "{accepted}");

    loop {
        if let ControlToNode::Cancel { conversation_id } = moving.source.next().await
            && conversation_id == moving.conversation
        {
            break;
        }
    }

    moving.source.send(NodeToControl::TurnEnd { conversation_id: moving.conversation, seq: 2, stop_reason: "cancelled".into(), usage: None }).await;

    let (_, command) = answer_next(&mut moving.source, Ok(snapshot())).await;
    assert!(matches!(command, GitCommand::Snapshot { .. }));
    assert_eq!(progress(&moving, "moving").await["state"], "moving");
}

#[tokio::test]
async fn a_waiting_move_can_be_cancelled_and_then_nothing_moves_when_the_turn_ends() {
    let mut moving = start(true, true).await;
    request_move(&moving, false).await;

    let (status, _) = moving.server.user.json(moving.server.user.delete(&format!("/api/v1/conversations/{}/move", moving.conversation))).await;
    assert_eq!(status, 204);
    assert_eq!(progress(&moving, "cancelled").await["state"], "cancelled");

    moving.source.send(NodeToControl::TurnEnd { conversation_id: moving.conversation, seq: 2, stop_reason: "end_turn".into(), usage: None }).await;
    moving.source.barrier(moving.conversation, 3).await;
    let conversation = moving.server.conversation(moving.conversation).await;
    assert_eq!(conversation["node_id"], json!(moving.source.id));
    let (status, error) = moving.server.user.json(moving.server.user.delete(&format!("/api/v1/conversations/{}/move", moving.conversation))).await;
    assert_eq!((status, error["error"].clone()), (409, json!("move_not_waiting")));
}

#[tokio::test]
async fn a_move_the_other_node_refuses_leaves_the_conversation_on_its_node_and_says_how_to_retry() {
    let mut moving = start(true, false).await;
    mirror_transcript(&mut moving).await;
    request_move(&moving, false).await;

    answer_next(&mut moving.source, Ok(snapshot())).await;
    answer_next(&mut moving.target, Err("The project folder on this node has uncommitted changes. Commit or discard them there, then try again.")).await;
    let failed = progress(&moving, "failed").await;

    let message = failed["message"].as_str().unwrap();
    assert!(message.contains("uncommitted changes") && message.contains("still on laptop") && message.contains("Choose Move to try again"), "{message}");
    let conversation = moving.server.conversation(moving.conversation).await;
    assert_eq!((conversation["node_id"].clone(), conversation["cwd"].clone()), (json!(moving.source.id), json!(SOURCE_PATH)));
}

#[tokio::test]
async fn an_agent_that_cannot_resume_on_the_other_node_puts_the_conversation_back_untouched() {
    let mut moving = start(true, false).await;
    mirror_transcript(&mut moving).await;
    let events_before = moving.server.events(moving.conversation).await;
    request_move(&moving, false).await;

    answer_next(&mut moving.source, Ok(snapshot())).await;
    answer_next(&mut moving.target, Ok(json!({"applied_files": 1}))).await;
    next_command(&mut moving.target).await;
    next_command(&mut moving.target).await;
    next_command(&mut moving.target).await;
    moving.target.send(NodeToControl::SessionFailed { conversation_id: moving.conversation, seq: 4, message: "The agent could not resume the session: no such session".into() }).await;
    assert_eq!(next_command(&mut moving.target).await, ControlToNode::CloseSession { conversation_id: moving.conversation });
    answer_next(&mut moving.target, Ok(json!({}))).await;
    let failed = progress(&moving, "failed").await;

    let message = failed["message"].as_str().unwrap();
    assert!(message.contains("could not resume on build") && message.contains("no such session") && message.contains("Choose Move to try again"), "{message}");
    let conversation = moving.server.conversation(moving.conversation).await;
    assert_eq!((conversation["node_id"].clone(), conversation["cwd"].clone(), conversation["status"].clone()), (json!(moving.source.id), json!(SOURCE_PATH), json!("review")));
    assert_eq!(moving.server.events(moving.conversation).await, events_before);
}

#[tokio::test]
async fn an_agent_that_cannot_resume_on_the_other_node_has_the_applied_work_undone_there() {
    let mut moving = start(true, false).await;
    mirror_transcript(&mut moving).await;
    request_move(&moving, false).await;

    answer_next(&mut moving.source, Ok(snapshot())).await;
    answer_next(&mut moving.target, Ok(json!({"applied_files": 1, "previous": "main", "branch_before": null}))).await;
    next_command(&mut moving.target).await;
    next_command(&mut moving.target).await;
    next_command(&mut moving.target).await;
    moving.target.send(NodeToControl::SessionFailed { conversation_id: moving.conversation, seq: 4, message: "The agent could not resume the session: no such session".into() }).await;
    assert_eq!(next_command(&mut moving.target).await, ControlToNode::CloseSession { conversation_id: moving.conversation });

    let (cwd, command) = answer_next(&mut moving.target, Ok(json!({}))).await;
    assert_eq!((cwd.as_str(), command), (TARGET_PATH, GitCommand::Undo { branch: "feature/moves".into(), previous: "main".into(), branch_before: None }));
    let failed = progress(&moving, "failed").await;

    let message = failed["message"].as_str().unwrap();
    assert!(message.contains("Nothing has changed") && message.contains("still on laptop"), "{message}");
}

#[tokio::test]
async fn a_transcript_that_cannot_be_copied_has_the_applied_work_undone_on_the_other_node() {
    let mut moving = start(true, false).await;
    request_move(&moving, false).await;

    let mut lost = snapshot();
    lost["transcript"] = Value::Null;
    answer_next(&mut moving.source, Ok(lost)).await;
    answer_next(&mut moving.target, Ok(json!({"applied_files": 1, "previous": "main", "branch_before": "0123456789abcdef0123456789abcdef01234500"}))).await;

    let (cwd, command) = answer_next(&mut moving.target, Ok(json!({}))).await;
    assert_eq!((cwd.as_str(), command), (TARGET_PATH, GitCommand::Undo { branch: "feature/moves".into(), previous: "main".into(), branch_before: Some("0123456789abcdef0123456789abcdef01234500".into()) }));
    let failed = progress(&moving, "failed").await;

    let message = failed["message"].as_str().unwrap();
    assert!(message.contains("was not found on its node") && message.contains("Nothing has changed"), "{message}");
}

#[tokio::test]
async fn when_the_undo_fails_the_message_says_what_was_left_on_the_other_node() {
    let mut moving = start(true, false).await;
    request_move(&moving, false).await;

    let mut lost = snapshot();
    lost["transcript"] = Value::Null;
    answer_next(&mut moving.source, Ok(lost)).await;
    answer_next(&mut moving.target, Ok(json!({"applied_files": 1, "previous": "main", "branch_before": null}))).await;
    answer_next(&mut moving.target, Err("git could not reset")).await;
    let failed = progress(&moving, "failed").await;

    let message = failed["message"].as_str().unwrap();
    assert!(!message.contains("Nothing has changed"), "{message}");
    assert!(message.contains("build") && message.contains(TARGET_PATH) && message.contains("feature/moves") && message.contains("git reset --hard") && message.contains("git clean -fd") && message.contains("git checkout main"), "{message}");
}

#[tokio::test]
async fn forking_starts_a_new_conversation_on_the_other_node_and_leaves_the_original_where_it_is() {
    let mut moving = start(true, false).await;
    mirror_transcript(&mut moving).await;
    let (_, original) = moving.server.user.json(moving.server.user.get(&format!("/api/v1/conversations/{}", moving.conversation))).await;

    let (status, accepted) = request_move(&moving, true).await;
    assert_eq!((status, accepted["fork"].clone()), (202, json!(true)), "{accepted}");
    answer_next(&mut moving.source, Ok(snapshot())).await;
    answer_next(&mut moving.target, Ok(json!({"applied_files": 1}))).await;
    next_command(&mut moving.target).await;

    let forked = match next_command(&mut moving.target).await {
        ControlToNode::StartSession { conversation_id, cwd, resume, fork, .. } => {
            assert_eq!((cwd.as_str(), resume.as_deref(), fork), (TARGET_PATH, Some(SESSION), true));
            conversation_id
        }
        other => panic!("expected start_session, got {other:?}"),
    };
    moving.target.start_session(forked, "acp-2").await;
    let done = progress(&moving, "done").await;

    assert_eq!(done["result_id"], json!(forked));
    assert_ne!(forked, moving.conversation);
    let fork = moving.server.conversation(forked).await;
    assert_eq!((fork["node_id"].clone(), fork["title"].clone(), fork["acp_session_id"].clone(), fork["archived_at"].clone()), (json!(moving.target.id), json!(format!("{} (fork)", original["title"].as_str().unwrap())), json!("acp-2"), Value::Null));
    let original_now = moving.server.conversation(moving.conversation).await;
    assert_eq!((original_now["node_id"].clone(), original_now["cwd"].clone()), (json!(moving.source.id), json!(SOURCE_PATH)));
    assert!(sessions_of(&moving, moving.source.id).await.contains(&json!(moving.conversation)));
    assert!(sessions_of(&moving, moving.target.id).await.contains(&json!(forked)));
}

#[tokio::test]
async fn a_conversation_cannot_move_to_its_own_node_to_a_busy_move_or_to_an_offline_node() {
    let mut moving = start(true, false).await;

    let (status, same) = moving.server.user.json(moving.server.user.post(&format!("/api/v1/conversations/{}/move", moving.conversation)).json(&json!({"node_id": moving.source.id}))).await;
    assert_eq!((status, same["error"].clone()), (409, json!("same_node")));

    mirror_transcript(&mut moving).await;
    request_move(&moving, false).await;
    let (status, again) = request_move(&moving, false).await;
    assert_eq!((status, again["error"].clone()), (409, json!("move_in_progress")));

    let offline = Uuid::new_v4();
    let (status, unknown) = moving.server.user.json(moving.server.user.post(&format!("/api/v1/conversations/{}/move", moving.conversation)).json(&json!({"node_id": offline}))).await;
    assert_eq!((status, unknown["error"].clone()), (404, json!("not_found")));
}

#[tokio::test]
async fn a_conversation_whose_node_went_offline_moves_from_its_last_working_copy() {
    let mut moving = start(true, false).await;
    mirror_transcript(&mut moving).await;
    moving.source.send(NodeToControl::WorkingCopy { conversation_id: moving.conversation, copy: snapshot() }).await;
    match next_command(&mut moving.target).await {
        ControlToNode::KeepStandby { data, .. } => assert_eq!(data, base64::engine::general_purpose::STANDARD.encode("one\ntwo\nxyz")),
        other => panic!("expected the ready copy, got {other:?}"),
    }
    let Moving { server, source, mut target, conversation, .. } = moving;
    let user = server.user.clone();
    eventually("the working copy", || async { (user.json(user.get(&format!("/api/v1/conversations/{conversation}/working-copy"))).await.1["branch"] == json!("feature/moves")).then_some(()) }).await;
    let source_id = source.id;
    drop(source);
    eventually("the node to go offline", || async {
        let (_, nodes) = user.json(user.get("/api/v1/nodes")).await;

        (nodes.as_array().unwrap().iter().find(|node| node["id"] == json!(source_id)).unwrap()["online"] == json!(false)).then_some(())
    })
    .await;

    let (status, accepted) = user.json(user.post(&format!("/api/v1/conversations/{conversation}/move")).json(&json!({"node_id": target.id}))).await;
    assert_eq!((status, accepted["state"].clone()), (202, json!("moving")), "{accepted}");

    let (cwd, command) = answer_next(&mut target, Ok(json!({"branch": "feature/moves", "applied_files": 1}))).await;
    let engine = base64::engine::general_purpose::STANDARD;
    match command {
        GitCommand::Apply { branch, patch, bundle, .. } => assert_eq!((cwd.as_str(), branch.as_str(), patch, bundle), (TARGET_PATH, "feature/moves", engine.encode("diff --git a/a.txt b/a.txt\n"), Some(engine.encode("bundle bytes")))),
        other => panic!("expected apply, got {other:?}"),
    }
    match next_command(&mut target).await {
        ControlToNode::UseStandby { path, .. } => assert_eq!(path, ".claude/projects/-b-acme-org-app/acp-1.jsonl"),
        other => panic!("expected the ready copy to be used, got {other:?}"),
    }
    assert!(matches!(next_command(&mut target).await, ControlToNode::ContinueSequence { .. }));
    match next_command(&mut target).await {
        ControlToNode::StartSession { cwd, resume, .. } => assert_eq!((cwd.as_str(), resume.as_deref()), (TARGET_PATH, Some(SESSION))),
        other => panic!("expected start_session, got {other:?}"),
    }
    target.start_session(conversation, SESSION).await;
    let done = eventually("the move to finish", || async { user.json(user.get(&format!("/api/v1/conversations/{conversation}/move"))).await.1.as_object().filter(|progress| progress["state"] == json!("done")).cloned() }).await;
    let (_, timings) = user.json(user.get("/api/v1/handovers/timings")).await;

    assert_eq!(server.conversation(conversation).await["node_id"], json!(target.id));
    assert!(done["ready_ms"].as_u64().unwrap() <= done["running_ms"].as_u64().unwrap(), "{done:?}");
    assert_eq!((timings["count"].clone(), timings["from_ready_copies"].clone(), timings["ready_p90_ms"].is_number(), timings["running_p90_ms"].is_number()), (json!(1), json!(1), true, true), "{timings}");
}

#[tokio::test]
async fn a_conversation_whose_node_went_offline_without_a_working_copy_cannot_move() {
    let moving = start(true, false).await;
    let Moving { server, source, target, conversation, .. } = moving;
    let user = server.user.clone();
    let source_id = source.id;
    drop(source);
    eventually("the node to go offline", || async {
        let (_, nodes) = user.json(user.get("/api/v1/nodes")).await;

        (nodes.as_array().unwrap().iter().find(|node| node["id"] == json!(source_id)).unwrap()["online"] == json!(false)).then_some(())
    })
    .await;

    let (status, refused) = user.json(user.post(&format!("/api/v1/conversations/{conversation}/move")).json(&json!({"node_id": target.id}))).await;

    assert_eq!((status, refused["error"].clone()), (409, json!("no_working_copy")), "{refused}");
}

#[tokio::test]
async fn a_node_holding_the_project_keeps_a_ready_copy_and_a_move_there_sends_only_what_it_lacks() {
    let mut moving = start(true, false).await;
    let engine = base64::engine::general_purpose::STANDARD;
    mirror_transcript(&mut moving).await;
    moving.source.send(NodeToControl::WorkingCopy { conversation_id: moving.conversation, copy: snapshot() }).await;

    match next_command(&mut moving.target).await {
        ControlToNode::KeepStandby { conversation_id, offset, data } => assert_eq!((conversation_id, offset, data), (moving.conversation, 0, engine.encode("one\ntwo\nxyz"))),
        other => panic!("expected a ready copy, got {other:?}"),
    }
    let user = moving.server.user.clone();
    let path = format!("/api/v1/conversations/{}/working-copy", moving.conversation);
    let ready = eventually("the ready copy", || async { user.json(user.get(&path)).await.1["ready"].as_array().filter(|ready| !ready.is_empty()).cloned() }).await;
    assert_eq!(ready.iter().map(|node| node["node_id"].clone()).collect::<Vec<_>>(), vec![json!(moving.target.id)]);
    let (_, copy) = user.json(user.get(&path)).await;
    assert_eq!((copy["ignored_files"].clone(), copy["bytes"].clone()), (json!([".env"]), json!(50)), "{copy}");

    moving.source.send(NodeToControl::Transcript { path: TRANSCRIPT.into(), offset: 11, data: engine.encode("\nfour"), size: None }).await;
    let mut grown = snapshot();
    grown["transcript"]["bytes"] = json!(16);
    moving.source.send(NodeToControl::WorkingCopy { conversation_id: moving.conversation, copy: grown.clone() }).await;
    match next_command(&mut moving.target).await {
        ControlToNode::KeepStandby { offset, data, .. } => assert_eq!((offset, data), (11, engine.encode("\nfour"))),
        other => panic!("expected the rest of the ready copy, got {other:?}"),
    }

    request_move(&moving, false).await;
    answer_next(&mut moving.source, Ok(grown)).await;
    answer_next(&mut moving.target, Ok(json!({"branch": "feature/moves", "applied_files": 1}))).await;

    match next_command(&mut moving.target).await {
        ControlToNode::UseStandby { conversation_id, path } => assert_eq!((conversation_id, path.as_str()), (moving.conversation, ".claude/projects/-b-acme-org-app/acp-1.jsonl")),
        other => panic!("expected the ready copy to be used, got {other:?}"),
    }
    assert!(matches!(next_command(&mut moving.target).await, ControlToNode::ContinueSequence { .. }));
}

#[tokio::test]
async fn a_node_that_comes_back_after_its_conversation_moved_is_told_to_set_its_later_changes_aside() {
    let mut moving = start(true, false).await;
    mirror_transcript(&mut moving).await;
    moving.source.send(NodeToControl::WorkingCopy { conversation_id: moving.conversation, copy: snapshot() }).await;
    assert!(matches!(next_command(&mut moving.target).await, ControlToNode::KeepStandby { .. }));
    let Moving { server, source, mut target, conversation, .. } = moving;
    let user = server.user.clone();
    eventually("the working copy", || async { (user.json(user.get(&format!("/api/v1/conversations/{conversation}/working-copy"))).await.1["branch"] == json!("feature/moves")).then_some(()) }).await;
    let (source_id, source_token) = (source.id, source.token.clone());
    drop(source);
    eventually("the node to go offline", || async {
        let (_, nodes) = user.json(user.get("/api/v1/nodes")).await;

        (nodes.as_array().unwrap().iter().find(|node| node["id"] == json!(source_id)).unwrap()["online"] == json!(false)).then_some(())
    })
    .await;
    user.json(user.post(&format!("/api/v1/conversations/{conversation}/move")).json(&json!({"node_id": target.id}))).await;
    answer_next(&mut target, Ok(json!({"branch": "feature/moves", "applied_files": 1}))).await;
    next_matching(&mut target, |message| matches!(message, ControlToNode::StartSession { .. }).then_some(())).await;
    target.start_session(conversation, SESSION).await;
    eventually("the move to finish", || async { (user.json(user.get(&format!("/api/v1/conversations/{conversation}/move"))).await.1["state"] == json!("done")).then_some(()) }).await;

    let mut back = server.connect_node(source_id, &source_token).await;
    back.hello(vec![(conversation, 0)]).await;
    let branch = next_matching(&mut back, |message| match message {
        ControlToNode::SetAside { conversation_id, branch } if *conversation_id == conversation => Some(branch.clone()),
        _ => None,
    })
    .await;
    let base = "0123456789abcdef0123456789abcdef01234567";
    let patch = base64::engine::general_purpose::STANDARD.encode("diff --git a/a.txt b/a.txt\n");
    back.send(NodeToControl::LeftBehind { conversation_id: conversation, branch: branch.clone(), changed_files: 2, base: Some(base.into()), patch: Some(patch.clone()) }).await;
    let commit = "89abcdef0123456789abcdef0123456789abcdef";
    let (cwd, kept) = answer_next(&mut target, Ok(json!({"commit": commit}))).await;
    let card = eventually("the card in the thread", || async { server.events(conversation).await.into_iter().find(|event| event["kind"] == json!("left_behind")) }).await;
    let left = eventually("the changes left behind", || async { user.json(user.get(&format!("/api/v1/conversations/{conversation}/working-copy"))).await.1["left_behind"].as_array().filter(|left| !left.is_empty()).cloned() }).await;
    let applying = tokio::spawn({
        let user = user.clone();
        let branch = branch.clone();

        async move { user.json(user.post(&format!("/api/v1/conversations/{conversation}/left-behind/apply")).json(&json!({"branch": branch}))).await }
    });
    let (apply_cwd, applied) = answer_next(&mut target, Ok(json!({"applied_files": 2}))).await;
    let (status, answer) = applying.await.unwrap();

    assert!(branch.starts_with(&format!("mycelium/left/{conversation}-")), "{branch}");
    assert_eq!((cwd.as_str(), kept), (TARGET_PATH, GitCommand::KeepLeftBehind { branch: branch.clone(), base: base.into(), patch }));
    assert_eq!((card["payload"]["from_node_id"].clone(), card["payload"]["branch"].clone(), card["payload"]["changed_files"].clone(), card["payload"]["commit"].clone()), (json!(source_id), json!(branch), json!(2), json!(commit)));
    assert_eq!((left[0]["node_id"].clone(), left[0]["branch"].clone(), left[0]["changed_files"].clone(), left[0]["commit"].clone()), (json!(source_id), json!(branch), json!(2), json!(commit)));
    assert_eq!((apply_cwd.as_str(), applied, status, answer["applied_files"].clone()), (TARGET_PATH, GitCommand::ApplyLeftBehind { commit: commit.into() }, 200, json!(2)));
}

#[tokio::test]
async fn a_conversation_set_to_hand_over_by_itself_moves_to_the_freshest_ready_copy_when_its_node_goes_offline() {
    let mut moving = start(true, false).await;
    let user = moving.server.user.clone();
    let conversation = moving.conversation;
    let (status, patched) = user.json(user.patch(&format!("/api/v1/conversations/{conversation}")).json(&json!({"hand_over_by_itself": true}))).await;
    assert_eq!((status, patched["hand_over_by_itself"].clone()), (200, json!(true)), "{patched}");
    mirror_transcript(&mut moving).await;
    moving.source.send(NodeToControl::WorkingCopy { conversation_id: conversation, copy: snapshot() }).await;
    assert!(matches!(next_command(&mut moving.target).await, ControlToNode::KeepStandby { .. }));
    eventually("the ready copy", || async { user.json(user.get(&format!("/api/v1/conversations/{conversation}/working-copy"))).await.1["ready"].as_array().filter(|ready| !ready.is_empty()).cloned() }).await;
    let Moving { server, source, mut target, .. } = moving;

    drop(source);
    let (_, command) = answer_next(&mut target, Ok(json!({"branch": "feature/moves", "applied_files": 1}))).await;
    assert!(matches!(command, GitCommand::Apply { .. }), "{command:?}");
    next_matching(&mut target, |message| matches!(message, ControlToNode::StartSession { .. }).then_some(())).await;
    target.start_session(conversation, SESSION).await;
    let marker = eventually("the marker in the thread", || async { server.events(conversation).await.into_iter().find(|event| event["kind"] == json!("handed_over")) }).await;

    assert_eq!(server.conversation(conversation).await["node_id"], json!(target.id));
    assert_eq!((marker["payload"]["from_node_name"].clone(), marker["payload"]["to_node_name"].clone(), marker["payload"]["reason"].clone()), (json!("laptop"), json!("build"), json!("offline")), "{marker}");
    assert_eq!(marker["payload"]["ignored_files"], json!([".env"]));
}

#[tokio::test]
async fn a_conversation_left_to_the_person_stays_on_its_offline_node() {
    let mut moving = start(true, false).await;
    let conversation = moving.conversation;
    mirror_transcript(&mut moving).await;
    moving.source.send(NodeToControl::WorkingCopy { conversation_id: conversation, copy: snapshot() }).await;
    assert!(matches!(next_command(&mut moving.target).await, ControlToNode::KeepStandby { .. }));
    let Moving { server, source, .. } = moving;
    let source_id = source.id;
    let user = server.user.clone();

    drop(source);
    eventually("the node to go offline", || async {
        let (_, nodes) = user.json(user.get("/api/v1/nodes")).await;

        (nodes.as_array().unwrap().iter().find(|node| node["id"] == json!(source_id)).unwrap()["online"] == json!(false)).then_some(())
    })
    .await;
    let (_, moving_now) = user.json(user.get(&format!("/api/v1/conversations/{conversation}/move"))).await;

    assert_eq!(moving_now, Value::Null);
    assert_eq!(server.conversation(conversation).await["node_id"], json!(source_id));
}

#[tokio::test]
async fn a_vibe_conversation_moves_with_its_session_folder_pointed_at_the_new_folder() {
    let mut moving = start_as("vibe", true, false).await;
    let engine = base64::engine::general_purpose::STANDARD;
    let messages = ".vibe/logs/session/session_20261219_101500_acp-1/messages.jsonl";
    moving.source.send(NodeToControl::Transcript { path: messages.into(), offset: 0, data: engine.encode("{}\n"), size: None }).await;
    let mut copied = snapshot();
    copied["transcript"] = json!({"path": messages, "bytes": 3, "meta": engine.encode(r#"{"session_id": "acp-1", "environment": {"working_directory": "/w/acme-org/app"}}"#)});

    request_move(&moving, false).await;
    answer_next(&mut moving.source, Ok(copied)).await;
    answer_next(&mut moving.target, Ok(json!({"branch": "feature/moves", "applied_files": 1}))).await;

    match next_command(&mut moving.target).await {
        ControlToNode::RestoreTranscript { path, .. } => assert_eq!(path, messages),
        other => panic!("expected the messages, got {other:?}"),
    }
    match next_command(&mut moving.target).await {
        ControlToNode::RestoreTranscript { path, offset, data, .. } => {
            let meta: Value = serde_json::from_slice(&engine.decode(data).unwrap()).unwrap();
            assert_eq!((path.as_str(), offset, meta["environment"]["working_directory"].clone(), meta["session_id"].clone()), (".vibe/logs/session/session_20261219_101500_acp-1/meta.json", 0, json!(TARGET_PATH), json!("acp-1")));
        }
        other => panic!("expected the session details, got {other:?}"),
    }
}

async fn next_sync_settings(link: &mut NodeLink, conversation: Uuid) -> SyncSettings {
    loop {
        if let ControlToNode::SyncSettings { conversation_id, sync } = next_command(link).await
            && conversation_id == conversation
        {
            return sync;
        }
    }
}

#[tokio::test]
async fn a_projects_sync_settings_reach_its_running_conversations_and_new_sessions() {
    let mut moving = start(true, false).await;
    let project = moving.server.conversation(moving.conversation).await["project_id"].clone();
    let user = moving.server.user.clone();
    let path = format!("/api/v1/projects/{}", project.as_str().unwrap());
    let wanted = SyncSettings { limit_bytes: 2 * 1024 * 1024, left_out: vec!["fixtures/*.sqlite".into(), "vendor/".into()] };

    let (status, patched) = user.json(user.patch(&path).json(&json!({"sync_limit_bytes": wanted.limit_bytes, "sync_left_out": [" fixtures/*.sqlite ", "", "vendor/"]}))).await;

    assert_eq!((status, patched["sync_limit_bytes"].clone(), patched["sync_left_out"].clone()), (200, json!(wanted.limit_bytes), json!(wanted.left_out)), "{patched}");
    assert_eq!(next_sync_settings(&mut moving.source, moving.conversation).await, wanted);

    let (status, started) = user.json(user.post("/api/v1/conversations").json(&json!({"node_id": moving.source.id, "agent": "claude", "project_id": project, "prompt": "again"}))).await;
    assert_eq!(status, 201, "{started}");
    let second: Uuid = started["id"].as_str().unwrap().parse().unwrap();
    moving.source.start_session(second, "acp-2").await;

    assert_eq!(next_sync_settings(&mut moving.source, second).await, wanted);
}

#[tokio::test]
async fn a_sync_limit_outside_1_to_64_mb_or_a_path_outside_the_project_is_refused() {
    let moving = start(true, false).await;
    let project = moving.server.conversation(moving.conversation).await["project_id"].clone();
    let user = moving.server.user.clone();
    let path = format!("/api/v1/projects/{}", project.as_str().unwrap());

    for (body, error) in [(json!({"sync_limit_bytes": 1024}), "sync_limit_invalid"), (json!({"sync_limit_bytes": 65 * 1024 * 1024}), "sync_limit_invalid"), (json!({"sync_left_out": ["../secrets"]}), "sync_left_out_invalid"), (json!({"sync_left_out": [":(top)x"]}), "sync_left_out_invalid")] {
        let (status, refused) = user.json(user.patch(&path).json(&body)).await;

        assert_eq!((status, refused["error"].clone()), (400, json!(error)), "{body}");
    }
}

#[tokio::test]
async fn a_copy_over_the_limit_pauses_sync_and_keeps_the_last_copy_until_one_fits_again() {
    let mut moving = start(true, false).await;
    mirror_transcript(&mut moving).await;
    moving.source.send(NodeToControl::WorkingCopy { conversation_id: moving.conversation, copy: snapshot() }).await;
    let user = moving.server.user.clone();
    let path = format!("/api/v1/conversations/{}/working-copy", moving.conversation);
    eventually("the working copy", || async { (user.json(user.get(&path)).await.1["branch"] == json!("feature/moves")).then_some(()) }).await;
    let largest = json!([{"path": "fixtures/dump.sqlite", "bytes": 54_525_952}, {"path": "vendor/pdfium.tar", "bytes": 14_680_064}]);

    moving.source.send(NodeToControl::WorkingCopy { conversation_id: moving.conversation, copy: json!({"branch": "feature/moves", "head": "abc", "paused": {"bytes": 74_448_896, "limit": 67_108_864, "largest": largest}}) }).await;
    let paused = eventually("the pause", || async { user.json(user.get(&path)).await.1.as_object().filter(|copy| copy["paused"].is_object()).cloned() }).await;

    assert_eq!((paused["branch"].clone(), paused["paused"]["bytes"].clone(), paused["paused"]["limit"].clone(), paused["paused"]["largest"].clone(), paused["paused"]["at"].is_string()), (json!("feature/moves"), json!(74_448_896), json!(67_108_864), largest, true));

    moving.source.send(NodeToControl::WorkingCopy { conversation_id: moving.conversation, copy: snapshot() }).await;
    eventually("the pause to clear", || async { user.json(user.get(&path)).await.1["paused"].is_null().then_some(()) }).await;
}

#[tokio::test]
async fn a_working_copy_that_is_slow_to_save_does_not_hold_up_the_rest_of_the_link() {
    let server = Server::start_with(|config| config.database_pool_size = 12).await;
    let mut link = server.online_node("laptop").await;
    let id = server.create_conversation(link.id, None).await.id;
    let path = format!("/api/v1/conversations/{id}/working-copy");
    let mut busy = server.pool.begin().await.unwrap();
    sqlx::query("lock table working_copies in access exclusive mode").execute(&mut *busy).await.unwrap();

    link.send(NodeToControl::WorkingCopy { conversation_id: id, copy: snapshot() }).await;
    link.barrier(id, 1).await;
    busy.rollback().await.unwrap();

    eventually("the working copy", || async { (server.user.json(server.user.get(&path)).await.1["branch"] == json!("feature/moves")).then_some(()) }).await;
}

#[tokio::test]
async fn a_working_copy_sent_in_parts_is_saved_whole_and_a_copy_started_again_replaces_the_unfinished_one() {
    let mut moving = start(true, false).await;
    let user = moving.server.user.clone();
    let conversation_id = moving.conversation;
    let path = format!("/api/v1/conversations/{conversation_id}/working-copy");
    let copy = snapshot().to_string();
    let (start, end) = copy.split_at(copy.len() / 2);
    let part = |first: bool, last: bool, data: &str| NodeToControl::WorkingCopyPart { conversation_id, first, last, data: data.into() };

    moving.source.send(part(true, false, "{\"branch\": \"unfinished")).await;
    moving.source.send(part(true, false, start)).await;
    moving.source.barrier(conversation_id, 50).await;
    assert!(user.json(user.get(&path)).await.1["branch"].is_null());
    moving.source.send(part(false, true, end)).await;

    eventually("the working copy", || async { (user.json(user.get(&path)).await.1["branch"] == json!("feature/moves")).then_some(()) }).await;
}

#[tokio::test]
async fn a_move_whose_unsaved_work_is_over_the_projects_limit_fails_with_the_way_to_move_it() {
    let mut moving = start(true, false).await;
    mirror_transcript(&mut moving).await;
    request_move(&moving, false).await;

    answer_next(&mut moving.source, Ok(json!({"branch": "feature/moves", "head": "abc", "paused": {"bytes": 74_448_896, "limit": 67_108_864, "largest": []}}))).await;
    let failed = progress(&moving, "failed").await;
    let message = failed["message"].as_str().unwrap();

    assert!(message.contains("71 MB, over this project's sync limit of 64 MB") && message.contains("Commit and push it to the forge"), "{message}");
}

#[tokio::test]
async fn an_offline_nodes_conversations_list_where_each_goes_and_hand_over_all_moves_the_synced_ones() {
    let mut moving = start(true, false).await;
    mirror_transcript(&mut moving).await;
    let project = moving.server.conversation(moving.conversation).await["project_id"].clone();
    let user = moving.server.user.clone();
    let (status, started) = user.json(user.post("/api/v1/conversations").json(&json!({"node_id": moving.source.id, "agent": "claude", "project_id": project, "prompt": "later"}))).await;
    assert_eq!(status, 201, "{started}");
    let never_synced: Uuid = started["id"].as_str().unwrap().parse().unwrap();
    moving.source.start_session(never_synced, "acp-2").await;
    moving.source.send(NodeToControl::WorkingCopy { conversation_id: moving.conversation, copy: snapshot() }).await;
    assert!(matches!(next_command(&mut moving.target).await, ControlToNode::KeepStandby { .. }));
    let listed = format!("/api/v1/nodes/{}/working-copies", moving.source.id);
    let all = format!("/api/v1/nodes/{}/hand-over", moving.source.id);
    eventually("the working copy", || async { user.json(user.get(&listed)).await.1.as_array().filter(|rows| rows.iter().any(|row| row["taken_at"].is_string())).cloned() }).await;

    let (status, refused) = user.json(user.post(&all)).await;
    assert_eq!((status, refused["error"].clone()), (409, json!("node_online")));

    let Moving { server, source, mut target, conversation, .. } = moving;
    let source_id = source.id;
    drop(source);
    eventually("the node to go offline", || async { (server.user.json(server.user.get("/api/v1/nodes")).await.1.as_array().unwrap().iter().find(|node| node["id"] == json!(source_id)).unwrap()["online"] == json!(false)).then_some(()) }).await;

    let (_, rows) = user.json(user.get(&listed)).await;
    let row_of = |id: Uuid| rows.as_array().unwrap().iter().find(|row| row["conversation_id"] == json!(id)).cloned().unwrap();
    assert_eq!((row_of(conversation)["taken_at"].is_string(), row_of(conversation)["goes_to"].clone()), (true, json!(target.id)), "{rows}");
    assert_eq!((row_of(conversation)["ready"][0]["node_id"].clone(), row_of(conversation)["bytes"].as_u64().is_some_and(|bytes| bytes > 0)), (json!(target.id), true), "{rows}");
    assert_eq!((row_of(never_synced)["taken_at"].clone(), row_of(never_synced)["goes_to"].clone(), row_of(never_synced)["title"].is_string()), (Value::Null, Value::Null, true), "{rows}");

    let (status, accepted) = user.json(user.post(&all)).await;
    assert_eq!((status, accepted["handing_over"].clone()), (202, json!(1)), "{accepted}");

    match answer_next(&mut target, Ok(json!({"branch": "feature/moves", "applied_files": 1}))).await {
        (cwd, GitCommand::Apply { .. }) => assert_eq!(cwd, TARGET_PATH),
        (_, other) => panic!("expected apply, got {other:?}"),
    }
    assert_eq!(server.conversation(never_synced).await["node_id"], json!(source_id));
}
