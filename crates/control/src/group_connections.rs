use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::CONVERSATION_GROUP_SQL;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use mycelium_proto::api::{CreateGroupConnectionRequest, GroupConnection};
use mycelium_proto::stream::StreamMessage;
use uuid::Uuid;

const COLUMNS: &str = "c.id, c.source_group_id, c.target_group_id, s.name as source_name, t.name as target_name, c.both_ways, c.created_at, c.revoked_at, c.messenger_id, false as from_swarm";
const JOINS: &str = "group_connections c join groups s on s.id = c.source_group_id join groups t on t.id = c.target_group_id";

#[derive(sqlx::FromRow)]
struct ConnectionRow {
    id: Uuid,
    source_group_id: Uuid,
    target_group_id: Uuid,
    source_name: String,
    target_name: String,
    both_ways: bool,
    created_at: chrono::DateTime<chrono::Utc>,
    revoked_at: Option<chrono::DateTime<chrono::Utc>>,
    messenger_id: Option<Uuid>,
    from_swarm: bool,
}

impl ConnectionRow {
    fn to_proto(self) -> GroupConnection {
        GroupConnection {
            id: self.id,
            source_group_id: self.source_group_id,
            target_group_id: self.target_group_id,
            source_name: self.source_name,
            target_name: self.target_name,
            both_ways: self.both_ways,
            created_at: self.created_at,
            revoked_at: self.revoked_at,
            messenger_id: self.messenger_id,
            from_swarm: self.from_swarm,
        }
    }
}

pub async fn active(state: &AppState, owner: Uuid, from_group: Uuid, to_group: Uuid) -> ApiResult<bool> {
    let found = sqlx::query_scalar(
        "select exists(select 1 from group_connections where owner = $1 and revoked_at is null and ((source_group_id = $2 and target_group_id = $3) or (both_ways and source_group_id = $3 and target_group_id = $2)))
             or exists(select 1 from groups swarm join groups enabled on enabled.owner = swarm.owner where swarm.owner = $1 and swarm.id = $2 and swarm.builtin_key = 'swarm' and enabled.id = $3 and enabled.in_swarm)",
    )
        .bind(owner).bind(from_group).bind(to_group).fetch_one(&state.pool).await?;

    Ok(found)
}

pub async fn reverse_only(state: &AppState, owner: Uuid, from_group: Uuid, to_group: Uuid) -> ApiResult<Option<String>> {
    if active(state, owner, from_group, to_group).await? {
        return Ok(None);
    }

    let swarm_group = crate::swarm::built_in_group(state, owner).await?;

    if from_group == swarm_group {
        return crate::swarm::off_refusal(state, &[to_group]).await;
    }

    if to_group != swarm_group && !active(state, owner, to_group, from_group).await? {
        return Ok(None);
    }

    let from_name = sqlx::query_scalar::<_, String>("select name from groups where id = $1").bind(from_group).fetch_one(&state.pool).await?;
    let to_name = sqlx::query_scalar::<_, String>("select name from groups where id = $1").bind(to_group).fetch_one(&state.pool).await?;

    if to_group == swarm_group {
        return Ok(Some(format!("{from_name} is not allowed to reach {to_name}. The Swarm's own connections only go one way.")));
    }

    Ok(Some(format!("{from_name} is not allowed to reach {to_name}. Ask the person to connect it that way in Settings, Agent connections.")))
}

pub async fn messenger(state: &AppState, owner: Uuid, from_group: Uuid, to_group: Uuid) -> ApiResult<Option<Uuid>> {
    let messenger = sqlx::query_scalar::<_, Option<Uuid>>("select messenger_id from group_connections where owner = $1 and revoked_at is null and ((source_group_id = $2 and target_group_id = $3) or (both_ways and source_group_id = $3 and target_group_id = $2))")
        .bind(owner).bind(from_group).bind(to_group).fetch_optional(&state.pool).await?;

    Ok(messenger.flatten())
}

#[derive(sqlx::FromRow)]
pub struct Messenger {
    pub id: Uuid,
    pub name: String,
    pub is_assistant: bool,
}

pub async fn vetting_messenger(state: &AppState, owner: Uuid, id: Uuid) -> ApiResult<Option<Messenger>> {
    let messenger = sqlx::query_as::<_, Messenger>(
        "select m.id, m.name, m.is_assistant from (
             select a.id, a.name, a.conversation_id, a.archived_at, true as is_assistant from assistants a where a.id = $1 and a.owner = $2
             union all select c.id, coalesce(nullif(c.title, ''), c.id::text), c.id, c.archived_at, false from conversations c where c.id = $1 and c.owner = $2 and c.assistant_id is null
         ) m left join conversations c on c.id = m.conversation_id
         where m.archived_at is null and c.archived_at is null and c.status is distinct from 'failed'
           and not exists (select 1 from duties d where d.holder_id = m.id and d.paused)
           and not exists (select 1 from swarm_holds h where h.conversation_id = c.id and (h.holds_queue or h.lifts_at > $3))
           and (select e.payload->>'stop_reason' from events e where e.conversation_id = c.id and e.kind in ('turn_end', 'user_message') order by e.seq desc limit 1) is distinct from 'cancelled'",
    )
    .bind(id)
    .bind(owner)
    .bind((state.config.clock)())
    .fetch_optional(&state.pool)
    .await?;

    Ok(messenger)
}

pub async fn group_of(state: &AppState, conversation: Uuid) -> ApiResult<Option<Uuid>> {
    let group = sqlx::query_scalar::<_, Option<Uuid>>(sqlx::AssertSqlSafe(format!("select {CONVERSATION_GROUP_SQL} from conversations where id = $1")))
        .bind(conversation)
        .fetch_optional(&state.pool)
        .await?;

    Ok(group.flatten())
}

pub async fn connected(state: &AppState, owner: Uuid, from: Uuid, to: Uuid) -> ApiResult<bool> {
    let (Some(source), Some(target)) = (group_of(state, from).await?, group_of(state, to).await?) else {
        return Ok(false);
    };

    if source == target {
        return Ok(true);
    }

    active(state, owner, source, target).await
}

async fn swarm_connections(state: &AppState, owner: Uuid, groups: &[Uuid]) -> ApiResult<Vec<GroupConnection>> {
    let rows = sqlx::query_as::<_, ConnectionRow>(
        "select t.id, s.id as source_group_id, t.id as target_group_id, s.name as source_name, t.name as target_name, false as both_ways, t.created_at, case when t.in_swarm then null else now() end as revoked_at, null::uuid as messenger_id, true as from_swarm
         from groups s join groups t on t.owner = s.owner where s.owner = $1 and s.builtin_key = 'swarm' and t.id = any($2) order by lower(t.name), t.id",
    )
    .bind(owner)
    .bind(groups)
    .fetch_all(&state.pool)
    .await?;

    Ok(rows.into_iter().map(ConnectionRow::to_proto).collect())
}

pub async fn publish_swarm_connections(state: &AppState, owner: Uuid, switched: &[Uuid]) -> ApiResult<()> {
    for connection in swarm_connections(state, owner, switched).await? {
        state.publish(Some(owner), StreamMessage::GroupConnection(connection));
    }

    Ok(())
}

async fn publish(state: &AppState, owner: Uuid, id: Uuid) -> ApiResult<GroupConnection> {
    let row = sqlx::query_as::<_, ConnectionRow>(sqlx::AssertSqlSafe(format!("select {COLUMNS} from {JOINS} where c.id = $1 and c.owner = $2")))
        .bind(id)
        .bind(owner)
        .fetch_one(&state.pool)
        .await?;
    let connection = row.to_proto();
    state.publish(Some(owner), StreamMessage::GroupConnection(connection.clone()));

    Ok(connection)
}

pub async fn connect(state: &AppState, owner: Uuid, source: Uuid, target: Uuid, both_ways: bool) -> ApiResult<GroupConnection> {
    if source == target {
        return Err(ApiError::bad_request("connection_self", "Choose two different groups."));
    }

    crate::groups::find_joinable(state, source, owner).await?;
    crate::groups::find_joinable(state, target, owner).await?;

    let id = sqlx::query_scalar::<_, Uuid>("insert into group_connections (owner, source_group_id, target_group_id, both_ways) values ($1, $2, $3, $4) on conflict (owner, least(source_group_id, target_group_id), greatest(source_group_id, target_group_id)) do update set source_group_id = excluded.source_group_id, target_group_id = excluded.target_group_id, both_ways = excluded.both_ways, revoked_at = null returning id")
        .bind(owner).bind(source).bind(target).bind(both_ways).fetch_one(&state.pool).await?;

    publish(state, owner, id).await
}

pub async fn list(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<GroupConnection>>> {
    let rows = sqlx::query_as::<_, ConnectionRow>(sqlx::AssertSqlSafe(format!("select {COLUMNS} from {JOINS} where c.owner = $1 and c.revoked_at is null order by c.created_at desc"))).bind(user.id).fetch_all(&state.pool).await?;

    let enabled = crate::swarm::enabled_groups(&state, user.id).await?;
    let mut connections = swarm_connections(&state, user.id, &enabled).await?;
    connections.extend(rows.into_iter().map(ConnectionRow::to_proto));

    Ok(Json(connections))
}

pub async fn create(
    State(state): State<AppState>,
    user: AuthUser,
    Json(request): Json<CreateGroupConnectionRequest>,
) -> ApiResult<(StatusCode, Json<GroupConnection>)> {
    user.require_full_access()?;
    let connection = connect(&state, user.id, request.source_group_id, request.target_group_id, request.both_ways).await?;

    Ok((StatusCode::CREATED, Json(connection)))
}

#[derive(serde::Deserialize)]
pub struct MessengerRequest {
    #[serde(alias = "assistant_id")]
    agent_id: Option<Uuid>,
}

pub async fn set_messenger(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<MessengerRequest>) -> ApiResult<Json<GroupConnection>> {
    user.require_full_access()?;

    if let Some(agent_id) = request.agent_id {
        let groups = sqlx::query_as::<_, (Uuid, Uuid)>("select source_group_id, target_group_id from group_connections where id = $1 and owner = $2 and revoked_at is null").bind(id).bind(user.id).fetch_optional(&state.pool).await?;
        let (source, target) = groups.ok_or_else(|| ApiError::not_found("That connection"))?;

        if let Some(refusal) = crate::swarm::off_refusal(&state, &[source, target]).await? {
            return Err(ApiError::conflict("swarm_off", refusal));
        }

        let is_assistant = sqlx::query_scalar::<_, bool>("select exists (select 1 from assistants where id = $1 and owner = $2)").bind(agent_id).bind(user.id).fetch_one(&state.pool).await?;

        if !is_assistant {
            crate::store::find_owned(&state.pool, agent_id, user.id).await?;
            let group = group_of(&state, agent_id).await?;

            if !crate::swarm::is_swarm_agent(&state, agent_id).await? || ![Some(source), Some(target)].contains(&group) {
                return Err(ApiError::conflict("messenger_not_in_groups", "Choose an agent of the Swarm that is in one of the two groups."));
            }
        }
    }

    let changed = sqlx::query("update group_connections set messenger_id = $3 where id = $1 and owner = $2 and revoked_at is null").bind(id).bind(user.id).bind(request.agent_id).execute(&state.pool).await?;

    if changed.rows_affected() == 0 {
        return Err(ApiError::not_found("That connection"));
    }

    crate::swarm::changed(&state, user.id);

    Ok(Json(publish(&state, user.id, id).await?))
}

pub async fn revoke(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<GroupConnection>> {
    user.require_full_access()?;
    let changed = sqlx::query("update group_connections set revoked_at = now() where id = $1 and owner = $2 and revoked_at is null").bind(id).bind(user.id).execute(&state.pool).await?;

    if changed.rows_affected() == 0 {
        return Err(ApiError::not_found("That connection"));
    }

    Ok(Json(publish(&state, user.id, id).await?))
}
