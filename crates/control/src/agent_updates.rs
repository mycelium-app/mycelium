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

const LONGEST_RETRY: Duration = Duration::from_secs(24 * 60 * 60);

static OFFERS: LazyLock<Mutex<HashMap<(Uuid, String), Offer>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static QUEUEING_NODES: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

#[derive(Debug, Clone)]
struct Offer {
    target: String,
    attempts: u32,
    at: Instant,
}

impl Offer {
    fn next(previous: Option<&Offer>, target: &str, now: Instant, first_retry: Duration) -> Option<Offer> {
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

    let rows = sqlx::query_as::<_, (Uuid, String, Option<String>, Option<String>)>(
        "select n.created_by, a.agent, a.version, a.cli_version from agents a join nodes n on n.id = a.node_id where a.node_id = $1 and a.available and n.revoked_at is null and n.kubernetes is null",
    )
    .bind(node_id)
    .fetch_all(&state.pool)
    .await?;

    for (owner, agent, version, cli_version) in rows {
        let Some(version) = target(state, &agent, version.as_deref(), cli_version.as_deref()) else {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_update_is_offered_again_after_a_wait_that_doubles_up_to_a_day() {
        let start = Instant::now();
        let hour = Duration::from_secs(3600);
        let first = Offer::next(None, "2.0.0", start, hour).unwrap();
        let second = Offer::next(Some(&first), "2.0.0", start + hour, hour).unwrap();
        let tenth = Offer { attempts: 10, ..first.clone() };

        assert!(Offer::next(Some(&first), "2.0.0", start + hour / 2, hour).is_none());
        assert!(Offer::next(Some(&second), "2.0.0", start + hour * 2, hour).is_none());
        assert!(Offer::next(Some(&second), "2.0.0", start + hour * 3, hour).is_some());
        assert!(Offer::next(Some(&tenth), "2.0.0", start + hour * 23, hour).is_none());
        assert!(Offer::next(Some(&tenth), "2.0.0", start + hour * 24, hour).is_some());
    }

    #[test]
    fn a_newer_release_is_offered_at_once() {
        let start = Instant::now();
        let first = Offer::next(None, "2.0.0", start, LONGEST_RETRY).unwrap();

        assert_eq!(Offer::next(Some(&first), "2.1.0", start, LONGEST_RETRY).unwrap().attempts, 1);
    }
}
