use crate::boot::run_while_ready;
use crate::config::FORGE_SYNC_MOST_DOUBLINGS;
use crate::conversations;
use crate::error::ApiResult;
use crate::forges::{self, ForgeApi};
use crate::state::AppState;
use mycelium_proto::stream::StreamMessage;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;
use uuid::Uuid;

#[derive(Default)]
struct Synced {
    signature: Option<u64>,
    due: Option<Instant>,
    failures: u32,
}

type Repositories = Arc<Mutex<HashMap<(Uuid, String), Synced>>>;

pub async fn sync_regularly(state: AppState) {
    let repositories = Repositories::default();

    run_while_ready(&state, "sync issues and pull requests from the forges", state.config.scheduler_tick.min(state.config.forge_sync_interval), || sync(&state, &repositories)).await;
}

fn signature<Item: serde::Serialize>(items: &[Item]) -> u64 {
    let mut hasher = DefaultHasher::new();

    serde_json::to_string(items).unwrap_or_default().hash(&mut hasher);

    hasher.finish()
}

async fn sync(state: &AppState, repositories: &Repositories) -> ApiResult<()> {
    let projects = sqlx::query_as::<_, (Uuid, Uuid, String)>("select distinct owner, forge_id, repository from projects where forge_id is not null and repository is not null").fetch_all(&state.pool).await?;
    let interval = state.config.forge_sync_interval;

    for (owner, forge_id, repository) in projects {
        let key = (forge_id, repository.clone());
        let now = Instant::now();
        let due = repositories.lock().unwrap_or_else(PoisonError::into_inner).get(&key).and_then(|synced| synced.due).is_none_or(|due| due <= now);

        if !due {
            continue;
        }

        let Ok(forge) = forges::find_owned(state, forge_id, owner).await else {
            continue;
        };
        let Ok(api) = ForgeApi::from_row(&forge) else {
            continue;
        };
        let api = api.cached(&state.forge_cache).refreshing(true);
        let fetched = match api.issues(&state.http, &repository, "").await {
            Ok(issues) => api.pull_requests(&state.http, &repository).await.map(|pull_requests| (issues, pull_requests)),
            Err(cause) => Err(cause),
        };
        let (previous, current) = {
            let mut known = repositories.lock().unwrap_or_else(PoisonError::into_inner);
            let synced = known.entry(key).or_default();

            let Ok((issues, pull_requests)) = fetched else {
                synced.failures += 1;
                synced.due = Some(Instant::now() + interval * 2u32.pow(synced.failures.min(FORGE_SYNC_MOST_DOUBLINGS)));

                continue;
            };

            let current = signature(&issues) ^ signature(&pull_requests).rotate_left(1);
            synced.failures = 0;
            synced.due = Some(Instant::now() + interval);

            (synced.signature.replace(current), current)
        };

        if previous.is_none_or(|known| known == current) {
            continue;
        }

        state.forge_cache.invalidate(forge_id);
        state.publish(Some(owner), StreamMessage::ForgeChanged);

        let tracking = sqlx::query_scalar::<_, Uuid>(
            "select id from conversations where archived_at is null and branch is not null
               and project_id in (select id from projects where owner = $1 and forge_id = $2 and repository = $3)",
        )
        .bind(owner)
        .bind(forge_id)
        .bind(&repository)
        .fetch_all(&state.pool)
        .await?;

        for conversation_id in tracking {
            conversations::spawn_branch_refresh(state, conversation_id);
        }
    }

    Ok(())
}
