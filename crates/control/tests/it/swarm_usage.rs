use crate::common::{NodeLink, Server, call_tool, next_matching};
use crate::continue_elsewhere::{report_accounts, with_usage};
use crate::group_connections::group;
use chrono::{DateTime, Utc};
use mycelium_proto::conversation::{AgentId, LoginInfo, UsageWindow};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use mycelium_proto::stream::StreamMessage;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicI64, Ordering};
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

pub(crate) fn account(agent: AgentId, name: &str, five_hour: f64, weekly: f64) -> LoginInfo {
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
        Swarm::on_node(server, "v0.11.0").await
    }

    async fn on_node(server: Server, version: &str) -> Swarm {
        let mut link = server.online_node_as("willow", version).await;
        let slop = group(&server, "Slop", "/work/slop").await;
        let infrastructure = group(&server, "Infrastructure", "/work/infrastructure").await;
        sqlx::query("update groups set in_swarm = true where builtin_key is null").execute(&server.pool).await.unwrap();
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

    async fn used(&self, conversation: Uuid, minutes_ago: i64, tokens: i64) {
        self.used_at(conversation, chrono::Utc::now() - chrono::Duration::minutes(minutes_ago), tokens).await;
    }

    async fn used_at(&self, conversation: Uuid, ended_at: DateTime<Utc>, tokens: i64) {
        sqlx::query(
            "insert into usage_turns (conversation_id, owner, node_id, agent, ended_at, day, reported, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, cost_usd)
             select id, owner, node_id, agent, $2, ($2 at time zone 'utc')::date, true, $3 - 3, 1, 1, 1, 0.5 from conversations where id = $1",
        )
        .bind(conversation)
        .bind(ended_at)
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
async fn swarm_usage_gives_the_output_tokens_an_agent_wrote_in_the_last_minute_while_its_turn_runs() {
    use base64::Engine;
    let mut swarm = Swarm::start().await;
    let line = |seconds_ago: i64, message: &str, output: i64| format!("{}\n", json!({"timestamp": (Utc::now() - chrono::Duration::seconds(seconds_ago)).to_rfc3339(), "type": "assistant", "message": {"id": message, "usage": {"input_tokens": 90_000, "output_tokens": output}}}));
    let count = |seconds_ago: i64, total: i64, output: i64| format!("{}\n", json!({"timestamp": (Utc::now() - chrono::Duration::seconds(seconds_ago)).to_rfc3339(), "type": "event_msg", "payload": {"type": "token_count", "info": {"total_token_usage": {"total_tokens": total}, "last_token_usage": {"total_tokens": total, "output_tokens": output}}}}));
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    let triage = swarm.agent("Triage atlas", "/work/slop/atlas").await;
    let quiet = swarm.agent("Tidy orion", "/work/slop/orion").await;
    let (claude, codex) = (Uuid::new_v4(), Uuid::new_v4());
    let transcripts = [
        (billing, claude, format!(".claude/projects/-work-slop-billing/{claude}.jsonl"), [line(90, "m1", 5_000), line(20, "m2", 40), line(19, "m2", 1_000), line(5, "m3", 240)].concat()),
        (triage, codex, format!(".codex/sessions/2026/12/25/rollout-2026-12-25T10-00-00-{codex}.jsonl"), [count(10, 9_000, 300), count(9, 9_000, 300), count(4, 9_500, 50)].concat()),
    ];

    for (conversation, session, path, text) in transcripts {
        sqlx::query("update conversations set acp_session_id = $2 where id = $1").bind(conversation).bind(session.to_string()).execute(&swarm.server.pool).await.unwrap();
        swarm.link.send(NodeToControl::Transcript { path, offset: 0, data: base64::engine::general_purpose::STANDARD.encode(&text), size: Some(text.len() as i64) }).await;
        swarm.link.barrier(conversation, 20).await;
    }

    assert_eq!(swarm.row(billing).await["tokens_per_minute"], 1_240);
    assert_eq!(swarm.row(triage).await["tokens_per_minute"], 350);
    assert_eq!(swarm.row(quiet).await["tokens_per_minute"], 0);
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

fn flags(row: &Value) -> Vec<(String, String)> {
    row["flags"].as_array().unwrap().iter().map(|flag| (flag["kind"].as_str().unwrap().to_string(), flag["text"].as_str().unwrap().to_string())).collect()
}

fn flagged(kind: &str, text: &str) -> (String, String) {
    (kind.to_string(), text.to_string())
}

impl Swarm {
    async fn update(&mut self, conversation: Uuid, seq: i64, update: Value) {
        self.link.send(NodeToControl::AcpUpdate { conversation_id: conversation, seq, update: json!({"update": update}) }).await;
        crate::common::eventually("the update to be stored", || async {
            let stored: bool = sqlx::query_scalar("select exists (select 1 from events where conversation_id = $1 and node_seq = $2)").bind(conversation).bind(seq).fetch_one(&self.server.pool).await.unwrap();

            stored.then_some(())
        })
        .await;
    }

    async fn ran(&mut self, conversation: Uuid, seq: i64, command: &str) {
        self.update(conversation, seq, json!({"sessionUpdate": "tool_call", "toolCallId": format!("run-{seq}"), "title": "Run a command", "kind": "execute", "status": "completed", "rawInput": {"command": command}})).await;
    }

    async fn failed(&mut self, conversation: Uuid, seq: i64, error: &str) {
        self.update(conversation, seq, json!({"sessionUpdate": "tool_call_update", "toolCallId": format!("call-{seq}"), "status": "failed", "content": [{"type": "content", "content": {"type": "text", "text": error}}]})).await;
    }
}

#[tokio::test]
async fn a_turn_over_thirty_minutes_without_a_commit_is_flagged_until_the_agent_commits() {
    let mut swarm = Swarm::start().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    swarm.turn_started(billing, 29).await;
    assert_eq!(flags(&swarm.row(billing).await), []);

    swarm.turn_started(billing, 42).await;
    assert_eq!(flags(&swarm.row(billing).await), [flagged("long_turn", "No commit in 42 min")]);

    swarm.ran(billing, 3, "git add src && git commit -m 'Fix the export'").await;
    assert_eq!(flags(&swarm.row(billing).await), []);
}

#[tokio::test]
async fn the_same_tool_error_three_times_in_a_turn_is_flagged() {
    let mut swarm = Swarm::start().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    swarm.failed(billing, 3, "No such file: export.csv").await;
    swarm.failed(billing, 4, "No such file: export.csv").await;
    swarm.failed(billing, 5, "Permission denied").await;
    assert_eq!(flags(&swarm.row(billing).await), []);

    swarm.failed(billing, 6, "No such file: export.csv").await;

    assert_eq!(flags(&swarm.row(billing).await), [flagged("repeated_error", "Same tool error 3 times")]);
}

#[tokio::test]
async fn an_agent_that_uses_many_tokens_and_changes_no_file_or_branch_is_flagged_as_a_hot_loop() {
    let mut swarm = Swarm::start().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    let triage = swarm.agent("Triage atlas", "/work/slop/atlas").await;
    let release = swarm.agent("Cut the release", "/work/slop/release").await;
    let quiet = swarm.agent("Read the docs", "/work/slop/docs").await;

    for agent in [billing, triage, release] {
        swarm.used(agent, 5, 200_001).await;
    }

    swarm.used(quiet, 5, 200_000).await;
    swarm.used(quiet, 16, 500_000).await;
    swarm.update(triage, 3, json!({"sessionUpdate": "tool_call", "toolCallId": "edit", "title": "Write", "kind": "edit", "status": "completed"})).await;
    swarm.ran(release, 3, "git switch -c release/next").await;

    assert_eq!(flags(&swarm.row(billing).await), [flagged("hot_loop", "High tokens, no changes")]);

    for agent in [triage, release, quiet] {
        assert_eq!(flags(&swarm.row(agent).await), []);
    }
}

#[tokio::test]
async fn the_hot_loop_check_reads_only_the_last_fifteen_minutes_of_a_long_conversation() {
    let mut swarm = Swarm::start().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    swarm.used(billing, 5, 200_001).await;
    swarm.server.long_history(billing).await;
    let before = swarm.server.event_rows_read().await;

    assert_eq!(flags(&swarm.row(billing).await), [flagged("hot_loop", "High tokens, no changes")]);

    let read = swarm.server.event_rows_read().await - before;
    assert!(read < 1000, "{read} events read");
}

#[tokio::test]
async fn an_agent_with_messages_waiting_is_flagged_with_how_many() {
    let mut swarm = Swarm::start().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    let waiting = "insert into queued_prompts (conversation_id, position, text) select $1, coalesce(max(position), 0) + 1, 'Check the totals' from queued_prompts where conversation_id = $1";
    sqlx::query(waiting).bind(billing).execute(&swarm.server.pool).await.unwrap();
    assert_eq!(flags(&swarm.row(billing).await), [flagged("queued", "1 message waiting")]);

    sqlx::query(waiting).bind(billing).execute(&swarm.server.pool).await.unwrap();
    let row = swarm.row(billing).await;

    assert_eq!((row["queued"].clone(), flags(&row)), (json!(2), vec![flagged("queued", "2 messages waiting")]));
}

impl Swarm {
    async fn budget(&self, group: Uuid, daily_tokens: i64) {
        let (status, settings) = self.server.user.json(self.server.user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 5_000_000, "group_budgets": [{"group_id": group, "daily_tokens": daily_tokens}]}))).await;
        assert_eq!(status, 200, "{settings}");
    }
}

#[tokio::test]
async fn group_budgets_are_kept_with_the_daily_cap_and_count_only_their_own_groups_agents_today() {
    let mut swarm = Swarm::start().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    let certificates = swarm.agent("Rotate certificates", "/work/infrastructure/certificates").await;
    swarm.used(billing, 0, 900).await;
    swarm.used(billing, 2_880, 7_000).await;
    swarm.used(certificates, 0, 50).await;

    swarm.budget(swarm.slop, 1_000).await;

    let budgets = json!([{"group_id": swarm.slop, "daily_tokens": 1_000}]);
    let (_, settings) = swarm.server.user.json(swarm.server.user.get("/api/v1/settings/swarm")).await;
    assert_eq!(settings, json!({"daily_token_cap": 5_000_000, "five_hour_limit": null, "weekly_limit": null, "enabled_groups": [swarm.slop, swarm.infrastructure], "group_budgets": budgets}));
    assert_eq!(swarm.usage("").await["budget"], json!({"daily_tokens": 5_000_000, "used_today": 0, "groups": [{"group_id": swarm.slop, "daily_tokens": 1_000, "used_today": 900}]}));

    let (status, kept) = swarm.server.user.json(swarm.server.user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 9_000}))).await;
    assert_eq!((status, kept), (200, json!({"daily_token_cap": 9_000, "five_hour_limit": null, "weekly_limit": null, "enabled_groups": [swarm.slop, swarm.infrastructure], "group_budgets": budgets})));
}

#[tokio::test]
async fn a_group_budget_below_one_token_is_refused_and_changes_nothing() {
    let swarm = Swarm::start().await;

    let (status, refused) = swarm.server.user.json(swarm.server.user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 9_000, "group_budgets": [{"group_id": swarm.slop, "daily_tokens": 0}]}))).await;

    assert_eq!((status, refused["message"].clone()), (400, json!("Enter a daily budget of 1 token or more for each group.")));
    let (_, settings) = swarm.server.user.json(swarm.server.user.get("/api/v1/settings/swarm")).await;
    assert_eq!(settings, json!({"daily_token_cap": 5_000_000, "five_hour_limit": null, "weekly_limit": null, "enabled_groups": [swarm.slop, swarm.infrastructure], "group_budgets": []}));
}

#[tokio::test]
async fn the_swarm_usage_tool_sorts_and_filters_the_same_rows_as_the_screen() {
    let mut swarm = Swarm::start().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    let atlas = swarm.agent("Triage atlas", "/work/slop/atlas").await;
    let certificates = swarm.agent("Rotate certificates", "/work/infrastructure/certificates").await;
    swarm.used(billing, 1, 1_000).await;
    swarm.used(atlas, 30, 5_000).await;
    swarm.used(certificates, 1, 90_000).await;

    let read = |arguments: Value| {
        let swarm = &swarm;

        async move {
            let reply = swarm.call(swarm.manager, "swarm_usage", arguments).await;
            assert_eq!(reply["isError"], false, "{reply}");
            let text = reply["content"][0]["text"].as_str().unwrap().to_string();
            let (readable, json) = text.split_once("\n\nAs JSON:\n").unwrap();

            (readable.to_string(), ids(&serde_json::from_str(json).unwrap()))
        }
    };

    let (readable, by_hour) = read(json!({"group": "Slop"})).await;
    assert_eq!(by_hour, [json!(atlas), json!(billing)]);
    assert!(readable.contains("Triage atlas") && readable.contains("1 h 5,000"), "{readable}");
    assert_eq!(read(json!({"group": "Slop", "sort": "tokens_5m"})).await.1, [json!(billing), json!(atlas)]);
    assert_eq!(read(json!({"sort": "name", "descending": false})).await.1, [json!(billing), json!(certificates), json!(atlas)]);
}

async fn fast_server() -> Server {
    Server::start_with(|config| config.scheduler_tick = std::time::Duration::from_millis(50)).await
}

impl Swarm {
    async fn assistant(&mut self, name: &str, folder: &str, group: Uuid, overseer: bool) -> (Uuid, Uuid) {
        let conversation = working_conversation(&self.server, &mut self.link, name, folder).await;
        let assistant: Uuid = sqlx::query_scalar("insert into assistants (owner, name, description, group_id, conversation_id) select owner, $2, '', $3, id from conversations where id = $1 returning id")
            .bind(conversation)
            .bind(name)
            .bind(group)
            .fetch_one(&self.server.pool)
            .await
            .unwrap();
        sqlx::query("update conversations set assistant_id = $2 where id = $1").bind(conversation).bind(assistant).execute(&self.server.pool).await.unwrap();
        sqlx::query("insert into duties (assistant_id, owner, text, branch_prefix, swarm_overseer) select $1, owner, 'Keep the swarm running', 'team/', $2 from assistants where id = $1").bind(assistant).bind(overseer).execute(&self.server.pool).await.unwrap();

        (assistant, conversation)
    }

    async fn posts(&self) -> Vec<(String, String)> {
        let (status, posts) = self.server.user.json(self.server.user.get("/api/v1/swarm/posts")).await;
        assert_eq!(status, 200, "{posts}");

        posts.as_array().unwrap().iter().map(|post| (post["author_name"].as_str().unwrap().to_string(), post["text"].as_str().unwrap().to_string())).collect()
    }

    async fn posted(&self, text: &str) {
        crate::common::eventually(text, || async { self.posts().await.contains(&("Overseer".to_string(), text.to_string())).then_some(()) }).await;
    }

    async fn end_turn(&mut self, conversation: Uuid, stop_reason: &str) {
        self.link.send(NodeToControl::TurnEnd { conversation_id: conversation, seq: 3, stop_reason: stop_reason.into(), usage: None }).await;
        crate::common::eventually("the turn to end", || async { (self.server.conversation(conversation).await["status"] == "review").then_some(()) }).await;
    }

    async fn accounts(&mut self, work: f64, backup: f64, codex: f64) {
        report_accounts(&self.server, &mut self.link, vec![account(AgentId::Claude, "work@example.com", 1.0, 1.0)]).await;
        sqlx::query("insert into agents (node_id, agent, available) values ($1, 'codex', true) on conflict do nothing").bind(self.link.id).execute(&self.server.pool).await.unwrap();
        report_accounts(&self.server, &mut self.link, vec![account(AgentId::Claude, "work@example.com", work, 10.0), account(AgentId::Claude, "backup@example.com", backup, 10.0), account(AgentId::Codex, "alex@example.org", codex, 10.0)]).await;
        crate::common::eventually("every account's windows", || async { (self.usage("").await["windows"].as_array().unwrap().len() == 3).then_some(()) }).await;
    }
}

#[tokio::test]
async fn an_agent_over_its_groups_budget_is_interrupted_and_held_until_the_person_writes_to_it() {
    let mut swarm = Swarm::on(fast_server().await).await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    let certificates = swarm.agent("Rotate certificates", "/work/infrastructure/certificates").await;
    swarm.used(billing, 0, 900).await;
    swarm.used(certificates, 0, 90_000).await;
    sqlx::query("insert into queued_prompts (conversation_id, position, text) values ($1, 1, 'Check the totals')").bind(billing).execute(&swarm.server.pool).await.unwrap();

    swarm.budget(swarm.slop, 500).await;

    swarm.posted("Paused Fix billing export: Slop is over its daily budget (900 of 500).").await;
    next_matching(&mut swarm.link, |message| matches!(message, ControlToNode::Cancel { conversation_id } if *conversation_id == billing).then_some(())).await;
    swarm.end_turn(billing, "cancelled").await;
    assert_eq!(swarm.row(billing).await["queued"], json!(1));

    swarm.budget(swarm.slop, 1_000_000).await;
    let (status, sent) = swarm.server.user.json(swarm.server.user.post(&format!("/api/v1/conversations/{billing}/prompt")).json(&json!({"text": "Carry on"}))).await;
    assert_eq!(status, 204, "{sent}");
    let delivered = next_matching(&mut swarm.link, |message| match message {
        ControlToNode::Prompt { conversation_id, text, .. } if *conversation_id == billing => Some(text.clone()),
        _ => None,
    })
    .await;

    assert!(delivered.contains("Check the totals"), "{delivered}");
    assert_eq!(swarm.posts().await.len(), 1);
}

#[tokio::test]
async fn a_team_agent_over_its_groups_budget_has_its_duty_paused() {
    let mut swarm = Swarm::on(fast_server().await).await;
    let (scout, chat) = swarm.assistant("Patch scout", "/work/slop/scout", swarm.slop, false).await;
    swarm.used(chat, 0, 900).await;

    swarm.budget(swarm.slop, 500).await;

    swarm.posted("Paused Patch scout: Slop is over its daily budget (900 of 500).").await;
    let (_, duty) = swarm.server.user.json(swarm.server.user.get(&format!("/api/v1/assistants/{scout}/duty"))).await;
    assert_eq!(duty["paused"], true, "{duty}");
}

#[tokio::test]
async fn an_agent_on_an_account_near_its_five_hour_limit_moves_to_the_other_account_when_its_turn_ends() {
    let mut swarm = Swarm::on(fast_server().await).await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    swarm.runs_on(billing, "claude", "work@example.com", "claude-opus-5-6").await;
    swarm.accounts(92.0, 40.0, 10.0).await;
    crate::common::eventually("the move to wait for the turn", || async { sqlx::query_scalar::<_, bool>("select pending_runner is not null from conversations where id = $1").bind(billing).fetch_one(&swarm.server.pool).await.unwrap().then_some(()) }).await;
    assert_eq!(swarm.posts().await, []);

    swarm.end_turn(billing, "end_turn").await;

    swarm.posted("Moved Fix billing export to Claude 2 · Opus 5.6: Claude 1 is at 92% of its 5-hour window.").await;
    assert_eq!(swarm.server.conversation(billing).await["account"], "backup@example.com");
    assert_eq!(swarm.posts().await.len(), 1);
}

#[tokio::test]
async fn an_agent_near_its_limit_moves_to_codex_when_the_other_claude_account_has_no_room() {
    let mut swarm = Swarm::on(fast_server().await).await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    swarm.end_turn(billing, "end_turn").await;
    swarm.runs_on(billing, "claude", "work@example.com", "claude-opus-5-6").await;

    swarm.accounts(95.0, 70.0, 40.0).await;

    let posts = crate::common::eventually("the move on the board", || async { Some(swarm.posts().await).filter(|posts| !posts.is_empty()) }).await;
    assert_eq!(posts, [("Overseer".to_string(), "Moved Fix billing export to Codex: Claude 1 is at 95% of its 5-hour window.".to_string())]);
    let moved = swarm.server.conversation(billing).await;
    assert_eq!((moved["agent"].clone(), moved["account"].clone()), (json!("codex"), json!("alex@example.org")));
}

#[tokio::test]
async fn only_the_overseer_moves_and_pauses_agents_and_each_goes_on_the_board_with_its_reason() {
    let mut swarm = Swarm::start().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    swarm.end_turn(billing, "end_turn").await;
    swarm.runs_on(billing, "claude", "work@example.com", "claude-opus-5-6").await;
    swarm.accounts(20.0, 40.0, 10.0).await;
    let (_, overseer) = swarm.assistant("Overseer", "/work/slop/overseer", swarm.slop, true).await;
    let to_backup = json!({"conversation": billing.to_string(), "account": "backup@example.com", "reason": "The release needs the first account."});
    let pause = json!({"conversation": billing.to_string(), "reason": "It repeats the same error."});

    for (tool, arguments) in [("swarm_move_agent", &to_backup), ("swarm_pause_agent", &pause)] {
        let refused = swarm.call(swarm.manager, tool, arguments.clone()).await;
        assert_eq!(refused["isError"], true, "{refused}");
    }

    assert_eq!(swarm.posts().await, []);

    let moved = swarm.call(overseer, "swarm_move_agent", to_backup).await;
    assert_eq!(moved["isError"], false, "{moved}");
    swarm.posted("Moved Fix billing export to Claude 2 · Opus 5.6: The release needs the first account.").await;

    let paused = swarm.call(overseer, "swarm_pause_agent", pause).await;
    assert_eq!(paused["isError"], false, "{paused}");
    swarm.posted("Paused Fix billing export: It repeats the same error.").await;
    let sent = swarm.call(swarm.manager, "send_to_conversation", json!({"conversation": billing.to_string(), "message": "Try again", "reason": "It stopped"})).await;
    assert_eq!(sent["isError"], false, "{sent}");
    assert_eq!(swarm.row(billing).await["queued"], json!(1));
}

#[tokio::test]
async fn the_overseers_round_starts_with_what_the_swarm_is_using() {
    let mut swarm = Swarm::on_node(fast_server().await, "0.34.170").await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    swarm.used(billing, 10, 4_200).await;
    let (assistant, overseer) = swarm.assistant("Overseer", "/work/slop/overseer", swarm.slop, true).await;
    swarm.end_turn(overseer, "end_turn").await;

    sqlx::query("update duties set sleep_until = now() where assistant_id = $1").bind(assistant).execute(&swarm.server.pool).await.unwrap();

    let round = next_matching(&mut swarm.link, |message| match message {
        ControlToNode::Prompt { conversation_id, text, .. } if *conversation_id == overseer => Some(text.clone()),
        _ => None,
    })
    .await;
    assert!(round.contains("Swarm usage") && round.contains("Fix billing export") && round.contains("1 h 4,200"), "{round}");
}

impl Swarm {
    async fn overseer_with_two_agents_that_have_messages_waiting(&mut self) -> (Uuid, [Uuid; 2]) {
        let agents = [self.agent("Fix billing export", "/work/slop/billing").await, self.agent("Write the notes", "/work/slop/notes").await];
        let (_, overseer) = self.assistant("Overseer", "/work/slop/overseer", self.slop, true).await;
        self.end_turn(overseer, "end_turn").await;

        for agent in agents {
            sqlx::query("insert into queued_prompts (conversation_id, position, text) values ($1, 1, 'Check the totals')").bind(agent).execute(&self.server.pool).await.unwrap();
        }

        (overseer, agents)
    }

    async fn go_offline(&mut self, last_seen: DateTime<Utc>) {
        self.link = self.server.connect_node(self.link.id, &self.link.token).await;
        crate::common::eventually("the node to be offline", || async {
            let (_, nodes) = self.server.user.json(self.server.user.get("/api/v1/nodes")).await;

            nodes.as_array().unwrap().iter().all(|node| node["online"] == false).then_some(())
        })
        .await;
        sqlx::query("update nodes set last_seen_at = $1").bind(last_seen).execute(&self.server.pool).await.unwrap();
    }

    async fn come_back(&mut self, sessions: &[Uuid]) {
        self.link.hello_as("0.34.170", sessions.iter().map(|session| (*session, 3)).collect()).await;
    }

    async fn told(&self, conversation: Uuid) -> Vec<String> {
        sqlx::query_scalar(
            "select text from (select payload->>'text' as text from events where conversation_id = $1 and kind = 'user_message' union all select text from queued_prompts where conversation_id = $1) said
             where text like '%is online again%'",
        )
        .bind(conversation)
        .fetch_all(&self.server.pool)
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn agents_on_an_offline_machine_show_since_when_and_the_overseer_is_told_once_when_it_is_back() {
    let mut swarm = Swarm::start().await;
    let (overseer, [billing, notes]) = swarm.overseer_with_two_agents_that_have_messages_waiting().await;
    let last_seen: DateTime<Utc> = "2026-03-02T14:05:00Z".parse().unwrap();

    swarm.go_offline(last_seen).await;

    for agent in [billing, notes] {
        assert_eq!(flags(&swarm.row(agent).await), [flagged("offline", "Machine offline since 2 Mar 14:05 UTC"), flagged("queued", "1 message waiting")]);
    }

    let usage = swarm.call(overseer, "swarm_usage", json!({})).await;
    assert!(usage.to_string().contains("Machine offline since 2 Mar 14:05 UTC. 1 message waiting"), "{usage}");

    swarm.come_back(&[swarm.manager, overseer, billing, notes]).await;

    let told = crate::common::eventually("the message to the Overseer", || async { Some(swarm.told(overseer).await).filter(|told| !told.is_empty()) }).await;
    assert_eq!(
        told,
        [format!(
            "willow is online again. It was offline since 2 Mar 14:05 UTC. These agents on it had messages waiting:\n- Fix billing export ({billing}): 1 message waiting\n- Write the notes ({notes}): 1 message waiting\n\nThe messages go out on their own. Check the status of these agents once with swarm_usage."
        )]
    );
    assert_eq!(flags(&swarm.row(billing).await), [flagged("queued", "1 message waiting")]);
}

#[tokio::test]
async fn a_machine_that_reconnects_at_once_sends_the_overseer_nothing() {
    let mut swarm = Swarm::start().await;
    let (overseer, [billing, notes]) = swarm.overseer_with_two_agents_that_have_messages_waiting().await;

    swarm.go_offline(Utc::now() - chrono::Duration::minutes(1)).await;
    swarm.come_back(&[swarm.manager, overseer, billing, notes]).await;
    swarm.link.send(NodeToControl::InstructionsHeld { revision: "after-hello".into(), unmanaged: Vec::new() }).await;
    crate::common::eventually("the greeting to be handled", || async {
        sqlx::query_scalar::<_, bool>("select coalesce(instructions_revision = 'after-hello', false) from nodes").fetch_one(&swarm.server.pool).await.unwrap().then_some(())
    })
    .await;

    assert_eq!(swarm.told(overseer).await, Vec::<String>::new());
}

const TEN_TO_MIDNIGHT: i64 = 1_772_495_400;
const MIDNIGHT: i64 = TEN_TO_MIDNIGHT + 600;

static NOW: AtomicI64 = AtomicI64::new(TEN_TO_MIDNIGHT);

fn test_clock() -> DateTime<Utc> {
    DateTime::from_timestamp(NOW.load(Ordering::SeqCst), 0).unwrap()
}

impl Swarm {
    async fn before_midnight() -> Swarm {
        let server = Server::start_with(|config| {
            config.scheduler_tick = std::time::Duration::from_millis(50);
            config.clock = test_clock;
        })
        .await;

        Swarm::on(server).await
    }

    async fn paused_over_budget(&mut self, conversation: Uuid, name: &str) {
        self.used_at(conversation, test_clock(), 900).await;
        self.budget(self.slop, 500).await;
        self.posted(&format!("Paused {name}: Slop is over its daily budget (900 of 500).")).await;
    }

    async fn delivered(&mut self, conversation: Uuid) -> String {
        next_matching(&mut self.link, |message| match message {
            ControlToNode::Prompt { conversation_id, text, .. } if *conversation_id == conversation => Some(text.clone()),
            _ => None,
        })
        .await
    }

    async fn commits_become(&self, conversation: Uuid, expected: Value) {
        crate::common::eventually("the commits in the last hour", || async { (self.row(conversation).await["commits_1h"] == expected).then_some(()) }).await;
    }

    async fn duty_is_paused(&self, assistant: Uuid) -> bool {
        let (_, duty) = self.server.user.json(self.server.user.get(&format!("/api/v1/assistants/{assistant}/duty"))).await;

        duty["paused"] == true
    }
}

#[tokio::test]
async fn a_conversation_paused_over_budget_at_23_50_sends_its_waiting_message_at_00_00_utc() {
    let mut swarm = Swarm::before_midnight().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    sqlx::query("insert into queued_prompts (conversation_id, position, text) values ($1, 1, 'Check the totals')").bind(billing).execute(&swarm.server.pool).await.unwrap();
    swarm.paused_over_budget(billing, "Fix billing export").await;
    swarm.end_turn(billing, "cancelled").await;
    assert_eq!(swarm.row(billing).await["queued"], json!(1));

    NOW.store(MIDNIGHT, Ordering::SeqCst);

    let delivered = swarm.delivered(billing).await;
    assert!(delivered.contains("Check the totals"), "{delivered}");
    assert_eq!(swarm.posts().await.len(), 1);
}

#[tokio::test]
async fn a_turn_interrupted_over_budget_carries_on_by_itself_at_00_00_utc() {
    let mut swarm = Swarm::before_midnight().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    swarm.paused_over_budget(billing, "Fix billing export").await;
    swarm.end_turn(billing, "cancelled").await;

    NOW.store(MIDNIGHT, Ordering::SeqCst);

    let delivered = swarm.delivered(billing).await;
    assert!(delivered.contains("The daily token budget has reset."), "{delivered}");
}

#[tokio::test]
async fn a_duty_paused_over_budget_resumes_at_00_00_utc() {
    let mut swarm = Swarm::before_midnight().await;
    let (scout, chat) = swarm.assistant("Patch scout", "/work/slop/scout", swarm.slop, false).await;
    swarm.paused_over_budget(chat, "Patch scout").await;
    assert!(swarm.duty_is_paused(scout).await);

    NOW.store(MIDNIGHT, Ordering::SeqCst);

    crate::common::eventually("the duty to resume", || async { (!swarm.duty_is_paused(scout).await).then_some(()) }).await;
}

#[tokio::test]
async fn a_duty_the_person_paused_stays_paused_at_00_00_utc() {
    let mut swarm = Swarm::before_midnight().await;
    let (scout, chat) = swarm.assistant("Patch scout", "/work/slop/scout", swarm.slop, false).await;
    swarm.paused_over_budget(chat, "Patch scout").await;
    let (status, duty) = swarm.server.user.json(swarm.server.user.post(&format!("/api/v1/assistants/{scout}/duty/pause"))).await;
    assert_eq!(status, 200, "{duty}");

    NOW.store(MIDNIGHT, Ordering::SeqCst);

    crate::common::eventually("the budget pause to lift", || async {
        let held: bool = sqlx::query_scalar("select exists (select 1 from swarm_holds)").fetch_one(&swarm.server.pool).await.unwrap();

        (!held).then_some(())
    })
    .await;
    assert!(swarm.duty_is_paused(scout).await);
}

#[tokio::test]
async fn a_message_sent_before_00_00_utc_runs_and_the_agent_is_not_paused_again_that_day() {
    let mut swarm = Swarm::before_midnight().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    swarm.paused_over_budget(billing, "Fix billing export").await;
    swarm.end_turn(billing, "cancelled").await;

    let (status, sent) = swarm.server.user.json(swarm.server.user.post(&format!("/api/v1/conversations/{billing}/prompt")).json(&json!({"text": "Finish the totals"}))).await;
    assert_eq!(status, 204, "{sent}");
    assert!(swarm.delivered(billing).await.contains("Finish the totals"));
    sqlx::query("update conversations set managed_by = $2, left_swarm_at = null where id = $1").bind(billing).bind(swarm.manager).execute(&swarm.server.pool).await.unwrap();

    swarm.agent("Triage atlas", "/work/slop/atlas").await;

    swarm.posted("Paused Triage atlas: Slop is over its daily budget (900 of 500).").await;
    assert_eq!(swarm.posts().await.len(), 2);
}

#[tokio::test]
async fn the_swarm_and_the_list_of_saved_changes_leave_the_changes_themselves_unread() {
    let mut swarm = Swarm::start().await;
    let user = swarm.server.user.clone();
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    let patch: String = (0..20_000).map(|_| Uuid::new_v4().simple().to_string()).collect();
    let bytes = patch.len() * 3 / 4;
    let copy = json!({"branch": "billing", "head": "0123456789abcdef0123456789abcdef01234567", "changed_files": 7, "unmerged_commits": 3, "commits_last_hour": 2, "patch": patch, "bundle": null, "ignored_files": []});
    swarm.link.send(NodeToControl::WorkingCopy { conversation_id: billing, copy }).await;
    swarm.commits_become(billing, json!(2)).await;
    let before = swarm.server.long_values_read("working_copies").await;
    assert!(before > 0, "the saved changes are counted as long values");

    let usage = swarm.row(billing).await;
    let (_, graph) = user.json(user.get("/api/v1/swarm")).await;
    let (_, saved) = user.json(user.get(&format!("/api/v1/nodes/{}/working-copies", swarm.link.id))).await;

    assert_eq!(usage["commits_1h"], 2, "{usage}");
    assert!(graph["agents"].as_array().unwrap().iter().any(|agent| agent["uncommitted_files"] == 7 && agent["unmerged_commits"] == 3), "{graph}");
    assert!(saved.as_array().unwrap().iter().any(|row| row["conversation_id"] == json!(billing) && row["bytes"] == json!(bytes)), "{saved}");
    assert_eq!(swarm.server.long_values_read("working_copies").await - before, 0);
}

#[tokio::test]
async fn changes_saved_before_the_summary_existed_have_one_after_the_migration() {
    let mut swarm = Swarm::start().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    let pool = &swarm.server.pool;
    sqlx::query("alter table working_copies drop column summary").execute(pool).await.unwrap();
    sqlx::query("insert into working_copies (conversation_id, node_id, copy) values ($1, $2, $3)")
        .bind(billing)
        .bind(swarm.link.id)
        .bind(json!({"branch": "billing", "commits_last_hour": 2, "patch": "AAAA", "bundle": "BBBBBBBB"}))
        .execute(pool)
        .await
        .unwrap();

    sqlx::raw_sql(include_str!("../../migrations/0257_working_copy_summary.sql")).execute(pool).await.unwrap();

    let summary: Value = sqlx::query_scalar("select summary from working_copies").fetch_one(pool).await.unwrap();
    assert_eq!(summary, json!({"branch": "billing", "commits_last_hour": 2, "change_bytes": 9}));
}

#[tokio::test]
async fn commits_in_the_last_hour_come_from_the_nodes_report_and_only_worktrees_have_them() {
    let mut swarm = Swarm::start().await;
    let billing = swarm.agent("Fix billing export", "/work/slop/billing").await;
    let reported = |last_hour: Value| json!({"branch": "billing", "head": "0123456789abcdef0123456789abcdef01234567", "changed_files": 0, "unmerged_commits": 3, "commits_last_hour": last_hour, "patch": "", "bundle": null, "ignored_files": []});

    swarm.commits_become(billing, Value::Null).await;

    let project: Uuid = sqlx::query_scalar("insert into projects (owner, node_id, name, path) select owner, node_id, 'atlas', '/work/slop/atlas' from conversations where id = $1 returning id").bind(billing).fetch_one(&swarm.server.pool).await.unwrap();
    sqlx::query("insert into worktrees (project_id, checkout_id, branch, path) values ($1, $1, 'billing', '/work/slop/billing')").bind(project).execute(&swarm.server.pool).await.unwrap();
    swarm.commits_become(billing, json!(0)).await;

    swarm.link.send(NodeToControl::WorkingCopy { conversation_id: billing, copy: reported(json!(2)) }).await;
    swarm.commits_become(billing, json!(2)).await;

    sqlx::query("update working_copies set taken_at = now() - interval '2 hours' where conversation_id = $1").bind(billing).execute(&swarm.server.pool).await.unwrap();
    swarm.commits_become(billing, json!(0)).await;
}
