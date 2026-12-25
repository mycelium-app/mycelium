use crate::assistants::create;
use crate::common::{self, NodeLink, Server, next_matching};
use crate::continue_elsewhere::allow_any_model_on;
use mycelium_proto::stream::StreamMessage;
use mycelium_proto::conversation::{AgentId, LoginInfo, LoginState, UsageWindow};
use mycelium_proto::link::{ControlToNode, GitCommand, NodeToControl};
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

const DUTY: &str = "Prepare patches for open issues";
const SANDBOXING_NODE: &str = "0.34.170";

pub(crate) struct TeamAgent {
    pub(crate) id: String,
    pub(crate) conversation: Uuid,
    pub(crate) token: String,
}

pub(crate) async fn fast_server() -> Server {
    Server::start_with(|config| config.scheduler_tick = Duration::from_millis(50)).await
}

async fn fast_server_for(github_api_url: &str) -> Server {
    let github_api_url = github_api_url.to_string();

    Server::start_with(move |config| {
        config.scheduler_tick = Duration::from_millis(50);
        config.forge_watch_interval = Duration::from_millis(50);
        config.github_api_url = github_api_url;
    })
    .await
}

async fn fast_server_with_registry(github_api_url: &str, registry_url: &str) -> Server {
    let github_api_url = github_api_url.to_string();
    let registry_url = registry_url.to_string();

    Server::start_with(move |config| {
        config.scheduler_tick = Duration::from_millis(50);
        config.forge_watch_interval = Duration::from_millis(50);
        config.dependency_check_interval = Duration::from_millis(50);
        config.github_api_url = github_api_url;
        config.npm_registry_url = registry_url.clone();
        config.crates_io_url = registry_url;
    })
    .await
}

pub(crate) async fn team_agent(server: &Server, link: &mut NodeLink) -> TeamAgent {
    allow_any_model_on(server, link).await;
    let assistant = create(&server.user, json!({"name": "Patch scout", "instructions": "Prepare patches."})).await;
    let id = assistant["id"].as_str().unwrap().to_string();
    let (status, started) = server.user.json(server.user.post(&format!("/api/v1/assistants/{id}/prompt")).json(&json!({"text": "Get ready", "model": {"agent": "claude"}, "node_id": link.id}))).await;
    assert_eq!(status, 200, "{started}");

    let conversation: Uuid = started["id"].as_str().unwrap().parse().unwrap();
    let token = next_matching(link, |message| match message {
        ControlToNode::StartSession { mcp_token, .. } => Some(mcp_token.clone()),
        _ => None,
    })
    .await;
    link.start_session(conversation, "acp-1").await;
    next_prompt(link, conversation).await;
    end_turn(server, link, conversation, "end_turn").await;

    TeamAgent { id, conversation, token }
}

pub(crate) async fn end_turn(server: &Server, link: &mut NodeLink, conversation: Uuid, stop_reason: &str) {
    let seq = server.events(conversation).await.iter().filter_map(|event| event["seq"].as_i64()).max().unwrap_or(0) + 1;
    link.send(NodeToControl::TurnEnd { conversation_id: conversation, seq, stop_reason: stop_reason.into(), usage: None }).await;
    link.barrier(conversation, seq + 1).await;
}

pub(crate) async fn next_prompt(link: &mut NodeLink, conversation: Uuid) -> String {
    next_matching(link, |message| match message {
        ControlToNode::Prompt { conversation_id, text, .. } if *conversation_id == conversation => Some(text.clone()),
        _ => None,
    })
    .await
}

pub(crate) async fn put_duty(server: &Server, agent: &TeamAgent, body: Value) -> Value {
    let (status, duty) = server.user.json(server.user.put(&format!("/api/v1/assistants/{}/duty", agent.id)).json(&body)).await;
    assert_eq!(status, 200, "{duty}");

    duty
}

async fn duty_of(server: &Server, agent: &TeamAgent) -> Value {
    let (status, duty) = server.user.json(server.user.get(&format!("/api/v1/assistants/{}/duty", agent.id))).await;
    assert_eq!(status, 200, "{duty}");

    duty
}

async fn post_duty(server: &Server, agent: &TeamAgent, action: &str) -> (u16, Value) {
    server.user.json(server.user.post(&format!("/api/v1/assistants/{}/duty/{action}", agent.id))).await
}

async fn duty_reaches(server: &Server, agent: &TeamAgent, state: &str) -> Value {
    let user = server.user.clone();
    let path = format!("/api/v1/assistants/{}/duty", agent.id);

    common::eventually(&format!("the duty to be {state}"), || async { let duty = user.json(user.get(&path)).await.1; (duty["state"] == state).then_some(duty) }).await
}

async fn expect_round(link: &mut NodeLink, conversation: Uuid) -> String {
    let text = next_prompt(link, conversation).await;
    assert!(text.contains(DUTY), "{text}");

    text
}

async fn wake_now(server: &Server, agent: &TeamAgent) {
    sqlx::query("update duties set sleep_until = now() where assistant_id = $1::uuid").bind(&agent.id).execute(&server.pool).await.unwrap();
}

pub(crate) async fn report_windows(link: &mut NodeLink, five_hour: f64, weekly: f64) {
    let window = |name: &str, used: f64| UsageWindow { name: name.into(), used_percent: used, resets_at: None, rate_per_hour: None, runs_out_at: None };
    let login = LoginInfo { managed: false, plan: None, usage_note: None, agent: AgentId::Claude, account: Some("sam@example.com".into()), method: "token".into(), state: LoginState::SignedIn, usage_left: None, windows: vec![window("five_hour", five_hour), window("seven_day", weekly)], usage_read_at: Some(chrono::Utc::now()), reset_credits: None, out_of_credits: None };
    link.send(NodeToControl::Logins { logins: vec![login] }).await;
}

#[tokio::test]
async fn a_duty_starts_a_round_then_sleeps_until_its_timer_and_wakes_for_the_next_round() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;

    let duty = put_duty(&server, &agent, json!({"text": DUTY, "wake_every_seconds": 3600})).await;
    assert_eq!(duty["text"], DUTY);
    let first = expect_round(&mut link, agent.conversation).await;
    assert!(first.contains("Duty started"), "{first}");
    assert_eq!(duty_reaches(&server, &agent, "working").await["text"], DUTY);

    end_turn(&server, &mut link, agent.conversation, "end_turn").await;
    let sleeping = duty_reaches(&server, &agent, "sleeping").await;
    let until: chrono::DateTime<chrono::Utc> = sleeping["sleep_until"].as_str().unwrap().parse().unwrap();
    let ahead = until - chrono::Utc::now();
    assert!(ahead > chrono::Duration::minutes(55) && ahead <= chrono::Duration::minutes(60), "{sleeping}");

    wake_now(&server, &agent).await;
    let second = expect_round(&mut link, agent.conversation).await;
    assert!(second.contains("timer"), "{second}");
    duty_reaches(&server, &agent, "working").await;
}

#[tokio::test]
async fn each_round_lists_the_journal_so_the_agent_reads_what_it_already_tried_on_an_issue() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    for (path, text) in [("journal/harbour/212.md", "Retry in the client: the queue drops it. Dead end."), ("journal/ledger/199.md", "Fixed the range filter."), ("notes/today.md", "Shopping list")] {
        let (status, written) = server.user.json(server.user.put(&format!("/api/v1/assistants/{}/files/{path}", agent.id)).body(text)).await;
        assert_eq!(status, 200, "{written}");
    }

    put_duty(&server, &agent, json!({"text": DUTY, "wake_every_seconds": 3600})).await;
    let round = expect_round(&mut link, agent.conversation).await;

    assert!(round.contains("journal/harbour/212.md") && round.contains("journal/ledger/199.md") && !round.contains("notes/today.md"), "{round}");
    assert!(round.contains("Before working on an issue, read its journal file") && round.contains("journal/<project>/<issue>.md"), "{round}");
}

#[tokio::test]
async fn interrupting_a_round_ends_only_that_round_and_the_duty_sleeps_until_the_next() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    put_duty(&server, &agent, json!({"text": DUTY, "wake_every_seconds": 3600})).await;
    expect_round(&mut link, agent.conversation).await;

    end_turn(&server, &mut link, agent.conversation, "cancelled").await;

    let duty = duty_reaches(&server, &agent, "sleeping").await;
    assert_eq!(duty["paused"], false, "{duty}");
    assert!(duty["sleep_until"].is_string(), "{duty}");
    wake_now(&server, &agent).await;
    expect_round(&mut link, agent.conversation).await;
}

#[tokio::test]
async fn pausing_lets_the_current_round_finish_and_then_starts_no_more() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    put_duty(&server, &agent, json!({"text": DUTY})).await;
    expect_round(&mut link, agent.conversation).await;

    let (status, pausing) = post_duty(&server, &agent, "pause").await;
    assert_eq!(status, 200, "{pausing}");
    assert_eq!((pausing["state"].clone(), pausing["paused"].clone()), (json!("working"), json!(true)));

    end_turn(&server, &mut link, agent.conversation, "end_turn").await;
    let paused = duty_reaches(&server, &agent, "paused").await;
    assert_eq!(paused["sleep_until"], Value::Null, "{paused}");

    let (status, resumed) = post_duty(&server, &agent, "resume").await;
    assert_eq!(status, 200, "{resumed}");
    expect_round(&mut link, agent.conversation).await;
}

#[tokio::test]
async fn run_now_starts_a_round_while_the_duty_sleeps_but_not_while_one_is_running() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    put_duty(&server, &agent, json!({"text": DUTY, "wake_every_seconds": 3600})).await;
    expect_round(&mut link, agent.conversation).await;

    let (status, busy) = post_duty(&server, &agent, "run").await;
    assert_eq!((status, busy["error"].clone()), (409, json!("round_running")), "{busy}");

    end_turn(&server, &mut link, agent.conversation, "end_turn").await;
    duty_reaches(&server, &agent, "sleeping").await;

    let (status, started) = post_duty(&server, &agent, "run").await;
    assert_eq!(status, 200, "{started}");
    let text = expect_round(&mut link, agent.conversation).await;
    assert!(text.contains("Run now"), "{text}");
}

#[tokio::test]
async fn a_duty_waits_for_spare_quota_while_the_five_hour_window_is_over_its_limit() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    report_windows(&mut link, 62.0, 10.0).await;

    put_duty(&server, &agent, json!({"text": DUTY})).await;
    let waiting = duty_reaches(&server, &agent, "waiting_for_quota").await;
    assert_eq!(waiting["reason"], "5-hour window at 62%, over this duty's limit of 50%.");
    assert_eq!(duty_of(&server, &agent).await["five_hour_limit"], json!(50.0));

    report_windows(&mut link, 30.0, 10.0).await;
    wake_now(&server, &agent).await;
    expect_round(&mut link, agent.conversation).await;
}

#[tokio::test]
async fn a_duty_waits_for_spare_quota_while_the_weekly_window_is_over_its_limit() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    report_windows(&mut link, 10.0, 71.0).await;

    put_duty(&server, &agent, json!({"text": DUTY})).await;

    let waiting = duty_reaches(&server, &agent, "waiting_for_quota").await;
    assert_eq!(waiting["reason"], "Weekly window at 71%, over this duty's limit of 70%.");
}

#[tokio::test]
async fn a_duty_stops_starting_rounds_once_the_days_tokens_reach_its_cap() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    sqlx::query("insert into usage_turns (conversation_id, owner, node_id, agent, day, input_tokens) select id, owner, node_id, agent, (now() at time zone 'utc')::date, 1200 from conversations where id = $1").bind(agent.conversation).execute(&server.pool).await.unwrap();

    put_duty(&server, &agent, json!({"text": DUTY, "daily_token_cap": 1000})).await;

    let waiting = duty_reaches(&server, &agent, "waiting_for_quota").await;
    assert_eq!(waiting["reason"], "1,200 tokens used today, over this duty's daily cap of 1,000.");
    assert_eq!(duty_of(&server, &agent).await["tokens_today"], json!(1200));
}

#[derive(Default)]
struct FakeRepository {
    head: std::sync::Mutex<String>,
    runs: std::sync::Mutex<Vec<Value>>,
    issues: std::sync::Mutex<Vec<Value>>,
    files: std::sync::Mutex<std::collections::HashMap<String, String>>,
    latest: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

type Repository = std::sync::Arc<FakeRepository>;

async fn serve_repository(repository: &Repository) -> String {
    async fn project() -> axum::Json<Value> {
        axum::Json(json!({"default_branch": "main"}))
    }

    async fn head(axum::extract::State(fake): axum::extract::State<Repository>) -> axum::Json<Value> {
        axum::Json(json!({"sha": fake.head.lock().unwrap().clone()}))
    }

    async fn runs(axum::extract::State(fake): axum::extract::State<Repository>) -> axum::Json<Value> {
        axum::Json(json!({"workflow_runs": fake.runs.lock().unwrap().clone()}))
    }

    async fn issues(axum::extract::State(fake): axum::extract::State<Repository>) -> axum::Json<Value> {
        axum::Json(json!({"items": fake.issues.lock().unwrap().clone()}))
    }

    async fn last_commit(axum::extract::State(fake): axum::extract::State<Repository>) -> axum::Json<Value> {
        axum::Json(json!([{"sha": fake.head.lock().unwrap().clone()}]))
    }

    async fn tree(axum::extract::State(fake): axum::extract::State<Repository>) -> axum::Json<Value> {
        let entries: Vec<Value> = fake.files.lock().unwrap().keys().map(|path| json!({"path": path, "type": "blob", "sha": format!("blob-{path}")})).collect();

        axum::Json(json!({"tree": entries}))
    }

    async fn contents(axum::extract::State(fake): axum::extract::State<Repository>, axum::extract::Path((_, _, path)): axum::extract::Path<(String, String, String)>) -> Result<axum::Json<Value>, axum::http::StatusCode> {
        use base64::Engine;

        let text = fake.files.lock().unwrap().get(&path).cloned().ok_or(axum::http::StatusCode::NOT_FOUND)?;

        Ok(axum::Json(json!({"content": base64::engine::general_purpose::STANDARD.encode(text), "sha": "blob1"})))
    }

    let api = axum::Router::new()
        .route("/user", axum::routing::get(|| async { axum::Json(json!({"login": "samexample"})) }))
        .route("/user/orgs", axum::routing::get(|| async { axum::Json(json!([])) }))
        .route("/repos/{owner}/{name}", axum::routing::get(project))
        .route("/repos/{owner}/{name}/commits/{reference}", axum::routing::get(head))
        .route("/repos/{owner}/{name}/actions/runs", axum::routing::get(runs))
        .route("/search/issues", axum::routing::get(issues))
        .route("/repos/{owner}/{name}/commits", axum::routing::get(last_commit))
        .route("/repos/{owner}/{name}/contents/{*path}", axum::routing::get(contents))
        .route("/repos/{owner}/{name}/git/trees/{reference}", axum::routing::get(tree))
        .with_state(repository.clone());

    common::serve(axum::Router::new().nest("/api/v3", api)).await
}

async fn serve_registry(repository: &Repository) -> String {
    async fn npm(axum::extract::State(fake): axum::extract::State<Repository>, axum::extract::Path(name): axum::extract::Path<String>) -> Result<axum::Json<Value>, axum::http::StatusCode> {
        let version = fake.latest.lock().unwrap().get(&format!("npm:{name}")).cloned().ok_or(axum::http::StatusCode::NOT_FOUND)?;

        Ok(axum::Json(json!({"name": name, "version": version})))
    }

    async fn crate_info(axum::extract::State(fake): axum::extract::State<Repository>, axum::extract::Path(name): axum::extract::Path<String>) -> Result<axum::Json<Value>, axum::http::StatusCode> {
        let version = fake.latest.lock().unwrap().get(&format!("crates:{name}")).cloned().ok_or(axum::http::StatusCode::NOT_FOUND)?;

        Ok(axum::Json(json!({"crate": {"name": name, "max_stable_version": version}})))
    }

    common::serve(axum::Router::new().route("/{name}/latest", axum::routing::get(npm)).route("/api/v1/crates/{name}", axum::routing::get(crate_info)).with_state(repository.clone())).await
}

fn forge_issue(number: i64, title: &str, updated_at: &str) -> Value {
    json!({"number": number, "title": title, "html_url": format!("https://github.example.com/acme/harbour/issues/{number}"), "body": "", "user": {"login": "alexexample"}, "assignees": [], "updated_at": updated_at})
}

fn ci_run(id: i64, sha: &str, conclusion: &str) -> Value {
    json!({"id": id, "name": "CI", "head_branch": "main", "head_sha": sha, "status": "completed", "conclusion": conclusion, "html_url": format!("https://github.example.com/acme/harbour/actions/runs/{id}")})
}

async fn project_on(server: &Server, link: &NodeLink, name: &str, forge: Option<Uuid>) -> Uuid {
    let owner = sqlx::query_scalar::<_, Uuid>("select id from users limit 1").fetch_one(&server.pool).await.unwrap();
    let repository = forge.map(|_| format!("acme/{name}"));

    sqlx::query_scalar::<_, Uuid>("insert into projects (owner, node_id, name, path, forge_id, repository) values ($1, $2, $3, $4, $5, $6) returning id")
        .bind(owner)
        .bind(link.id)
        .bind(name)
        .bind(format!("/work/{name}"))
        .bind(forge)
        .bind(repository)
        .fetch_one(&server.pool)
        .await
        .unwrap()
}

async fn connect_github(server: &Server, base_url: &str) -> Uuid {
    let (status, forge) = server.user.json(server.user.post("/api/v1/forges").json(&json!({"kind": "github", "base_url": base_url, "token": "ghp_0123456789abcdefghijklmnopqrstuvwxyz", "add_mcp": false}))).await;
    assert_eq!(status, 201, "{forge}");

    forge["id"].as_str().unwrap().parse().unwrap()
}

async fn asleep_after_first_round(server: &Server, link: &mut NodeLink, agent: &TeamAgent, duty: Value) {
    put_duty(server, agent, duty).await;
    expect_round(link, agent.conversation).await;
    end_turn(server, link, agent.conversation, "end_turn").await;
    duty_reaches(server, agent, "sleeping").await;
}

async fn open_group_issue(server: &Server, agent: &TeamAgent, project: Uuid, title: &str) -> Value {
    let (status, group) = server.user.json(server.user.post("/api/v1/groups").json(&json!({"name": "harbour-team"}))).await;
    assert_eq!(status, 201, "{group}");
    sqlx::query("update assistants set group_id = $1::uuid where id = $2::uuid").bind(group["id"].as_str().unwrap()).bind(&agent.id).execute(&server.pool).await.unwrap();

    let (status, issue) = server.user.json(server.user.post("/api/v1/group-issues").json(&json!({"group_id": group["id"], "title": title, "body": "Steps to reproduce.", "project_id": project}))).await;
    assert_eq!(status, 201, "{issue}");

    issue
}

#[tokio::test]
async fn an_issue_opened_on_one_of_its_projects_wakes_a_sleeping_duty_with_the_issue_named() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    let harbour = project_on(&server, &link, "harbour", None).await;
    asleep_after_first_round(&server, &mut link, &agent, json!({"text": DUTY, "project_ids": [harbour], "wake_on": ["issue"]})).await;

    open_group_issue(&server, &agent, harbour, "Uploads stall on a flaky connection").await;

    let round = expect_round(&mut link, agent.conversation).await;
    assert!(round.contains("Uploads stall on a flaky connection"), "{round}");
}

#[tokio::test]
async fn a_duty_that_does_not_wake_on_issues_sleeps_through_one() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    let harbour = project_on(&server, &link, "harbour", None).await;
    asleep_after_first_round(&server, &mut link, &agent, json!({"text": DUTY, "project_ids": [harbour], "wake_on": ["push"]})).await;

    open_group_issue(&server, &agent, harbour, "Uploads stall on a flaky connection").await;
    let prompted = tokio::time::timeout(Duration::from_millis(500), next_prompt(&mut link, agent.conversation)).await;

    assert!(prompted.is_err(), "{prompted:?}");
    assert_eq!(duty_of(&server, &agent).await["state"], "sleeping");
}

#[tokio::test]
async fn a_comment_during_a_round_starts_the_next_round_as_soon_as_that_one_ends() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    let harbour = project_on(&server, &link, "harbour", None).await;
    asleep_after_first_round(&server, &mut link, &agent, json!({"text": DUTY, "project_ids": [harbour], "wake_on": ["issue"]})).await;
    let issue = open_group_issue(&server, &agent, harbour, "Dark mode loses focus ring").await;
    expect_round(&mut link, agent.conversation).await;

    let (status, comment) = server.user.json(server.user.post(&format!("/api/v1/group-issues/{}/comments", issue["id"].as_str().unwrap())).json(&json!({"body": "It happens in Firefox too."}))).await;
    assert_eq!(status, 201, "{comment}");
    end_turn(&server, &mut link, agent.conversation, "end_turn").await;

    let round = common::eventually("the next round to start", || async {
        server.events(agent.conversation).await.into_iter().filter(|event| event["kind"] == "user_message").filter_map(|event| event["payload"]["text"].as_str().map(String::from)).find(|text| text.contains("commented on issue"))
    })
    .await;
    assert!(round.contains(DUTY) && round.contains("Dark mode loses focus ring"), "{round}");
}

#[tokio::test]
async fn a_push_to_main_wakes_the_duty_with_the_new_head() {
    let repository = Repository::default();
    *repository.head.lock().unwrap() = "1111111aaaa".into();
    let github = serve_repository(&repository).await;
    let server = fast_server_for(&github).await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    let forge = connect_github(&server, &github).await;
    let harbour = project_on(&server, &link, "harbour", Some(forge)).await;
    asleep_after_first_round(&server, &mut link, &agent, json!({"text": DUTY, "project_ids": [harbour], "wake_on": ["push"]})).await;
    common::eventually("main's head to be seen", || async { sqlx::query_scalar::<_, Option<String>>("select head from duty_forge_marks").fetch_optional(&server.pool).await.unwrap().flatten() }).await;

    *repository.head.lock().unwrap() = "2222222bbbb".into();

    let round = expect_round(&mut link, agent.conversation).await;
    assert!(round.contains("acme/harbour") && round.contains("2222222"), "{round}");
}

#[tokio::test]
async fn a_failed_ci_run_on_main_wakes_the_duty_once() {
    let repository = Repository::default();
    *repository.head.lock().unwrap() = "1111111aaaa".into();
    *repository.runs.lock().unwrap() = vec![ci_run(7, "1111111aaaa", "success")];
    let github = serve_repository(&repository).await;
    let server = fast_server_for(&github).await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    let forge = connect_github(&server, &github).await;
    let harbour = project_on(&server, &link, "harbour", Some(forge)).await;
    asleep_after_first_round(&server, &mut link, &agent, json!({"text": DUTY, "project_ids": [harbour], "wake_on": ["ci_failure"]})).await;
    common::eventually("main's runs to be seen", || async { sqlx::query_scalar::<_, Option<String>>("select head from duty_forge_marks").fetch_optional(&server.pool).await.unwrap().flatten() }).await;

    *repository.runs.lock().unwrap() = vec![ci_run(8, "1111111aaaa", "failure"), ci_run(7, "1111111aaaa", "success")];

    let round = expect_round(&mut link, agent.conversation).await;
    end_turn(&server, &mut link, agent.conversation, "end_turn").await;
    duty_reaches(&server, &agent, "sleeping").await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    assert!(round.contains("CI") && round.contains("actions/runs/8"), "{round}");
    assert_eq!(duty_of(&server, &agent).await["state"], "sleeping");
}

#[tokio::test]
async fn a_new_issue_or_comment_on_a_project_repository_wakes_the_duty_with_the_issue_named() {
    let repository = Repository::default();
    *repository.head.lock().unwrap() = "1111111aaaa".into();
    *repository.issues.lock().unwrap() = vec![forge_issue(195, "Crash when a webhook has no body", "2026-12-18T10:00:00Z")];
    let github = serve_repository(&repository).await;
    let server = fast_server_for(&github).await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    let forge = connect_github(&server, &github).await;
    let harbour = project_on(&server, &link, "harbour", Some(forge)).await;
    asleep_after_first_round(&server, &mut link, &agent, json!({"text": DUTY, "project_ids": [harbour], "wake_on": ["issue"]})).await;
    common::eventually("the issues to be seen", || async { sqlx::query_scalar::<_, Option<chrono::DateTime<chrono::Utc>>>("select issues_seen_at from duty_forge_marks").fetch_optional(&server.pool).await.unwrap().flatten() }).await;

    *repository.issues.lock().unwrap() = vec![forge_issue(212, "Uploads stall on a flaky connection", "2026-12-20T09:00:00Z"), forge_issue(195, "Crash when a webhook has no body", "2026-12-18T10:00:00Z")];

    let round = expect_round(&mut link, agent.conversation).await;
    assert!(round.contains("#212") && round.contains("Uploads stall on a flaky connection") && !round.contains("#195"), "{round}");
}

async fn duty_watching_dependencies(repository: &Repository) -> (Server, NodeLink, TeamAgent) {
    let files = [("package.json", json!({"dependencies": {"left-pad": "^1.3.0"}, "devDependencies": {"vitest": "^3.0.0"}}).to_string()), ("Cargo.toml", "[package]\nname = \"harbour\"\n\n[dependencies]\nserde = \"1\"\n\n[workspace.dependencies]\ntokio = { version = \"1\" }\n".into())];

    duty_watching_manifests(repository, &files, &[("npm:left-pad", "1.3.0"), ("npm:vitest", "3.2.0"), ("crates:serde", "1.0.200"), ("crates:tokio", "1.40.0")]).await
}

async fn duty_watching_manifests(repository: &Repository, files: &[(&str, String)], latest: &[(&str, &str)]) -> (Server, NodeLink, TeamAgent) {
    *repository.head.lock().unwrap() = "1111111aaaa".into();
    repository.files.lock().unwrap().extend(files.iter().map(|(path, text)| (path.to_string(), text.clone())));
    repository.latest.lock().unwrap().extend(latest.iter().map(|(name, version)| (name.to_string(), version.to_string())));
    let expected = latest.len() as i64;
    let github = serve_repository(repository).await;
    let registry = serve_registry(repository).await;
    let server = fast_server_with_registry(&github, &registry).await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    let forge = connect_github(&server, &github).await;
    let harbour = project_on(&server, &link, "harbour", Some(forge)).await;
    asleep_after_first_round(&server, &mut link, &agent, json!({"text": DUTY, "project_ids": [harbour], "wake_on": ["dependency_release"]})).await;
    common::eventually("the dependencies to be recorded", || async { (sqlx::query_scalar::<_, i64>("select count(*) from duty_dependency_versions").fetch_one(&server.pool).await.unwrap() == expected).then_some(()) }).await;

    (server, link, agent)
}

#[tokio::test]
async fn a_new_npm_release_of_a_dependency_wakes_the_duty_with_the_package_and_version() {
    let repository = Repository::default();
    let (_server, mut link, agent) = duty_watching_dependencies(&repository).await;

    repository.latest.lock().unwrap().insert("npm:vitest".into(), "3.3.0".into());

    let round = expect_round(&mut link, agent.conversation).await;
    assert!(round.contains("vitest 3.3.0") && round.contains("acme/harbour") && !round.contains("left-pad"), "{round}");
}

#[tokio::test]
async fn a_new_crates_io_release_of_a_dependency_wakes_the_duty_with_the_crate_and_version() {
    let repository = Repository::default();
    let (_server, mut link, agent) = duty_watching_dependencies(&repository).await;

    repository.latest.lock().unwrap().insert("crates:tokio".into(), "1.41.0".into());

    let round = expect_round(&mut link, agent.conversation).await;
    assert!(round.contains("tokio 1.41.0") && round.contains("acme/harbour") && !round.contains("serde"), "{round}");
}

#[tokio::test]
async fn dependencies_of_pnpm_and_cargo_workspace_members_and_the_pnpm_catalog_are_watched() {
    let repository = Repository::default();
    let files = [
        ("package.json", json!({"private": true, "devDependencies": {"turbo": "^2.0.0"}}).to_string()),
        ("pnpm-workspace.yaml", "packages:\n  - apps/*\n  - packages/**\ncatalog:\n  zod: ^4.0.0\ncatalogs:\n  web:\n    svelte: ^5.0.0\n".to_string()),
        ("apps/harbour/package.json", json!({"dependencies": {"zod": "catalog:", "date-fns": "^4.0.0"}}).to_string()),
        ("packages/ui/kit/package.json", json!({"dependencies": {"svelte": "catalog:web"}}).to_string()),
        ("tools/scratch/package.json", json!({"dependencies": {"ignored-tool": "^1.0.0"}}).to_string()),
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.dependencies]\nserde = \"1\"\n".to_string()),
        ("crates/control/Cargo.toml", "[package]\nname = \"control\"\n\n[dependencies]\nserde.workspace = true\naxum = \"0.8\"\n".to_string()),
        ("crates/node/Cargo.toml", "[package]\nname = \"node\"\n\n[dev-dependencies]\ntempfile = \"3\"\n".to_string()),
    ];
    let latest = [("npm:turbo", "2.5.0"), ("npm:zod", "4.1.0"), ("npm:svelte", "5.40.0"), ("npm:date-fns", "4.1.0"), ("crates:serde", "1.0.200"), ("crates:axum", "0.8.4"), ("crates:tempfile", "3.20.0")];
    let (server, mut link, agent) = duty_watching_manifests(&repository, &files, &latest).await;

    repository.latest.lock().unwrap().extend([("npm:date-fns".to_string(), "4.2.0".to_string()), ("crates:tempfile".to_string(), "3.21.0".to_string())]);

    let mut round = expect_round(&mut link, agent.conversation).await;

    if !(round.contains("date-fns 4.2.0") && round.contains("tempfile 3.21.0")) {
        end_turn(&server, &mut link, agent.conversation, "end_turn").await;
        let next = common::eventually("the next round to start", || async {
            server.events(agent.conversation).await.into_iter().filter(|event| event["kind"] == "user_message").filter_map(|event| event["payload"]["text"].as_str().map(String::from)).find(|text| text.contains("was released on") && !round.contains(text.as_str()))
        })
        .await;
        round.push_str(&next);
    }

    assert!(round.contains("date-fns 4.2.0") && round.contains("tempfile 3.21.0") && !round.contains("ignored-tool"), "{round}");
}

async fn forge_tool_server(server: &Server, agent: &TeamAgent) {
    let owner: Uuid = sqlx::query_scalar("select owner from conversations where id = $1").bind(agent.conversation).fetch_one(&server.pool).await.unwrap();
    let forge: Uuid = sqlx::query_scalar("insert into forges (owner, kind, base_url, account, token) values ($1, 'gitlab', 'https://gitlab.example.com', 'sam', 'glpat-0123456789abcdef') returning id").bind(owner).fetch_one(&server.pool).await.unwrap();
    let tools = json!([
        {"name": "create_merge_request", "description": "Open a merge request", "input_schema": {"type": "object"}, "read_only": false},
        {"name": "create_note", "description": "Comment on an issue", "input_schema": {"type": "object"}, "read_only": false},
        {"name": "get_issue", "description": "Read an issue", "input_schema": {"type": "object"}, "read_only": true}
    ]);
    sqlx::query("insert into chat_tool_servers (owner, name, tool_prefix, kind, url, tools, forge_id) values ($1, 'GitLab', 'gitlab', 'mcp', 'http://127.0.0.1:1/mcp', $2, $3)").bind(owner).bind(tools).bind(forge).execute(&server.pool).await.unwrap();
}

async fn call_integration(server: &Server, agent: &TeamAgent, tool: &str) -> Value {
    let anonymous = server.anonymous();
    let request = anonymous
        .post("/api/v1/mcp/integrations")
        .header("authorization", format!("Bearer {}", agent.token))
        .header("x-mycelium-conversation", agent.conversation.to_string())
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": {}}}));
    let (status, body) = anonymous.json(request).await;
    assert_eq!(status, 200, "{body}");

    body["result"].clone()
}

#[tokio::test]
async fn a_team_agent_cannot_comment_on_a_forge_or_open_a_merge_request() {
    let server = fast_server().await;
    let mut link = server.online_node_as("atlas", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    forge_tool_server(&server, &agent).await;
    put_duty(&server, &agent, json!({"text": DUTY, "wake_every_seconds": 3600})).await;

    for tool in ["gitlab__create_merge_request", "gitlab__create_note"] {
        let result = call_integration(&server, &agent, tool).await;
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        assert!(result["isError"] == json!(true) && text.contains("Team agents only prepare work"), "{tool}: {result}");
    }

    let read = call_integration(&server, &agent, "gitlab__get_issue").await;
    assert!(!read["content"][0]["text"].as_str().unwrap_or_default().contains("Team agents only prepare work"), "{read}");
}

#[tokio::test]
async fn an_assistant_without_a_duty_can_still_ask_to_open_a_merge_request() {
    let server = fast_server().await;
    let mut link = server.online_node_as("atlas", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    forge_tool_server(&server, &agent).await;

    let result = call_integration(&server, &agent, "gitlab__create_merge_request").await;
    assert!(!result["content"][0]["text"].as_str().unwrap_or_default().contains("Team agents only prepare work"), "{result}");
}

async fn next_secrets(link: &mut NodeLink, conversation: Uuid) -> Vec<(String, String)> {
    next_matching(link, |message| match message {
        ControlToNode::SecretsChanged { conversation_id, env } if *conversation_id == conversation => Some(env.clone()),
        _ => None,
    })
    .await
}

#[tokio::test]
async fn a_team_agent_session_runs_without_ssh_or_git_credentials_until_its_duty_is_removed() {
    let server = fast_server().await;
    let mut link = server.online_node_as("atlas", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;

    put_duty(&server, &agent, json!({"text": DUTY, "wake_every_seconds": 3600})).await;
    let locked = next_secrets(&mut link, agent.conversation).await;
    let value = |env: &[(String, String)], name: &str| env.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone());
    assert_eq!(value(&locked, "SSH_AUTH_SOCK").as_deref(), Some(""), "{locked:?}");
    assert!(value(&locked, "GIT_SSH_COMMAND").is_some_and(|command| command.contains("Team agents cannot push")), "{locked:?}");
    assert_eq!((value(&locked, "GIT_CONFIG_KEY_0").as_deref(), value(&locked, "GIT_CONFIG_VALUE_0").as_deref()), (Some("credential.helper"), Some("")), "{locked:?}");

    let (status, _) = server.user.json(server.user.delete(&format!("/api/v1/assistants/{}/duty", agent.id))).await;
    assert_eq!(status, 204);
    let released = next_secrets(&mut link, agent.conversation).await;
    assert!(value(&released, "GIT_SSH_COMMAND").is_none(), "{released:?}");
}

async fn push_from(server: &Server, conversation: Uuid) -> tokio::task::JoinHandle<(u16, Value)> {
    let user = server.user.clone();

    tokio::spawn(async move { user.json(user.post(&format!("/api/v1/conversations/{conversation}/git/push")).json(&json!({}))).await })
}

#[tokio::test]
async fn mycelium_pushes_a_team_agents_folder_only_through_the_check_for_its_own_branch_prefix() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", "0.34.170").await;
    let agent = team_agent(&server, &mut link).await;

    let refused = server.user.json(server.user.put(&format!("/api/v1/assistants/{}/duty", agent.id)).json(&json!({"text": DUTY, "branch_prefix": "Main Line/"}))).await;
    assert_eq!((refused.0, refused.1["error"].as_str()), (400, Some("branch_prefix_invalid")), "{}", refused.1);

    let duty = put_duty(&server, &agent, json!({"text": DUTY, "role": "Patch scout", "wake_every_seconds": 3600})).await;
    assert_eq!(duty["branch_prefix"], "scout/");

    let pushing = push_from(&server, agent.conversation).await;
    let command = next_matching(&mut link, |message| match message {
        ControlToNode::Git { request_id, command, .. } => Some((*request_id, command.clone())),
        _ => None,
    })
    .await;
    link.send(NodeToControl::GitResult { request_id: command.0, ok: true, output: json!({}), error: None }).await;

    assert_eq!(command.1, GitCommand::LimitedPush { branch_prefix: "scout/".into(), command: Box::new(GitCommand::Push { force: false }) });
    assert_eq!(pushing.await.unwrap().0, 200);
}

#[tokio::test]
async fn a_team_agents_push_is_refused_on_a_node_too_old_to_check_the_branch() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", "0.34.169").await;
    let agent = team_agent(&server, &mut link).await;
    put_duty(&server, &agent, json!({"text": DUTY, "wake_every_seconds": 3600})).await;

    let (status, body) = push_from(&server, agent.conversation).await.await.unwrap();

    assert_eq!((status, body["error"].as_str()), (409, Some("node_outdated")), "{body}");
}

async fn next_start(link: &mut NodeLink, conversation: Uuid) -> bool {
    next_matching(link, |message| match message {
        ControlToNode::StartSession { conversation_id, sandboxed, .. } if *conversation_id == conversation => Some(*sandboxed),
        _ => None,
    })
    .await
}

#[tokio::test]
async fn a_team_agents_session_restarts_in_the_sandbox_and_leaves_it_when_its_duty_is_removed() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;

    put_duty(&server, &agent, json!({"text": DUTY, "wake_every_seconds": 3600})).await;
    assert!(next_start(&mut link, agent.conversation).await);
    link.start_session(agent.conversation, "acp-2").await;
    expect_round(&mut link, agent.conversation).await;
    end_turn(&server, &mut link, agent.conversation, "end_turn").await;

    let (status, _) = server.user.json(server.user.delete(&format!("/api/v1/assistants/{}/duty", agent.id))).await;
    assert_eq!(status, 204);
    let (status, body) = server.user.json(server.user.post(&format!("/api/v1/assistants/{}/prompt", agent.id)).json(&json!({"text": "Anything new?"}))).await;
    assert_eq!(status, 200, "{body}");

    assert!(!next_start(&mut link, agent.conversation).await);
}

async fn duty_refused_on(version: &str, os: &str) -> String {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", version).await;
    let agent = team_agent(&server, &mut link).await;
    sqlx::query("update nodes set os = $2 where id = $1").bind(link.id).bind(os).execute(&server.pool).await.unwrap();

    put_duty(&server, &agent, json!({"text": DUTY, "wake_every_seconds": 3600})).await;

    common::eventually("the round to be refused", || async { duty_of(&server, &agent).await["reason"].as_str().map(String::from) }).await
}

#[tokio::test]
async fn a_team_agent_is_not_started_unsandboxed_on_windows_macos_or_a_node_too_old_to_sandbox_it() {
    let windows = duty_refused_on(SANDBOXING_NODE, "windows").await;
    assert!(windows.contains("runs Windows, where Mycelium cannot yet sandbox a team agent"), "{windows}");

    let macos = duty_refused_on(SANDBOXING_NODE, "macos").await;
    assert!(macos.contains("runs macOS, where Mycelium cannot yet sandbox a team agent"), "{macos}");

    let outdated = duty_refused_on("0.34.169", "linux").await;
    assert!(outdated.contains("needs Mycelium v0.34.170 or newer to sandbox a team agent"), "{outdated}");
}

fn tool_text(result: &Value) -> String {
    result["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

#[tokio::test]
async fn a_submitted_result_links_its_branch_posts_its_write_up_and_is_ready_for_the_person() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    let harbour = project_on(&server, &link, "harbour", None).await;
    asleep_after_first_round(&server, &mut link, &agent, json!({"text": DUTY, "project_ids": [harbour]})).await;
    let stall = open_group_issue(&server, &agent, harbour, "Uploads stall on a flaky connection").await;
    let (status, crash) = server.user.json(server.user.post("/api/v1/group-issues").json(&json!({"group_id": stall["group_id"], "title": "Crash when a webhook has no body", "body": "Send an empty webhook.", "project_id": harbour}))).await;
    assert_eq!(status, 201, "{crash}");
    let submit = |arguments: Value| common::call_tool(&server, &agent.token, agent.conversation, "submit_result", arguments);

    let outside = submit(json!({"number": stall["number"], "branch": "main", "summary": "Tests pass", "write_up": "Retry with backoff."})).await;
    assert!(outside["isError"] == json!(true) && tool_text(&outside).contains("starts with scout/"), "{outside}");

    let patch = submit(json!({"number": stall["number"], "branch": "scout/212-upload-retry", "summary": "Tests pass, 3 files, +84 -12", "write_up": "## Change\nRetry with backoff in the upload queue.\n\n## Tests\n41 of 41 upload tests pass.\n\n## Directions considered\nRetrying in the client drops queued uploads."})).await;
    assert!(patch["isError"] != json!(true), "{patch}");
    let write_up = submit(json!({"number": crash["number"], "summary": "Write-up only: two directions, needs your call", "write_up": "Either reject an empty body or treat it as a ping."})).await;
    assert!(write_up["isError"] != json!(true), "{write_up}");

    let (status, issue) = server.user.json(server.user.get(&format!("/api/v1/group-issues/{}", stall["id"].as_str().unwrap()))).await;
    assert_eq!(status, 200, "{issue}");
    let entries = issue["entries"].as_array().unwrap();
    assert!(entries.iter().any(|entry| entry["kind"] == "comment" && entry["body"].as_str().unwrap().contains("41 of 41 upload tests pass")), "{issue}");
    assert!(entries.iter().any(|entry| entry["kind"] == "branch" && entry["to"] == "scout/212-upload-retry"), "{issue}");

    let (status, results) = server.user.json(server.user.get(&format!("/api/v1/assistants/{}/duty/results", agent.id))).await;
    assert_eq!(status, 200, "{results}");
    let found: Vec<(Value, Value, Value, Value, Value)> = results.as_array().unwrap().iter().map(|result| (result["number"].clone(), result["project"].clone(), result["branch"].clone(), result["state"].clone(), result["summary"].clone())).collect();
    assert_eq!(found, [
        (crash["number"].clone(), json!("harbour"), Value::Null, json!("write_up"), json!("Write-up only: two directions, needs your call")),
        (stall["number"].clone(), json!("harbour"), json!("scout/212-upload-retry"), json!("ready"), json!("Tests pass, 3 files, +84 -12")),
    ]);
}

#[tokio::test]
async fn only_a_team_agent_can_submit_a_result() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    let harbour = project_on(&server, &link, "harbour", None).await;
    let issue = open_group_issue(&server, &agent, harbour, "Uploads stall on a flaky connection").await;

    let refused = common::call_tool(&server, &agent.token, agent.conversation, "submit_result", json!({"number": issue["number"], "summary": "Tests pass", "write_up": "Retry with backoff."})).await;

    assert!(refused["isError"] == json!(true) && tool_text(&refused).contains("Only a team agent submits results"), "{refused}");
}

async fn submitted(server: &Server, link: &mut NodeLink, branch: Option<&str>) -> (TeamAgent, Value) {
    let agent = team_agent(server, link).await;
    let harbour = project_on(server, link, "harbour", None).await;
    asleep_after_first_round(server, link, &agent, json!({"text": DUTY, "project_ids": [harbour]})).await;
    let issue = open_group_issue(server, &agent, harbour, "Uploads stall on a flaky connection").await;
    let mut arguments = json!({"number": issue["number"], "summary": "Tests pass, 3 files, +84 -12", "write_up": "## Change\nRetry with backoff in the upload queue.\n\n## Tests\n41 of 41 upload tests pass."});

    if let Some(branch) = branch {
        arguments["branch"] = json!(branch);
    }

    let result = common::call_tool(server, &agent.token, agent.conversation, "submit_result", arguments).await;
    assert!(result["isError"] != json!(true), "{result}");

    (agent, issue)
}

#[tokio::test]
async fn picking_up_a_result_opens_a_workspace_on_its_branch_with_the_write_up_as_the_first_message() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let (agent, issue) = submitted(&server, &mut link, Some("scout/212-upload-retry")).await;
    let user = server.user.clone();
    let path = format!("/api/v1/assistants/{}/duty/results/{}/pick-up", agent.id, issue["id"].as_str().unwrap());
    let picking = tokio::spawn(async move { user.json(user.post(&path).json(&json!({"agent": "claude"}))).await });

    let (request_id, cwd, command) = next_matching(&mut link, |message| match message {
        ControlToNode::Git { request_id, cwd, command } => Some((*request_id, cwd.clone(), command.clone())),
        _ => None,
    })
    .await;
    assert_eq!((cwd.as_str(), command), ("/work/harbour", GitCommand::AddRemoteWorktree { branch: "scout/212-upload-retry".into() }));
    link.send(NodeToControl::GitResult { request_id, ok: true, output: json!({"path": "/work/harbour-worktrees/scout-212-upload-retry"}), error: None }).await;

    let (status, conversation) = picking.await.unwrap();
    assert_eq!(status, 201, "{conversation}");
    assert_eq!((conversation["cwd"].clone(), conversation["title"].clone()), (json!("/work/harbour-worktrees/scout-212-upload-retry"), json!(format!("#{} Uploads stall on a flaky connection", issue["number"]))));

    let picked: Uuid = conversation["id"].as_str().unwrap().parse().unwrap();
    link.start_session(picked, "acp-2").await;
    let prompt = next_prompt(&mut link, picked).await;
    assert!(prompt.contains("Patch scout prepared scout/212-upload-retry") && prompt.contains("41 of 41 upload tests pass"), "{prompt}");
}

#[tokio::test]
async fn a_write_up_without_a_branch_cannot_be_picked_up() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let (agent, issue) = submitted(&server, &mut link, None).await;

    let (status, refused) = server.user.json(server.user.post(&format!("/api/v1/assistants/{}/duty/results/{}/pick-up", agent.id, issue["id"].as_str().unwrap())).json(&json!({"agent": "claude"}))).await;

    assert_eq!((status, refused["error"].clone()), (409, json!("result_without_branch")), "{refused}");
}

#[tokio::test]
async fn when_main_moves_a_prepared_branch_is_retested_and_comes_back_ready_or_stale() {
    let repository = Repository::default();
    *repository.head.lock().unwrap() = "1111111aaaa".into();
    let github = serve_repository(&repository).await;
    let server = fast_server_for(&github).await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    let forge = connect_github(&server, &github).await;
    let harbour = project_on(&server, &link, "harbour", Some(forge)).await;
    asleep_after_first_round(&server, &mut link, &agent, json!({"text": DUTY, "project_ids": [harbour], "wake_on": []})).await;
    let issue = open_group_issue(&server, &agent, harbour, "Uploads stall on a flaky connection").await;
    let submit = |extra: Value| {
        let mut arguments = json!({"number": issue["number"], "branch": "scout/212-upload-retry", "summary": "Tests pass, 3 files, +84 -12", "write_up": "Retry with backoff."});
        arguments.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        common::call_tool(&server, &agent.token, agent.conversation, "submit_result", arguments)
    };
    let state_of_result = || async {
        let (_, results) = server.user.json(server.user.get(&format!("/api/v1/assistants/{}/duty/results", agent.id))).await;
        results[0]["state"].as_str().unwrap_or_default().to_string()
    };
    submit(json!({})).await;
    common::eventually("main's head to be seen", || async { sqlx::query_scalar::<_, Option<String>>("select head from duty_forge_marks").fetch_optional(&server.pool).await.unwrap().flatten() }).await;

    *repository.head.lock().unwrap() = "2222222bbbb".into();

    let round = expect_round(&mut link, agent.conversation).await;
    assert!(round.contains("scout/212-upload-retry") && round.contains("Rebase"), "{round}");
    assert_eq!(state_of_result().await, "retesting");

    let stale = submit(json!({"stale": true, "summary": "Rebase conflicts with main in upload.rs"})).await;
    assert!(stale["isError"] != json!(true), "{stale}");
    assert_eq!(state_of_result().await, "stale");

    submit(json!({})).await;
    assert_eq!(state_of_result().await, "ready");
}

async fn feed_messages(server: &Server) -> Vec<String> {
    let (_, feed) = server.user.json(server.user.get("/api/v1/inbox/feed")).await;

    feed["posts"].as_array().unwrap().iter().map(|post| post["message"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn a_digest_of_new_results_goes_to_the_feed_and_counts_only_what_changed_since_the_last_one() {
    let server = Server::start_with(|config| {
        config.scheduler_tick = Duration::from_millis(50);
        config.duty_digest_interval = Duration::ZERO;
    })
    .await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let (agent, _) = submitted(&server, &mut link, Some("scout/212-upload-retry")).await;

    let first = common::eventually("the first digest", || async { feed_messages(&server).await.into_iter().find(|message| message.contains("Patch scout")) }).await;
    assert_eq!(first, "Patch scout since its last digest: 1 ready for you.");

    let harbour: Uuid = sqlx::query_scalar("select id from projects where name = 'harbour'").fetch_one(&server.pool).await.unwrap();
    let group: Uuid = sqlx::query_scalar("select group_id from assistants where id = $1::uuid").bind(&agent.id).fetch_one(&server.pool).await.unwrap();
    let (_, crash) = server.user.json(server.user.post("/api/v1/group-issues").json(&json!({"group_id": group, "title": "Crash when a webhook has no body", "body": "Send an empty webhook.", "project_id": harbour}))).await;
    let write_up = common::call_tool(&server, &agent.token, agent.conversation, "submit_result", json!({"number": crash["number"], "summary": "Two directions, needs your call", "write_up": "Reject an empty body or treat it as a ping."})).await;
    assert!(write_up["isError"] != json!(true), "{crash} {write_up}");

    let second = common::eventually("the second digest", || async { feed_messages(&server).await.into_iter().find(|message| message.contains("Patch scout") && message.contains("write-up")) }).await;
    assert_eq!(second, "Patch scout since its last digest: 1 write-up.");
}

#[tokio::test]
async fn with_commenting_off_a_result_stays_off_the_issue_and_its_write_up_is_kept_for_ready_for_you() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    let harbour = project_on(&server, &link, "harbour", None).await;
    asleep_after_first_round(&server, &mut link, &agent, json!({"text": DUTY, "project_ids": [harbour], "comment_write_up": false})).await;
    let issue = open_group_issue(&server, &agent, harbour, "Uploads stall on a flaky connection").await;

    let result = common::call_tool(&server, &agent.token, agent.conversation, "submit_result", json!({"number": issue["number"], "branch": "scout/212-upload-retry", "summary": "Tests pass", "write_up": "Retry with backoff. 41 of 41 upload tests pass."})).await;
    assert!(result["isError"] != json!(true), "{result}");

    let (_, shown) = server.user.json(server.user.get(&format!("/api/v1/group-issues/{}", issue["id"].as_str().unwrap()))).await;
    let kinds: Vec<Value> = shown["entries"].as_array().unwrap().iter().map(|entry| entry["kind"].clone()).collect();
    assert!(!kinds.contains(&json!("comment")) && !kinds.contains(&json!("branch")), "{shown}");

    let (_, results) = server.user.json(server.user.get(&format!("/api/v1/assistants/{}/duty/results", agent.id))).await;
    assert_eq!((results[0]["write_up"].clone(), results[0]["state"].clone()), (json!("Retry with backoff. 41 of 41 upload tests pass."), json!("ready")), "{results}");
}

#[tokio::test]
async fn only_team_agents_that_post_a_digest_post_one() {
    let server = Server::start_with(|config| {
        config.scheduler_tick = Duration::from_millis(50);
        config.duty_digest_interval = Duration::ZERO;
    })
    .await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let quiet = team_agent(&server, &mut link).await;
    let (status, renamed) = server.user.json(server.user.patch(&format!("/api/v1/assistants/{}", quiet.id)).json(&json!({"name": "Quiet scout"}))).await;
    assert_eq!(status, 200, "{renamed}");
    let harbour = project_on(&server, &link, "harbour", None).await;
    asleep_after_first_round(&server, &mut link, &quiet, json!({"text": DUTY, "project_ids": [harbour], "post_digest": false})).await;
    let issue = open_group_issue(&server, &quiet, harbour, "Uploads stall on a flaky connection").await;
    common::call_tool(&server, &quiet.token, quiet.conversation, "submit_result", json!({"number": issue["number"], "branch": "scout/212-upload-retry", "summary": "Tests pass", "write_up": "Retry with backoff."})).await;

    let loud = team_agent(&server, &mut link).await;
    sqlx::query("update assistants set group_id = (select group_id from assistants where id = $1::uuid) where id = $2::uuid").bind(&quiet.id).bind(&loud.id).execute(&server.pool).await.unwrap();
    asleep_after_first_round(&server, &mut link, &loud, json!({"text": DUTY, "project_ids": [harbour]})).await;
    common::call_tool(&server, &loud.token, loud.conversation, "submit_result", json!({"number": issue["number"], "branch": "scout/212-upload-retry", "summary": "Tests pass", "write_up": "Retry with backoff."})).await;

    common::eventually("the digest of the agent that posts one", || async { feed_messages(&server).await.into_iter().find(|message| message.starts_with("Patch scout")) }).await;
    assert!(!feed_messages(&server).await.iter().any(|message| message.starts_with("Quiet scout")));
}

struct FakeOutline {
    documents: std::sync::Mutex<Vec<Value>>,
    writes: std::sync::Mutex<Vec<Value>>,
}

async fn outline_mcp(axum::Json(body): axum::Json<Value>) -> axum::response::Response {
    use axum::response::IntoResponse;

    if body.get("id").is_none() {
        return axum::http::StatusCode::ACCEPTED.into_response();
    }

    let result = match body["method"].as_str().unwrap_or_default() {
        "initialize" => json!({"protocolVersion": "2025-11-25", "capabilities": {"tools": {}}, "serverInfo": {"name": "outline", "version": "1"}}),
        "tools/list" => json!({"tools": [{"name": "list_collections", "description": "List collections", "inputSchema": {"type": "object"}}, {"name": "list_collection_documents", "description": "List a collection's documents", "inputSchema": {"type": "object"}}, {"name": "search", "description": "Search", "inputSchema": {"type": "object"}}]}),
        _ => return axum::http::StatusCode::NOT_FOUND.into_response(),
    };

    axum::Json(json!({"jsonrpc": "2.0", "id": body["id"], "result": result})).into_response()
}

async fn outline_api(axum::extract::State(fake): axum::extract::State<std::sync::Arc<FakeOutline>>, axum::extract::Path(action): axum::extract::Path<String>, axum::Json(body): axum::Json<Value>) -> axum::Json<Value> {
    let data = match action.as_str() {
        "collections.list" => json!([{"id": "col-handbook", "name": "Handbook"}, {"id": "col-agents", "name": "Agents"}, {"id": "col-empty", "name": "Engineering"}]),
        "documents.list" => {
            let documents = fake.documents.lock().unwrap();
            let listed: Vec<&Value> = match (body["collectionId"].as_str(), body["parentDocumentId"].as_str()) {
                (_, Some(parent)) => documents.iter().filter(|document| document["parentDocumentId"] == parent).collect(),
                (Some(collection), None) => documents.iter().filter(|document| document["collectionId"] == collection).collect(),
                _ => Vec::new(),
            };

            json!(listed)
        }
        "documents.create" => {
            let mut documents = fake.documents.lock().unwrap();
            let created = json!({"id": format!("doc-{}", documents.len() + 1), "title": body["title"], "text": body["text"], "collectionId": body["collectionId"], "parentDocumentId": body.get("parentDocumentId").cloned().unwrap_or(Value::Null)});
            documents.push(created.clone());
            fake.writes.lock().unwrap().push(body);

            created
        }
        _ => json!([]),
    };

    axum::Json(json!({"data": data}))
}

const SCOUT_ROLE: &str = "Prepares a tested patch and a write-up for open issues.\n\n## Duty\n\nPrepare a tested patch and a short write-up for every open issue.\n\n## Defaults\n\n- Wake on: issue, push\n- Every: 2 h\n- Five-hour limit: 40%\n- Weekly limit: 60%\n- Tokens a day: 2M\n- Branch prefix: scout/\n- Daily digest: no";

impl FakeOutline {
    fn set_scout(&self, text: &str) {
        let mut documents = self.documents.lock().unwrap();
        let scout = documents.iter_mut().find(|document| document["id"] == "doc-scout").unwrap();
        scout["text"] = json!(text);
    }
}

async fn add_outline(server: &Server, name: &str) -> (std::sync::Arc<FakeOutline>, String) {
    add_outline_as(server, name, "outline").await
}

async fn add_outline_as(server: &Server, name: &str, kind: &str) -> (std::sync::Arc<FakeOutline>, String) {
    let fake = std::sync::Arc::new(FakeOutline {
        documents: std::sync::Mutex::new(vec![
            json!({"id": "doc-slop", "title": "SLOP.md", "collectionId": "col-agents", "parentDocumentId": null, "text": "House rules."}),
            json!({"id": "doc-team", "title": "Team", "collectionId": "col-agents", "parentDocumentId": null, "text": ""}),
            json!({"id": "doc-scout", "title": "Patch scout", "collectionId": "col-agents", "parentDocumentId": "doc-team", "text": SCOUT_ROLE}),
            json!({"id": "doc-gardener", "title": "Gardener", "collectionId": "col-agents", "parentDocumentId": "doc-team", "text": "Tests dependency upgrades and fixes what they break.\n\n## Duty\n\nUpgrade one dependency at a time and fix what breaks."}),
        ]),
        writes: std::sync::Mutex::new(Vec::new()),
    });
    let base = common::serve(axum::Router::new().route("/mcp", axum::routing::post(outline_mcp)).route("/api/{action}", axum::routing::post(outline_api)).with_state(fake.clone())).await;
    let (status, added) = server.user.json(server.user.post("/api/v1/chat-tool-servers").json(&json!({"name": name, "kind": kind, "url": if kind == "mcp" { format!("{base}/mcp") } else { base }, "bearer_token": "outline-key-1234"}))).await;
    assert_eq!(status, 201, "{added}");

    (fake, added["id"].as_str().unwrap().to_string())
}

async fn with_outline(server: &Server) -> std::sync::Arc<FakeOutline> {
    let (fake, id) = add_outline(server, "Docs").await;
    roles_live_in(server, &id, "col-agents").await;

    fake
}

async fn roles_live_in(server: &Server, integration: &str, collection: &str) {
    let (status, location) = server.user.json(server.user.put("/api/v1/team-roles/location").json(&json!({"integration_id": integration, "collection_id": collection}))).await;
    assert_eq!(status, 200, "{location}");
}

#[tokio::test]
async fn team_roles_are_the_documents_under_team_in_the_chosen_collection_with_their_defaults() {
    let server = Server::start().await;
    with_outline(&server).await;

    let (status, roles) = server.user.json(server.user.get("/api/v1/team-roles")).await;

    assert_eq!(status, 200, "{roles}");
    assert_eq!(roles, json!([
        {"name": "Patch scout", "path": "Agents/Team/Patch scout", "description": "Prepares a tested patch and a write-up for open issues.", "duty": "Prepare a tested patch and a short write-up for every open issue.", "wake_on": ["issue", "push"], "wake_every_seconds": 7200, "five_hour_limit": 40.0, "weekly_limit": 60.0, "daily_token_cap": 2000000, "branch_prefix": "scout/", "comment_write_up": null, "post_digest": false},
        {"name": "Gardener", "path": "Agents/Team/Gardener", "description": "Tests dependency upgrades and fixes what they break.", "duty": "Upgrade one dependency at a time and fix what breaks.", "wake_on": null, "wake_every_seconds": null, "five_hour_limit": null, "weekly_limit": null, "daily_token_cap": null, "branch_prefix": null, "comment_write_up": null, "post_digest": null}
    ]));
}

#[tokio::test]
async fn every_outline_account_is_offered_for_team_roles_even_when_it_is_limited_to_chosen_groups() {
    let server = Server::start().await;
    let mut ids = Vec::new();

    for (name, group_name) in [("Personal docs", "personal"), ("Work docs", "work"), ("Lab docs", "lab")] {
        let (_, id) = add_outline(&server, name).await;
        let (_, group) = server.user.json(server.user.post("/api/v1/groups").json(&json!({"name": group_name}))).await;
        sqlx::query("update chat_tool_servers set groups_chosen = true where id = $1::uuid").bind(&id).execute(&server.pool).await.unwrap();
        sqlx::query("insert into integration_groups (server_id, group_id) values ($1::uuid, $2::uuid)").bind(&id).bind(group["id"].as_str().unwrap()).execute(&server.pool).await.unwrap();
        ids.push(id);
    }

    let (status, outlines) = server.user.json(server.user.get("/api/v1/team-roles/outlines")).await;
    assert_eq!(status, 200, "{outlines}");
    assert_eq!(outlines, json!([{"id": ids[0], "name": "Personal docs"}, {"id": ids[1], "name": "Work docs"}, {"id": ids[2], "name": "Lab docs"}]));

    let (status, collections) = server.user.json(server.user.get(&format!("/api/v1/team-roles/outlines/{}/collections", ids[1]))).await;
    assert_eq!(status, 200, "{collections}");
    assert_eq!(collections[1], json!({"id": "col-agents", "name": "Agents"}));
}

#[tokio::test]
async fn an_outline_added_as_a_plain_mcp_server_is_offered_and_its_roles_are_read() {
    let server = Server::start().await;
    let (_, id) = add_outline_as(&server, "Wiki", "mcp").await;

    let (status, outlines) = server.user.json(server.user.get("/api/v1/team-roles/outlines")).await;
    assert_eq!(status, 200, "{outlines}");
    assert_eq!(outlines, json!([{"id": id, "name": "Wiki"}]));

    roles_live_in(&server, &id, "col-agents").await;
    let (status, roles) = server.user.json(server.user.get("/api/v1/team-roles")).await;
    assert_eq!(status, 200, "{roles}");
    assert_eq!(roles.as_array().unwrap().iter().map(|role| role["name"].clone()).collect::<Vec<_>>(), vec![json!("Patch scout"), json!("Gardener")]);
}

#[tokio::test]
async fn until_a_collection_is_chosen_there_are_no_team_roles_and_the_error_says_where_to_choose_one() {
    let server = Server::start().await;
    add_outline(&server, "Docs").await;

    let (status, refused) = server.user.json(server.user.get("/api/v1/team-roles")).await;

    assert_eq!((status, refused["error"].clone()), (409, json!("roles_location_unset")), "{refused}");
    assert!(refused["message"].as_str().unwrap().contains("Settings, Team"), "{refused}");
}

#[tokio::test]
async fn nothing_is_written_to_outline_until_the_base_roles_are_added_and_then_only_to_the_chosen_collection() {
    let server = Server::start().await;
    let (fake, id) = add_outline(&server, "Docs").await;
    server.user.json(server.user.get("/api/v1/team-roles/outlines")).await;
    server.user.json(server.user.get(&format!("/api/v1/team-roles/outlines/{id}/collections"))).await;
    roles_live_in(&server, &id, "col-empty").await;

    let (status, roles) = server.user.json(server.user.get("/api/v1/team-roles")).await;
    assert_eq!((status, roles), (200, json!([])));
    assert_eq!(fake.writes.lock().unwrap().len(), 0);

    let (status, roles) = server.user.json(server.user.post("/api/v1/team-roles/base")).await;

    assert_eq!(status, 200, "{roles}");
    let names: Vec<&str> = roles.as_array().unwrap().iter().map(|role| role["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Patch scout", "Gardener", "Scribe", "Flake hunter"]);
    assert_eq!(roles[0]["path"], "Engineering/Team/Patch scout");
    let writes = fake.writes.lock().unwrap().clone();
    assert_eq!(writes.len(), 5, "{writes:?}");
    assert!(writes.iter().all(|write| write["collectionId"] == "col-empty"), "{writes:?}");
    assert_eq!(fake.documents.lock().unwrap().iter().filter(|document| document["collectionId"] == "col-agents").count(), 4);
}

#[tokio::test]
async fn each_round_reads_the_role_afresh_so_a_change_in_outline_applies_at_the_next_round() {
    let server = fast_server().await;
    let fake = with_outline(&server).await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    put_duty(&server, &agent, json!({"text": DUTY, "role": "Patch scout", "wake_every_seconds": 3600})).await;
    let first = expect_round(&mut link, agent.conversation).await;
    assert!(first.contains("Prepare a tested patch and a short write-up for every open issue."), "{first}");

    fake.set_scout(&SCOUT_ROLE.replace("every open issue", "every open issue labelled bug"));
    end_turn(&server, &mut link, agent.conversation, "end_turn").await;
    duty_reaches(&server, &agent, "sleeping").await;
    wake_now(&server, &agent).await;

    let second = expect_round(&mut link, agent.conversation).await;
    assert!(second.contains("every open issue labelled bug"), "{second}");
}

#[tokio::test]
async fn a_team_agent_lists_with_its_duty_state_and_the_step_it_is_on_so_the_sidebar_can_show_it() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    let mut stream = server.user.stream().await;

    put_duty(&server, &agent, json!({"text": DUTY})).await;
    expect_round(&mut link, agent.conversation).await;
    duty_reaches(&server, &agent, "working").await;
    let plan = json!({"update": {"sessionUpdate": "plan", "entries": [
        {"content": "Read the issues in harbour", "status": "completed", "priority": "medium"},
        {"content": "Testing ui-kit 0.32 on harbour", "status": "in_progress", "priority": "medium"},
    ]}});
    let seq = server.events(agent.conversation).await.iter().filter_map(|event| event["seq"].as_i64()).max().unwrap_or(0) + 1;
    link.send(NodeToControl::AcpUpdate { conversation_id: agent.conversation, seq, update: plan }).await;
    link.barrier(agent.conversation, seq + 1).await;

    let watching = async {
        loop {
            if let StreamMessage::Assistant(assistant) = stream.next().await
                && let Some(duty) = assistant.duty.filter(|duty| duty.activity.as_deref() == Some("Testing ui-kit 0.32 on harbour"))
            {
                break duty;
            }
        }
    };
    let published = tokio::time::timeout(Duration::from_secs(20), watching).await.expect("the team agent is published with the step it is on");
    assert_eq!(published.state, "working");
    let (status, listed) = server.user.json(server.user.get("/api/v1/assistants")).await;
    assert_eq!(status, 200, "{listed}");
    let listed = listed.as_array().unwrap().iter().find(|assistant| assistant["id"] == agent.id.as_str()).unwrap().clone();
    assert_eq!(listed["duty"]["activity"], "Testing ui-kit 0.32 on harbour", "{listed}");

    end_turn(&server, &mut link, agent.conversation, "end_turn").await;
    duty_reaches(&server, &agent, "sleeping").await;
    let (_, listed) = server.user.json(server.user.get("/api/v1/assistants")).await;
    let listed = listed.as_array().unwrap().iter().find(|assistant| assistant["id"] == agent.id.as_str()).unwrap().clone();
    assert_eq!((listed["duty"]["state"].as_str(), listed["duty"]["activity"].is_null(), listed["duty"]["sleep_until"].is_string()), (Some("sleeping"), true, true), "{listed}");

    let (_, plain) = server.user.json(server.user.post("/api/v1/assistants").json(&json!({"name": "Archivist"}))).await;
    assert!(plain.get("duty").is_none(), "{plain}");
}
