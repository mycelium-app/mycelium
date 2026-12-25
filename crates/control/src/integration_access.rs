use crate::auth::AuthUser;
use crate::chat_tool_servers::{ServerRow, list_owned};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::{CONVERSATION_GROUP_SQL, parse_enum};
use axum::Json;
use axum::extract::{Path, Query, State};
use mycelium_proto::api::{AccessScope, ChatToolServer, GroupLimits, IntegrationAccessAnswer, ModelClass, SetIntegrationAccessRequest, WhenMissing};
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct Audience {
    pub group: Option<Uuid>,
    pub group_name: Option<String>,
    pub class: ModelClass,
    pub hosted_in_eu: bool,
    pub chosen: Option<Vec<Uuid>>,
}

impl Audience {
    pub fn new(group: Option<Uuid>, class: ModelClass) -> Audience {
        Audience { group, group_name: None, class, hosted_in_eu: false, chosen: None }
    }

    pub async fn of_conversation(state: &AppState, conversation_id: Uuid) -> ApiResult<Audience> {
        let (group, group_name, class, hosted_in_eu, chosen) = sqlx::query_as::<_, (Option<Uuid>, Option<String>, Option<String>, bool, Option<Vec<Uuid>>)>(sqlx::AssertSqlSafe(format!("select c.group_id, (select g.name from groups g where g.id = c.group_id), (select p.model_class from model_providers p where p.id = c.provider_id), coalesce((select p.hosted_in_eu from model_providers p where p.id = c.provider_id), false), c.chat_tool_servers from (select {CONVERSATION_GROUP_SQL} as group_id, provider_id, chat_tool_servers from conversations where id = $1) c")))
            .bind(conversation_id)
            .fetch_one(&state.pool)
            .await?;
        let class = match class {
            Some(class) => parse_enum(&class)?,
            None => ModelClass::Cloud,
        };

        Ok(Audience { group_name, hosted_in_eu, chosen, ..Audience::new(group, class) })
    }

    pub async fn of_group(state: &AppState, owner: Uuid, group_id: Uuid, class: ModelClass) -> ApiResult<Audience> {
        let name = sqlx::query_scalar::<_, String>("select name from groups where id = $1 and owner = $2").bind(group_id).bind(owner).fetch_optional(&state.pool).await?;
        let name = name.ok_or_else(|| ApiError::bad_request("group_invalid", "Choose a group you own. Use the group ids from /api/v1/groups."))?;

        Ok(Audience { group_name: Some(name), ..Audience::new(Some(group_id), class) })
    }
}

impl ServerRow {
    pub fn allows(&self, audience: &Audience) -> bool {
        self.access_block(audience).is_none()
    }

    pub fn access_block(&self, audience: &Audience) -> Option<&'static str> {
        let places = [
            (audience.class != ModelClass::Private, self.blocked.cloud),
            (audience.class != ModelClass::Cloud, self.blocked.zdr),
            (audience.hosted_in_eu, self.blocked.eu),
            (audience.class == ModelClass::Private, self.blocked.local),
        ];
        let model = match (places.iter().any(|(belongs, blocked)| *belongs && !blocked), audience.class) {
            (true, _) => None,
            (false, ModelClass::Private) => Some("Blocked for local models"),
            (false, _) => Some("Blocked for cloud models"),
        };
        let group = match (&self.blocked.chosen_groups, audience.group) {
            (Some(_), None) => Some("Offered only in chosen groups"),
            (Some(chosen), Some(group)) if !chosen.contains(&group) => Some("Blocked in this group"),
            (None, Some(group)) if self.blocked.groups.contains(&group) => Some("Blocked in this group"),
            _ => None,
        };
        let conversation = match &audience.chosen {
            Some(chosen) if !chosen.contains(&self.id) => Some("Not chosen for this conversation"),
            _ => None,
        };

        model.or(group).or(conversation)
    }

    fn limits_for(&self, audience: &Audience) -> Option<&GroupLimits> {
        let group = audience.group?;

        self.blocked.limits.iter().find(|limits| limits.group_id == group)
    }

    pub fn blocks_tool(&self, audience: &Audience, tool: &str) -> bool {
        self.limits_for(audience).is_some_and(|limits| limits.blocked_tools.iter().any(|blocked| blocked == tool))
    }

    pub fn limit_schema(&self, audience: &Audience, tool: &str, mut schema: Value) -> Option<Value> {
        if self.blocks_tool(audience, tool) {
            return None;
        }

        let Some(limits) = self.limits_for(audience) else {
            return Some(schema);
        };

        for limit in &limits.limits {
            let Some(property) = schema.get_mut("properties").and_then(|properties| properties.get_mut(&limit.field)).and_then(Value::as_object_mut) else {
                continue;
            };

            property.insert("enum".to_string(), Value::Array(limit.allowed.clone()));

            if limit.when_missing == WhenMissing::Fill
                && let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut)
            {
                required.retain(|name| name.as_str() != Some(limit.field.as_str()));
            }
        }

        Some(schema)
    }

    pub fn limit_arguments(&self, audience: &Audience, tool: &str, arguments: &mut Value) -> Result<(), String> {
        let Some(limits) = self.limits_for(audience) else {
            return Ok(());
        };
        let group = audience.group_name.as_deref().unwrap_or("this group");
        let schema = self.tool_list().into_iter().find(|stored| stored.name == tool).map(|stored| stored.input_schema);
        let takes = |field: &str| schema.as_ref().is_none_or(|schema| schema.get("properties").and_then(|properties| properties.get(field)).is_some());

        if self.blocks_tool(audience, tool) {
            let untaken: Vec<&str> = limits.limits.iter().map(|limit| limit.field.as_str()).filter(|field| !takes(field)).collect();

            return Err(match untaken.is_empty() {
                true => format!("{tool} is blocked in {group}."),
                false => format!("{tool} is blocked in {group}: it takes no {}, so it could reach values outside the ones allowed there.", untaken.join(" or ")),
            });
        }

        if arguments.is_null() {
            *arguments = Value::Object(serde_json::Map::new());
        }

        for limit in &limits.limits {
            let allowed = limit.allowed.iter().map(|value| value.as_str().map_or_else(|| value.to_string(), str::to_string)).collect::<Vec<_>>().join(" or ");

            match arguments.get(&limit.field) {
                Some(value) if !limit.allowed.contains(value) => return Err(format!("{} must be {allowed} in {group}.", limit.field)),
                Some(_) => {}
                None if !takes(&limit.field) => {}
                None => match (limit.when_missing, limit.allowed.as_slice(), arguments.as_object_mut()) {
                    (WhenMissing::Fill, [value], Some(object)) => {
                        object.insert(limit.field.clone(), value.clone());
                    }
                    _ => return Err(format!("{} must be given in {group}: set it to {allowed}.", limit.field)),
                },
            }
        }

        Ok(())
    }
}

#[derive(serde::Deserialize)]
pub struct AccessQuery {
    #[serde(default)]
    pub provider_id: Option<Uuid>,
    #[serde(default)]
    pub group_id: Option<Uuid>,
}

pub async fn check(State(state): State<AppState>, user: AuthUser, Query(query): Query<AccessQuery>) -> ApiResult<Json<Vec<IntegrationAccessAnswer>>> {
    let (class, hosted_in_eu) = match query.provider_id {
        Some(provider_id) => {
            let stored = sqlx::query_as::<_, (String, bool)>("select model_class, hosted_in_eu from model_providers where id = $1 and owner = $2").bind(provider_id).bind(user.id).fetch_optional(&state.pool).await?;
            let (class, hosted_in_eu) = stored.ok_or_else(|| ApiError::not_found("That model provider"))?;

            (parse_enum(&class)?, hosted_in_eu)
        }
        None => (ModelClass::Cloud, false),
    };
    let audience = match query.group_id {
        Some(group_id) => Audience::of_group(&state, user.id, group_id, class).await?,
        None => Audience::new(None, class),
    };
    let audience = Audience { hosted_in_eu, ..audience };
    let servers = list_owned(&state, user.id).await?;

    Ok(Json(
        servers
            .iter()
            .map(|server| {
                let reason = match server.enabled {
                    false => Some("Switched off"),
                    true => server.access_block(&audience),
                };

                let tools = server.tool_list();
                let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).filter(|name| !server.blocks_tool(&audience, name)).collect();
                let limits = server.limits_for(&audience);

                IntegrationAccessAnswer { server_id: server.id, name: server.name.clone(), description: crate::chat_tools::listed_tools(&names), tool_prefix: server.tool_prefix.clone(), allowed: reason.is_none(), reason: reason.map(str::to_string), limits: limits.map(|limits| limits.limits.clone()).unwrap_or_default(), blocked_tools: limits.map(|limits| limits.blocked_tools.clone()).unwrap_or_default() }
            })
            .collect(),
    ))
}

pub async fn set(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<SetIntegrationAccessRequest>) -> ApiResult<Json<ChatToolServer>> {
    let servers = list_owned(&state, user.id).await?;
    let server = servers.iter().find(|server| server.id == id).ok_or_else(|| ApiError::not_found("That tool server"))?;

    apply(&state, user.id, &[server.id], request).await?;

    Ok(Json(crate::chat_tool_servers::reloaded(&state, user.id, id).await?))
}

pub async fn set_all(State(state): State<AppState>, user: AuthUser, Json(request): Json<SetIntegrationAccessRequest>) -> ApiResult<Json<Vec<ChatToolServer>>> {
    let ids: Vec<Uuid> = list_owned(&state, user.id).await?.iter().map(|server| server.id).collect();

    apply(&state, user.id, &ids, request).await?;

    Ok(Json(list_owned(&state, user.id).await?.iter().map(ServerRow::to_proto).collect()))
}

async fn apply(state: &AppState, owner: Uuid, ids: &[Uuid], request: SetIntegrationAccessRequest) -> ApiResult<()> {
    let (scope, group) = match request.scope {
        AccessScope::Cloud => ("cloud", None),
        AccessScope::Zdr => ("zdr", None),
        AccessScope::Eu => ("eu", None),
        AccessScope::Local => ("local", None),
        AccessScope::Group { group_id } => ("group", Some(group_id)),
    };

    if let Some(group) = group {
        let owned = sqlx::query_scalar::<_, bool>("select exists (select 1 from groups where id = $1 and owner = $2)").bind(group).bind(owner).fetch_one(&state.pool).await?;

        if !owned {
            return Err(ApiError::bad_request("group_invalid", "Choose a group you own."));
        }
    }

    let statements = match request.allowed {
        true => [
            "delete from integration_blocks where server_id = any($1) and scope = $2 and group_id is not distinct from $3",
            "insert into integration_groups (server_id, group_id) select id, $3 from chat_tool_servers where id = any($1) and groups_chosen and $2 = 'group' on conflict do nothing",
        ],
        false => [
            "insert into integration_blocks (server_id, scope, group_id) select id, $2, $3 from chat_tool_servers where id = any($1) and not ($2 = 'group' and groups_chosen) on conflict do nothing",
            "delete from integration_groups where server_id = any($1) and $2 = 'group' and group_id = $3",
        ],
    };
    let mut transaction = state.pool.begin().await?;

    for statement in statements {
        sqlx::query(statement).bind(ids).bind(scope).bind(group).execute(&mut *transaction).await?;
    }

    transaction.commit().await?;
    state.hub.tools_changed(owner);

    Ok(())
}

pub async fn set_limits(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<GroupLimits>) -> ApiResult<Json<ChatToolServer>> {
    let servers = list_owned(&state, user.id).await?;
    let server = servers.iter().find(|server| server.id == id).ok_or_else(|| ApiError::not_found("That tool server"))?;

    Audience::of_group(&state, user.id, request.group_id, ModelClass::Cloud).await?;

    for (at, limit) in request.limits.iter().enumerate() {
        if limit.field.trim().is_empty() {
            return Err(ApiError::bad_request("limit_invalid", "Enter the name of the field to limit."));
        }

        if limit.allowed.is_empty() {
            return Err(ApiError::bad_request("limit_invalid", format!("Add at least one allowed value for {}.", limit.field)));
        }

        if limit.when_missing == WhenMissing::Fill && limit.allowed.len() != 1 {
            return Err(ApiError::bad_request("limit_invalid", format!("{} can only be filled in when it has one allowed value. Choose Refuse, or keep one value.", limit.field)));
        }

        if request.limits[..at].iter().any(|earlier| earlier.field == limit.field) {
            return Err(ApiError::bad_request("limit_invalid", format!("{} is limited twice. Keep one limit for it.", limit.field)));
        }
    }

    let mut transaction = state.pool.begin().await?;

    sqlx::query("delete from integration_field_limits where server_id = $1 and group_id = $2").bind(server.id).bind(request.group_id).execute(&mut *transaction).await?;
    sqlx::query("delete from integration_tool_blocks where server_id = $1 and group_id = $2").bind(server.id).bind(request.group_id).execute(&mut *transaction).await?;

    for limit in &request.limits {
        let when_missing = match limit.when_missing {
            WhenMissing::Fill => "fill",
            WhenMissing::Refuse => "refuse",
        };

        sqlx::query("insert into integration_field_limits (server_id, group_id, field, allowed, when_missing) values ($1, $2, $3, $4, $5)").bind(server.id).bind(request.group_id).bind(limit.field.trim()).bind(sqlx::types::Json(&limit.allowed)).bind(when_missing).execute(&mut *transaction).await?;
    }

    sqlx::query("insert into integration_tool_blocks (server_id, group_id, tool) select $1, $2, unnest($3::text[]) on conflict do nothing").bind(server.id).bind(request.group_id).bind(&request.blocked_tools).execute(&mut *transaction).await?;
    transaction.commit().await?;
    state.hub.tools_changed(user.id);

    Ok(Json(crate::chat_tool_servers::reloaded(&state, user.id, id).await?))
}

#[derive(serde::Serialize, sqlx::FromRow)]
pub struct AccessGroup {
    id: Uuid,
    name: String,
}

pub async fn groups(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<AccessGroup>>> {
    let groups = sqlx::query_as::<_, AccessGroup>("select id, name from groups where owner = $1 and builtin_key is null order by lower(name), id").bind(user.id).fetch_all(&state.pool).await?;

    Ok(Json(groups))
}
