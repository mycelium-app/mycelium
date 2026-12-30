use crate::error::ApiResult;
use crate::memories_contract::{AppAnswer, AppRequest, Audience, Remember};
use crate::memories_link;
use crate::memories_store::MemoriesRepository;
use crate::memory_approvals;
use crate::state::AppState;
use mycelium_proto::stream::StreamMessage;
use std::sync::PoisonError;
use std::time::Duration;
use uuid::Uuid;

const SAVE_WITHIN: Duration = Duration::from_secs(10);
pub(crate) const RETRY_AFTER: Duration = Duration::from_secs(60);

pub(crate) enum Delivered {
    Saved { id: Uuid, is_asked: bool },
    Asking,
    Refused(String),
    Kept,
}

pub(crate) async fn deliver(state: &AppState, owner: Uuid, id: Uuid) -> ApiResult<Option<Delivered>> {
    let repository = MemoriesRepository(&state.pool);
    let Some(memory) = repository.learned(owner, id).await?.filter(|memory| memory.state == "waiting") else {
        return Ok(None);
    };
    let remember = Remember {
        id,
        at: memory.learned_at.timestamp_millis(),
        chat: memory.conversation_id.unwrap_or_default(),
        group: memory.runtime_group,
        project: memory.project_name,
        text: memory.text,
        audience: if memory.every_group { Audience::EveryGroup } else { Audience::Group },
        approved: memory.approved,
    };
    let answered = memories_link::request(state, owner, AppRequest::Remember(remember), SAVE_WITHIN).await;
    let delivered = match answered {
        Ok(AppAnswer::Saved { memory, is_asked }) => {
            repository.saved(owner, id, &memory).await?;

            Delivered::Saved { id: memory.id, is_asked }
        }
        Ok(AppAnswer::AskFirst) => {
            if repository.ask(owner, id).await?
                && let Some(card) = repository.learned(owner, id).await?.and_then(memory_approvals::card)
            {
                state.publish(Some(owner), StreamMessage::MemoryApproval(card));
            }

            Delivered::Asking
        }
        Ok(AppAnswer::Refused { message }) => Delivered::Refused(message),
        Ok(AppAnswer::Unavailable {} | AppAnswer::Done | AppAnswer::Imported(_)) | Err(_) => Delivered::Kept,
    };

    Ok(Some(delivered))
}

pub(crate) fn send_waiting(state: &AppState, owner: Uuid, after: Duration) {
    let mut resends = state.hub.memories_resends.lock().unwrap_or_else(PoisonError::into_inner);
    let task = tokio::spawn(resend(state.clone(), owner, after)).abort_handle();

    if let Some(replaced) = resends.insert(owner, task) {
        replaced.abort();
    }
}

async fn resend(state: AppState, owner: Uuid, after: Duration) {
    tokio::time::sleep(after).await;

    loop {
        let sent = send_all(&state, owner).await;

        match sent {
            Ok(true) => tokio::time::sleep(RETRY_AFTER).await,
            Ok(false) => return,
            Err(error) => {
                tracing::warn!("could not send the waiting memories to Memories: {}", error.into_cause());

                return;
            }
        }
    }
}

async fn send_all(state: &AppState, owner: Uuid) -> ApiResult<bool> {
    let repository = MemoriesRepository(&state.pool);

    if repository.in_use(owner).await?.is_none() {
        return Ok(false);
    }

    for id in repository.waiting(owner).await? {
        match deliver(state, owner, id).await? {
            Some(Delivered::Refused(reason)) => repository.refuse(owner, id, &reason).await?,
            Some(Delivered::Kept) => return Ok(true),
            Some(Delivered::Saved { .. } | Delivered::Asking) | None => {}
        }
    }

    Ok(false)
}
