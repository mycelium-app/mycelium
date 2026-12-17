use crate::common::{Server, serve};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use uuid::Uuid;

const GITLAB_TOKEN: &str = "glpat-0123456789abcdefghij";
const REFUSED: &str = "slop/locked";
const SLOW: &str = "slop/slow";
const SLOW_ANSWER: Duration = Duration::from_millis(200);

#[derive(Clone, Default)]
struct Fake {
    issue_lookups: Arc<Mutex<Vec<(String, Instant)>>>,
    looked_up: Arc<Notify>,
    merge_requests_answered: Arc<Mutex<Vec<Instant>>>,
}

impl Fake {
    fn times(&self, repository: &str) -> Vec<Instant> {
        self.issue_lookups.lock().unwrap().iter().filter(|(asked, _)| asked == repository).map(|(_, at)| *at).collect()
    }

    async fn until_asked(&self, repository: &str, times: usize) -> Vec<Instant> {
        loop {
            let asked = self.times(repository);

            if asked.len() >= times {
                return asked;
            }

            tokio::time::timeout(Duration::from_secs(10), self.looked_up.notified()).await.expect("the forge was not asked again");
        }
    }
}

async fn serve_gitlab(fake: &Fake) -> String {
    async fn issues(State(fake): State<Fake>, Path(repository): Path<String>) -> Json<serde_json::Value> {
        fake.issue_lookups.lock().unwrap().push((repository, Instant::now()));
        fake.looked_up.notify_one();

        Json(json!([]))
    }

    async fn merge_requests(State(fake): State<Fake>, Path(repository): Path<String>) -> Response {
        if repository == REFUSED {
            return (StatusCode::FORBIDDEN, Json(json!({"message": "403 Forbidden"}))).into_response();
        }

        if repository == SLOW {
            tokio::time::sleep(SLOW_ANSWER).await;
            fake.merge_requests_answered.lock().unwrap().push(Instant::now());
        }

        Json(json!([])).into_response()
    }

    let api = Router::new()
        .route("/user", get(|| async { Json(json!({"username": "sam"})) }))
        .route("/groups", get(|| async { Json(json!([])) }))
        .route("/projects/{id}/issues", get(issues))
        .route("/projects/{id}/merge_requests", get(merge_requests))
        .with_state(fake.clone());

    serve(Router::new().nest("/api/v4", api)).await
}

async fn server_syncing_every(interval: Duration) -> Server {
    Server::start_with(move |config| {
        config.scheduler_tick = Duration::from_millis(10);
        config.forge_sync_interval = interval;
    })
    .await
}

async fn project_on(server: &Server, gitlab: &str, repositories: &[&str]) {
    let (status, forge) = server.user.json(server.user.post("/api/v1/forges").json(&json!({"kind": "gitlab", "base_url": gitlab, "token": GITLAB_TOKEN, "add_mcp": false}))).await;
    assert_eq!(status, 201, "{forge}");
    let forge: Uuid = forge["id"].as_str().unwrap().parse().unwrap();
    let node = server.online_node("atlas").await;
    let owner = sqlx::query_scalar::<_, Uuid>("select id from users limit 1").fetch_one(&server.pool).await.unwrap();

    for repository in repositories {
        sqlx::query("insert into projects (owner, node_id, name, path, forge_id, repository) values ($1, $2, $3, $4, $5, $3)")
            .bind(owner)
            .bind(node.id)
            .bind(repository)
            .bind(format!("/work/{repository}"))
            .bind(forge)
            .execute(&server.pool)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_repository_is_synced_once_an_interval_however_often_the_scheduler_ticks() {
    let fake = Fake::default();
    let gitlab = serve_gitlab(&fake).await;
    let server = server_syncing_every(Duration::from_millis(300)).await;
    project_on(&server, &gitlab, &[SLOW]).await;

    let asked = fake.until_asked(SLOW, 2).await;
    let finished = fake.merge_requests_answered.lock().unwrap()[0];

    assert!(asked[1] - finished >= Duration::from_millis(300), "asked again {:?} after the last sync finished", asked[1] - finished);
}

#[tokio::test]
async fn a_repository_the_forge_keeps_refusing_is_asked_less_and_less_often() {
    let fake = Fake::default();
    let gitlab = serve_gitlab(&fake).await;
    let server = server_syncing_every(Duration::from_millis(100)).await;
    project_on(&server, &gitlab, &["slop/app", REFUSED]).await;

    let refused = fake.until_asked(REFUSED, 3).await;
    let healthy = fake.times("slop/app");

    assert!(refused[1] - refused[0] >= Duration::from_millis(200), "asked again after {:?}", refused[1] - refused[0]);
    assert!(refused[2] - refused[1] >= Duration::from_millis(400), "asked again after {:?}", refused[2] - refused[1]);
    assert!(healthy.len() >= 4, "the healthy repository was asked {} times", healthy.len());
}
