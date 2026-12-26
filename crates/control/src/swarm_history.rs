use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::state::AppState;
use crate::store::CONVERSATION_GROUP_SQL;
use crate::swarm::{Connection, Group, Reader};
use axum::Json;
use axum::extract::State;
use chrono::{DateTime, Utc};
use mycelium_proto::api::SwarmPost;
use serde::Serialize;
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Serialize)]
pub struct History {
    from: Option<DateTime<Utc>>,
    until: DateTime<Utc>,
    agents: Vec<Agent>,
    subagents: Vec<Subagent>,
    groups: Vec<Group>,
    events: Vec<Event>,
    posts: Vec<SwarmPost>,
    messages: Vec<Message>,
    turns: Vec<Turn>,
}

#[derive(Serialize)]
struct Agent {
    kind: &'static str,
    connection: Option<Connection>,
    #[serde(flatten)]
    row: AgentRow,
}

#[derive(sqlx::FromRow, Serialize)]
struct AgentRow {
    id: Uuid,
    name: String,
    group_id: Option<Uuid>,
    project_id: Option<Uuid>,
    project_name: Option<String>,
    conversation_id: Option<Uuid>,
    assistant_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    role_since: Option<DateTime<Utc>>,
    #[serde(skip)]
    overseer: bool,
}

#[derive(sqlx::FromRow, Serialize)]
struct Subagent {
    id: Uuid,
    parent_id: Uuid,
    title: String,
    started_at: DateTime<Utc>,
    ended_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow, Serialize)]
struct Event {
    agent_id: Uuid,
    kind: String,
    manager_id: Option<Uuid>,
    at: DateTime<Utc>,
}

#[derive(sqlx::FromRow, Serialize)]
struct Message {
    id: Uuid,
    from: Uuid,
    to: Uuid,
    at: DateTime<Utc>,
}

#[derive(sqlx::FromRow, Serialize)]
struct Turn {
    agent_id: Uuid,
    started_at: DateTime<Utc>,
    ended_at: Option<DateTime<Utc>>,
    output_tokens: i64,
}

async fn began_at(state: &AppState, owner: Uuid) -> ApiResult<Option<DateTime<Utc>>> {
    let began = sqlx::query_scalar::<_, Option<DateTime<Utc>>>(
        "select least((select min(created_at) from swarm_posts where owner = $1), (select min(created_at) from swarm_events where owner = $1 and kind in ('start', 'manage')))",
    )
    .bind(owner)
    .fetch_one(&state.pool)
    .await?;

    Ok(began)
}

async fn agents_since(state: &AppState, owner: Uuid, from: DateTime<Utc>) -> ApiResult<Vec<Agent>> {
    let enabled = crate::swarm::enabled_groups(state, owner).await?;
    let listed = crate::swarm::agents_in(state, owner).await?;
    let messengers = crate::swarm::messengers_of(state, owner).await?;
    let rows = sqlx::query_as::<_, AgentRow>(sqlx::AssertSqlSafe(format!(
        "select listed.*, (select p.name from projects p where p.id = listed.project_id) as project_name from (
             select a.id, a.name, a.group_id, c.project_id, a.conversation_id, a.id as assistant_id, a.created_at, null::timestamptz as role_since, coalesce(d.swarm_overseer, false) as overseer
             from assistants a left join conversations c on c.id = a.conversation_id left join duties d on d.assistant_id = a.id
             where a.owner = $1 and (a.archived_at is null or a.archived_at >= $2)
             union all
             select c.id, c.title, (select {CONVERSATION_GROUP_SQL} from conversations where id = c.id), c.project_id, c.id, null, c.created_at,
                    case when role.since is not null then greatest(role.since, (select min(e.created_at) from swarm_events e where e.conversation_id = c.id and e.kind in ('start', 'manage'))) end, false
             from conversations c cross join lateral (
                 select min(given.created_at) as since from (
                     select d.created_at from duties d where d.holder_id = c.id
                     union all select g.created_at from group_connections g where g.messenger_id = c.id and g.revoked_at is null
                 ) given
             ) role
             where c.owner = $1 and c.assistant_id is null and c.side_kind is distinct from 'subagent' and (c.archived_at is null or c.archived_at >= $2)
               and (c.id = any($3) or exists (select 1 from swarm_events e where e.conversation_id = c.id and e.kind in ('start', 'manage')))
         ) listed order by listed.created_at, listed.id"
    )))
    .bind(owner)
    .bind(from)
    .bind(&listed)
    .fetch_all(&state.pool)
    .await?;

    Ok(rows
        .into_iter()
        .filter(|row| row.overseer || row.group_id.is_some_and(|group_id| enabled.contains(&group_id)))
        .map(|mut row| {
            if row.assistant_id.is_none() {
                row.name = crate::message_proposals::label(row.id, &row.name);
            }

            let connection = messengers.get(&row.id).copied();

            Agent { kind: crate::swarm::agent_kind(row.overseer, connection), connection, row }
        })
        .collect())
}

async fn subagents_since(state: &AppState, owner: Uuid, from: DateTime<Utc>) -> ApiResult<Vec<Subagent>> {
    let subagents = sqlx::query_as::<_, Subagent>(
        "select distinct on (c.id) c.id, c.title, coalesce(starter.assistant_id, starter.id) as parent_id, w.created_at as started_at, w.ended_at
         from workflows w cross join lateral jsonb_array_elements(w.steps) step join conversations c on c.id::text = step->>'conversation_id' join conversations starter on starter.id = w.conversation_id
         where w.owner = $1 and (w.ended_at is null or w.ended_at >= $2) and c.id <> starter.id
         order by c.id, w.created_at desc",
    )
    .bind(owner)
    .bind(from)
    .fetch_all(&state.pool)
    .await?;

    Ok(subagents)
}

async fn events_of(state: &AppState, owner: Uuid) -> ApiResult<Vec<Event>> {
    let events = sqlx::query_as::<_, Event>("select coalesce(assistant_id, conversation_id) as agent_id, kind, manager_id, created_at as at from swarm_events where owner = $1 order by created_at, id").bind(owner).fetch_all(&state.pool).await?;

    Ok(events)
}

async fn messages_since(state: &AppState, owner: Uuid, from: DateTime<Utc>) -> ApiResult<Vec<Message>> {
    let messages = sqlx::query_as::<_, Message>(
        "select m.id, coalesce(s.assistant_id, s.id) as \"from\", coalesce(t.assistant_id, t.id) as \"to\", m.decided_at as at
         from message_proposals m join conversations s on s.id = m.conversation_id join conversations t on t.id = m.target_id
         where m.owner = $1 and m.state = 'sent' and m.decided_at >= $2 order by m.decided_at, m.id",
    )
    .bind(owner)
    .bind(from)
    .fetch_all(&state.pool)
    .await?;

    Ok(messages)
}

async fn turns_since(state: &AppState, owner: Uuid, from: DateTime<Utc>) -> ApiResult<Vec<Turn>> {
    let turns = sqlx::query_as::<_, Turn>(
        "select coalesce(c.assistant_id, c.id) as agent_id, u.ended_at - make_interval(secs => coalesce(u.working_ms, 0) / 1000.0) as started_at, u.ended_at, u.output_tokens
         from usage_turns u join conversations c on c.id = u.conversation_id where u.owner = $1 and u.ended_at >= $2
         union all
         select coalesce(c.assistant_id, c.id), asked.created_at, null, 0
         from conversations c cross join lateral (select e.created_at from events e where e.conversation_id = c.id and e.kind = 'user_message' order by e.seq desc limit 1) asked
         where c.owner = $1 and c.archived_at is null and c.status in ('working', 'input')
         order by 2, 1",
    )
    .bind(owner)
    .bind(from)
    .fetch_all(&state.pool)
    .await?;

    Ok(turns)
}

pub async fn get(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<History>> {
    let owner = user.id;
    let until = (state.config.clock)();
    let groups = crate::swarm::groups_of(&state, owner).await?;
    let Some(from) = began_at(&state, owner).await? else {
        return Ok(Json(History { from: None, until, agents: Vec::new(), subagents: Vec::new(), groups, events: Vec::new(), posts: Vec::new(), messages: Vec::new(), turns: Vec::new() }));
    };
    let agents = agents_since(&state, owner, from).await?;
    let shown: HashSet<Uuid> = agents.iter().map(|agent| agent.row.id).collect();
    let mut subagents = subagents_since(&state, owner, from).await?;
    let mut events = events_of(&state, owner).await?;
    let mut messages = messages_since(&state, owner, from).await?;
    let mut turns = turns_since(&state, owner, from).await?;

    subagents.retain(|subagent| shown.contains(&subagent.parent_id) && !shown.contains(&subagent.id));
    events.retain(|event| shown.contains(&event.agent_id));
    messages.retain(|message| message.from != message.to && shown.contains(&message.from) && shown.contains(&message.to));
    turns.retain(|turn| shown.contains(&turn.agent_id));

    let posts = crate::swarm::visible_posts(&state, owner, Reader::person(), None, i64::MAX).await?;

    Ok(Json(History { from: Some(from), until, agents, subagents, groups, events, posts, messages, turns }))
}
