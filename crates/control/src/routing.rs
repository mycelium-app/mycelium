use crate::agent_settings;
use crate::continuation::{self, Target};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::{CONVERSATION_COLUMNS, ConversationRow, TURN_HAS_ENDED, find_owned, parse_enum};
use chrono::{DateTime, Utc};
use mycelium_proto::api::ModelChoice;
use mycelium_proto::conversation::{AgentId, UsageWindow};
use mycelium_proto::routing::Routing;
use mycelium_proto::stream::StreamMessage;
use serde_json::{Value, json};
use sqlx::types::Json;
use uuid::Uuid;

const FIVE_HOUR: &str = "five_hour";
const SEVEN_DAY: &str = "seven_day";
const FULL: f64 = 100.0;
const UNKNOWN: f64 = -1.0;
pub const CONVERSATIONS_WAITING_FOR_A_NODE: &str = "select c.id, c.owner from (
         select c.id, c.owner, c.resume_at from conversations c join nodes n on n.id = $1 and c.owner = n.created_by where c.archived_at is null and ((c.routing is null and c.node_id = $1 and c.resume_at > now()) or c.routing is not null
           and (c.resume_at > now() or (c.status = 'failed' and c.resume_at is null and c.parent_id is null and c.limit_resumes < $2)))
         offset 0
     ) c
     where c.resume_at > now() or (coalesce((select s.on_usage_limit from user_settings s where s.owner = c.owner), 'resume') = 'resume' and exists (select 1 from events e where e.conversation_id = c.id and e.kind = 'error' and e.payload ? 'usage_limit'
         and e.seq > coalesce((select max(u.seq) from events u where u.conversation_id = c.id and u.kind = 'user_message'), 0)))";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Usage {
    pub limited: bool,
    pub five_left: Option<f64>,
    pub week_left: Option<f64>,
    pub week_resets: Option<DateTime<Utc>>,
    pub frees_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub node_id: Uuid,
    pub account: String,
    pub usage: Usage,
    pub out_of_credits: bool,
}

struct Move {
    target: Target,
    reason: &'static str,
    detail: Value,
}

pub fn usage_of(windows: &[UsageWindow], now: DateTime<Utc>) -> Usage {
    let left = |name: &str| {
        windows.iter().find(|window| window.name == name).map(|window| if window.resets_at.is_some_and(|reset| reset <= now) { FULL } else { (FULL - window.used_percent).clamp(0.0, FULL) })
    };
    let five_left = left(FIVE_HOUR);
    let week_left = left(SEVEN_DAY);
    let week_resets = windows.iter().find(|window| window.name == SEVEN_DAY).and_then(|window| window.resets_at).filter(|reset| *reset > now);
    let limiting = windows.iter().filter(|window| [FIVE_HOUR, SEVEN_DAY].contains(&window.name.as_str()) && window.used_percent >= FULL);
    let frees_at = limiting.filter_map(|window| window.resets_at).filter(|reset| *reset > now).max();

    Usage { limited: [five_left, week_left].into_iter().flatten().any(|remaining| remaining <= 0.0), five_left, week_left, week_resets, frees_at }
}

fn usage_with_fallback(windows: &[UsageWindow], usage_left: Option<i16>, now: DateTime<Utc>) -> Usage {
    match usage_left.filter(|_| windows.is_empty()) {
        Some(left) => Usage { limited: left <= 0, five_left: Some(f64::from(left)), week_left: None, week_resets: None, frees_at: None },
        None => usage_of(windows, now),
    }
}

fn standing(candidate: &Candidate) -> (bool, Option<std::cmp::Reverse<DateTime<Utc>>>, f64, f64) {
    let usage = candidate.usage;

    (usage.five_left.is_some(), usage.week_resets.map(std::cmp::Reverse), usage.five_left.unwrap_or(UNKNOWN), usage.week_left.unwrap_or(UNKNOWN))
}

pub fn most_left<'a>(candidates: impl Iterator<Item = &'a Candidate>) -> Option<&'a Candidate> {
    candidates.max_by(|left, right| standing(left).partial_cmp(&standing(right)).unwrap_or(std::cmp::Ordering::Equal).then_with(|| right.account.cmp(&left.account)))
}

pub fn best(candidates: &[Candidate]) -> Option<&Candidate> {
    most_left(candidates.iter().filter(|candidate| !candidate.usage.limited))
}

#[derive(sqlx::FromRow)]
struct LoginReading {
    agent: String,
    node_id: Uuid,
    account: String,
    usage_windows: Json<Vec<UsageWindow>>,
    usage_left: Option<i16>,
    usage_read_at: Option<DateTime<Utc>>,
    out_of_credits: Option<bool>,
    limit_recorded_at: Option<DateTime<Utc>>,
    limited_until: Option<DateTime<Utc>>,
}

fn usage_of_login(login: &LoginReading, now: DateTime<Utc>) -> Usage {
    let mut usage = usage_with_fallback(&login.usage_windows.0, login.usage_left, now);

    if recorded_limit_holds(login, usage.limited, now) {
        usage.limited = true;
        usage.frees_at = usage.frees_at.into_iter().chain(login.limited_until).max();
    }

    usage
}

fn out_of_credits(login: &LoginReading, now: DateTime<Utc>) -> bool {
    login.limited_until.is_none() && recorded_limit_holds(login, false, now)
}

fn recorded_limit_holds(login: &LoginReading, spent: bool, now: DateTime<Utc>) -> bool {
    let Some(recorded) = login.limit_recorded_at else {
        return false;
    };

    match login.limited_until {
        Some(_) => spent || !login.usage_read_at.is_some_and(|read| read > recorded) || (login.usage_windows.0.is_empty() && login.usage_left.is_none()),
        None => credits_refusal_holds(recorded, login.usage_read_at, login.out_of_credits, &login.usage_windows.0, now),
    }
}

pub fn credits_refusal_holds(recorded: DateTime<Utc>, read_at: Option<DateTime<Utc>>, balance_empty: Option<bool>, windows: &[UsageWindow], now: DateTime<Utc>) -> bool {
    if usage_of(windows, now).limited {
        return true;
    }

    if windows.is_empty() {
        return !read_at.is_some_and(|read| read > recorded) || balance_empty != Some(false);
    }

    if read_at.is_some_and(|read| read > recorded) {
        return balance_empty != Some(false) && !windows.iter().any(|window| period_start(window).is_some_and(|start| start > recorded));
    }

    false
}

fn period_start(window: &UsageWindow) -> Option<DateTime<Utc>> {
    let length = match window.name.as_str() {
        FIVE_HOUR => chrono::Duration::hours(5),
        SEVEN_DAY => chrono::Duration::days(7),
        _ => return None,
    };

    window.resets_at.map(|reset| reset - length)
}

pub async fn candidates(state: &AppState, owner: Uuid, agent: AgentId, node_id: Option<Uuid>) -> ApiResult<Vec<Candidate>> {
    let logins = signed_in_logins(state, owner, Some(agent), node_id).await?;

    Ok(logins.into_iter().filter(|login| login.online).map(|login| login.candidate).collect())
}

pub struct SignedIn {
    pub agent: AgentId,
    pub online: bool,
    pub candidate: Candidate,
}

pub async fn signed_in_logins(state: &AppState, owner: Uuid, agent: Option<AgentId>, node_id: Option<Uuid>) -> ApiResult<Vec<SignedIn>> {
    let logins = sqlx::query_as::<_, LoginReading>(
        "select l.agent, l.node_id, l.account, l.usage_windows, l.usage_left, l.usage_read_at, l.out_of_credits, a.recorded_at as limit_recorded_at, a.limited_until from logins l join nodes n on n.id = l.node_id
         left join account_limits a on a.node_id = l.node_id and a.agent = l.agent and a.account = l.account and (a.limited_until is null or a.limited_until > now())
         where n.created_by = $1 and n.revoked_at is null and ($2::text is null or l.agent = $2) and l.state = 'signed_in' and l.account is not null and ($3::uuid is null or l.node_id = $3)
         order by l.agent, l.account",
    )
    .bind(owner)
    .bind(agent.map(AgentId::as_str))
    .bind(node_id)
    .fetch_all(&state.pool)
    .await?;
    let now = Utc::now();
    let mut signed_in = Vec::new();

    for login in logins {
        let candidate = Candidate { node_id: login.node_id, usage: usage_of_login(&login, now), out_of_credits: out_of_credits(&login, now), account: login.account.clone() };
        signed_in.push(SignedIn { agent: parse_enum(&login.agent)?, online: state.hub.is_online(login.node_id), candidate });
    }

    Ok(signed_in)
}

pub async fn same_node_target(state: &AppState, row: &ConversationRow, mut target: Target) -> ApiResult<Target> {
    if !state.hub.is_online(row.node_id) {
        return Err(crate::nodes::node_offline());
    }

    if target.agent.is_empty() {
        target.agent.clone_from(&row.agent);
    }

    let agent: AgentId = parse_enum(&target.agent).map_err(|_| ApiError::bad_request("agent_unknown", "Choose Claude Code, Codex or Mistral Vibe."))?;
    let available = sqlx::query_scalar::<_, bool>("select available from agents where node_id = $1 and agent = $2").bind(row.node_id).bind(agent.as_str()).fetch_optional(&state.pool).await?;

    if available != Some(true) {
        return Err(ApiError::conflict("agent_unavailable", format!("{} is unavailable on this conversation's node.", agent.display_name())));
    }

    let mut found = candidates(state, row.owner, agent, Some(row.node_id)).await?;

    if let Some(account) = &target.account {
        found.retain(|candidate| &candidate.account == account);
    }

    let Some(chosen) = best(&found) else {
        let message = match (found.is_empty(), &target.account) {
            (true, Some(account)) => format!("{account} is not signed in to {} on this conversation's node.", agent.display_name()),
            (true, None) => format!("No {} account is signed in on this conversation's node.", agent.display_name()),
            (false, Some(account)) => format!("{account} has reached its usage limit."),
            (false, None) => format!("Every signed-in {} account on this conversation's node has reached its usage limit.", agent.display_name()),
        };

        return Err(ApiError::conflict("no_routing_choice", message));
    };
    let current = found.iter().find(|candidate| !candidate.usage.limited && row.agent == target.agent && row.account.as_ref() == Some(&candidate.account));
    target.account = Some(current.unwrap_or(chosen).account.clone());
    target.node_id = Some(row.node_id);

    if let Some(model) = target.model.as_mut() {
        let offered = crate::prompts::offered_models(state, row.owner, row.node_id, agent.as_str()).await?;

        if !offered.is_empty() {
            *model = crate::prompts::resolve_model(&offered, model).map_err(|message| ApiError::bad_request("model_unknown", message))?;
        }
    }

    Ok(target)
}

fn any_account(agent: AgentId) -> ModelChoice {
    ModelChoice { agent: Some(agent), provider_id: None, model: None, account: None, any_model: false }
}

async fn entries_of(state: &AppState, owner: Uuid, routing: Routing) -> ApiResult<Vec<ModelChoice>> {
    match routing {
        Routing::AnyModel => Ok(agent_settings::read(state, owner).await?.any_model),
        single => Ok(single.agent().map(any_account).into_iter().collect()),
    }
}

pub struct Start {
    pub agent: AgentId,
    pub account: String,
    pub model: Option<String>,
}

pub async fn start_pick(state: &AppState, owner: Uuid, node_id: Uuid, routing: Routing) -> ApiResult<Start> {
    let entries = entries_of(state, owner, routing).await?;
    let mut exhausted: Option<Start> = None;

    for entry in &entries {
        let Some(agent) = entry.agent else {
            continue;
        };
        let mut found = candidates(state, owner, agent, Some(node_id)).await?;

        if let Some(account) = &entry.account {
            found.retain(|candidate| &candidate.account == account);
        }

        if let Some(chosen) = best(&found) {
            return Ok(Start { agent, account: chosen.account.clone(), model: entry.model.clone() });
        }

        if exhausted.is_none() && let Some(chosen) = most_left(found.iter()) {
            exhausted = Some(Start { agent, account: chosen.account.clone(), model: entry.model.clone() });
        }
    }

    exhausted.ok_or_else(|| match routing.agent() {
        Some(agent) => ApiError::conflict("no_routing_choice", format!("No {} account is signed in on this node. Sign in to one in Settings, Accounts and nodes, or choose another node.", agent.display_name())),
        None => ApiError::conflict("no_routing_choice", "Nothing in your Any model list can start on this node. Sign in to an account it lists, or edit the list in Settings, Agents."),
    })
}

pub async fn for_agent_start(state: &AppState, owner: Uuid, node_id: Uuid, asked: Option<Routing>, account: Option<&str>, kept_agent: Option<AgentId>) -> ApiResult<Option<Routing>> {
    if asked.is_some() {
        return Ok(asked);
    }

    if account.is_some() {
        return Ok(None);
    }

    let routing = kept_agent.map_or(Routing::AnyModel, Routing::for_agent);
    let pickable = start_pick(state, owner, node_id, routing).await.is_ok();

    Ok(pickable.then_some(routing))
}

fn matches_current(entry: &ModelChoice, row: &ConversationRow) -> bool {
    match (entry.agent, entry.provider_id) {
        (Some(agent), _) => agent.as_str() == row.agent && entry.account.as_ref().is_none_or(|account| row.account.as_ref() == Some(account)),
        (None, Some(provider_id)) => row.provider_id == Some(provider_id) && entry.model.as_ref().is_none_or(|model| row.model.as_ref() == Some(model)),
        _ => false,
    }
}

async fn folder_exists(state: &AppState, owner: Uuid, node_id: Uuid, cwd: &str) -> ApiResult<bool> {
    Ok(sqlx::query_scalar::<_, bool>("select exists (select 1 from project_checkouts c join projects p on p.id = c.project_id where p.owner = $1 and c.node_id = $2 and c.path = $3)").bind(owner).bind(node_id).bind(cwd).fetch_one(&state.pool).await?)
}

async fn target_for(state: &AppState, owner: Uuid, entry: &ModelChoice, row: &ConversationRow, leaving_current: bool) -> ApiResult<Option<Target>> {
    if let Some(agent) = entry.agent {
        let here = state.hub.is_online(row.node_id).then_some(row.node_id);
        let mut found = candidates(state, owner, agent, here).await?;

        found.retain(|candidate| !(leaving_current && agent.as_str() == row.agent && row.account.as_ref() == Some(&candidate.account) && candidate.node_id == row.node_id));

        if let Some(account) = &entry.account {
            found.retain(|candidate| &candidate.account == account);
        }

        if here.is_none() {
            let mut reachable = Vec::new();

            for candidate in found {
                if folder_exists(state, owner, candidate.node_id, &row.cwd).await? {
                    reachable.push(candidate);
                }
            }

            found = reachable;
        }

        let model = if agent.as_str() == row.agent { entry.model.clone().or_else(|| row.model.clone()) } else { entry.model.clone() };

        return Ok(best(&found).map(|chosen| Target { agent: agent.as_str().to_string(), account: Some(chosen.account.clone()), provider_id: None, model, node_id: Some(chosen.node_id), cwd: None }));
    }

    let Some(provider_id) = entry.provider_id else {
        return Ok(None);
    };
    let exists = sqlx::query_scalar::<_, bool>("select exists (select 1 from model_providers where id = $1 and owner = $2)").bind(provider_id).bind(owner).fetch_one(&state.pool).await?;

    Ok(exists.then(|| Target { agent: crate::chats::CHAT_AGENT.to_string(), account: None, provider_id: Some(provider_id), model: entry.model.clone(), node_id: None, cwd: None }))
}

fn limited_window(usage: Usage) -> &'static str {
    if usage.five_left.is_some_and(|left| left <= 0.0) { FIVE_HOUR } else { SEVEN_DAY }
}

async fn plan(state: &AppState, owner: Uuid, row: &ConversationRow, entries: &[ModelChoice], limit: Option<&str>, repick: bool) -> ApiResult<Option<Move>> {
    let current_agent = parse_enum::<AgentId>(&row.agent).ok();
    let on_current_node = match current_agent {
        Some(agent) => candidates(state, owner, agent, Some(row.node_id)).await?,
        None => Vec::new(),
    };
    let current_usage = on_current_node.iter().find(|candidate| row.account.as_ref() == Some(&candidate.account)).map(|candidate| candidate.usage);
    let (cause, window): (Option<&'static str>, Option<String>) = match (current_agent, limit) {
        (Some(_), Some(window)) => (Some("usage_limit"), Some(window.to_string())),
        (Some(_), None) if !state.hub.is_online(row.node_id) => (Some("offline"), None),
        (Some(_), None) if row.account.is_some() => match current_usage {
            None => (Some("signed_out"), None),
            Some(usage) if usage.limited => (Some("usage_limit"), Some(limited_window(usage).to_string())),
            Some(_) => (None, None),
        },
        _ => (None, None),
    };

    if cause.is_none() && !repick {
        return Ok(None);
    }

    let leaving_agent = current_agent.filter(|_| cause.is_some());
    let same_agent = leaving_agent.map(|agent| ModelChoice { model: row.model.clone(), ..any_account(agent) });
    let listed_first = entries.iter().filter(|entry| leaving_agent.is_some() && entry.agent == leaving_agent);
    let others = entries.iter().filter(|entry| leaving_agent.is_none() || entry.agent != leaving_agent);

    for entry in listed_first.chain(same_agent.iter()).chain(others) {
        if cause.is_none() && !repick && matches_current(entry, row) {
            return Ok(None);
        }

        let Some(target) = target_for(state, owner, entry, row, cause.is_some()).await? else {
            continue;
        };

        if cause.is_none() && target.agent == row.agent && target.account == row.account && target.node_id.is_none_or(|node_id| node_id == row.node_id) {
            return Ok(None);
        }

        let others_left = on_current_node.iter().any(|candidate| row.account.as_ref() != Some(&candidate.account) && !candidate.usage.limited);
        let every_account = cause.is_some() && !others_left && target.agent != row.agent;

        return Ok(Some(Move { reason: cause.unwrap_or("usage_returned"), detail: json!({"window": window, "every_account": every_account}), target }));
    }

    Ok(None)
}

pub async fn rebalance(state: &AppState, owner: Uuid, id: Uuid, limit: Option<&str>) -> ApiResult<bool> {
    let row = find_owned(&state.pool, id, owner).await?;
    let Some(routing) = row.routing.as_deref().and_then(Routing::parse) else {
        return Ok(false);
    };

    if row.side_kind.as_deref() == Some("subagent") {
        return Ok(false);
    }

    let entries = entries_of(state, owner, routing).await?;
    let Some(chosen) = plan(state, owner, &row, &entries, limit, false).await? else {
        return Ok(false);
    };

    continuation::continue_with(state, owner, id, chosen.target, Some(chosen.reason), chosen.detail, None).await?;

    Ok(true)
}

pub async fn before_turn(state: &AppState, conversation_id: Uuid) {
    let due = sqlx::query_scalar::<_, Uuid>(sqlx::AssertSqlSafe(format!(
        "select owner from conversations where id = $1 and routing is not null and (status in ('review', 'done') or (status in ('working', 'input') and {TURN_HAS_ENDED}))
           and exists (select 1 from queued_prompts where conversation_id = $1)",
    )))
    .bind(conversation_id)
    .fetch_optional(&state.pool)
    .await;

    let owner = match due {
        Ok(Some(owner)) => owner,
        Ok(None) => return,
        Err(cause) => {
            tracing::warn!("could not check whether {conversation_id} should change account before its turn: {cause}");

            return;
        }
    };

    if let Err(error) = rebalance(state, owner, conversation_id, None).await {
        tracing::warn!("could not re-pick the account of {conversation_id} before its turn: {}", error.message());
    }
}

pub async fn before_chat_turn(state: &AppState, owner: Uuid, id: Uuid) -> ApiResult<bool> {
    let row = find_owned(&state.pool, id, owner).await?;

    if row.routing.is_none() || row.status == "working" {
        return Ok(false);
    }

    let moved = match rebalance(state, owner, id, None).await {
        Ok(moved) => moved,
        Err(error) => {
            tracing::warn!("could not re-pick the model of {id} before its turn: {}", error.message());

            false
        }
    };

    if !moved {
        return Ok(false);
    }

    let after = find_owned(&state.pool, id, owner).await?;

    Ok(!crate::chats::is_chat(&after))
}

async fn record_limit(state: &AppState, owner: Uuid, id: Uuid, window: &str, until: Option<DateTime<Utc>>) -> ApiResult<()> {
    let row = find_owned(&state.pool, id, owner).await?;

    if let Some(account) = &row.account {
        sqlx::query("insert into account_limits (node_id, agent, account, limited_until) values ($1, $2, $3, case when $5 = 'credits' then null else coalesce($4, now() + interval '1 hour') end) on conflict (node_id, agent, account) do update set limited_until = excluded.limited_until, recorded_at = now()")
            .bind(row.node_id)
            .bind(&row.agent)
            .bind(account)
            .bind(until)
            .bind(window)
            .execute(&state.pool)
            .await?;
    }

    sqlx::query(
        "update logins set usage_left = 0,
             usage_windows = coalesce((select jsonb_agg(case when w->>'name' = $4 then jsonb_set(w, '{used_percent}', '100') else w end) from jsonb_array_elements(usage_windows) w), '[]')
         where node_id = $1 and agent = $2 and account = $3",
    )
    .bind(row.node_id)
    .bind(&row.agent)
    .bind(&row.account)
    .bind(window)
    .execute(&state.pool)
    .await?;

    Ok(())
}

pub async fn switch_after_limit(state: &AppState, owner: Uuid, conversation_id: Uuid, window: &str, until: Option<DateTime<Utc>>) -> bool {
    if let Err(error) = record_limit(state, owner, conversation_id, window, until).await {
        tracing::warn!("could not record the usage limit of {conversation_id}: {}", error.message());
    }

    match rebalance(state, owner, conversation_id, Some(window)).await {
        Ok(moved) => moved,
        Err(error) => {
            tracing::warn!("could not move {conversation_id} on after its usage limit: {}", error.message());

            false
        }
    }
}

pub async fn next_free_at(state: &AppState, owner: Uuid, conversation_id: Uuid) -> ApiResult<Option<DateTime<Utc>>> {
    let row = find_owned(&state.pool, conversation_id, owner).await?;
    let Some(routing) = row.routing.as_deref().and_then(Routing::parse) else {
        return Ok(None);
    };
    let here = state.hub.is_online(row.node_id).then_some(row.node_id);
    let mut earliest: Option<DateTime<Utc>> = None;

    for entry in entries_of(state, owner, routing).await? {
        let Some(agent) = entry.agent else {
            continue;
        };
        let found = candidates(state, owner, agent, here).await?;
        let others = found.iter().filter(|candidate| !(agent.as_str() == row.agent && row.account.as_ref() == Some(&candidate.account)));
        let frees = others.filter(|candidate| entry.account.as_ref().is_none_or(|account| &candidate.account == account)).filter_map(|candidate| candidate.usage.frees_at);

        earliest = earliest.into_iter().chain(frees).min();
    }

    Ok(earliest)
}

pub async fn wake_waiting(state: &AppState, node_id: Uuid) -> ApiResult<()> {
    let waiting = sqlx::query_as::<_, (Uuid, Uuid)>(CONVERSATIONS_WAITING_FOR_A_NODE).bind(node_id).bind(crate::usage_limits::AUTOMATIC_RESUME_CAP).fetch_all(&state.pool).await?;

    for (id, owner) in waiting {
        let row = find_owned(&state.pool, id, owner).await?;
        let current_free = match parse_enum::<AgentId>(&row.agent) {
            Ok(agent) => candidates(state, owner, agent, Some(row.node_id)).await?.iter().any(|candidate| row.account.as_ref() == Some(&candidate.account) && !candidate.usage.limited),
            Err(_) => false,
        };
        let moves_elsewhere = match row.routing.as_deref().and_then(Routing::parse) {
            Some(routing) if !current_free => {
                let entries = entries_of(state, owner, routing).await?;

                plan(state, owner, &row, &entries, None, true).await?.is_some()
            }
            _ => false,
        };

        if current_free || moves_elsewhere {
            sqlx::query("update conversations set resume_at = now() where id = $1 and (resume_at is null or resume_at > now())").bind(id).execute(&state.pool).await?;
        }
    }

    Ok(())
}

pub async fn exhausted(state: &AppState, owner: Uuid, conversation_id: Uuid, resume_at: Option<DateTime<Utc>>) -> ApiResult<Option<String>> {
    let row = find_owned(&state.pool, conversation_id, owner).await?;
    let Some(routing) = row.routing.as_deref().and_then(Routing::parse) else {
        return Ok(None);
    };
    let mut agents: Vec<AgentId> = Vec::new();
    let mut earliest = resume_at;

    for agent in entries_of(state, owner, routing).await?.into_iter().filter_map(|entry| entry.agent) {
        if !agents.contains(&agent) {
            agents.push(agent);
        }

        earliest = earliest.into_iter().chain(candidates(state, owner, agent, None).await?.iter().filter_map(|candidate| candidate.usage.frees_at)).min();
    }

    let names: Vec<&str> = agents.iter().map(|agent| agent.display_name()).collect();
    let listed = match names.as_slice() {
        [] => return Ok(None),
        [only] => (*only).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    let zone = crate::wellness::zone_of(state, owner, None).await?;
    let next = earliest.map(|at| format!(" The next resets at {}.", at.with_timezone(&zone).format("%H:%M"))).unwrap_or_default();
    let agent_names: Vec<&str> = agents.iter().map(|agent| agent.as_str()).collect();
    let mut out_of_credits: Vec<(String, String)> = Vec::new();

    for agent in &agents {
        let spent = candidates(state, owner, *agent, Some(row.node_id)).await?.into_iter().filter(|candidate| candidate.out_of_credits);
        out_of_credits.extend(spent.map(|candidate| (agent.as_str().to_string(), candidate.account)));
    }
    let elsewhere = sqlx::query_as::<_, (String, String)>(
        "select distinct l.agent, l.account from logins l join nodes n on n.id = l.node_id
         where n.created_by = $1 and n.revoked_at is null and l.node_id <> $2 and l.agent = any($3) and l.state = 'signed_in' and l.account is not null
           and not exists (select 1 from logins h where h.node_id = $2 and h.agent = l.agent and h.account = l.account and h.state = 'signed_in')
         order by l.agent, l.account",
    )
    .bind(owner)
    .bind(row.node_id)
    .bind(&agent_names)
    .fetch_all(&state.pool)
    .await?;
    let node_name = sqlx::query_scalar::<_, String>("select name from nodes where id = $1").bind(row.node_id).fetch_one(&state.pool).await?;
    let display = |agent: &str| parse_enum::<AgentId>(agent).map_or_else(|_| agent.to_string(), |agent| agent.display_name().to_string());
    let credits: String = out_of_credits.iter().map(|(agent, account)| format!(" {} {account} is out of credits.", display(agent))).collect();
    let sign_ins: String = elsewhere.iter().map(|(agent, account)| format!(" Sign in {} {account} on the {node_name} node to use it here.", display(agent))).collect();

    Ok(Some(format!("Every signed-in account for {listed} is at its limit.{next}{credits}{sign_ins}")))
}

pub async fn carry_on(state: &AppState, owner: Uuid, id: Uuid, text: &str) -> ApiResult<()> {
    let row = find_owned(&state.pool, id, owner).await?;

    if crate::chats::is_chat(&row) {
        crate::chats::send(state, owner, id, text, Vec::new()).await?;

        return Ok(());
    }

    let messages_waiting = crate::prompts::retry_failed(state, owner, id).await?;

    if crate::goals::resumed(state, owner, id).await? || messages_waiting {
        return Ok(());
    }

    crate::prompts::continue_unless_queued(state, owner, id, text).await
}

pub async fn choose(state: &AppState, owner: Uuid, id: Uuid, routing: Routing, request: Target) -> ApiResult<(ConversationRow, bool)> {
    let entries = entries_of(state, owner, routing).await?;

    if entries.is_empty() {
        return Err(ApiError::conflict("any_model_empty", "Your Any model list is empty. Add models to it in Settings, Agents."));
    }

    let current = find_owned(&state.pool, id, owner).await?;
    let explicit = if let Some(model) = request.model {
        let Some(agent) = routing.agent().filter(|agent| agent.as_str() == request.agent) else {
            return Err(ApiError::bad_request("model_routing_mismatch", "Choose routing for the agent that offers this model."));
        };
        let entry = ModelChoice { model: Some(model), account: request.account, ..any_account(agent) };
        let Some(target) = target_for(state, owner, &entry, &current, false).await? else {
            return Err(ApiError::conflict("no_routing_choice", format!("No available {} account can run this model here. Sign in to another account or wait for usage to reset.", agent.display_name())));
        };

        Some(target)
    } else {
        None
    };

    let interrupted = crate::prompts::interrupt(state, owner, id).await?;
    let chosen = match explicit {
        Some(target) if target.agent == current.agent && target.account == current.account && target.model == current.model && target.node_id == Some(current.node_id) => None,
        Some(target) => Some((target, json!({}))),
        None => plan(state, owner, &current, &entries, None, true).await?.map(|chosen| (chosen.target, chosen.detail)),
    };

    let row = match chosen {
        Some((target, detail)) => continuation::continue_with(state, owner, id, target, Some("chosen"), detail, Some(routing)).await?,
        None => {
            let row = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!("update conversations set routing = $3 where id = $1 and owner = $2 returning {CONVERSATION_COLUMNS}")))
                .bind(id)
                .bind(owner)
                .bind(routing.as_str())
                .fetch_one(&state.pool)
                .await?;
            state.publish(Some(owner), StreamMessage::Conversation(row.to_proto()?));

            row
        }
    };

    Ok((row, interrupted))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    fn window(name: &str, used: f64, resets: Option<&str>) -> UsageWindow {
        UsageWindow { name: name.into(), used_percent: used, resets_at: resets.map(at), rate_per_hour: None, runs_out_at: None }
    }

    fn candidate(account: &str, five_used: Option<f64>, week_used: Option<f64>) -> Candidate {
        let now = at("2026-10-27T12:00:00Z");
        let windows: Vec<UsageWindow> = [five_used.map(|used| window(FIVE_HOUR, used, None)), week_used.map(|used| window(SEVEN_DAY, used, None))].into_iter().flatten().collect();

        Candidate { node_id: Uuid::nil(), account: account.into(), usage: usage_of(&windows, now), out_of_credits: false }
    }

    #[test]
    fn the_account_with_the_most_five_hour_usage_left_wins_then_the_weekly_window_breaks_a_tie() {
        let accounts = [candidate("a", Some(60.0), Some(10.0)), candidate("b", Some(20.0), Some(90.0)), candidate("c", Some(20.0), Some(40.0))];

        assert_eq!(best(&accounts).map(|chosen| chosen.account.as_str()), Some("c"));
    }

    #[test]
    fn an_account_at_a_limit_is_never_chosen_while_another_has_usage() {
        let accounts = [candidate("full", Some(100.0), Some(10.0)), candidate("weekly", Some(5.0), Some(100.0)), candidate("ok", Some(95.0), Some(95.0))];

        assert_eq!(best(&accounts).map(|chosen| chosen.account.as_str()), Some("ok"));
        assert_eq!(best(&accounts[..2]), None);
    }

    #[test]
    fn an_account_with_unknown_usage_ranks_after_one_with_a_reading() {
        let accounts = [candidate("unknown", None, None), candidate("known", Some(90.0), Some(90.0))];

        assert_eq!(best(&accounts).map(|chosen| chosen.account.as_str()), Some("known"));
        assert_eq!(best(&accounts[..1]).map(|chosen| chosen.account.as_str()), Some("unknown"));
    }

    #[test]
    fn a_window_that_has_reset_counts_as_unused() {
        let now = at("2026-10-27T12:00:00Z");
        let usage = usage_of(&[window(FIVE_HOUR, 100.0, Some("2026-10-27T11:00:00Z"))], now);

        assert!(!usage.limited);
        assert_eq!(usage.five_left, Some(100.0));
    }

    #[test]
    fn the_account_whose_weekly_window_resets_sooner_wins_while_both_have_usage() {
        let now = at("2026-11-04T13:00:00Z");
        let candidate = |account: &str, week_used: f64, resets: &str| Candidate { node_id: Uuid::nil(), account: account.into(), usage: usage_of(&[window(FIVE_HOUR, 2.0, None), window(SEVEN_DAY, week_used, Some(resets))], now), out_of_credits: false };
        let soon = candidate("work", 81.0, "2026-11-04T15:00:00Z");
        let later = candidate("home", 41.0, "2026-11-07T15:00:00Z");
        let spent = candidate("spent", 100.0, "2026-11-04T14:00:00Z");

        assert_eq!(best(&[later.clone(), soon.clone()]).map(|chosen| chosen.account.as_str()), Some("work"));
        assert_eq!(best(&[later, spent]).map(|chosen| chosen.account.as_str()), Some("home"));
    }

    #[test]
    fn equal_standing_is_settled_by_account_name_so_the_choice_is_stable() {
        let accounts = [candidate("b", Some(10.0), Some(10.0)), candidate("a", Some(10.0), Some(10.0))];

        assert_eq!(best(&accounts).map(|chosen| chosen.account.as_str()), Some("a"));
    }

    fn reading(windows: Vec<UsageWindow>, read_at: &str, out_of_credits: Option<bool>, recorded_at: Option<&str>, limited_until: Option<&str>) -> LoginReading {
        LoginReading { agent: "claude".into(), node_id: Uuid::nil(), account: "sam@example.com".into(), usage_windows: Json(windows), usage_left: None, usage_read_at: Some(at(read_at)), out_of_credits, limit_recorded_at: recorded_at.map(at), limited_until: limited_until.map(at) }
    }

    #[test]
    fn a_recorded_limit_gives_way_to_a_later_reading_with_room_in_every_window() {
        let now = at("2026-12-07T19:45:00Z");
        let windows = vec![window(FIVE_HOUR, 80.0, Some("2026-12-07T20:40:00Z")), window(SEVEN_DAY, 12.0, Some("2026-12-12T15:00:00Z"))];

        assert!(!usage_of_login(&reading(windows, "2026-12-07T19:44:00Z", None, Some("2026-12-07T14:34:00Z"), Some("2026-12-12T15:01:00Z")), now).limited);
    }

    #[test]
    fn a_recorded_limit_gives_way_only_to_a_reading_with_room_taken_after_it_and_holds_while_a_window_is_spent_or_usage_is_unknown() {
        let now = at("2026-12-07T19:45:00Z");
        let room = vec![window(FIVE_HOUR, 10.0, Some("2026-12-07T22:20:00Z"))];
        let spent = vec![window(FIVE_HOUR, 100.0, Some("2026-12-07T22:20:00Z"))];

        assert!(usage_of_login(&reading(room.clone(), "2026-12-07T19:30:00Z", None, Some("2026-12-07T19:40:00Z"), Some("2026-12-07T22:21:00Z")), now).limited);
        assert!(!usage_of_login(&reading(room, "2026-12-07T19:44:00Z", None, Some("2026-12-07T19:40:00Z"), Some("2026-12-07T22:21:00Z")), now).limited);
        assert!(usage_of_login(&reading(spent, "2026-12-07T19:44:00Z", None, Some("2026-12-07T19:40:00Z"), Some("2026-12-07T22:21:00Z")), now).limited);
        assert!(usage_of_login(&reading(vec![], "2026-12-07T19:44:00Z", None, Some("2026-12-07T19:40:00Z"), Some("2026-12-07T22:21:00Z")), now).limited);
    }

    #[test]
    fn an_empty_credit_balance_alone_leaves_a_codex_account_usable() {
        let now = at("2026-12-07T19:45:00Z");
        let windows = vec![window(FIVE_HOUR, 0.0, Some("2026-12-08T00:45:00Z")), window(SEVEN_DAY, 16.0, Some("2026-12-11T09:00:00Z"))];

        assert!(!usage_of_login(&reading(windows, "2026-12-07T19:44:00Z", Some(true), None, None), now).limited);
    }

    #[test]
    fn a_credits_refusal_gives_way_to_a_contradictory_reading_and_holds_while_a_window_is_spent_or_the_balance_is_still_empty() {
        let now = at("2026-12-07T19:45:00Z");
        let room = vec![window(FIVE_HOUR, 0.0, Some("2026-12-07T23:45:00Z")), window(SEVEN_DAY, 0.0, Some("2026-12-11T09:00:00Z"))];
        let spent = vec![window(FIVE_HOUR, 100.0, Some("2026-12-07T23:45:00Z"))];

        assert!(!usage_of_login(&reading(room.clone(), "2026-12-07T19:44:00Z", Some(true), Some("2026-12-07T21:49:00Z"), None), now).limited);
        assert!(!usage_of_login(&reading(room.clone(), "2026-12-07T19:44:00Z", Some(false), Some("2026-12-07T19:00:00Z"), None), now).limited);
        assert!(usage_of_login(&reading(room, "2026-12-07T19:44:00Z", Some(true), Some("2026-12-07T19:00:00Z"), None), now).limited);
        assert!(usage_of_login(&reading(spent, "2026-12-07T19:44:00Z", Some(true), Some("2026-12-07T19:00:00Z"), None), now).limited);
        assert!(usage_of_login(&reading(vec![], "2026-12-07T19:44:00Z", Some(true), Some("2026-12-07T19:00:00Z"), None), now).limited);
        assert!(!usage_of_login(&reading(vec![], "2026-12-07T19:44:00Z", Some(false), Some("2026-12-07T19:00:00Z"), None), now).limited);
    }
}
