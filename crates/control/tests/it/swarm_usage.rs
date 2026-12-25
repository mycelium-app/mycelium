use crate::common::{NodeLink, Server, call_tool, next_matching};
use crate::continue_elsewhere::{report_accounts, with_usage};
use crate::group_connections::group;
use mycelium_proto::conversation::{AgentId, LoginInfo, UsageWindow};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use mycelium_proto::stream::StreamMessage;
use serde_json::{Value, json};
use uuid::Uuid;

struct Swarm {
    server: Server,
    link: NodeLink,
    slop: Uuid,
    infrastructure: Uuid,
    manager: Uuid,
}

fn windows(five_hour: f64, weekly: f64) -> Vec<UsageWindow> {
    let window = |name: &str, used_percent: f64| UsageWindow { name: name.into(), used_percent, resets_at: Some(chrono::Utc::now() + chrono::Duration::hours(2)), rate_per_hour: None, runs_out_at: None };

    vec![window("five_hour", five_hour), window("seven_day", weekly)]
}

fn account(agent: AgentId, name: &str, five_hour: f64, weekly: f64) -> LoginInfo {
    LoginInfo { agent, windows: windows(five_hour, weekly), usage_read_at: Some(chrono::Utc::now()), ..with_usage(name, 100 - five_hour as u8) }
}

async fn working_conversation(server: &Server, link: &mut NodeLink, title: &str, folder: &str) -> Uuid {
    let id = server.create_conversation(link.id, Some("Plan the release")).await.id;
    next_matching(link, |message| matches!(message, ControlToNode::StartSession { conversation_id, .. } if *conversation_id == id).then_some(())).await;
    link.start_session(id, &format!("acp-{id}")).await;
    next_matching(link, |message| matches!(message, ControlToNode::Prompt { conversation_id, .. } if *conversation_id == id).then_some(())).await;
    sqlx::query("update conversations set title = $2, cwd = $3 where id = $1").bind(id).bind(title).bind(folder).execute(&server.pool).await.unwrap();

    id
}

impl Swarm {
    async fn on(server: Server) -> Swarm {
        let mut link = server.online_node_as("willow", "v0.11.0").await;
        let slop = group(&server, "Slop", "/work/slop").await;
        let infrastructure = group(&server, "Infrastructure", "/work/infrastructure").await;
        let manager = working_conversation(&server, &mut link, "Manage the release", "/work/slop/manager").await;

        Swarm { server, link, slop, infrastructure, manager }
    }

    async fn start() -> Swarm {
        Swarm::on(Server::start().await).await
    }

    async fn agent(&mut self, title: &str, folder: &str) -> Uuid {
        let id = working_conversation(&self.server, &mut self.link, title, folder).await;
        sqlx::query("update conversations set managed_by = $2 where id = $1").bind(id).bind(self.manager).execute(&self.server.pool).await.unwrap();

        id
    }

    async fn runs_on(&self, conversation: Uuid, agent: &str, account: &str, model: &str) {
        sqlx::query("update conversations set agent = $2, account = $3, model = $4 where id = $1").bind(conversation).bind(agent).bind(account).bind(model).execute(&self.server.pool).await.unwrap();
    }

    async fn used(&self, conversation: Uuid, minutes_ago: i32, tokens: i64) {
        sqlx::query(
            "insert into usage_turns (conversation_id, owner, node_id, agent, ended_at, day, reported, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, cost_usd)
             select id, owner, node_id, agent, now() - make_interval(mins => $2), ((now() - make_interval(mins => $2)) at time zone 'utc')::date, true, $3 - 3, 1, 1, 1, 0.5 from conversations where id = $1",
        )
        .bind(conversation)
        .bind(minutes_ago)
        .bind(tokens)
        .execute(&self.server.pool)
        .await
        .unwrap();
    }

    async fn turn_started(&self, conversation: Uuid, minutes_ago: i32) {
        sqlx::query("update events set created_at = now() - make_interval(mins => $2) where conversation_id = $1").bind(conversation).bind(minutes_ago).execute(&self.server.pool).await.unwrap();
    }

    async fn usage(&self, query: &str) -> Value {
        let (status, usage) = self.server.user.json(self.server.user.get(&format!("/api/v1/swarm/usage{query}"))).await;
        assert_eq!(status, 200, "{usage}");

        usage
    }

    async fn row(&self, conversation: Uuid) -> Value {
        let usage = self.usage("").await;

        usage["rows"].as_array().unwrap().iter().find(|row| row["conversation_id"] == json!(conversation)).unwrap_or_else(|| panic!("{conversation} is missing from {usage}")).clone()
    }

    async fn call(&self, conversation: Uuid, tool: &str, arguments: Value) -> Value {
        call_tool(&self.server, &self.link.token, conversation, tool, arguments).await
    }
}

fn ids(usage: &Value) -> Vec<Value> {
    usage["rows"].as_array().unwrap().iter().map(|row| row["conversation_id"].clone()).collect()
}

#[tokio::test]
async fn swarm_usage_sums_each_agents_reported_turns_over_five_minutes_an_hour_and_a_day() {
    let mut swarm = Swarm::start().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    let triage = swarm.agent("Triage atlas", "/work/slop/atlas").await;
    swarm.used(billing, 1, 1_000).await;
    swarm.used(billing, 30, 20_000).await;
    swarm.used(billing, 600, 300_000).await;
    swarm.used(billing, 1_500, 4_000_000).await;
    swarm.used(triage, 10, 70).await;

    let row = swarm.row(billing).await;

    assert_eq!((row["tokens_5m"].clone(), row["tokens_1h"].clone(), row["tokens_24h"].clone()), (json!(1_000), json!(21_000), json!(321_000)));
    assert_eq!(row["cost_24h"], json!(1.5));
    assert_eq!(row["name"], "Fix billing export");
    assert_eq!(row["kind"], "agent");
    assert_eq!(row["agent_id"], json!(billing));
    assert_eq!(row["state"], "running");
    assert_eq!(row["commits_1h"], Value::Null);
    assert_eq!(swarm.row(triage).await["tokens_1h"], json!(70));
}

#[tokio::test]
async fn swarm_usage_lists_only_managed_conversations_and_assistants_and_a_group_narrows_it() {
    let mut swarm = Swarm::start().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    let certificates = swarm.agent("Rotate certificates", "/work/infrastructure/certificates").await;
    let flagged = swarm.agent("Ask about the invoice", "/work/slop/invoice").await;
    sqlx::query("update conversations set flagged_at = now() where id = $1").bind(flagged).execute(&swarm.server.pool).await.unwrap();

    let everything = ids(&swarm.usage("").await);
    let infrastructure = swarm.usage(&format!("?group={}", swarm.infrastructure)).await;

    assert!(everything.contains(&json!(billing)) && everything.contains(&json!(certificates)), "{everything:?}");
    assert!(!everything.contains(&json!(flagged)) && !everything.contains(&json!(swarm.manager)), "{everything:?}");
    assert_eq!(ids(&infrastructure), [json!(certificates)]);
    assert_eq!(infrastructure["rows"][0]["group_id"], json!(swarm.infrastructure));
}

#[tokio::test]
async fn swarm_usage_shows_how_long_a_turn_has_run_and_nothing_once_it_ends() {
    let mut swarm = Swarm::start().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    swarm.turn_started(billing, 7).await;

    let running = swarm.row(billing).await["turn_seconds"].as_i64().unwrap();
    assert!((420..440).contains(&running), "{running}");

    let mut stream = swarm.server.user.stream().await;
    swarm.link.send(NodeToControl::TurnEnd { conversation_id: billing, seq: 3, stop_reason: "end_turn".into(), usage: Some(json!({"inputTokens": 40, "outputTokens": 2})) }).await;
    stream.until(|message| matches!(message, StreamMessage::SwarmUsageChanged).then_some(())).await;

    let ended = swarm.row(billing).await;
    assert_eq!((ended["turn_seconds"].clone(), ended["state"].clone(), ended["tokens_5m"].clone()), (Value::Null, json!("idle"), json!(42)));
}

#[tokio::test]
async fn swarm_usage_names_each_runner_by_its_account_and_lists_every_accounts_windows() {
    let mut swarm = Swarm::start().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    report_accounts(&swarm.server, &mut swarm.link, vec![account(AgentId::Claude, "work@example.com", 64.0, 31.0)]).await;
    report_accounts(&swarm.server, &mut swarm.link, vec![account(AgentId::Claude, "work@example.com", 64.0, 31.0), account(AgentId::Claude, "backup@example.com", 12.0, 5.0), account(AgentId::Codex, "alex@example.org", 40.0, 20.0)]).await;
    crate::common::eventually("every account's windows", || async { (swarm.usage("").await["windows"].as_array().unwrap().len() == 3).then_some(()) }).await;
    swarm.runs_on(billing, "claude", "backup@example.com", "claude-opus-5-6").await;

    let usage = swarm.usage("").await;

    assert_eq!(
        usage["windows"],
        json!([
            {"label": "Claude 1", "agent": "claude", "account": "work@example.com", "five_hour_percent": 64.0, "weekly_percent": 31.0},
            {"label": "Claude 2", "agent": "claude", "account": "backup@example.com", "five_hour_percent": 12.0, "weekly_percent": 5.0},
            {"label": "Codex", "agent": "codex", "account": "alex@example.org", "five_hour_percent": 40.0, "weekly_percent": 20.0},
        ])
    );
    assert_eq!(swarm.row(billing).await["runner"], json!({"agent": "claude", "account": "backup@example.com", "model": "claude-opus-5-6", "label": "Claude 2 · Opus 5.6"}));
}
