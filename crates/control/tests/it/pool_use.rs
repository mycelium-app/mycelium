use crate::common::{Server, eventually, hash, serve};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use base64::Engine;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::NamedTempFile;
use tokio::sync::watch;
use uuid::Uuid;

const GITLAB_TOKEN: &str = "glpat-0123456789abcdefghij";
const POOL_SIZE: u32 = 5;

struct SlowForge {
    waiting: watch::Sender<usize>,
    answers: watch::Sender<bool>,
    files: Mutex<HashMap<String, String>>,
}

fn slow_gitlab(forge: Arc<SlowForge>) -> Router {
    async fn read(State(forge): State<Arc<SlowForge>>, Path((_, path)): Path<(String, String)>) -> Result<Json<Value>, StatusCode> {
        let mut answers = forge.answers.subscribe();
        forge.waiting.send_modify(|waiting| *waiting += 1);
        answers.wait_for(|answers| *answers).await.unwrap();

        forge.files.lock().unwrap().get(&path).map(|content| Json(json!({"content": content, "last_commit_id": "0".repeat(40)}))).ok_or(StatusCode::NOT_FOUND)
    }

    async fn write(State(forge): State<Arc<SlowForge>>, Path((_, path)): Path<(String, String)>, Json(body): Json<Value>) -> Json<Value> {
        forge.files.lock().unwrap().insert(path, base64::engine::general_purpose::STANDARD.encode(body["content"].as_str().unwrap()));

        Json(json!({}))
    }

    Router::new()
        .route("/api/v4/user", get(|| async { Json(json!({"username": "sam"})) }))
        .route("/api/v4/groups", get(|| async { Json(json!([])) }))
        .route("/api/v4/projects/{id}", get(|| async { Json(json!({"default_branch": "main"})) }))
        .route("/api/v4/projects/{id}/repository/files/{path}", get(read).put(write).post(write))
        .with_state(forge)
}

async fn small_pool_server() -> (Server, NamedTempFile) {
    let logs = NamedTempFile::new().unwrap();
    tracing_subscriber::fmt().with_max_level(tracing::Level::WARN).with_writer(Arc::new(logs.reopen().unwrap())).init();
    let server = Server::start_with(|config| {
        config.database_pool_size = POOL_SIZE;
        config.database_acquire_timeout = Duration::from_secs(1);
        config.scheduler_tick = Duration::from_millis(50);
        config.forge_watch_interval = Duration::from_millis(50);
        config.dependency_check_interval = Duration::from_millis(50);
        config.forge_sync_interval = Duration::from_millis(50);
        config.duty_digest_interval = Duration::ZERO;
    })
    .await;

    (server, logs)
}

fn pool_timeouts(logs: &NamedTempFile) -> Vec<String> {
    std::fs::read_to_string(logs.path()).unwrap().lines().filter(|line| line.contains("pool timed out")).map(str::to_string).collect()
}

async fn propose_for_a_new_group(server: &Server, name: &str) -> Uuid {
    let (status, group) = server.user.json(server.user.post("/api/v1/groups").json(&json!({"name": name}))).await;
    assert_eq!(status, 201, "{group}");

    sqlx::query_scalar("insert into instruction_proposals (owner, layer, layer_name, base_revision, base_text, text, reason) values ((select id from users limit 1), $1, $2, 'none', '', 'Be brief.', 'because') returning id")
        .bind(group["id"].as_str().unwrap())
        .bind(name)
        .fetch_one(&server.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn background_jobs_run_on_time_while_as_many_forge_calls_as_the_pool_has_connections_are_in_flight() {
    let (server, logs) = small_pool_server().await;
    let forge = Arc::new(SlowForge { waiting: watch::Sender::new(0), answers: watch::Sender::new(false), files: Mutex::default() });
    let base = serve(slow_gitlab(forge.clone())).await;
    let (status, connected) = server.user.json(server.user.post("/api/v1/forges").json(&json!({"kind": "gitlab", "base_url": base, "token": GITLAB_TOKEN, "add_mcp": false}))).await;
    assert_eq!(status, 201, "{connected}");
    let mut link = server.online_node("atlas").await;
    let snoozed = server.create_conversation(link.id, None).await.id;
    link.expect_start_session().await;
    let (status, schedule) = server.user.json(server.user.post("/api/v1/schedules").json(&json!({"node_id": link.id, "agent": "claude", "prompt": "Water the plants", "cwd": "/work/app", "cron": "0 9 * * 1", "each_run": "new"}))).await;
    assert_eq!(status, 201, "{schedule}");
    let mut proposals = Vec::new();

    for number in 0..POOL_SIZE {
        proposals.push(propose_for_a_new_group(&server, &format!("willow-{number}")).await);
    }

    sqlx::query("insert into instruction_source (forge_id, repository, path) values ($1, 'slop/agents-md', 'AGENTS.md')").bind(connected["id"].as_str().unwrap().parse::<Uuid>().unwrap()).execute(&server.pool).await.unwrap();

    let approvals: Vec<_> = proposals
        .into_iter()
        .map(|id| {
            let user = server.user.clone();

            tokio::spawn(async move { user.json(user.post(&format!("/api/v1/instruction-proposals/{id}/approve"))).await })
        })
        .collect();
    let mut waiting = forge.waiting.subscribe();
    tokio::time::timeout(Duration::from_secs(20), waiting.wait_for(|waiting| *waiting == POOL_SIZE as usize)).await.expect("every approval should reach the forge").unwrap();
    let while_starting = pool_timeouts(&logs);

    sqlx::query("update schedules set next_run_at = now() - interval '1 minute'").execute(&server.pool).await.unwrap();
    sqlx::query("update conversations set snoozed_until = now() - interval '1 minute' where id = $1").bind(snoozed).execute(&server.pool).await.unwrap();
    sqlx::query("insert into watches (owner, watcher_id, kind, due_at, note) select owner, id, 'timer', now(), 'Check the greenhouse' from conversations where id = $1").bind(snoozed).execute(&server.pool).await.unwrap();

    eventually("the due schedule, snooze and wake-up to be handled", || async {
        sqlx::query_scalar::<_, bool>(
            "select exists (select 1 from schedule_runs where outcome = 'started')
                and not exists (select 1 from conversations where snoozed_until is not null)
                and not exists (select 1 from watches where ended_at is null)",
        )
        .fetch_one(&server.pool)
        .await
        .unwrap()
        .then_some(())
    })
    .await;
    let (listed, _) = server.user.json(server.user.get("/api/v1/schedules")).await;

    forge.answers.send_replace(true);

    for approval in approvals {
        let (status, approved) = approval.await.unwrap();
        assert_eq!((status, approved["state"].clone()), (200, json!("approved")), "{approved}");
    }

    assert_eq!(listed, 200);
    assert_eq!(pool_timeouts(&logs), while_starting);
}

#[tokio::test]
async fn requests_from_one_client_answer_while_the_note_of_its_last_use_is_still_being_written() {
    let (server, logs) = small_pool_server().await;
    let secret = "a".repeat(64);
    let token = sqlx::query_scalar::<_, Uuid>("insert into client_tokens (user_id, label, token_hash) values ((select id from users limit 1), 'orion', $1) returning id").bind(hash(&secret)).fetch_one(&server.pool).await.unwrap();
    let mut stalled_write = server.pool.begin().await.unwrap();
    sqlx::query("update client_tokens set last_used_at = now() where id = $1").bind(token).execute(&mut *stalled_write).await.unwrap();
    let anonymous = server.anonymous();
    let while_starting = pool_timeouts(&logs);

    let requests = (0..POOL_SIZE * 2).map(|_| {
        let anonymous = anonymous.clone();
        let bearer = format!("Bearer myc_client_{secret}");

        tokio::spawn(async move { tokio::time::timeout(Duration::from_secs(20), anonymous.json(anonymous.get("/api/v1/conversations").header("authorization", bearer))).await })
    });
    let requests: Vec<_> = requests.collect();

    for request in requests {
        let (status, body) = request.await.unwrap().expect("a request waited for the stalled write");
        assert_eq!(status, 200, "{body}");
    }

    stalled_write.rollback().await.unwrap();
    assert_eq!(pool_timeouts(&logs), while_starting);
}
