use crate::boot::run_while_ready;
use crate::error::ApiResult;
use crate::state::AppState;
use crate::store::{enum_text, node_summaries, publish_summaries};
use anyhow::{Context, Result, bail};
use mycelium_proto::conversation::AgentId;
use semver::Version;
use std::collections::HashMap;
use std::sync::Mutex;

const MYCELIUM: &str = "mycelium";
const UPDATE_ASKED: &str = "update hook";
const AGENTS: [(AgentId, &str); 2] = [(AgentId::Claude, "@agentclientprotocol/claude-agent-acp"), (AgentId::Codex, "@agentclientprotocol/codex-acp")];
pub const CLAUDE_CLI: &str = "claude-cli";
const CLAUDE_CLI_PACKAGE: &str = "@anthropic-ai/claude-code";
const VIBE_PACKAGE: &str = "mistral-vibe";

#[derive(Default)]
pub struct LatestVersions {
    known: Mutex<HashMap<String, String>>,
}

impl LatestVersions {
    pub fn get(&self, source: &str) -> Option<String> {
        self.known.lock().ok().and_then(|known| known.get(source).cloned())
    }

    fn keep(&self, source: &str, latest: String) -> bool {
        let Ok(mut known) = self.known.lock() else {
            return false;
        };

        known.insert(source.to_string(), latest.clone()).is_none_or(|previous| previous != latest)
    }
}

pub fn newer(installed: &str, latest: Option<String>) -> Option<String> {
    let latest = latest?;

    (parse(&latest)? > parse(installed)?).then_some(latest)
}

fn parse(text: &str) -> Option<Version> {
    Version::parse(text.split_whitespace().next_back()?.trim_start_matches('v')).ok()
}

async fn fetch(state: &AppState, url: &str) -> Result<String> {
    let followed = crate::outbound::get_following_redirects(&state.http, url, |_| Ok::<(), std::convert::Infallible>(())).await;
    let response = match followed {
        Ok(followed) => followed.response,
        Err(crate::outbound::Stopped::Request(error)) => return Err(error).context("the request failed"),
        Err(crate::outbound::Stopped::Refused(never)) => match never {},
    };

    if !response.status().is_success() {
        bail!("it answered {}", response.status());
    }

    Ok(response.text().await?)
}

async fn fetch_agent_version(state: &AppState, package: &str) -> Result<String> {
    let body = fetch(state, &format!("{}/{package}/latest", state.config.npm_registry_url.trim_end_matches('/'))).await?;
    let document: serde_json::Value = serde_json::from_str(&body).context("the answer was not JSON")?;

    document["version"].as_str().map(str::to_string).context("the answer has no version")
}

async fn fetch_vibe_version(state: &AppState) -> Result<String> {
    let body = fetch(state, &format!("{}/{VIBE_PACKAGE}/json", state.config.pypi_url.trim_end_matches('/'))).await?;
    let document: serde_json::Value = serde_json::from_str(&body).context("the answer was not JSON")?;

    document["info"]["version"].as_str().map(str::to_string).context("the answer has no version")
}

async fn fetch_opencode_version(state: &AppState) -> Result<String> {
    let request = state.http.get(&state.config.opencode_release_url).header("user-agent", "mycelium");
    let response = crate::traces::send(request).await.context("the request failed")?;

    if !response.status().is_success() {
        bail!("it answered {}", response.status());
    }

    let document: serde_json::Value = response.json().await.context("the answer was not JSON")?;

    document["tag_name"].as_str().map(|tag| tag.trim_start_matches('v').to_string()).context("the answer has no version")
}

async fn refresh(state: &AppState) -> bool {
    let mut changed = false;
    let release = fetch(state, &state.config.release_url).await.map(|text| text.trim().to_string());
    let mut found = vec![(MYCELIUM.to_string(), "the Mycelium release marker".to_string(), release)];

    for (agent, package) in AGENTS {
        found.push((enum_text(&agent), package.to_string(), fetch_agent_version(state, package).await));
    }

    found.push((enum_text(&AgentId::Opencode), "the OpenCode release".to_string(), fetch_opencode_version(state).await));
    found.push((enum_text(&AgentId::Vibe), VIBE_PACKAGE.to_string(), fetch_vibe_version(state).await));
    found.push((CLAUDE_CLI.to_string(), CLAUDE_CLI_PACKAGE.to_string(), fetch_agent_version(state, CLAUDE_CLI_PACKAGE).await));

    for (source, name, result) in found {
        match result {
            Ok(latest) if parse(&latest).is_some() => changed |= state.latest.keep(&source, latest),
            Ok(latest) => tracing::warn!("could not read a version from {name}: {latest:?} is not a version. The last known version stays."),
            Err(cause) => tracing::warn!("could not check the latest version of {name}: {cause:#}. The last known version stays."),
        }
    }

    changed
}

async fn announce_refreshed(state: &AppState) -> ApiResult<()> {
    if refresh(state).await {
        let summaries = node_summaries(state, None).await?;

        publish_summaries(state, summaries, None).await?;
    }

    ask_for_update(state).await;
    crate::agent_updates::offer_to_online_nodes(state).await?;

    Ok(())
}

async fn ask_for_update(state: &AppState) {
    let Some(url) = &state.config.update_hook_url else {
        return;
    };
    let Some(release) = newer(&crate::node_updates::control_version(), state.latest.get(MYCELIUM)) else {
        return;
    };

    if state.latest.get(UPDATE_ASKED).as_deref() == Some(release.as_str()) {
        return;
    }

    let mut request = state.http.post(url);

    if let Some(token) = &state.config.update_hook_token {
        request = request.bearer_auth(token);
    }

    match crate::traces::send(request).await {
        Ok(response) if response.status().is_success() => {
            tracing::info!("asked the update hook to install Mycelium {release}");
            state.latest.keep(UPDATE_ASKED, release);
        }
        Ok(response) => tracing::warn!("the update hook answered {} when asked to install Mycelium {release}; asking again at the next check", response.status()),
        Err(error) => tracing::warn!("could not reach the update hook to install Mycelium {release}: {error}; asking again at the next check"),
    }
}

pub async fn refresh_regularly(state: AppState) {
    run_while_ready(&state, "announce the latest versions", state.config.version_check_interval, || announce_refreshed(&state)).await;
}
