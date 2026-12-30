use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::memories_contract::AppRequest;
use crate::memories_link;
use crate::memories_move::{self, progress_of, rules_of, sorted};
use crate::memories_store::{GoneBack, MemoriesRepository, WentBack};
use crate::memory_approvals;
use crate::secrets::Sealed;
use crate::state::{AppState, MovedTo, new_token};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use mycelium_proto::api::{MemoriesApp, MemoriesGroup, MemoriesMachine, MemoriesRowState};
use mycelium_proto::stream::StreamMessage;
use serde::Deserialize;
use std::time::Duration;
use uuid::Uuid;

const DISCONNECT_WITHIN: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
pub struct PlaceRequest {
    to: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct ConnectRequest {
    node_id: Uuid,
}

async fn machines(state: &AppState, owner: Uuid) -> ApiResult<Vec<MemoriesMachine>> {
    let nodes = sqlx::query_as::<_, (Uuid, String)>("select id, name from nodes where created_by = $1 and revoked_at is null order by lower(name), id").bind(owner).fetch_all(&state.pool).await?;

    Ok(nodes.into_iter().filter(|(id, _)| state.hub.is_online(*id) && state.hub.has_memories(*id)).map(|(id, name)| MemoriesMachine { id, name }).collect())
}

fn move_running() -> ApiError {
    ApiError::conflict("move_running", "The move to Memories is running. Wait until it finishes, or cancel it.")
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

    let in_use_since = stored.as_ref().and_then(|stored| stored.in_use_since);
    let move_state = stored.as_ref().map_or_else(|| "idle".to_string(), |stored| stored.move_state.clone());
    let progress = stored.as_ref().map(progress_of).unwrap_or_default();
    let mut app = MemoriesApp {
        machines,
        machine,
        state: connection_state.to_string(),
        error: stored.as_ref().and_then(|stored| stored.error.clone()),
        off_since: stored.as_ref().and_then(|stored| stored.off_since),
        in_use_since,
        move_state: move_state.clone(),
        move_error: stored.as_ref().and_then(|stored| stored.move_error.clone()),
        rows: Vec::new(),
        groups: Vec::new(),
        waiting: 0,
        refused: Vec::new(),
        problems: progress.problems,
    };

    if let Some(stored) = stored
        && (connection_state == "connected" || in_use_since.is_some())
    {
        let repository = MemoriesRepository(&state.pool);
        app.groups = rules_of(&stored).into_iter().flat_map(|rules| rules.groups).filter(|group| group.is_here).map(|group| MemoriesGroup { id: group.id, name: group.name }).collect();
        app.groups.sort_by_key(|group| group.name.to_lowercase());
        app.waiting = repository.waiting(user.id).await?.len() as i64;
        app.refused = repository.refused(user.id).await?;
        app.rows = if (move_state == "moving" || in_use_since.is_some()) && !progress.rows.is_empty() {
            progress.rows
        } else {
            let mut rows = sorted(&state, user.id, &stored).await?.rows;

            for row in &mut rows {
                if let Some(moved) = progress.rows.iter().find(|moved| moved.key == row.key) {
                    row.there = moved.there;

                    if move_state == "failed" {
                        row.state = match moved.state {
                            MemoriesRowState::Waiting | MemoriesRowState::Importing => MemoriesRowState::Failed,
                            other => other,
                        };
                    }
                }
            }

            rows
        };
    }

    Ok(Json(app))
}

pub async fn connect(State(state): State<AppState>, user: AuthUser, Json(request): Json<ConnectRequest>) -> ApiResult<StatusCode> {
    user.require_full_access()?;

    let repository = MemoriesRepository(&state.pool);
    let stored = repository.read(user.id).await?;

    if stored.as_ref().is_some_and(|stored| stored.move_state == "moving") {
        return Err(move_running());
    }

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
        return Err(move_running());
    }

    leave(&state, user.id, stored.token.is_some()).await?;

    Ok(StatusCode::NO_CONTENT)
}

async fn leave(state: &AppState, owner: Uuid, has_token: bool) -> ApiResult<()> {
    if has_token {
        let answered = memories_link::request(state, owner, AppRequest::Disconnect, DISCONNECT_WITHIN).await;

        if answered.is_err() {
            tracing::info!("disconnecting from Memories without its answer");
        }
    }

    MemoriesRepository(&state.pool).forget(owner, None, None).await?;
    memories_link::follow_again(state, owner);
    state.publish(Some(owner), StreamMessage::MemoriesAppChanged);

    Ok(())
}

pub async fn choose_place(State(state): State<AppState>, user: AuthUser, Path(key): Path<String>, Json(request): Json<PlaceRequest>) -> ApiResult<StatusCode> {
    user.require_full_access()?;

    let repository = MemoriesRepository(&state.pool);
    let stored = repository.read(user.id).await?.ok_or_else(|| ApiError::not_found("That row"))?;

    if stored.in_use_since.is_some() {
        return Err(ApiError::conflict("memories_in_use", "Go back to Mycelium's copies before you change where memories go."));
    }

    if stored.move_state == "moving" {
        return Err(move_running());
    }

    let rows = sorted(&state, user.id, &stored).await?.rows;
    let row = rows.iter().find(|row| row.key == key).ok_or_else(|| ApiError::not_found("That row"))?;

    if !row.can_choose {
        return Err(ApiError::conflict("place_fixed", "Where these memories go cannot be changed."));
    }

    let is_here = |wanted: Uuid| rules_of(&stored).is_some_and(|rules| rules.groups.iter().any(|group| group.is_here && group.id == wanted));

    if request.to.is_some_and(|to| !is_here(to)) {
        return Err(ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "group_not_here", "That group is not on this machine. Choose another."));
    }

    repository.choose(user.id, &key, request.to).await?;
    state.publish(Some(user.id), StreamMessage::MemoriesAppChanged);

    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_refused(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    user.require_full_access()?;

    if !MemoriesRepository(&state.pool).delete_refused(user.id, id).await? {
        return Err(ApiError::not_found("That memory"));
    }

    state.publish(Some(user.id), StreamMessage::MemoriesAppChanged);

    Ok(StatusCode::NO_CONTENT)
}

pub async fn start_move(State(state): State<AppState>, user: AuthUser) -> ApiResult<StatusCode> {
    user.require_full_access()?;

    let repository = MemoriesRepository(&state.pool);
    let connected = repository.read(user.id).await?.filter(|stored| stored.token.is_some() && stored.state == "connected");
    let stored = connected.ok_or_else(|| ApiError::conflict("not_connected", "Connect Memories in Settings, Mycelium Next Migration first."))?;

    if stored.move_state == "moving" {
        return Err(move_running());
    }

    if stored.in_use_since.is_some() {
        return Err(ApiError::conflict("memories_in_use", "Memories is already in use."));
    }

    if !state.hub.is_memories_complete(user.id) {
        let machine = stored.node_name.unwrap_or_else(|| "Its machine".to_string());

        return Err(ApiError::conflict("memories_offline", format!("{machine} is off. Turn it on, then try again.")));
    }

    if !repository.claim_move(user.id).await? {
        return Err(move_running());
    }

    state.publish(Some(user.id), StreamMessage::MemoriesAppChanged);
    memories_move::start(state, user.id);

    Ok(StatusCode::ACCEPTED)
}

pub async fn cancel_move(State(state): State<AppState>, user: AuthUser) -> ApiResult<StatusCode> {
    user.require_full_access()?;
    state.hub.cancel_move(MovedTo::Memories, user.id);

    Ok(StatusCode::NO_CONTENT)
}

pub async fn go_back(State(state): State<AppState>, user: AuthUser) -> ApiResult<StatusCode> {
    user.require_full_access()?;

    let repository = MemoriesRepository(&state.pool);
    let gone_back = repository.go_back(user.id).await?;

    match gone_back {
        GoneBack::Moving => return Err(move_running()),
        GoneBack::NotInUse => {}
        GoneBack::Back(back) => {
            went_back(&state, user.id, back);

            let has_token = repository.read(user.id).await?.is_some_and(|stored| stored.token.is_some());
            leave(&state, user.id, has_token).await?;
        }
    }

    Ok(StatusCode::NO_CONTENT)
}

pub(crate) fn went_back(state: &AppState, owner: Uuid, back: WentBack) {
    for memory in back.added {
        state.publish(Some(owner), StreamMessage::Memory(memory.to_proto()));
    }

    for card in back.declined.into_iter().filter_map(memory_approvals::card) {
        state.publish(Some(owner), StreamMessage::MemoryApproval(card));
    }

    state.publish(Some(owner), StreamMessage::MemoriesAppChanged);
}
