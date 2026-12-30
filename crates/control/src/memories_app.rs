use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::memories_contract::AppRequest;
use crate::memories_link;
use crate::memories_store::MemoriesRepository;
use crate::secrets::Sealed;
use crate::state::{AppState, new_token};
use axum::Json;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use mycelium_proto::api::{MemoriesApp, MemoriesMachine};
use mycelium_proto::stream::StreamMessage;
use serde::Deserialize;
use std::time::Duration;
use uuid::Uuid;

const DISCONNECT_WITHIN: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
pub struct ConnectRequest {
    node_id: Uuid,
}

async fn machines(state: &AppState, owner: Uuid) -> ApiResult<Vec<MemoriesMachine>> {
    let nodes = sqlx::query_as::<_, (Uuid, String)>("select id, name from nodes where created_by = $1 and revoked_at is null order by lower(name), id").bind(owner).fetch_all(&state.pool).await?;

    Ok(nodes.into_iter().filter(|(id, _)| state.hub.is_online(*id) && state.hub.has_memories(*id)).map(|(id, name)| MemoriesMachine { id, name }).collect())
}

pub(crate) async fn refuse_moved(State(state): State<AppState>, user: AuthUser, request: Request, next: Next) -> ApiResult<Response> {
    if MemoriesRepository(&state.pool).in_use(user.id).await?.is_some() {
        return Err(ApiError::moved_to_memories());
    }

    Ok(next.run(request).await)
}

fn in_use() -> ApiError {
    ApiError::conflict("memories_in_use", "Go back to Mycelium's copies before you connect Memories on another machine.")
}

pub async fn get(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<MemoriesApp>> {
    user.require_full_access()?;

    let stored = MemoriesRepository(&state.pool).read(user.id).await?;
    let machines = machines(&state, user.id).await?;
    let connection_state = match stored.as_ref().map(|stored| stored.state.as_str()) {
        Some("waiting") => "waiting",
        Some("connected") => "connected",
        _ => "not_connected",
    };
    let machine = stored
        .as_ref()
        .filter(|_| connection_state != "not_connected")
        .and_then(|stored| Some(MemoriesMachine { id: stored.node_id?, name: stored.node_name.clone()? }));

    Ok(Json(MemoriesApp {
        machines,
        machine,
        state: connection_state.to_string(),
        error: stored.as_ref().and_then(|stored| stored.error.clone()),
        off_since: stored.as_ref().and_then(|stored| stored.off_since),
        in_use_since: stored.as_ref().and_then(|stored| stored.in_use_since),
        move_state: stored.as_ref().map_or_else(|| "idle".to_string(), |stored| stored.move_state.clone()),
        move_error: stored.and_then(|stored| stored.move_error),
    }))
}

pub async fn connect(State(state): State<AppState>, user: AuthUser, Json(request): Json<ConnectRequest>) -> ApiResult<StatusCode> {
    user.require_full_access()?;

    let repository = MemoriesRepository(&state.pool);
    let stored = repository.read(user.id).await?;

    if stored.is_some_and(|stored| stored.in_use_since.is_some()) {
        return Err(in_use());
    }

    if !machines(&state, user.id).await?.iter().any(|machine| machine.id == request.node_id) {
        return Err(ApiError::conflict("memories_not_found", "That machine has no Memories. Open Memories there, then try again."));
    }

    if !repository.begin(user.id, request.node_id, Sealed::from(new_token())).await? {
        return Err(in_use());
    }

    memories_link::follow_again(&state, user.id);
    state.publish(Some(user.id), StreamMessage::MemoriesAppChanged);

    Ok(StatusCode::ACCEPTED)
}

pub async fn disconnect(State(state): State<AppState>, user: AuthUser) -> ApiResult<StatusCode> {
    user.require_full_access()?;

    let repository = MemoriesRepository(&state.pool);
    let Some(stored) = repository.read(user.id).await? else {
        return Ok(StatusCode::NO_CONTENT);
    };

    if stored.in_use_since.is_some() {
        return Err(ApiError::conflict("memories_in_use", "Go back to Mycelium's copies before you disconnect Memories."));
    }

    if stored.move_state == "moving" {
        return Err(ApiError::conflict("move_running", "The move to Memories is running. Wait until it finishes, or cancel it."));
    }

    if stored.token.is_some() {
        let answered = memories_link::request(&state, user.id, AppRequest::Disconnect, DISCONNECT_WITHIN).await;

        if answered.is_err() {
            tracing::info!("disconnecting from Memories without its answer");
        }
    }

    repository.forget(user.id, None, None).await?;
    memories_link::follow_again(&state, user.id);
    state.publish(Some(user.id), StreamMessage::MemoriesAppChanged);

    Ok(StatusCode::NO_CONTENT)
}
