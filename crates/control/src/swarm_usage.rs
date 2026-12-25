use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::routing::usage_of;
use crate::state::AppState;
use crate::store::{CONVERSATION_GROUP_SQL, parse_enum, turn_has_ended_of};
use axum::Json;
use axum::extract::{Query, State};
use chrono::{DateTime, Utc};
use mycelium_proto::conversation::{AgentId, UsageWindow};
use mycelium_proto::stream::StreamMessage;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

const CHANGE_INTERVAL: Duration = Duration::from_secs(10);

static LAST_CHANGE: LazyLock<Mutex<HashMap<Uuid, (Instant, bool)>>> = LazyLock::new(Mutex::default);

#[derive(sqlx::FromRow)]
struct SwarmAgent {
    conversation_id: Uuid,
    assistant_id: Option<Uuid>,
    title: String,
    group_id: Option<Uuid>,
    agent: String,
    account: Option<String>,
    model: Option<String>,
    status: String,
    resume_at: Option<DateTime<Utc>>,
    duty_state: Option<String>,
    overseer: bool,
    messenger: bool,
    queued: i64,
    turn_seconds: Option<i64>,
}

#[derive(sqlx::FromRow, Default, Clone, Copy)]
struct Tokens {
    five_minutes: i64,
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
    windows: Vec<AccountWindows>,
    rows: Vec<Row>,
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
    cost_24h: f64,
    turn_seconds: Option<i64>,
    commits_1h: Option<i64>,
    queued: i64,
}

#[derive(Serialize)]
struct Runner {
    agent: String,
    account: Option<String>,
    model: Option<String>,
    label: String,
}

#[derive(Deserialize)]
pub struct UsageQuery {
    group: Option<Uuid>,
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

    fn runner(&self, accounts: &[Account]) -> Runner {
        let label = runner_label(accounts, &self.agent, self.account.as_deref(), self.model.as_deref());

        Runner { agent: self.agent.clone(), account: self.account.clone(), model: self.model.clone(), label }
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
    let agents = sqlx::query_as::<_, SwarmAgent>(sqlx::AssertSqlSafe(format!(
        "select c.id as conversation_id, a.id as assistant_id, coalesce(a.name, c.title) as title, (select {CONVERSATION_GROUP_SQL} from conversations where id = c.id) as group_id,
                c.agent, c.account, coalesce(c.model, (select u.model from usage_turns u where u.conversation_id = c.id and u.agent = c.agent and u.model is not null order by u.id desc limit 1)) as model,
                c.status, c.resume_at, d.state as duty_state, coalesce(d.swarm_overseer, false) as overseer,
                exists (select 1 from group_connections g where g.messenger_id = a.id and g.revoked_at is null) as messenger,
                (select count(*) from queued_prompts q where q.conversation_id = c.id) as queued,
                case when c.status in ('working', 'input') and not {} then
                    (select extract(epoch from now() - e.created_at)::bigint from events e where e.conversation_id = c.id and e.kind = 'user_message' order by e.seq desc limit 1)
                end as turn_seconds
         from conversations c left join assistants a on a.conversation_id = c.id and a.archived_at is null left join duties d on d.assistant_id = a.id
         where c.owner = $1 and c.archived_at is null
           and (a.id is not null or (c.managed_by is not null and c.flagged_at is null and c.assistant_id is null and c.side_kind is distinct from 'subagent'))
         order by c.created_at, c.id",
        turn_has_ended_of("c.id"),
    )))
    .bind(owner)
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
    let mut rows: Vec<Row> = agents_of(state, owner)
        .await?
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
                cost_24h: used.cost,
                turn_seconds: agent.turn_seconds,
                commits_1h: None,
                queued: agent.queued,
            }
        })
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row.tokens_1h));

    let windows = accounts
        .into_iter()
        .filter(|account| matches!(account.agent, AgentId::Claude | AgentId::Codex))
        .map(|account| {
            let usage = usage_of(&account.windows, now);
            let used = |left: f64| 100.0 - left;

            AccountWindows { label: account.label, agent: account.agent, account: account.account, five_hour_percent: usage.five_left.map(used), weekly_percent: usage.week_left.map(used) }
        })
        .collect();

    Ok(Usage { windows, rows })
}

pub async fn get(State(state): State<AppState>, user: AuthUser, Query(query): Query<UsageQuery>) -> ApiResult<Json<Usage>> {
    if let Some(group) = query.group {
        crate::groups::find_owned(&state, group, user.id).await?;
    }

    Ok(Json(usage_for(&state, user.id, query.group).await?))
}
