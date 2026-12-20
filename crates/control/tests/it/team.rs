use crate::assistants::create;
use crate::common::{self, NodeLink, Server, next_matching};
use crate::continue_elsewhere::allow_any_model_on;
use mycelium_proto::conversation::{AgentId, LoginInfo, LoginState, UsageWindow};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

const DUTY: &str = "Prepare patches for open issues";

struct TeamAgent {
    id: String,
    conversation: Uuid,
}

async fn fast_server() -> Server {
    Server::start_with(|config| config.scheduler_tick = Duration::from_millis(50)).await
}

async fn team_agent(server: &Server, link: &mut NodeLink) -> TeamAgent {
    allow_any_model_on(server, link).await;
    let assistant = create(&server.user, json!({"name": "Patch scout", "instructions": "Prepare patches."})).await;
    let id = assistant["id"].as_str().unwrap().to_string();
    let (status, started) = server.user.json(server.user.post(&format!("/api/v1/assistants/{id}/prompt")).json(&json!({"text": "Get ready", "model": {"agent": "claude"}, "node_id": link.id}))).await;
    assert_eq!(status, 200, "{started}");

    let conversation: Uuid = started["id"].as_str().unwrap().parse().unwrap();
    next_matching(link, |message| matches!(message, ControlToNode::StartSession { .. }).then_some(())).await;
    link.start_session(conversation, "acp-1").await;
    next_prompt(link, conversation).await;
    end_turn(server, link, conversation, "end_turn").await;

    TeamAgent { id, conversation }
}

async fn end_turn(server: &Server, link: &mut NodeLink, conversation: Uuid, stop_reason: &str) {
    let seq = server.events(conversation).await.iter().filter_map(|event| event["seq"].as_i64()).max().unwrap_or(0) + 1;
    link.send(NodeToControl::TurnEnd { conversation_id: conversation, seq, stop_reason: stop_reason.into(), usage: None }).await;
    link.barrier(conversation, seq + 1).await;
}

async fn next_prompt(link: &mut NodeLink, conversation: Uuid) -> String {
    next_matching(link, |message| match message {
        ControlToNode::Prompt { conversation_id, text, .. } if *conversation_id == conversation => Some(text.clone()),
        _ => None,
    })
    .await
}

async fn put_duty(server: &Server, agent: &TeamAgent, body: Value) -> Value {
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

async fn report_windows(link: &mut NodeLink, five_hour: f64, weekly: f64) {
    let window = |name: &str, used: f64| UsageWindow { name: name.into(), used_percent: used, resets_at: None, rate_per_hour: None, runs_out_at: None };
    let login = LoginInfo { managed: false, plan: None, usage_note: None, agent: AgentId::Claude, account: Some("sam@example.com".into()), method: "token".into(), state: LoginState::SignedIn, usage_left: None, windows: vec![window("five_hour", five_hour), window("seven_day", weekly)], usage_read_at: Some(chrono::Utc::now()), reset_credits: None, out_of_credits: None };
    link.send(NodeToControl::Logins { logins: vec![login] }).await;
}

#[tokio::test]
async fn a_duty_starts_a_round_then_sleeps_until_its_timer_and_wakes_for_the_next_round() {
    let server = fast_server().await;
    let mut link = server.online_node("laptop").await;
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
async fn interrupting_a_round_ends_only_that_round_and_the_duty_sleeps_until_the_next() {
    let server = fast_server().await;
    let mut link = server.online_node("laptop").await;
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
    let mut link = server.online_node("laptop").await;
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
    let mut link = server.online_node("laptop").await;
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
    let mut link = server.online_node("laptop").await;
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
    let mut link = server.online_node("laptop").await;
    let agent = team_agent(&server, &mut link).await;
    report_windows(&mut link, 10.0, 71.0).await;

    put_duty(&server, &agent, json!({"text": DUTY})).await;

    let waiting = duty_reaches(&server, &agent, "waiting_for_quota").await;
    assert_eq!(waiting["reason"], "Weekly window at 71%, over this duty's limit of 70%.");
}

#[tokio::test]
async fn a_duty_stops_starting_rounds_once_the_days_tokens_reach_its_cap() {
    let server = fast_server().await;
    let mut link = server.online_node("laptop").await;
    let agent = team_agent(&server, &mut link).await;
    sqlx::query("insert into usage_turns (conversation_id, owner, node_id, agent, day, input_tokens) select id, owner, node_id, agent, (now() at time zone 'utc')::date, 1200 from conversations where id = $1").bind(agent.conversation).execute(&server.pool).await.unwrap();

    put_duty(&server, &agent, json!({"text": DUTY, "daily_token_cap": 1000})).await;

    let waiting = duty_reaches(&server, &agent, "waiting_for_quota").await;
    assert_eq!(waiting["reason"], "1,200 tokens used today, over this duty's daily cap of 1,000.");
    assert_eq!(duty_of(&server, &agent).await["tokens_today"], json!(1200));
}
