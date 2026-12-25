use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::{CONVERSATION_GROUP_SQL, parse_enum, text_without_nul};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use mycelium_proto::firewall::{
    AllowFirewallEventRequest, Allowance, CreateFirewallRuleRequest, EventKind, Exchange, FirewallAction, FirewallEvent, FirewallEvents, FirewallRule, FirewallRules, LONGEST_EXCERPT, ListedAllowance, MYCELIUM_KEY_PREFIXES, RuleKind, RuleScope, RuleSet, SessionContext, UpdateFirewallRuleRequest, Way,
    mask_fragments,
};
use mycelium_proto::link::ControlToNode;
use mycelium_proto::stream::StreamMessage;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

const PAGE: i64 = 50;
const LONGEST_PAGE: i64 = 200;
const LONGEST_NAME: usize = 80;
const LONGEST_PATTERN: usize = 500;
const MOST_PATTERNS: usize = 100;
const LONGEST_FIELD: usize = 500;
const RULE_COLUMNS: &str = "id, kind, name, way, network_action, mcp_action, patterns, all_agents, assistant_ids, group_ids, enabled";
const EVENT_COLUMNS: &str = "id, at, way, conversation_id, assistant_id, destination, kind, rule_id, rule_name, label, action, request, excerpt";
const ALLOWANCE_COLUMNS: &str = "id, rule_id, assistant_id, conversation_id, destination, once, created_at, coalesce((select a.name from assistants a where a.id = firewall_allowances.assistant_id), (select c.title from conversations c where c.id = firewall_allowances.conversation_id), '') as agent_name";
const BUILT_IN_RULES: [(RuleKind, &str, FirewallAction, FirewallAction); 4] = [
    (RuleKind::MyceliumKeys, "Mycelium API keys", FirewallAction::Block, FirewallAction::Block),
    (RuleKind::AgentSecrets, "Agent secrets", FirewallAction::Block, FirewallAction::Block),
    (RuleKind::EnvValues, ".env values", FirewallAction::Block, FirewallAction::Block),
    (RuleKind::Emails, "Emails", FirewallAction::Redact, FirewallAction::Log),
];

#[derive(sqlx::FromRow)]
struct RuleRow {
    id: Uuid,
    kind: String,
    name: String,
    way: String,
    network_action: String,
    mcp_action: String,
    patterns: Vec<String>,
    all_agents: bool,
    assistant_ids: Vec<Uuid>,
    group_ids: Vec<Uuid>,
    enabled: bool,
}

impl RuleRow {
    fn to_proto(self) -> ApiResult<FirewallRule> {
        let scope = match self.all_agents {
            true => RuleScope::All,
            false => RuleScope::Only { assistants: self.assistant_ids, groups: self.group_ids },
        };

        Ok(FirewallRule { id: self.id, kind: parse_enum(&self.kind)?, name: self.name, way: parse_enum(&self.way)?, network_action: parse_enum(&self.network_action)?, mcp_action: parse_enum(&self.mcp_action)?, patterns: self.patterns, scope, enabled: self.enabled })
    }
}

#[derive(sqlx::FromRow)]
struct EventRow {
    id: Uuid,
    at: DateTime<Utc>,
    way: String,
    conversation_id: Uuid,
    assistant_id: Option<Uuid>,
    destination: String,
    kind: String,
    rule_id: Uuid,
    rule_name: String,
    label: String,
    action: String,
    request: String,
    excerpt: String,
}

impl EventRow {
    fn to_proto(self) -> ApiResult<FirewallEvent> {
        Ok(FirewallEvent {
            id: self.id,
            at: self.at,
            way: parse_enum(&self.way)?,
            conversation_id: self.conversation_id,
            assistant_id: self.assistant_id,
            destination: self.destination,
            kind: parse_enum(&self.kind)?,
            rule_id: self.rule_id,
            rule_name: self.rule_name,
            label: self.label,
            action: parse_enum(&self.action)?,
            request: self.request,
            excerpt: self.excerpt,
        })
    }
}

#[derive(sqlx::FromRow)]
struct AllowanceRow {
    id: Uuid,
    rule_id: Uuid,
    assistant_id: Option<Uuid>,
    conversation_id: Option<Uuid>,
    destination: Option<String>,
    once: bool,
    created_at: DateTime<Utc>,
    agent_name: String,
}

impl AllowanceRow {
    fn to_proto(self) -> ListedAllowance {
        let allowance = Allowance { id: self.id, rule_id: self.rule_id, assistant_id: self.assistant_id, conversation_id: self.conversation_id, destination: self.destination, once: self.once };

        ListedAllowance { allowance, agent_name: self.agent_name, created_at: self.created_at }
    }
}

#[derive(Deserialize)]
pub struct EventsQuery {
    way: Option<Way>,
    action: Option<FirewallAction>,
    before: Option<DateTime<Utc>>,
    limit: Option<i64>,
}

fn clean_name(name: &str) -> ApiResult<String> {
    let name = name.trim();

    if name.is_empty() {
        return Err(ApiError::bad_request("rule_name_required", "Enter a name for the rule."));
    }

    if name.chars().count() > LONGEST_NAME || name.contains('\n') {
        return Err(ApiError::bad_request("rule_name_invalid", format!("A rule's name must be one line of {LONGEST_NAME} characters or fewer.")));
    }

    Ok(name.to_string())
}

fn clean_patterns(patterns: Vec<String>) -> ApiResult<Vec<String>> {
    let mut cleaned: Vec<String> = Vec::new();

    for pattern in patterns {
        if !pattern.trim().is_empty() && !cleaned.contains(&pattern) {
            cleaned.push(pattern);
        }
    }

    if cleaned.is_empty() {
        return Err(ApiError::bad_request("rule_pattern_required", "Enter the text the rule looks for."));
    }

    if cleaned.len() > MOST_PATTERNS {
        return Err(ApiError::bad_request("rule_patterns_too_many", format!("A rule can look for {MOST_PATTERNS} strings or fewer.")));
    }

    if cleaned.iter().any(|pattern| pattern.chars().count() > LONGEST_PATTERN) {
        return Err(ApiError::bad_request("rule_pattern_too_long", format!("The text a rule looks for must be {LONGEST_PATTERN} characters or fewer.")));
    }

    Ok(cleaned)
}

fn scope_columns(scope: RuleScope) -> ApiResult<(bool, Vec<Uuid>, Vec<Uuid>)> {
    match scope {
        RuleScope::All => Ok((true, Vec::new(), Vec::new())),
        RuleScope::Only { assistants, groups } if assistants.is_empty() && groups.is_empty() => Err(ApiError::bad_request("rule_scope_empty", "Choose at least one agent or group, or apply the rule to all agents.")),
        RuleScope::Only { assistants, groups } => Ok((false, assistants, groups)),
    }
}

async fn stored_rules(state: &AppState, owner: Uuid) -> ApiResult<Vec<FirewallRule>> {
    let rows = sqlx::query_as::<_, RuleRow>(sqlx::AssertSqlSafe(format!("select {RULE_COLUMNS} from firewall_rules where owner = $1 order by array_position(array['mycelium_keys', 'agent_secrets', 'env_values', 'emails', 'custom'], kind), created_at, id"))).bind(owner).fetch_all(&state.pool).await?;

    rows.into_iter().map(RuleRow::to_proto).collect()
}

async fn rules_of(state: &AppState, owner: Uuid) -> ApiResult<Vec<FirewallRule>> {
    let rules = stored_rules(state, owner).await?;

    if rules.iter().filter(|rule| rule.kind != RuleKind::Custom).count() == BUILT_IN_RULES.len() {
        return Ok(rules);
    }

    for (kind, name, network_action, mcp_action) in BUILT_IN_RULES {
        sqlx::query("insert into firewall_rules (owner, kind, name, way, network_action, mcp_action) values ($1, $2, $3, 'outgoing', $4, $5) on conflict (owner, kind) where kind <> 'custom' do nothing")
            .bind(owner)
            .bind(kind.as_str())
            .bind(name)
            .bind(network_action.as_str())
            .bind(mcp_action.as_str())
            .execute(&state.pool)
            .await?;
    }

    stored_rules(state, owner).await
}

async fn owned_rule(state: &AppState, owner: Uuid, id: Uuid) -> ApiResult<FirewallRule> {
    let row = sqlx::query_as::<_, RuleRow>(sqlx::AssertSqlSafe(format!("select {RULE_COLUMNS} from firewall_rules where id = $1 and owner = $2"))).bind(id).bind(owner).fetch_optional(&state.pool).await?;

    row.ok_or_else(|| ApiError::not_found("That rule"))?.to_proto()
}

async fn allowances_of(state: &AppState, owner: Uuid) -> ApiResult<Vec<ListedAllowance>> {
    let rows = sqlx::query_as::<_, AllowanceRow>(sqlx::AssertSqlSafe(format!("select {ALLOWANCE_COLUMNS} from firewall_allowances where owner = $1 and used_at is null order by created_at, id"))).bind(owner).fetch_all(&state.pool).await?;

    Ok(rows.into_iter().map(AllowanceRow::to_proto).collect())
}

async fn rule_set(state: &AppState, owner: Uuid) -> ApiResult<RuleSet> {
    let allowances = allowances_of(state, owner).await?.into_iter().map(|listed| listed.allowance).collect();

    Ok(RuleSet { rules: rules_of(state, owner).await?, mycelium_key_prefixes: MYCELIUM_KEY_PREFIXES.map(String::from).to_vec(), allowances })
}

fn midnight(state: &AppState) -> DateTime<Utc> {
    (state.config.clock)().date_naive().and_time(chrono::NaiveTime::MIN).and_utc()
}

async fn rules_message(state: &AppState, owner: Uuid) -> ApiResult<ControlToNode> {
    let RuleSet { rules, mycelium_key_prefixes, allowances } = rule_set(state, owner).await?;

    Ok(ControlToNode::FirewallRules { owner, rules, mycelium_key_prefixes, allowances })
}

async fn agent_message(state: &AppState, conversation_id: Uuid) -> ApiResult<Option<(Uuid, ControlToNode)>> {
    let found = context_of(state, conversation_id).await?;

    Ok(found.map(|(owner, context)| (owner, ControlToNode::FirewallAgent { conversation_id, owner, assistant_id: context.assistant_id, group_id: context.group_id, secret_names: context.secrets.into_iter().map(|(name, _)| name).collect() })))
}

async fn changed(state: &AppState, owner: Uuid) -> ApiResult<()> {
    let nodes = sqlx::query_scalar::<_, Uuid>("select id from nodes where revoked_at is null and (created_by = $1 or exists (select 1 from conversations c where c.node_id = nodes.id and c.owner = $1))").bind(owner).fetch_all(&state.pool).await?;
    let message = rules_message(state, owner).await?;

    for node_id in nodes {
        state.hub.send(node_id, message.clone());
    }

    state.publish(Some(owner), StreamMessage::FirewallRulesChanged);

    Ok(())
}

pub async fn push_to(state: &AppState, node_id: Uuid, live: &[Uuid]) -> ApiResult<()> {
    let owners = sqlx::query_scalar::<_, Uuid>("select created_by from nodes where id = $1 union select owner from conversations where node_id = $1").bind(node_id).fetch_all(&state.pool).await?;

    for owner in owners {
        state.hub.send(node_id, rules_message(state, owner).await?);
    }

    for conversation_id in live {
        if let Some((_, agent)) = agent_message(state, *conversation_id).await? {
            state.hub.send(node_id, agent);
        }
    }

    Ok(())
}

pub async fn introduce(state: &AppState, node_id: Uuid, conversation_id: Uuid) -> ApiResult<()> {
    let Some((owner, agent)) = agent_message(state, conversation_id).await? else {
        return Ok(());
    };

    state.hub.send(node_id, rules_message(state, owner).await?);
    state.hub.send(node_id, agent);

    Ok(())
}

async fn context_of(state: &AppState, conversation_id: Uuid) -> ApiResult<Option<(Uuid, SessionContext)>> {
    let found = sqlx::query_as::<_, (Uuid, Option<Uuid>, Option<Uuid>)>(sqlx::AssertSqlSafe(format!("select owner, assistant_id, {CONVERSATION_GROUP_SQL} from conversations where id = $1"))).bind(conversation_id).fetch_optional(&state.pool).await?;
    let Some((owner, assistant_id, group_id)) = found else {
        return Ok(None);
    };
    let secrets = sqlx::query_as::<_, (String, crate::secrets::Sealed)>("select name, value from assistant_secrets where assistant_id = $1 and value is not null order by name").bind(assistant_id).fetch_all(&state.pool).await?;

    Ok(Some((owner, SessionContext { conversation_id, assistant_id, group_id, secrets: secrets.into_iter().map(|(name, value)| (name, value.into_string())).collect(), env_values: Vec::new() })))
}

async fn use_allowances(state: &AppState, owner: Uuid, ids: &[Uuid]) -> ApiResult<bool> {
    let mut tx = state.pool.begin().await?;
    let used = sqlx::query("update firewall_allowances set used_at = now() where id = any($1) and owner = $2 and once and used_at is null").bind(ids).bind(owner).execute(&mut *tx).await?;

    if used.rows_affected() != ids.len() as u64 {
        return Ok(false);
    }

    tx.commit().await?;

    Ok(true)
}

pub async fn allowance_used(state: &AppState, node_id: Uuid, id: Uuid) -> ApiResult<()> {
    let owner = sqlx::query_scalar::<_, Uuid>(
        "select a.owner from firewall_allowances a where a.id = $1 and exists (select 1 from conversations c where c.node_id = $2 and c.owner = a.owner and (c.id = a.conversation_id or c.assistant_id = a.assistant_id))",
    )
    .bind(id)
    .bind(node_id)
    .fetch_optional(&state.pool)
    .await?;

    if let Some(owner) = owner
        && use_allowances(state, owner, &[id]).await?
    {
        changed(state, owner).await?;
    }

    Ok(())
}

pub async fn ingest(state: &AppState, node_id: Uuid, event: FirewallEvent) -> ApiResult<()> {
    let found = sqlx::query_as::<_, (Uuid, Option<Uuid>)>("select owner, assistant_id from conversations where id = $1 and node_id = $2").bind(event.conversation_id).bind(node_id).fetch_optional(&state.pool).await?;
    let Some((owner, assistant_id)) = found else {
        return Ok(());
    };

    store(state, owner, FirewallEvent { assistant_id, ..event }).await
}

async fn store(state: &AppState, owner: Uuid, event: FirewallEvent) -> ApiResult<()> {
    let secrets = sqlx::query_scalar::<_, crate::secrets::Sealed>("select s.value from assistant_secrets s join assistants a on a.id = s.assistant_id where a.owner = $1 and s.value is not null").bind(owner).fetch_all(&state.pool).await?;
    let secrets: Vec<String> = secrets.into_iter().map(crate::secrets::Sealed::into_string).collect();
    let secrets: Vec<&str> = secrets.iter().map(String::as_str).collect();
    let clean = |text: &str, longest: usize| text_without_nul(&mask_fragments(text, &secrets)).chars().take(longest).collect::<String>();
    let event = FirewallEvent {
        destination: clean(&event.destination, LONGEST_FIELD),
        rule_name: clean(&event.rule_name, LONGEST_FIELD),
        label: clean(&event.label, LONGEST_FIELD),
        request: clean(&event.request, LONGEST_FIELD),
        excerpt: clean(&event.excerpt, LONGEST_EXCERPT),
        ..event
    };
    let inserted = sqlx::query(sqlx::AssertSqlSafe(format!("insert into firewall_events (owner, {EVENT_COLUMNS}) values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14) on conflict (id) do nothing")))
        .bind(owner)
        .bind(event.id)
        .bind(event.at)
        .bind(event.way.as_str())
        .bind(event.conversation_id)
        .bind(event.assistant_id)
        .bind(&event.destination)
        .bind(event.kind.as_str())
        .bind(event.rule_id)
        .bind(&event.rule_name)
        .bind(&event.label)
        .bind(event.action.as_str())
        .bind(&event.request)
        .bind(&event.excerpt)
        .execute(&state.pool)
        .await?;

    if inserted.rows_affected() == 1 {
        state.publish(Some(owner), StreamMessage::FirewallEvent(event));
    }

    Ok(())
}

pub struct ToolGuard<'a> {
    state: &'a AppState,
    owner: Uuid,
    context: SessionContext,
    destination: String,
    tool: &'a str,
}

impl<'a> ToolGuard<'a> {
    pub async fn of(state: &'a AppState, conversation_id: Uuid, server: &str, tool: &'a str) -> ApiResult<ToolGuard<'a>> {
        let (owner, context) = context_of(state, conversation_id).await?.ok_or_else(|| ApiError::not_found("conversation"))?;

        Ok(ToolGuard { state, owner, context, destination: format!("{server} · {tool}"), tool })
    }

    pub async fn check(&self, way: Way, value: &Value) -> ApiResult<Result<Value, String>> {
        Box::pin(self.checked(way, value)).await
    }

    async fn checked(&self, way: Way, value: &Value) -> ApiResult<Result<Value, String>> {
        let exchange = Exchange { at: (self.state.config.clock)(), way, kind: EventKind::Mcp, destination: &self.destination, request: self.tool };

        loop {
            let rules = rule_set(self.state, self.owner).await?;
            let filtered = rules.filter(&self.context, &exchange, value);

            if !filtered.allowances.is_empty() {
                if !use_allowances(self.state, self.owner, &filtered.allowances).await? {
                    continue;
                }

                changed(self.state, self.owner).await?;
            }

            for event in filtered.events {
                store(self.state, self.owner, event).await?;
            }

            return Ok(filtered.outcome.map_err(|blocked| blocked.message()));
        }
    }

    pub async fn check_text(&self, way: Way, text: String) -> ApiResult<Result<String, String>> {
        let checked = self.check(way, &Value::String(text)).await?;

        Ok(checked.map(|value| value.as_str().unwrap_or_default().to_string()))
    }
}

pub async fn list_rules(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<FirewallRules>> {
    let caught = sqlx::query_as::<_, (Uuid, i64)>("select rule_id, count(*) from firewall_events where owner = $1 and at >= $2 group by rule_id").bind(user.id).bind(midnight(&state)).fetch_all(&state.pool).await?;

    Ok(Json(FirewallRules { rules: rules_of(&state, user.id).await?, allowances: allowances_of(&state, user.id).await?, today: caught.into_iter().collect() }))
}

pub async fn create_rule(State(state): State<AppState>, user: AuthUser, Json(request): Json<CreateFirewallRuleRequest>) -> ApiResult<(StatusCode, Json<FirewallRule>)> {
    user.require_full_access()?;

    let name = clean_name(&request.name)?;
    let patterns = clean_patterns(request.patterns)?;
    let (all_agents, assistants, groups) = scope_columns(request.scope)?;
    let row = sqlx::query_as::<_, RuleRow>(sqlx::AssertSqlSafe(format!("insert into firewall_rules (owner, kind, name, way, network_action, mcp_action, patterns, all_agents, assistant_ids, group_ids) values ($1, 'custom', $2, $3, $4, $5, $6, $7, $8, $9) returning {RULE_COLUMNS}")))
        .bind(user.id)
        .bind(&name)
        .bind(request.way.as_str())
        .bind(request.network_action.as_str())
        .bind(request.mcp_action.as_str())
        .bind(&patterns)
        .bind(all_agents)
        .bind(&assistants)
        .bind(&groups)
        .fetch_one(&state.pool)
        .await?;

    changed(&state, user.id).await?;

    Ok((StatusCode::CREATED, Json(row.to_proto()?)))
}

pub async fn update_rule(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<UpdateFirewallRuleRequest>) -> ApiResult<Json<FirewallRule>> {
    user.require_full_access()?;

    let found = owned_rule(&state, user.id, id).await?;

    if found.kind != RuleKind::Custom && (request.name.is_some() || request.patterns.is_some()) {
        return Err(ApiError::conflict("builtin_rule", "A built-in rule keeps its name and what it looks for. Change its actions, its agents or whether it is on."));
    }

    let name = request.name.as_deref().map(clean_name).transpose()?;
    let patterns = request.patterns.map(clean_patterns).transpose()?;
    let (all_agents, assistants, groups) = match request.scope {
        Some(scope) => scope_columns(scope).map(|(all, assistants, groups)| (Some(all), Some(assistants), Some(groups)))?,
        None => (None, None, None),
    };
    let row = sqlx::query_as::<_, RuleRow>(sqlx::AssertSqlSafe(format!(
        "update firewall_rules set name = coalesce($3, name), patterns = coalesce($4, patterns), network_action = coalesce($5, network_action), mcp_action = coalesce($6, mcp_action), enabled = coalesce($7, enabled), all_agents = coalesce($8, all_agents), assistant_ids = coalesce($9, assistant_ids), group_ids = coalesce($10, group_ids)
         where id = $1 and owner = $2 returning {RULE_COLUMNS}"
    )))
    .bind(id)
    .bind(user.id)
    .bind(name)
    .bind(patterns)
    .bind(request.network_action.map(FirewallAction::as_str))
    .bind(request.mcp_action.map(FirewallAction::as_str))
    .bind(request.enabled)
    .bind(all_agents)
    .bind(assistants)
    .bind(groups)
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| ApiError::not_found("That rule"))?;

    changed(&state, user.id).await?;

    Ok(Json(row.to_proto()?))
}

pub async fn delete_rule(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    user.require_full_access()?;

    let found = owned_rule(&state, user.id, id).await?;

    if found.kind != RuleKind::Custom {
        return Err(ApiError::conflict("builtin_rule", "A built-in rule cannot be deleted. Turn it off instead."));
    }

    sqlx::query("delete from firewall_rules where id = $1 and owner = $2").bind(id).bind(user.id).execute(&state.pool).await?;
    changed(&state, user.id).await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_events(State(state): State<AppState>, user: AuthUser, Query(query): Query<EventsQuery>) -> ApiResult<Json<FirewallEvents>> {
    let rows = sqlx::query_as::<_, EventRow>(sqlx::AssertSqlSafe(format!(
        "select {EVENT_COLUMNS} from firewall_events where owner = $1 and ($2::text is null or way = $2) and ($3::text is null or action = $3) and ($4::timestamptz is null or at < $4) order by at desc, id desc limit $5"
    )))
    .bind(user.id)
    .bind(query.way.map(Way::as_str))
    .bind(query.action.map(FirewallAction::as_str))
    .bind(query.before)
    .bind(query.limit.unwrap_or(PAGE).clamp(1, LONGEST_PAGE))
    .fetch_all(&state.pool)
    .await?;
    let today = sqlx::query_scalar::<_, i64>("select count(*) from firewall_events where owner = $1 and at >= $2").bind(user.id).bind(midnight(&state)).fetch_one(&state.pool).await?;
    let events = rows.into_iter().map(EventRow::to_proto).collect::<ApiResult<Vec<_>>>()?;

    Ok(Json(FirewallEvents { events, today }))
}

pub async fn allow_event(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<AllowFirewallEventRequest>) -> ApiResult<(StatusCode, Json<ListedAllowance>)> {
    user.require_full_access()?;

    let event = sqlx::query_as::<_, EventRow>(sqlx::AssertSqlSafe(format!("select {EVENT_COLUMNS} from firewall_events where id = $1 and owner = $2"))).bind(id).bind(user.id).fetch_optional(&state.pool).await?;
    let event = event.ok_or_else(|| ApiError::not_found("That event"))?;

    owned_rule(&state, user.id, event.rule_id).await?;

    let conversation_id = match event.assistant_id {
        Some(_) => None,
        None => Some(event.conversation_id),
    };
    let agent_exists = sqlx::query_scalar::<_, bool>("select exists (select 1 from assistants where id = $1 and owner = $3) or exists (select 1 from conversations where id = $2 and owner = $3)").bind(event.assistant_id).bind(conversation_id).bind(user.id).fetch_one(&state.pool).await?;

    if !agent_exists {
        return Err(ApiError::not_found("That agent"));
    }

    let existing = sqlx::query_as::<_, AllowanceRow>(sqlx::AssertSqlSafe(format!(
        "select {ALLOWANCE_COLUMNS} from firewall_allowances where owner = $1 and rule_id = $2 and assistant_id is not distinct from $3 and conversation_id is not distinct from $4 and destination = $5 and once = $6 and used_at is null limit 1"
    )))
    .bind(user.id)
    .bind(event.rule_id)
    .bind(event.assistant_id)
    .bind(conversation_id)
    .bind(&event.destination)
    .bind(request.once)
    .fetch_optional(&state.pool)
    .await?;

    if let Some(existing) = existing {
        return Ok((StatusCode::CREATED, Json(existing.to_proto())));
    }

    let row = sqlx::query_as::<_, AllowanceRow>(sqlx::AssertSqlSafe(format!("insert into firewall_allowances (owner, rule_id, assistant_id, conversation_id, destination, once) values ($1, $2, $3, $4, $5, $6) returning {ALLOWANCE_COLUMNS}")))
        .bind(user.id)
        .bind(event.rule_id)
        .bind(event.assistant_id)
        .bind(conversation_id)
        .bind(&event.destination)
        .bind(request.once)
        .fetch_one(&state.pool)
        .await?;

    changed(&state, user.id).await?;

    Ok((StatusCode::CREATED, Json(row.to_proto())))
}

pub async fn delete_allowance(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    user.require_full_access()?;

    let deleted = sqlx::query("delete from firewall_allowances where id = $1 and owner = $2 and used_at is null").bind(id).bind(user.id).execute(&state.pool).await?;

    if deleted.rows_affected() == 0 {
        return Err(ApiError::not_found("That allowance"));
    }

    changed(&state, user.id).await?;

    Ok(StatusCode::NO_CONTENT)
}
