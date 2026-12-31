use crate::auth::AuthUser;
use crate::boot::run_while_ready;
use crate::duties::{grouped, windows_over};
use crate::error::{ApiError, ApiResult};
use crate::routing::{Candidate, StartOption, candidates, most_left, usage_of};
use crate::state::AppState;
use crate::store::{CONVERSATION_GROUP_SQL, parse_enum, turn_has_ended_of};
use axum::Json;
use axum::extract::{Query, State};
use chrono::{DateTime, Days, NaiveTime, Utc};
use mycelium_proto::conversation::{AgentId, UsageWindow};
use mycelium_proto::stream::StreamMessage;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

const CHANGE_INTERVAL: Duration = Duration::from_secs(10);
const LONG_TURN_SECONDS: i64 = 30 * 60;
const REPEATED_ERRORS: i64 = 3;
const HOT_LOOP_TOKENS: i64 = 200_000;
const OVERSEER_AGENTS: usize = 10;
const GUARD_TICKS: u32 = 4;
const NEAR_LIMIT_PERCENT: f64 = 90.0;
const ROOM_PERCENT: f64 = 70.0;
const TOOL_COMMAND: &str = "(e.payload->'update'->'rawInput'->>'command')";
const TOOL_ERROR: &str = "nullif(coalesce(nullif(e.payload->'update'->>'content', '[]'), e.payload->'update'->>'rawOutput'), '')";
const COMMIT_COMMAND: &str = r"\mgit\M.*\mcommit\M";
const CARRY_ON: &str = "The daily token budget has reset. Carry on with the work that was interrupted.";
const BRANCH_COMMAND: &str = r"\mgit\M.*\m(commit|switch|checkout|merge|rebase|reset|pull|cherry-pick|am)\M";

static LAST_CHANGE: LazyLock<Mutex<HashMap<Uuid, (Instant, bool)>>> = LazyLock::new(Mutex::default);

#[derive(sqlx::FromRow)]
struct SwarmAgent {
    conversation_id: Uuid,
    node_id: Uuid,
    assistant_id: Option<Uuid>,
    title: String,
    group_id: Option<Uuid>,
    agent: String,
    account: Option<String>,
    model: Option<String>,
    status: String,
    resume_at: Option<DateTime<Utc>>,
    duty_state: Option<String>,
    paused: bool,
    may_overspend: bool,
    moving: bool,
    overseer: bool,
    messenger: bool,
    queued: i64,
    node_last_seen_at: Option<DateTime<Utc>>,
    turn_seconds: Option<i64>,
    commits_1h: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct DueHold {
    conversation_id: Uuid,
    owner: Uuid,
    agent_id: Uuid,
    holds_queue: bool,
    carries_on: bool,
}

#[derive(sqlx::FromRow, Default, Clone, Copy)]
struct Tokens {
    five_minutes: i64,
    quarter_hour: i64,
    hour: i64,
    day: i64,
    cost: f64,
}

struct Account {
    agent: AgentId,
    account: String,
    label: String,
    windows: Vec<UsageWindow>,
}

#[derive(Serialize)]
pub struct Usage {
    budget: Budget,
    windows: Vec<AccountWindows>,
    rows: Vec<Row>,
}

#[derive(Serialize)]
struct Budget {
    daily_tokens: i64,
    used_today: i64,
    groups: Vec<GroupBudget>,
}

#[derive(Serialize, sqlx::FromRow)]
struct GroupBudget {
    group_id: Uuid,
    #[serde(skip)]
    name: String,
    daily_tokens: i64,
    used_today: i64,
}

#[derive(Serialize)]
struct AccountWindows {
    label: String,
    agent: AgentId,
    account: String,
    five_hour_percent: Option<f64>,
    weekly_percent: Option<f64>,
}

#[derive(Serialize)]
struct Row {
    agent_id: Uuid,
    conversation_id: Uuid,
    name: String,
    kind: &'static str,
    group_id: Option<Uuid>,
    runner: Runner,
    state: &'static str,
    tokens_5m: i64,
    tokens_1h: i64,
    tokens_24h: i64,
    tokens_per_minute: i64,
    cost_24h: f64,
    turn_seconds: Option<i64>,
    commits_1h: Option<i64>,
    queued: i64,
    flags: Vec<Flag>,
}

#[derive(Serialize)]
struct Flag {
    kind: &'static str,
    text: String,
}

#[derive(Serialize)]
struct Runner {
    agent: String,
    account: Option<String>,
    model: Option<String>,
    label: String,
}

pub struct SwarmRunner {
    pub agent: Option<AgentId>,
    pub account: Option<String>,
}

pub struct Moved {
    pub name: String,
    pub label: String,
    pub switched: bool,
    pub pending: bool,
}

#[derive(Deserialize)]
pub struct UsageQuery {
    group: Option<Uuid>,
}

#[derive(Serialize, Deserialize, sqlx::FromRow)]
struct GroupBudgetSetting {
    group_id: Uuid,
    daily_tokens: i64,
}

#[derive(Serialize)]
pub struct Settings {
    #[serde(flatten)]
    swarm: crate::swarm::SwarmSettings,
    group_budgets: Option<Vec<GroupBudgetSetting>>,
}

#[derive(Deserialize)]
pub struct SettingsRequest {
    #[serde(flatten)]
    swarm: crate::swarm::SwarmSettingsRequest,
    group_budgets: Option<Vec<GroupBudgetSetting>>,
}

impl SwarmAgent {
    fn id(&self) -> Uuid {
        self.assistant_id.unwrap_or(self.conversation_id)
    }

    fn name(&self) -> String {
        match self.assistant_id {
            Some(_) => self.title.clone(),
            None => crate::message_proposals::label(self.conversation_id, &self.title),
        }
    }

    fn kind(&self) -> &'static str {
        match (self.overseer, self.messenger) {
            (true, _) => "overseer",
            (false, true) => "messenger",
            (false, false) => "agent",
        }
    }

    fn state(&self, now: DateTime<Utc>) -> &'static str {
        let waits_for_quota = self.duty_state.as_deref() == Some("waiting_for_quota") || self.resume_at.is_some_and(|at| at > now);

        match self.status.as_str() {
            "working" | "input" => "running",
            _ if waits_for_quota => "waiting",
            "failed" => "failed",
            _ if self.queued > 0 => "waiting",
            _ if self.duty_state.as_deref() == Some("sleeping") => "sleeping",
            _ => "idle",
        }
    }

    fn waiting_messages(&self) -> String {
        format!("{} {} waiting", self.queued, if self.queued == 1 { "message" } else { "messages" })
    }

    fn offline_text(&self, now: DateTime<Utc>) -> String {
        let since = self.node_last_seen_at.map(|seen| if seen.date_naive() == now.date_naive() { seen.format(" since %H:%M UTC").to_string() } else { seen.format(" since %-d %b %H:%M UTC").to_string() });

        format!("Machine offline{}", since.unwrap_or_default())
    }

    fn has_work(&self) -> bool {
        self.turn_seconds.is_some() || self.queued > 0 || self.duty_state.is_some()
    }

    fn runner(&self, accounts: &[Account]) -> Runner {
        let label = runner_label(accounts, &self.agent, self.account.as_deref(), self.model.as_deref());

        Runner { agent: self.agent.clone(), account: self.account.clone(), model: self.model.clone(), label }
    }
}

impl Row {
    fn line(&self) -> String {
        let counted = [("5 min", self.tokens_5m), ("1 h", self.tokens_1h), ("24 h", self.tokens_24h)].map(|(window, tokens)| format!("{window} {}", grouped(tokens))).join(", ");
        let turn = self.turn_seconds.map(|seconds| format!(", turn {} min", seconds / 60)).unwrap_or_default();
        let flags: String = self.flags.iter().map(|flag| format!(". {}", flag.text)).collect();

        format!("- {} ({}), {}, {}: tokens {counted}, ${:.2} in 24 h{turn}{flags}", self.name, self.conversation_id, self.state, self.runner.label, self.cost_24h)
    }
}

impl Usage {
    pub fn sort(&mut self, column: &str, descending: bool) -> bool {
        self.rows.sort_by(|a, b| a.name.cmp(&b.name));

        match column {
            "tokens_5m" => self.rows.sort_by_key(|row| row.tokens_5m),
            "tokens_1h" => self.rows.sort_by_key(|row| row.tokens_1h),
            "tokens_24h" => self.rows.sort_by_key(|row| row.tokens_24h),
            "turn" => self.rows.sort_by_key(|row| row.turn_seconds),
            "commits_1h" => self.rows.sort_by_key(|row| row.commits_1h),
            "state" => self.rows.sort_by_key(|row| row.state),
            "name" => {}
            _ => return false,
        }

        if descending {
            self.rows.reverse();
        }

        true
    }

    pub fn summary(&self, agents: usize) -> String {
        let budgets: String = self.budget.groups.iter().map(|group| format!("\n- {}: {} of {} tokens", group.name, grouped(group.used_today), grouped(group.daily_tokens))).collect();
        let percent = |percent: Option<f64>| percent.map_or("not reported".to_string(), |percent| format!("{}%", percent.round()));
        let windows: String = self.windows.iter().map(|window| format!("\n- {} ({}): 5-hour {}, weekly {}", window.label, window.account, percent(window.five_hour_percent), percent(window.weekly_percent))).collect();
        let rows: String = self.rows.iter().take(agents).map(|row| format!("\n{}", row.line())).collect();

        format!("Budget today (UTC): {} of {} tokens used.{budgets}\nAccount windows:{windows}\nAgents:{rows}", grouped(self.budget.used_today), grouped(self.budget.daily_tokens))
    }
}

pub fn changed(state: &AppState, owner: Uuid) {
    let now = Instant::now();
    let Ok(mut last) = LAST_CHANGE.lock() else {
        return;
    };
    let wait = match last.get(&owner).copied() {
        Some((_, true)) => return,
        Some((sent, false)) => CHANGE_INTERVAL.saturating_sub(now.duration_since(sent)),
        None => Duration::ZERO,
    };
    last.insert(owner, (now, !wait.is_zero()));
    drop(last);

    if wait.is_zero() {
        state.publish(Some(owner), StreamMessage::SwarmUsageChanged);

        return;
    }

    let state = state.clone();

    tokio::spawn(async move {
        tokio::time::sleep(wait).await;

        if let Ok(mut last) = LAST_CHANGE.lock() {
            last.insert(owner, (Instant::now(), false));
        }

        state.publish(Some(owner), StreamMessage::SwarmUsageChanged);
    });
}

pub async fn reported(state: &AppState, conversation_id: Uuid) {
    match sqlx::query_scalar::<_, Uuid>("select owner from conversations where id = $1").bind(conversation_id).fetch_optional(&state.pool).await {
        Ok(owner) => owner.into_iter().for_each(|owner| changed(state, owner)),
        Err(error) => tracing::warn!("could not tell the apps that {conversation_id} reported its usage: {error}"),
    }
}

async fn agents_of(state: &AppState, owner: Uuid) -> ApiResult<Vec<SwarmAgent>> {
    let listed = crate::swarm::agents_in(state, owner).await?;
    let agents = sqlx::query_as::<_, SwarmAgent>(sqlx::AssertSqlSafe(format!(
        "select c.id as conversation_id, c.node_id, a.id as assistant_id, coalesce(a.name, c.title) as title, (select {CONVERSATION_GROUP_SQL} from conversations where id = c.id) as group_id,
                c.agent, c.account, coalesce(c.model, (select u.model from usage_turns u where u.conversation_id = c.id and u.agent = c.agent and u.model is not null order by u.id desc limit 1)) as model,
                c.status, c.resume_at, d.state as duty_state, coalesce(d.paused, exists (select 1 from swarm_holds h where h.conversation_id = c.id and h.holds_queue)) as paused,
                exists (select 1 from swarm_holds h where h.conversation_id = c.id and not h.holds_queue and h.lifts_at > $2) as may_overspend, c.pending_runner is not null as moving,
                coalesce(d.swarm_overseer, false) as overseer,
                exists (select 1 from group_connections g where g.messenger_id = coalesce(a.id, c.id) and g.revoked_at is null) as messenger,
                (select count(*) from queued_prompts q where q.conversation_id = c.id) as queued,
                (select n.last_seen_at from nodes n where n.id = c.node_id) as node_last_seen_at,
                case when c.status in ('working', 'input') and not {} then
                    (select extract(epoch from now() - e.created_at)::bigint from events e where e.conversation_id = c.id and e.kind = 'user_message' order by e.seq desc limit 1)
                end as turn_seconds,
                coalesce(
                    (select case when w.taken_at > $2 - interval '1 hour' then (w.summary->>'commits_last_hour')::bigint when w.summary->>'commits_last_hour' is not null then 0 end from working_copies w where w.conversation_id = c.id and w.node_id = c.node_id),
                    (select 0 from worktrees t join project_checkouts p on p.id = t.checkout_id where p.node_id = c.node_id and (c.cwd = t.path or starts_with(c.cwd, t.path || '/')) limit 1)
                )::bigint as commits_1h
         from conversations c left join assistants a on a.conversation_id = c.id and a.archived_at is null left join duties d on d.holder_id = coalesce(a.id, c.id)
         where c.owner = $1 and c.archived_at is null and coalesce(a.id, c.id) = any($3)
         order by c.created_at, c.id",
        turn_has_ended_of("c.id"),
    )))
    .bind(owner)
    .bind((state.config.clock)())
    .bind(&listed)
    .fetch_all(&state.pool)
    .await?;

    Ok(agents)
}

async fn tokens_of(state: &AppState, owner: Uuid) -> ApiResult<HashMap<Uuid, Tokens>> {
    #[derive(sqlx::FromRow)]
    struct AgentTokens {
        agent_id: Uuid,
        #[sqlx(flatten)]
        tokens: Tokens,
    }

    let sums = sqlx::query_as::<_, AgentTokens>(
        "select t.agent_id, coalesce(sum(t.tokens) filter (where t.ended_at > now() - interval '5 minutes'), 0)::bigint as five_minutes,
                coalesce(sum(t.tokens) filter (where t.ended_at > now() - interval '15 minutes'), 0)::bigint as quarter_hour,
                coalesce(sum(t.tokens) filter (where t.ended_at > now() - interval '1 hour'), 0)::bigint as hour,
                sum(t.tokens)::bigint as day, coalesce(sum(t.cost_usd), 0)::float8 as cost
         from (
             select coalesce(c.assistant_id, c.id) as agent_id, u.ended_at, u.cost_usd, u.input_tokens + u.output_tokens + u.cache_read_tokens + u.cache_write_tokens as tokens
             from usage_turns u join conversations c on c.id = u.conversation_id
             where u.owner = $1 and u.day >= ((now() - interval '24 hours') at time zone 'utc')::date and u.ended_at > now() - interval '24 hours'
         ) t group by t.agent_id",
    )
    .bind(owner)
    .fetch_all(&state.pool)
    .await?;

    Ok(sums.into_iter().map(|sum| (sum.agent_id, sum.tokens)).collect())
}

async fn tokens_a_minute_of(state: &AppState, owner: Uuid) -> ApiResult<HashMap<Uuid, i64>> {
    let written = sqlx::query_as::<_, (Uuid, i64)>(
        "select coalesce(c.assistant_id, c.id), sum(s.output_tokens)::bigint from conversation_usage_samples s join conversations c on c.id = s.conversation_id
         where c.owner = $1 and s.recorded_at > now() - interval '1 minute' group by 1",
    )
    .bind(owner)
    .fetch_all(&state.pool)
    .await?;

    Ok(written.into_iter().collect())
}

async fn flags_of(state: &AppState, agents: &[SwarmAgent], tokens: &HashMap<Uuid, Tokens>) -> ApiResult<HashMap<Uuid, Vec<Flag>>> {
    let in_a_turn: Vec<Uuid> = agents.iter().filter(|agent| agent.turn_seconds.is_some()).map(|agent| agent.conversation_id).collect();
    let turns: HashMap<Uuid, (bool, i64)> = sqlx::query_as::<_, (Uuid, bool, i64)>(sqlx::AssertSqlSafe(format!(
        "select turn.id,
                exists (select 1 from events e where e.conversation_id = turn.id and e.seq > turn.started and e.kind = 'acp_update' and {TOOL_COMMAND} ~ '{COMMIT_COMMAND}'),
                coalesce((select max(alike.failures) from (
                    select count(distinct e.payload->'update'->>'toolCallId') as failures from events e
                    where e.conversation_id = turn.id and e.seq > turn.started and e.kind = 'acp_update' and e.payload->'update'->>'status' = 'failed' and {TOOL_ERROR} is not null
                    group by md5({TOOL_ERROR})
                ) alike), 0)
         from (select agent.id, (select max(e.seq) from events e where e.conversation_id = agent.id and e.kind = 'user_message') as started from unnest($1::uuid[]) agent(id)) turn"
    )))
    .bind(&in_a_turn)
    .fetch_all(&state.pool)
    .await?
    .into_iter()
    .map(|(id, committed, repeated)| (id, (committed, repeated)))
    .collect();
    let busy: Vec<Uuid> = agents.iter().filter(|agent| tokens.get(&agent.id()).is_some_and(|used| used.quarter_hour > HOT_LOOP_TOKENS)).map(|agent| agent.conversation_id).collect();
    let hot_loops = sqlx::query_scalar::<_, Uuid>(sqlx::AssertSqlSafe(format!(
        "with recent as materialized (
             select agent.id, coalesce((select older.seq from events older where older.conversation_id = agent.id and older.created_at <= now() - interval '15 minutes' order by older.seq desc limit 1), 0) as after
             from unnest($1::uuid[]) agent(id)
         )
         select recent.id from recent where (
             select true from events e where e.conversation_id = recent.id and e.seq > recent.after and e.kind = 'acp_update'
               and (e.payload->'update'->>'kind' in ('edit', 'delete', 'move') or e.payload->'update'->'content' @> '[{{\"type\": \"diff\"}}]' or {TOOL_COMMAND} ~ '{BRANCH_COMMAND}') limit 1) is null"
    )))
    .bind(&busy)
    .fetch_all(&state.pool)
    .await?;
    let now = (state.config.clock)();
    let flags = agents.iter().map(|agent| {
        let (committed, repeated) = turns.get(&agent.conversation_id).copied().unwrap_or_default();
        let long_turn = agent.turn_seconds.filter(|seconds| *seconds > LONG_TURN_SECONDS && !committed).map(|seconds| Flag { kind: "long_turn", text: format!("No commit in {} min", seconds / 60) });
        let repeated_error = (repeated >= REPEATED_ERRORS).then(|| Flag { kind: "repeated_error", text: format!("Same tool error {repeated} times") });
        let hot_loop = hot_loops.contains(&agent.conversation_id).then(|| Flag { kind: "hot_loop", text: "High tokens, no changes".to_string() });
        let offline = (agent.agent != crate::chats::CHAT_AGENT && !state.hub.is_online(agent.node_id)).then(|| Flag { kind: "offline", text: agent.offline_text(now) });
        let queued = (agent.queued > 0).then(|| Flag { kind: "queued", text: agent.waiting_messages() });

        (agent.conversation_id, [long_turn, repeated_error, hot_loop, offline, queued].into_iter().flatten().collect())
    });

    Ok(flags.collect())
}

async fn budgets_of(state: &AppState, owner: Uuid, now: DateTime<Utc>) -> ApiResult<Vec<GroupBudget>> {
    let budgets = sqlx::query_as::<_, GroupBudget>(sqlx::AssertSqlSafe(format!(
        "select b.group_id, g.name, b.daily_tokens, coalesce((
                select sum(spent.tokens) from (
                    select u.conversation_id, sum(u.input_tokens + u.output_tokens + u.cache_read_tokens + u.cache_write_tokens) as tokens
                    from usage_turns u where u.owner = $1 and u.day = $2 group by u.conversation_id
                ) spent
                where exists (select 1 from conversations where id = spent.conversation_id and (managed_by is not null or assistant_id is not null) and {CONVERSATION_GROUP_SQL} = b.group_id)
            ), 0)::bigint as used_today
         from swarm_group_budgets b join groups g on g.id = b.group_id
         where b.owner = $1 order by g.created_at, g.id"
    )))
    .bind(owner)
    .bind(now.date_naive())
    .fetch_all(&state.pool)
    .await?;

    Ok(budgets)
}

async fn accounts_of(state: &AppState, owner: Uuid) -> ApiResult<Vec<Account>> {
    let logins = sqlx::query_as::<_, (String, String, sqlx::types::Json<Vec<UsageWindow>>)>(
        "select agent, account, usage_windows from (
             select distinct on (l.agent, coalesce(l.account, '')) l.agent, coalesce(l.account, '') as account, l.usage_windows,
                    (select min(h.read_at) from login_usage_history h join nodes held on held.id = h.node_id where held.created_by = $1 and h.agent = l.agent and h.account = coalesce(l.account, '')) as first_read_at
             from logins l join nodes n on n.id = l.node_id
             where n.created_by = $1 and n.revoked_at is null and l.state = 'signed_in'
             order by l.agent, coalesce(l.account, ''), jsonb_array_length(l.usage_windows) > 0 desc, l.usage_read_at desc nulls last
         ) signed_in order by first_read_at nulls last, account",
    )
    .bind(owner)
    .fetch_all(&state.pool)
    .await?;
    let mut accounts = Vec::new();

    for agent in AgentId::ALL {
        let of_agent: Vec<_> = logins.iter().filter(|(name, ..)| name == agent.as_str()).collect();

        for (index, (_, account, windows)) in of_agent.iter().enumerate() {
            let label = match of_agent.len() {
                1 => short_name(agent).to_string(),
                _ => format!("{} {}", short_name(agent), index + 1),
            };
            accounts.push(Account { agent, account: account.clone(), label, windows: windows.0.clone() });
        }
    }

    Ok(accounts)
}

pub async fn leave_out_accounts_over(state: &AppState, owner: Uuid, (five_hour_limit, weekly_limit): (f64, f64), options: &mut [StartOption]) -> ApiResult<Vec<String>> {
    let accounts = accounts_of(state, owner).await?;
    let now = Utc::now();
    let resets = |at: Option<DateTime<Utc>>| at.map(|at| format!(", resets {}", at.format("%-d %b %H:%M UTC"))).unwrap_or_default();
    let mut left_out = Vec::new();

    for option in options {
        let agent = option.agent;

        option.found.retain(|candidate| {
            let windows: Vec<UsageWindow> = accounts
                .iter()
                .find(|account| account.agent == agent && account.account == candidate.account)
                .map(|account| account.windows.iter().filter(|window| window.resets_at.is_none_or(|reset| reset > now)).cloned().collect())
                .unwrap_or_default();
            let mut over: Vec<String> = windows_over(&windows, five_hour_limit, weekly_limit, "the swarm's").into_iter().map(|(window, over)| format!("{over}{}", resets(window.resets_at))).collect();

            if over.is_empty() && candidate.usage.limited {
                over.push(format!("at its usage limit{}", resets(candidate.usage.frees_at)));
            }

            if over.is_empty() {
                return true;
            }

            let line = format!("{}: {}", account_label(&accounts, agent.as_str(), Some(&candidate.account)), over.join("; "));

            if !left_out.contains(&line) {
                left_out.push(line);
            }

            false
        });
    }

    Ok(left_out)
}

fn short_name(agent: AgentId) -> &'static str {
    match agent {
        AgentId::Claude => "Claude",
        other => other.display_name(),
    }
}

fn account_label(accounts: &[Account], agent: &str, account: Option<&str>) -> String {
    let signed_in = accounts.iter().find(|candidate| candidate.agent.as_str() == agent && account == Some(candidate.account.as_str()));

    match (signed_in, parse_enum::<AgentId>(agent)) {
        (Some(signed_in), _) => signed_in.label.clone(),
        (None, Ok(agent)) => short_name(agent).to_string(),
        (None, Err(_)) => "Chat".to_string(),
    }
}

fn runner_label(accounts: &[Account], agent: &str, account: Option<&str>, model: Option<&str>) -> String {
    let account = account_label(accounts, agent, account);

    match model {
        Some(model) => format!("{account} · {}", model_label(model)),
        None => account,
    }
}

fn model_label(model: &str) -> String {
    let Some(name) = model.strip_prefix("claude-") else {
        return model.to_string();
    };
    let is_number = |part: &&str| part.len() < 8 && part.chars().all(|letter| letter.is_ascii_digit());
    let parts: Vec<&str> = name.split('[').next().unwrap_or(name).split('-').collect();
    let version: Vec<&str> = parts.iter().copied().filter(is_number).collect();
    let family = parts.iter().find(|part| part.chars().all(|letter| letter.is_ascii_alphabetic())).copied().unwrap_or(name);
    let (first, rest) = family.split_at(family.chars().next().map_or(0, char::len_utf8));

    format!("{}{rest} {}", first.to_uppercase(), version.join(".")).trim_end().to_string()
}

pub async fn usage_for(state: &AppState, owner: Uuid, group: Option<Uuid>) -> ApiResult<Usage> {
    let now = Utc::now();
    let accounts = accounts_of(state, owner).await?;
    let tokens = tokens_of(state, owner).await?;
    let writing = tokens_a_minute_of(state, owner).await?;
    let agents = agents_of(state, owner).await?;
    let mut flags = flags_of(state, &agents, &tokens).await?;
    let rows: Vec<Row> = agents
        .into_iter()
        .filter(|agent| group.is_none() || agent.group_id == group)
        .map(|agent| {
            let used = tokens.get(&agent.id()).copied().unwrap_or_default();

            Row {
                agent_id: agent.id(),
                conversation_id: agent.conversation_id,
                name: agent.name(),
                kind: agent.kind(),
                group_id: agent.group_id,
                runner: agent.runner(&accounts),
                state: agent.state(now),
                tokens_5m: used.five_minutes,
                tokens_1h: used.hour,
                tokens_24h: used.day,
                tokens_per_minute: writing.get(&agent.id()).copied().unwrap_or_default(),
                cost_24h: used.cost,
                turn_seconds: agent.turn_seconds,
                commits_1h: agent.commits_1h,
                queued: agent.queued,
                flags: flags.remove(&agent.conversation_id).unwrap_or_default(),
            }
        })
        .collect();

    let windows = accounts
        .into_iter()
        .filter(|account| matches!(account.agent, AgentId::Claude | AgentId::Codex))
        .map(|account| {
            let usage = usage_of(&account.windows, now);
            let used = |left: f64| 100.0 - left;

            AccountWindows { label: account.label, agent: account.agent, account: account.account, five_hour_percent: usage.five_left.map(used), weekly_percent: usage.week_left.map(used) }
        })
        .collect();

    let budget = Budget { daily_tokens: crate::swarm::daily_cap(state, owner).await?, used_today: crate::swarm::tokens_today(state, owner).await?, groups: budgets_of(state, owner, (state.config.clock)()).await? };
    let mut usage = Usage { budget, windows, rows };
    usage.sort("tokens_1h", true);

    Ok(usage)
}

pub async fn get(State(state): State<AppState>, user: AuthUser, Query(query): Query<UsageQuery>) -> ApiResult<Json<Usage>> {
    if let Some(group) = query.group {
        crate::groups::find_owned(&state, group, user.id).await?;
    }

    Ok(Json(usage_for(&state, user.id, query.group).await?))
}

async fn group_budgets(state: &AppState, owner: Uuid) -> ApiResult<Vec<GroupBudgetSetting>> {
    let budgets = sqlx::query_as::<_, GroupBudgetSetting>("select b.group_id, b.daily_tokens from swarm_group_budgets b join groups g on g.id = b.group_id where b.owner = $1 order by g.created_at, g.id").bind(owner).fetch_all(&state.pool).await?;

    Ok(budgets)
}

pub async fn get_settings(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Settings>> {
    let group_budgets = group_budgets(&state, user.id).await?;
    let Json(swarm) = crate::swarm::get_settings(State(state), user).await?;

    Ok(Json(Settings { swarm, group_budgets: Some(group_budgets) }))
}

pub async fn put_settings(State(state): State<AppState>, user: AuthUser, Json(request): Json<SettingsRequest>) -> ApiResult<Json<Settings>> {
    let owner = user.id;

    if let Some(budgets) = &request.group_budgets {
        let mut groups = HashSet::new();

        for budget in budgets {
            crate::groups::find_owned(&state, budget.group_id, owner).await?;

            if budget.daily_tokens <= 0 {
                return Err(ApiError::bad_request("group_budget_invalid", "Enter a daily budget of 1 token or more for each group."));
            }

            if !groups.insert(budget.group_id) {
                return Err(ApiError::bad_request("group_budget_repeated", "Give each group one daily budget."));
            }
        }
    }

    let Json(swarm) = crate::swarm::put_settings(State(state.clone()), user, Json(request.swarm)).await?;

    if let Some(budgets) = request.group_budgets {
        let mut tx = state.pool.begin().await?;
        sqlx::query("delete from swarm_group_budgets where owner = $1").bind(owner).execute(&mut *tx).await?;

        for budget in budgets {
            sqlx::query("insert into swarm_group_budgets (owner, group_id, daily_tokens) values ($1, $2, $3) on conflict (owner, group_id) do update set daily_tokens = excluded.daily_tokens")
                .bind(owner)
                .bind(budget.group_id)
                .bind(budget.daily_tokens)
                .execute(&mut *tx)
                .await?;
        }

        tx.commit().await?;
    }

    changed(&state, owner);

    Ok(Json(Settings { swarm, group_budgets: Some(group_budgets(&state, owner).await?) }))
}

async fn agent_in(state: &AppState, owner: Uuid, conversation_id: Uuid) -> ApiResult<SwarmAgent> {
    let agent = agents_of(state, owner).await?.into_iter().find(|agent| agent.conversation_id == conversation_id);

    agent.ok_or_else(|| ApiError::not_found("That swarm agent"))
}

pub async fn move_agent(state: &AppState, owner: Uuid, conversation_id: Uuid, runner: SwarmRunner, reason: &str) -> ApiResult<Moved> {
    let agent = agent_in(state, owner, conversation_id).await?;
    let result = crate::continuation::switch_swarm_agent(state, owner, conversation_id, runner, reason).await?;
    let label = runner_of(state, owner, conversation_id).await?;

    Ok(Moved { name: agent.name(), label, switched: result["switched"] == true, pending: result["pending"] == true })
}

async fn runner_of(state: &AppState, owner: Uuid, conversation_id: Uuid) -> ApiResult<String> {
    let accounts = accounts_of(state, owner).await?;

    Ok(agent_in(state, owner, conversation_id).await?.runner(&accounts).label)
}

pub async fn moved(state: &AppState, owner: Uuid, conversation_id: Uuid, reason: &str) -> ApiResult<()> {
    let name = agent_in(state, owner, conversation_id).await?.name();
    let label = runner_of(state, owner, conversation_id).await?;
    crate::swarm::post_as_overseer(state, owner, &format!("Moved {name} to {label}: {reason}")).await?;
    crate::swarm::changed(state, owner);
    changed(state, owner);

    Ok(())
}

pub async fn pause_agent(state: &AppState, owner: Uuid, conversation_id: Uuid, reason: &str, lifts_at: Option<DateTime<Utc>>) -> ApiResult<String> {
    let agent = agent_in(state, owner, conversation_id).await?;
    let on_duty = Some(agent.id()).filter(|_| agent.duty_state.is_some());

    if agent.turn_seconds.is_some() && !state.hub.is_online(agent.node_id) {
        return Err(crate::nodes::node_offline());
    }

    if let Some(holder_id) = on_duty {
        crate::duties::pause_for(state, holder_id).await?;
    }

    sqlx::query(
        "insert into swarm_holds (conversation_id, holds_queue, carries_on, lifts_at) values ($1, $2, $3, $4)
         on conflict (conversation_id) do update set held_at = excluded.held_at, holds_queue = excluded.holds_queue, carries_on = excluded.carries_on, lifts_at = excluded.lifts_at",
    )
    .bind(conversation_id)
    .bind(on_duty.is_none())
    .bind(on_duty.is_some() || agent.turn_seconds.is_some())
    .bind(lifts_at)
    .execute(&state.pool)
    .await?;

    if agent.turn_seconds.is_some() {
        crate::prompts::stop(state, owner, conversation_id).await?;
    }

    let name = agent.name();
    crate::swarm::post_as_overseer(state, owner, &format!("Paused {name}: {reason}")).await?;
    crate::swarm::changed(state, owner);
    changed(state, owner);

    Ok(name)
}

pub async fn is_held(state: &AppState, conversation_id: Uuid) -> ApiResult<bool> {
    let held = sqlx::query_scalar::<_, bool>("select exists (select 1 from swarm_holds where conversation_id = $1 and holds_queue)").bind(conversation_id).fetch_one(&state.pool).await?;

    Ok(held)
}

pub async fn release(state: &AppState, owner: Uuid, conversation_id: Uuid) -> ApiResult<()> {
    let released = sqlx::query("update swarm_holds h set holds_queue = false, carries_on = false from conversations c where h.holds_queue and h.conversation_id = $1 and c.id = h.conversation_id and c.owner = $2").bind(conversation_id).bind(owner).execute(&state.pool).await?;

    if released.rows_affected() > 0 {
        crate::swarm::changed(state, owner);
        changed(state, owner);
    }

    Ok(())
}

pub async fn stays_paused(state: &AppState, holder_id: Uuid) -> ApiResult<()> {
    sqlx::query("update swarm_holds h set carries_on = false from conversations c where c.id = h.conversation_id and (c.assistant_id = $1 or c.id = $1)").bind(holder_id).execute(&state.pool).await?;

    Ok(())
}

async fn lift_due(state: &AppState) -> ApiResult<()> {
    let due = sqlx::query_as::<_, DueHold>("select h.conversation_id, c.owner, coalesce(c.assistant_id, c.id) as agent_id, h.holds_queue, h.carries_on from swarm_holds h join conversations c on c.id = h.conversation_id where h.lifts_at <= $1 and c.archived_at is null order by h.held_at, h.conversation_id")
        .bind((state.config.clock)())
        .fetch_all(&state.pool)
        .await?;

    for hold in due {
        let conversation_id = hold.conversation_id;

        if let Err(error) = lift(state, hold).await {
            let cause = error.into_cause();
            tracing::warn!("could not lift the budget pause of {conversation_id}: {cause}");
        }
    }

    Ok(())
}

async fn lift(state: &AppState, hold: DueHold) -> ApiResult<()> {
    let DueHold { conversation_id, owner, agent_id, holds_queue, carries_on } = hold;

    if carries_on && !holds_queue {
        crate::duties::resume_for(state, agent_id).await?;
    }

    let mut tx = state.pool.begin().await?;
    let lifted = sqlx::query_scalar::<_, bool>("delete from swarm_holds where conversation_id = $1 and lifts_at <= $2 returning holds_queue").bind(conversation_id).bind((state.config.clock)()).fetch_optional(&mut *tx).await?;

    if lifted != Some(true) {
        tx.commit().await?;
        changed(state, owner);

        return Ok(());
    }

    if carries_on && !crate::prompts::has_queued(&mut *tx, conversation_id).await? {
        crate::store::enqueue(&mut tx, conversation_id, CARRY_ON, &[], None).await?;
    }

    tx.commit().await?;
    crate::store::publish_queue(state, owner, conversation_id).await?;

    if crate::chats::is_chat(&crate::store::find_owned(&state.pool, conversation_id, owner).await?) {
        crate::chats::pump_queue(state, owner, conversation_id).await?;
    } else {
        crate::prompts::pump(state, conversation_id, false).await?;
    }

    crate::swarm::changed(state, owner);
    changed(state, owner);

    Ok(())
}

pub async fn overseer_summary(state: &AppState, owner: Uuid) -> ApiResult<String> {
    let usage = usage_for(state, owner, None).await?;

    Ok(format!("\n\nSwarm usage, the {OVERSEER_AGENTS} agents that used the most in the last hour. Read the rest with swarm_usage, move an agent with swarm_move_agent and pause one with swarm_pause_agent.\n{}", usage.summary(OVERSEER_AGENTS)))
}

pub async fn tell_overseer_node_is_back(state: &AppState, node_id: Uuid, offline_since: DateTime<Utc>, waiting: &[(Uuid, Uuid)]) -> ApiResult<()> {
    let owners: HashSet<Uuid> = waiting.iter().map(|(_, owner)| *owner).collect();
    let node = sqlx::query_scalar::<_, String>("select name from nodes where id = $1").bind(node_id).fetch_one(&state.pool).await?;

    for owner in owners {
        let overseer = sqlx::query_scalar::<_, Uuid>("select a.id from duties d join assistants a on a.id = d.assistant_id where d.owner = $1 and d.swarm_overseer and not d.paused and a.archived_at is null").bind(owner).fetch_optional(&state.pool).await?;
        let Some(overseer) = overseer else {
            continue;
        };
        let agents: String = agents_of(state, owner)
            .await?
            .iter()
            .filter(|agent| !agent.overseer && agent.queued > 0 && waiting.contains(&(agent.conversation_id, owner)))
            .map(|agent| format!("\n- {} ({}): {}", agent.name(), agent.conversation_id, agent.waiting_messages()))
            .collect();

        if agents.is_empty() {
            continue;
        }

        let text = format!("{node} is online again. It was offline since {}. These agents on it had messages waiting:{agents}\n\nThe messages go out on their own. Check the status of these agents once with swarm_usage.", offline_since.format("%-d %b %H:%M UTC"));
        let request = mycelium_proto::api::PromptRequest { text, origin: Some(crate::watches::EVENT_ORIGIN.to_string()), ..Default::default() };
        crate::assistants::wake(state, owner, overseer, request, &crate::assistants::StartOverrides::default()).await?;
    }

    Ok(())
}

pub async fn guard_regularly(state: AppState) {
    run_while_ready(&state, "keep the swarm within its budgets and usage windows", state.config.scheduler_tick * GUARD_TICKS, || guard(&state)).await;
}

async fn guard(state: &AppState) -> ApiResult<()> {
    lift_due(state).await?;
    let owners = sqlx::query_scalar::<_, Uuid>("select owner from swarm_group_budgets union select n.created_by from logins l join nodes n on n.id = l.node_id where l.agent = 'claude' and l.state = 'signed_in' and n.revoked_at is null").fetch_all(&state.pool).await?;

    for owner in owners {
        if let Err(error) = guard_swarm(state, owner).await {
            let cause = error.into_cause();
            tracing::warn!("could not guard the swarm of {owner}: {cause}");
        }
    }

    Ok(())
}

async fn guard_swarm(state: &AppState, owner: Uuid) -> ApiResult<()> {
    let now = (state.config.clock)();
    let resets_at = (now.date_naive() + Days::new(1)).and_time(NaiveTime::MIN).and_utc();
    let over_budget: Vec<GroupBudget> = budgets_of(state, owner, now).await?.into_iter().filter(|budget| budget.used_today >= budget.daily_tokens).collect();

    for agent in agents_of(state, owner).await?.into_iter().filter(|agent| !agent.paused) {
        let budget = over_budget.iter().find(|budget| agent.group_id == Some(budget.group_id));
        let guarded = match budget {
            Some(budget) if agent.has_work() && !agent.may_overspend => {
                let reason = format!("{} is over its daily budget ({} of {}).", budget.name, grouped(budget.used_today), grouped(budget.daily_tokens));

                pause_agent(state, owner, agent.conversation_id, &reason, Some(resets_at)).await.map(|_| ())
            }
            _ => move_near_limit(state, owner, &agent).await,
        };

        if let Err(error) = guarded {
            let cause = error.into_cause();
            tracing::warn!("could not guard swarm agent {}: {cause}", agent.conversation_id);
        }
    }

    Ok(())
}

async fn move_near_limit(state: &AppState, owner: Uuid, agent: &SwarmAgent) -> ApiResult<()> {
    if agent.agent != AgentId::Claude.as_str() || agent.moving {
        return Ok(());
    }

    let claude = candidates(state, owner, AgentId::Claude, Some(agent.node_id)).await?;
    let Some(current) = claude.iter().find(|candidate| agent.account.as_ref() == Some(&candidate.account)) else {
        return Ok(());
    };
    let used = 100.0 - current.usage.five_left.unwrap_or(100.0);

    if used < NEAR_LIMIT_PERCENT || (agent.status == "failed" && !current.usage.limited) {
        return Ok(());
    }

    let has_room = |candidate: &&Candidate| !candidate.usage.limited && candidate.usage.five_left.or(candidate.usage.week_left).is_some_and(|left| 100.0 - left < ROOM_PERCENT);
    let other_claude = most_left(claude.iter().filter(|candidate| candidate.account != current.account).filter(has_room)).map(|candidate| (AgentId::Claude, candidate.account.clone()));
    let chosen = match other_claude {
        Some(chosen) => Some(chosen),
        None if crate::opencode::startable(state, agent.node_id, AgentId::Codex.as_str()).await? == Some(true) => {
            let codex = candidates(state, owner, AgentId::Codex, Some(agent.node_id)).await?;

            most_left(codex.iter().filter(has_room)).map(|candidate| (AgentId::Codex, candidate.account.clone()))
        }
        None => None,
    };
    let Some((runner, account)) = chosen else {
        return Ok(());
    };
    let accounts = accounts_of(state, owner).await?;
    let reason = format!("{} is at {}% of its 5-hour window.", account_label(&accounts, &agent.agent, agent.account.as_deref()), used.round());
    move_agent(state, owner, agent.conversation_id, SwarmRunner { agent: Some(runner), account: Some(account) }, &reason).await?;

    Ok(())
}
