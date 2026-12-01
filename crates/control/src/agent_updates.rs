use crate::error::ApiResult;
use crate::state::AppState;
use crate::store::parse_enum;
use crate::versions::{CLAUDE_CLI, newer};
use mycelium_proto::conversation::AgentId;
use mycelium_proto::link::ControlToNode;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use uuid::Uuid;

static OFFERED: LazyLock<Mutex<HashMap<(Uuid, String), String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn installed_number(version: &str) -> Option<String> {
    version.split_whitespace().next_back().map(|number| number.trim_start_matches('v').to_string())
}

fn target(state: &AppState, agent: &str, version: Option<&str>, cli_version: Option<&str>) -> Option<String> {
    let installed = version?;

    if let Some(newer_adapter) = newer(installed, state.latest.get(agent)) {
        return Some(newer_adapter);
    }

    let cli_behind = agent == "claude" && cli_version.and_then(|cli| newer(cli, state.latest.get(CLAUDE_CLI))).is_some();

    cli_behind.then(|| installed_number(installed)).flatten()
}

pub async fn offer(state: &AppState, node_id: Uuid) -> ApiResult<()> {
    if !state.hub.is_online(node_id) {
        return Ok(());
    }

    let rows = sqlx::query_as::<_, (Uuid, String, Option<String>, Option<String>)>(
        "select n.created_by, a.agent, a.version, a.cli_version from agents a join nodes n on n.id = a.node_id where a.node_id = $1 and a.available and n.revoked_at is null",
    )
    .bind(node_id)
    .fetch_all(&state.pool)
    .await?;

    for (owner, agent, version, cli_version) in rows {
        let Some(version) = target(state, &agent, version.as_deref(), cli_version.as_deref()) else {
            continue;
        };
        let signature = format!("{version} {}", state.latest.get(CLAUDE_CLI).unwrap_or_default());
        let fresh = OFFERED.lock().is_ok_and(|mut offered| offered.insert((node_id, agent.clone()), signature.clone()).as_ref() != Some(&signature));

        if !fresh {
            continue;
        }

        let parsed: AgentId = parse_enum(&agent)?;
        let update_id = Uuid::new_v4();
        state.hub.track_agent_update(update_id, node_id, owner);
        tracing::info!(node = %node_id, agent, version, "updating an agent that is behind the latest release");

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
