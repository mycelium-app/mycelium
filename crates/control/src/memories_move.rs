use crate::artefacts_move::cancelled;
use crate::error::{ApiError, ApiResult};
use crate::memories_contract::{AppAnswer, AppRequest, FromMycelium, Outcome, Rules};
use crate::memories_link;
use crate::memories_rows::{self, OwnMemory, Sorted};
use crate::memories_store::{MemoriesRepository, StoredMemories};
use crate::state::{AppState, MovedTo};
use axum::http::StatusCode;
use mycelium_proto::api::{MemoriesProblem, MemoriesRow, MemoriesRowState, MemoryPlace};
use mycelium_proto::stream::StreamMessage;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::time::Instant;
use uuid::Uuid;

const MOST_IN_PART: usize = 100;
const LARGEST_PART: usize = 200 * 1024 - 256;
const IMPORT_WITHIN: Duration = Duration::from_secs(60);
const UNREACHABLE_PATIENCE: Duration = Duration::from_secs(30);
const RETRY_PAUSE: Duration = Duration::from_secs(1);
const SHOWN_CHARACTERS: usize = 80;
const RESTARTED: &str = "Mycelium restarted during the move. Nothing changed. Try again.";

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Progress {
    pub rows: Vec<MemoriesRow>,
    pub problems: Vec<MemoriesProblem>,
}

struct Moving<'a> {
    state: &'a AppState,
    owner: Uuid,
    machine: String,
    progress: Progress,
    taken: HashMap<Uuid, OwnMemory>,
    refused: HashMap<Uuid, OwnMemory>,
}

pub(crate) fn progress_of(stored: &StoredMemories) -> Progress {
    stored.move_progress.as_ref().and_then(|progress| serde_json::from_value(progress.0.clone()).ok()).unwrap_or_default()
}

pub(crate) fn rules_of(stored: &StoredMemories) -> Option<Rules> {
    stored.rules.as_ref().and_then(|rules| serde_json::from_value(rules.0.clone()).ok())
}

pub(crate) async fn sorted(state: &AppState, owner: Uuid, stored: &StoredMemories) -> ApiResult<Sorted> {
    let repository = MemoriesRepository(&state.pool);
    let memories = repository.own_memories(owner).await?;
    let groups = repository.group_names(owner).await?;
    let choices: HashMap<String, Option<Uuid>> = serde_json::from_value(stored.choices.0.clone()).unwrap_or_default();

    Ok(memories_rows::sort(&memories, &groups, rules_of(stored).as_ref(), &choices))
}

pub(crate) fn start(state: AppState, owner: Uuid) {
    let cancel = state.hub.track_move(MovedTo::Memories, owner);

    tokio::spawn(run(state, owner, cancel));
}

async fn run(state: AppState, owner: Uuid, cancel: Arc<AtomicBool>) {
    let moved = tokio::select! {
        moved = move_all(&state, owner) => Some(moved),
        () = cancelled(&cancel) => None,
    };
    let repository = MemoriesRepository(&state.pool);
    let ended = match moved {
        Some(Ok(())) => Ok(()),
        Some(Err(error)) if !cancel.load(Ordering::Relaxed) => repository.end_move(owner, "failed", Some(error.message())).await,
        _ => repository.end_move(owner, "cancelled", None).await,
    };

    if let Err(cause) = ended {
        tracing::error!("could not end the move to Memories: {cause}");
    }

    state.publish(Some(owner), StreamMessage::MemoriesAppChanged);
}

async fn move_all(state: &AppState, owner: Uuid) -> ApiResult<()> {
    let repository = MemoriesRepository(&state.pool);
    let Some(stored) = repository.read(owner).await? else {
        return Ok(());
    };
    let Sorted { mut rows, members, group_places } = sorted(state, owner, &stored).await?;

    for row in &mut rows {
        row.state = if row.to.is_some() { MemoriesRowState::Waiting } else { MemoriesRowState::Stays };
    }

    let machine = stored.node_name.clone().unwrap_or_else(|| "Its machine".to_string());
    let mut moving = Moving { state, owner, machine, progress: Progress { rows, problems: Vec::new() }, taken: HashMap::new(), refused: HashMap::new() };
    moving.keep().await?;

    for index in 0..moving.progress.rows.len() {
        let row = &mut moving.progress.rows[index];
        let Some(place) = row.to else {
            continue;
        };
        row.state = MemoriesRowState::Importing;
        let held = members.get(&row.key).cloned().unwrap_or_default();
        moving.send(index, place, &held).await?;
        moving.progress.rows[index].state = MemoriesRowState::Imported;
        moving.keep().await?;
    }

    let later = sorted(state, owner, &stored).await?.members;

    for index in 0..moving.progress.rows.len() {
        let row = &moving.progress.rows[index];
        let Some(place) = row.to else {
            continue;
        };
        let unsent: Vec<OwnMemory> = later.get(&row.key).into_iter().flatten().filter(|memory| moving.taken.get(&memory.id) != Some(*memory) && moving.refused.get(&memory.id) != Some(*memory)).cloned().collect();
        moving.send(index, place, &unsent).await?;
    }

    repository.switch(owner, &group_places, &moving.taken).await?;

    Ok(())
}

impl Moving<'_> {
    async fn keep(&self) -> ApiResult<()> {
        let progress = serde_json::to_value(&self.progress).map_err(ApiError::internal)?;

        if MemoriesRepository(&self.state.pool).keep_progress(self.owner, &progress).await? {
            self.state.publish(Some(self.owner), StreamMessage::MemoriesAppChanged);
        }

        Ok(())
    }

    async fn send(&mut self, index: usize, place: MemoryPlace, memories: &[OwnMemory]) -> ApiResult<()> {
        let mut rest = memories;

        while !rest.is_empty() {
            let mut part: Vec<FromMycelium> = Vec::new();
            let mut size = 0;

            for memory in rest.iter().take(MOST_IN_PART) {
                let sent = FromMycelium {
                    original: memory.id,
                    text: memory.text.clone(),
                    place,
                    project: memory.project_name.clone(),
                    chat: memory.conversation_id,
                    created_at: memory.created_at.timestamp_millis(),
                    updated_at: memory.updated_at.timestamp_millis(),
                };
                size += serde_json::to_string(&sent).map_err(ApiError::internal)?.len() + 1;

                if size > LARGEST_PART && !part.is_empty() {
                    break;
                }

                part.push(sent);
            }

            let (sent, left) = rest.split_at(part.len());
            let outcomes = self.import(part).await?;

            for (memory, outcome) in sent.iter().zip(outcomes) {
                if let Outcome::Refused { message } = outcome {
                    let text = memory.text.chars().take(SHOWN_CHARACTERS).collect();
                    self.progress.problems.push(MemoriesProblem { row: self.progress.rows[index].key.clone(), text, reason: message });
                    self.refused.insert(memory.id, memory.clone());
                } else if self.taken.insert(memory.id, memory.clone()).is_none() {
                    self.progress.rows[index].there += 1;
                }
            }

            self.keep().await?;
            rest = left;
        }

        Ok(())
    }

    async fn import(&self, memories: Vec<FromMycelium>) -> ApiResult<Vec<Outcome>> {
        let unreachable = || ApiError::new(StatusCode::BAD_GATEWAY, "memories_unreachable", format!("{} cannot be reached. Nothing changed in Mycelium. Try again.", self.machine));
        let mut failing_since: Option<Instant> = None;

        loop {
            let answered = if self.state.hub.is_memories_complete(self.owner) {
                memories_link::request(self.state, self.owner, AppRequest::Import { memories: memories.clone() }, IMPORT_WITHIN).await.ok()
            } else {
                None
            };

            match answered {
                Some(AppAnswer::Imported(outcomes)) if outcomes.len() == memories.len() => return Ok(outcomes),
                Some(AppAnswer::Refused { message }) => return Err(ApiError::new(StatusCode::BAD_GATEWAY, "memories_refused", message)),
                Some(AppAnswer::Unavailable {}) | None => {}
                Some(_) => return Err(unreachable()),
            }

            if failing_since.get_or_insert_with(Instant::now).elapsed() >= UNREACHABLE_PATIENCE {
                return Err(unreachable());
            }

            tokio::time::sleep(RETRY_PAUSE).await;
        }
    }
}

pub(crate) async fn end_interrupted(state: AppState) {
    let failed = MemoriesRepository(&state.pool).fail_moves(RESTARTED).await;

    if let Err(cause) = failed {
        tracing::error!("could not end the moves to Memories that were running when the control plane stopped: {cause}");
    }
}
