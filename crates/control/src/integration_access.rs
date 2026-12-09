use crate::auth::AuthUser;
use crate::chat_tool_servers::{ServerRow, list_owned};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::{CONVERSATION_GROUP_SQL, parse_enum};
use axum::Json;
use axum::extract::{Path, Query, State};
use mycelium_proto::api::{AccessScope, ChatToolServer, IntegrationAccessAnswer, ModelClass, SetIntegrationAccessRequest};
use uuid::Uuid;

#[derive(Debug, Clone, Copy)]
pub struct Audience {
    pub group: Option<Uuid>,
    pub local: bool,
}

impl Audience {
    pub fn new(group: Option<Uuid>, class: ModelClass) -> Audience {
        Audience { group, local: class == ModelClass::Private }
    }

    pub async fn of_conversation(state: &AppState, conversation_id: Uuid) -> ApiResult<Audience> {
        let (group, class) = sqlx::query_as::<_, (Option<Uuid>, Option<String>)>(sqlx::AssertSqlSafe(format!("select {CONVERSATION_GROUP_SQL}, (select p.model_class from model_providers p where p.id = conversations.provider_id) from conversations where id = $1")))
            .bind(conversation_id)
            .fetch_one(&state.pool)
            .await?;
        let class = match class {
            Some(class) => parse_enum(&class)?,
            None => ModelClass::Cloud,
        };

        Ok(Audience::new(group, class))
    }
}

impl ServerRow {
    pub fn allows(&self, audience: Audience) -> bool {
        self.access_block(audience).is_none()
    }

    pub fn access_block(&self, audience: Audience) -> Option<&'static str> {
        match audience {
            Audience { local: true, .. } if self.blocked.local => Some("Blocked for local models"),
            Audience { local: false, .. } if self.blocked.cloud => Some("Blocked for cloud models"),
            Audience { group: Some(group), .. } if self.blocked.groups.contains(&group) => Some("Blocked in this group"),
            _ => None,
        }
    }
}

#[derive(serde::Deserialize)]
pub struct AccessQuery {
    #[serde(default)]
    pub provider_id: Option<Uuid>,
}

pub async fn check(State(state): State<AppState>, user: AuthUser, Query(query): Query<AccessQuery>) -> ApiResult<Json<Vec<IntegrationAccessAnswer>>> {
    let class = match query.provider_id {
        Some(provider_id) => {
            let stored = sqlx::query_scalar::<_, String>("select model_class from model_providers where id = $1 and owner = $2").bind(provider_id).bind(user.id).fetch_optional(&state.pool).await?;

            parse_enum(&stored.ok_or_else(|| ApiError::not_found("That model provider"))?)?
        }
        None => ModelClass::Cloud,
    };
    let audience = Audience::new(None, class);
    let servers = list_owned(&state, user.id).await?;

    Ok(Json(
        servers
            .iter()
            .map(|server| {
                let reason = match server.enabled {
                    false => Some("Switched off"),
                    true => server.access_block(audience),
                };

                IntegrationAccessAnswer { server_id: server.id, allowed: reason.is_none(), reason: reason.map(str::to_string) }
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
        AccessScope::Local => ("local", None),
        AccessScope::Group { group_id } => ("group", Some(group_id)),
    };

    if let Some(group) = group {
        let owned = sqlx::query_scalar::<_, bool>("select exists (select 1 from groups where id = $1 and owner = $2)").bind(group).bind(owner).fetch_one(&state.pool).await?;

        if !owned {
            return Err(ApiError::bad_request("group_invalid", "Choose a group you own."));
        }
    }

    let statement = match request.allowed {
        true => "delete from integration_blocks where server_id = any($1) and scope = $2 and group_id is not distinct from $3",
        false => "insert into integration_blocks (server_id, scope, group_id) select unnest($1::uuid[]), $2, $3 on conflict do nothing",
    };

    sqlx::query(statement).bind(ids).bind(scope).bind(group).execute(&state.pool).await?;
    state.hub.tools_changed(owner);

    Ok(())
}
