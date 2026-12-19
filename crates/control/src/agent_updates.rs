use crate::error::ApiResult;
use crate::state::AppState;
use crate::store::parse_enum;
use crate::versions::{CLAUDE_CLI, newer};
use mycelium_proto::conversation::AgentId;
use mycelium_proto::link::ControlToNode;
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const LONGEST_RETRY: Duration = Duration::from_secs(24 * 60 * 60);

static OFFERS: LazyLock<Mutex<HashMap<(Uuid, String), Offer>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static QUEUEING_NODES: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

#[derive(Debug, Clone)]
pub struct Offer {
    pub target: String,
    pub attempts: u32,
    pub at: Instant,
}

impl Offer {
    pub fn next(previous: Option<&Offer>, target: &str, now: Instant, first_retry: Duration) -> Option<Offer> {
        let Some(previous) = previous.filter(|previous| previous.target == target) else {
            return Some(Offer { target: target.to_string(), attempts: 1, at: now });
        };
        let wait = first_retry.saturating_mul(2u32.saturating_pow(previous.attempts - 1)).min(LONGEST_RETRY);

        (now.duration_since(previous.at) >= wait).then(|| Offer { target: target.to_string(), attempts: previous.attempts + 1, at: now })
    }
}

pub fn set_queueing(node_id: Uuid, queues: bool) {
    let Ok(mut nodes) = QUEUEING_NODES.lock() else {
        return;
    };

    if queues {
        nodes.insert(node_id);
    } else {
        nodes.remove(&node_id);
    }
}

pub fn queues(node_id: Uuid) -> bool {
    QUEUEING_NODES.lock().is_ok_and(|nodes| nodes.contains(&node_id))
}

fn installed_number(version: &str) -> Option<String> {
    version.split_whitespace().next_back().map(|number| number.trim_start_matches('v').to_string())
}

fn target(state: &AppState, agent: &str, version: Option<&str>, cli_version: Option<&str>) -> Option<String> {
    let latest = state.latest.get(agent);
    let Some(installed) = version else {
        return latest;
    };
    let cli_behind = agent == "claude" && cli_version.and_then(|cli| newer(cli, state.latest.get(CLAUDE_CLI))).is_some();

    newer(installed, latest).or_else(|| cli_behind.then(|| installed_number(installed)).flatten())
}

pub async fn offer(state: &AppState, node_id: Uuid) -> ApiResult<()> {
    if !state.hub.is_online(node_id) || !queues(node_id) || crate::node_updates::is_pending(node_id) {
        return Ok(());
    }

    let rows = sqlx::query_as::<_, (Uuid, String, Option<String>, Option<String>, bool)>(
        "select n.created_by, a.agent, a.version, a.cli_version, a.available from agents a join nodes n on n.id = a.node_id where a.node_id = $1 and (a.available or a.cli_version is not null) and n.revoked_at is null and n.kubernetes is null",
    )
    .bind(node_id)
    .fetch_all(&state.pool)
    .await?;

    for (owner, agent, version, cli_version, available) in rows {
        let wanted_version = match available {
            true => target(state, &agent, version.as_deref(), cli_version.as_deref()),
            false => Some(state.latest.get(&agent).unwrap_or_else(|| "latest".to_string())),
        };
        let Some(version) = wanted_version else {
            continue;
        };
        let wanted = format!("{version} {}", state.latest.get(CLAUDE_CLI).unwrap_or_default());
        let Some(attempt) = OFFERS.lock().ok().and_then(|mut offers| {
            let key = (node_id, agent.clone());
            let offer = Offer::next(offers.get(&key), &wanted, Instant::now(), state.config.agent_update_retry)?;
            offers.insert(key, offer.clone());

            Some(offer.attempts)
        }) else {
            continue;
        };

        let parsed: AgentId = parse_enum(&agent)?;
        let update_id = Uuid::new_v4();
        state.hub.track_agent_update(update_id, node_id, owner);
        tracing::info!(node = %node_id, agent, version, attempt, "updating an agent that is behind the latest release");

        if !state.hub.send(node_id, ControlToNode::UpdateAgent { update_id, agent: parsed, version }) {
            state.hub.finish_agent_update(update_id);
        }
    }

    Ok(())
}

pub async fn offer_to_online_nodes(state: &AppState) -> ApiResult<()> {
    let nodes = sqlx::query_scalar::<_, Uuid>("select id from nodes where revoked_at is null").fetch_all(&state.pool).await?;

    for node_id in nodes {
        offer(state, node_id).await?;
    }

    Ok(())
}
