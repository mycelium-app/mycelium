use crate::agent_settings;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::Json;
use axum::extract::{Query, State};
use mycelium_proto::link::{ControlToNode, ResourceSample};
use mycelium_proto::routing::{AnyNodePick, NodePreference};
use std::collections::HashMap;
use std::time::Duration;
use uuid::Uuid;

const WATCH_SECONDS: u32 = 10;
const FRESH_MILLISECONDS: i64 = 10_000;
const WAIT_FOR_SAMPLES: Duration = Duration::from_secs(4);
const SAMPLE_POLL: Duration = Duration::from_millis(200);
const UNMEASURED_FREE: f64 = 0.5;
const FREE_FLOOR: f64 = 0.01;

pub fn score(sample: Option<&ResourceSample>, preference: NodePreference) -> Option<f64> {
    let weight = preference.weight()?;
    let free = match sample {
        Some(sample) if sample.memory_total_bytes > 0 => {
            let cpu_free = (1.0 - f64::from(sample.cpu_percent) / 100.0).clamp(0.0, 1.0);
            let memory_free = (sample.memory_available_bytes as f64 / sample.memory_total_bytes as f64).clamp(0.0, 1.0);

            cpu_free * memory_free
        }
        _ => UNMEASURED_FREE,
    };

    Some(weight * free.max(FREE_FLOOR))
}

pub fn best(scored: &[(Uuid, f64)]) -> Option<Uuid> {
    scored.iter().max_by(|left, right| left.1.partial_cmp(&right.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| right.0.cmp(&left.0))).map(|(id, _)| *id)
}

fn is_fresh(sample: &ResourceSample) -> bool {
    chrono::Utc::now().timestamp_millis() - sample.at_ms < FRESH_MILLISECONDS
}

async fn measured(state: &AppState, online: &[Uuid]) -> HashMap<Uuid, ResourceSample> {
    for id in online {
        state.hub.send(*id, ControlToNode::Watch { seconds: WATCH_SECONDS });
    }

    let deadline = tokio::time::Instant::now() + WAIT_FOR_SAMPLES;

    loop {
        let samples: HashMap<Uuid, ResourceSample> = online.iter().filter_map(|id| state.hub.resources_of(*id).latest.map(|sample| (*id, sample))).collect();
        let waiting = online.iter().any(|id| !samples.get(id).is_some_and(is_fresh));

        if !waiting || tokio::time::Instant::now() >= deadline {
            return samples;
        }

        tokio::time::sleep(SAMPLE_POLL).await;
    }
}

pub async fn pick(state: &AppState, owner: Uuid, among: Option<&[Uuid]>) -> ApiResult<AnyNodePick> {
    let nodes = sqlx::query_as::<_, (Uuid, String)>("select id, name from nodes where created_by = $1 and revoked_at is null and not draining order by name").bind(owner).fetch_all(&state.pool).await?;
    let online: Vec<(Uuid, String)> = nodes.into_iter().filter(|(id, _)| state.hub.is_online(*id) && among.is_none_or(|allowed| allowed.contains(id))).collect();
    let preferences = agent_settings::read(state, owner).await?.node_preferences;
    let ids: Vec<Uuid> = online.iter().map(|(id, _)| *id).collect();
    let samples = measured(state, &ids).await;
    let scored: Vec<(Uuid, f64)> = online.iter().filter_map(|(id, _)| score(samples.get(id), preferences.get(id).copied().unwrap_or_default()).map(|score| (*id, score))).collect();
    let chosen = best(&scored).and_then(|id| online.iter().find(|(candidate, _)| *candidate == id));

    chosen.map(|(node_id, name)| AnyNodePick { node_id: *node_id, name: name.clone() }).ok_or_else(|| ApiError::conflict("no_node_available", "No node can start a conversation right now. Bring one online, or change a node set to Never in Settings, Agents."))
}

#[derive(serde::Deserialize)]
pub struct PreviewQuery {
    project_id: Option<Uuid>,
}

pub async fn preview(State(state): State<AppState>, user: AuthUser, Query(query): Query<PreviewQuery>) -> ApiResult<Json<AnyNodePick>> {
    let holding = match query.project_id {
        Some(id) => {
            let project = crate::projects::find_owned(&state, id, user.id).await?;

            Some(project.checkout_nodes())
        }
        None => None,
    };

    Ok(Json(pick(&state, user.id, holding.as_deref()).await?))
}
