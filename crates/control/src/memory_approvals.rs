use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::memories_saving::{self, Delivered, RETRY_AFTER};
use crate::memories_store::{LearnedMemory, MemoriesRepository};
use crate::prompts;
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, State};
use mycelium_proto::api::{MemoryApproval, MemoryApprovalState};
use mycelium_proto::stream::StreamMessage;
use uuid::Uuid;

const QUOTED_CHARACTERS: usize = 80;

pub(crate) fn card(memory: LearnedMemory) -> Option<MemoryApproval> {
    let state = match memory.state.as_str() {
        "asking" => MemoryApprovalState::Requested,
        "declined" => MemoryApprovalState::Declined,
        _ => MemoryApprovalState::Approved,
    };

    Some(MemoryApproval { id: memory.id, conversation_id: memory.conversation_id?, text: memory.text, state, created_at: memory.learned_at, decided_at: memory.decided_at })
}

fn already_decided() -> ApiError {
    ApiError::conflict("request_decided", "This request was not found or has already been decided.")
}

pub async fn list(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<MemoryApproval>>> {
    let memories = MemoriesRepository(&state.pool).cards(user.id).await?;

    Ok(Json(memories.into_iter().filter_map(card).collect()))
}

pub async fn approve(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<MemoryApproval>> {
    user.require_full_access()?;

    let repository = MemoriesRepository(&state.pool);
    let approved = repository.approve(user.id, id).await?.and_then(card).ok_or_else(already_decided)?;
    state.publish(Some(user.id), StreamMessage::MemoryApproval(approved.clone()));

    let quoted: String = approved.text.chars().take(QUOTED_CHARACTERS).collect();
    let delivered = memories_saving::deliver(&state, user.id, id).await?;
    let told = match delivered {
        Some(Delivered::Saved { .. }) => Some(format!("I allowed it: every conversation may now recall \"{quoted}\".")),
        Some(Delivered::Refused(reason)) => {
            repository.refuse(user.id, id, &reason).await?;

            Some(format!("I allowed it, but Memories did not save \"{quoted}\": {reason}"))
        }
        Some(Delivered::Kept) => {
            memories_saving::send_waiting(&state, user.id, RETRY_AFTER);

            let machine = repository.read(user.id).await?.and_then(|stored| stored.node_name).unwrap_or_else(|| "its machine".to_string());

            Some(format!("I allowed it: \"{quoted}\" is saved in Memories when {machine} is back."))
        }
        Some(Delivered::Asking) | None => None,
    };

    if let Some(text) = told {
        prompts::tell_agent(&state, user.id, approved.conversation_id, text).await;
    }

    Ok(Json(approved))
}

pub async fn decline(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<MemoryApproval>> {
    user.require_full_access()?;

    let declined = MemoriesRepository(&state.pool).decline(user.id, id).await?.and_then(card).ok_or_else(already_decided)?;
    state.publish(Some(user.id), StreamMessage::MemoryApproval(declined.clone()));

    let quoted: String = declined.text.chars().take(QUOTED_CHARACTERS).collect();
    prompts::tell_agent(&state, user.id, declined.conversation_id, format!("I did not allow every conversation to know \"{quoted}\". Nothing was stored.")).await;

    Ok(Json(declined))
}
