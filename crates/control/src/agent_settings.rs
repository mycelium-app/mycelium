use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::{enum_text, parse_enum};
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use mycelium_proto::api::{HarnessModel, ModelChoice};
use mycelium_proto::conversation::AgentId;
use mycelium_proto::routing::{AccountMode, AgentSettings, DefaultModes, NodePreference, SaveAgentSettingsRequest, SetAccountModeRequest};
use sqlx::types::Json as Sql;
use std::collections::HashMap;
use uuid::Uuid;

const CLAUDE_MODES: [(&str, &str); 5] = [("default", "Manual"), ("acceptEdits", "Accept edits"), ("plan", "Plan"), ("auto", "Auto"), ("bypassPermissions", "Bypass permissions")];
const CODEX_MODES: [(&str, &str); 4] = [("read-only", "Read-only"), ("workspace-write", "Workspace access"), ("agent", "Auto review"), ("agent-full-access", "Full access")];
const VIBE_MODES: [(&str, &str); 3] = [("ask", "Ask"), ("accept-edits", "Accept Edits"), ("auto-approve", "Auto Approve")];
const ANY_MODEL_LIMIT: usize = 20;

async fn offered_modes(state: &AppState, agent: AgentId) -> ApiResult<Vec<HarnessModel>> {
    let reported = sqlx::query_scalar::<_, Sql<Vec<HarnessModel>>>("select modes from harness_models where agent = $1 and modes is not null order by reported_at desc").bind(enum_text(&agent)).fetch_all(&state.pool).await?;
    let mut offered: Vec<HarnessModel> = Vec::new();

    for mode in reported.into_iter().flat_map(|modes| modes.0) {
        if !offered.iter().any(|held| held.id == mode.id) {
            offered.push(mode);
        }
    }

    if offered.is_empty() {
        let known = match agent {
            AgentId::Claude => CLAUDE_MODES.as_slice(),
            AgentId::Codex => CODEX_MODES.as_slice(),
            AgentId::Vibe => VIBE_MODES.as_slice(),
        };
        offered = known.iter().map(|(id, name)| HarnessModel { id: id.to_string(), name: name.to_string() }).collect();
    }

    Ok(offered)
}

fn valid_mode(agent: AgentId, offered: &[HarnessModel], mode: &str) -> ApiResult<()> {
    if offered.iter().any(|offer| offer.id == mode) {
        return Ok(());
    }

    let names: Vec<&str> = offered.iter().map(|offer| offer.name.as_str()).collect();
    let choices = match names.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => "a mode".to_string(),
    };

    Err(ApiError::bad_request("mode_invalid", format!("Choose {choices} as the default mode for {}.", AgentId::display_name(agent))))
}

fn valid_entry(entry: &ModelChoice) -> ApiResult<()> {
    let kinds = [entry.agent.is_some(), entry.provider_id.is_some()].into_iter().filter(|kind| *kind).count();

    if kinds != 1 {
        return Err(ApiError::bad_request("any_model_entry_invalid", "Each entry in the Any model list is either Claude Code, Codex, Mistral Vibe or a chat model. Remove the entry and add it again."));
    }

    Ok(())
}

pub fn automatic() -> ModelChoice {
    ModelChoice { agent: None, provider_id: None, model: None, account: None, any_model: true }
}

fn is_automatic(choice: &ModelChoice) -> bool {
    choice.any_model && choice.agent.is_none() && choice.provider_id.is_none() && choice.model.is_none() && choice.account.is_none()
}

fn without_duplicates(entries: Vec<ModelChoice>) -> Vec<ModelChoice> {
    let mut kept: Vec<ModelChoice> = Vec::new();

    for entry in entries {
        let listed = kept.iter().any(|held| held.agent == entry.agent && held.provider_id == entry.provider_id && held.model == entry.model && held.account == entry.account && held.any_model == entry.any_model);

        if !listed {
            kept.push(entry);
        }
    }

    kept
}

pub async fn get(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<AgentSettings>> {
    Ok(Json(read(&state, user.id).await?))
}

pub async fn read(state: &AppState, owner: Uuid) -> ApiResult<AgentSettings> {
    let stored = sqlx::query_as::<_, (Option<String>, Option<String>, Option<String>, Sql<Vec<ModelChoice>>, Sql<HashMap<Uuid, NodePreference>>, Option<Sql<ModelChoice>>)>("select default_mode_claude, default_mode_codex, default_mode_vibe, any_model, node_preferences, default_model from user_settings where owner = $1").bind(owner).fetch_optional(&state.pool).await?;
    let (claude, codex, vibe, any_model, node_preferences, default_model) = stored.map_or((None, None, None, Vec::new(), HashMap::new(), None), |(claude, codex, vibe, any_model, node_preferences, default_model)| (claude, codex, vibe, without_duplicates(any_model.0), node_preferences.0, default_model.map(|chosen| chosen.0)));
    let overrides = sqlx::query_as::<_, (String, String, String)>("select agent, account, default_mode from account_settings where owner = $1 and default_mode is not null order by agent, account").bind(owner).fetch_all(&state.pool).await?;
    let mut account_modes = Vec::new();

    for (agent, account, mode) in overrides {
        account_modes.push(AccountMode { agent: parse_enum(&agent)?, account, mode });
    }

    Ok(AgentSettings { default_modes: DefaultModes { claude, codex, vibe }, account_modes, any_model, node_preferences, default_model: Some(default_model.unwrap_or_else(automatic)) })
}

pub async fn save(State(state): State<AppState>, user: AuthUser, Json(request): Json<SaveAgentSettingsRequest>) -> ApiResult<Json<AgentSettings>> {
    if let Some(mode) = &request.default_modes.claude {
        valid_mode(AgentId::Claude, &offered_modes(&state, AgentId::Claude).await?, mode)?;
    }

    if let Some(mode) = &request.default_modes.codex {
        valid_mode(AgentId::Codex, &offered_modes(&state, AgentId::Codex).await?, mode)?;
    }

    if let Some(mode) = &request.default_modes.vibe {
        valid_mode(AgentId::Vibe, &offered_modes(&state, AgentId::Vibe).await?, mode)?;
    }

    let any_model = without_duplicates(request.any_model);

    if any_model.len() > ANY_MODEL_LIMIT {
        return Err(ApiError::bad_request("any_model_too_long", format!("The Any model list holds up to {ANY_MODEL_LIMIT} entries. Remove one to add another.")));
    }

    for entry in &any_model {
        valid_entry(entry)?;
    }

    if let Some(chosen) = &request.default_model
        && !is_automatic(chosen)
    {
        valid_entry(chosen).map_err(|_| ApiError::bad_request("default_model_invalid", "The default model is Automatic, Claude Code, Codex, Mistral Vibe or a chat model. Choose it again in Settings, Chat models."))?;
    }

    sqlx::query(
        "insert into user_settings (owner, default_mode_claude, default_mode_codex, default_mode_vibe, any_model, node_preferences, default_model) values ($1, $2, $3, $4, $5, coalesce($6, '{}'::jsonb), $7)
         on conflict (owner) do update set default_mode_claude = excluded.default_mode_claude, default_mode_codex = excluded.default_mode_codex, default_mode_vibe = excluded.default_mode_vibe, any_model = excluded.any_model, node_preferences = coalesce($6, user_settings.node_preferences), default_model = coalesce($7, user_settings.default_model)",
    )
    .bind(user.id)
    .bind(&request.default_modes.claude)
    .bind(&request.default_modes.codex)
    .bind(&request.default_modes.vibe)
    .bind(Sql(&any_model))
    .bind(request.node_preferences.as_ref().map(Sql))
    .bind(request.default_model.as_ref().map(Sql))
    .execute(&state.pool)
    .await?;

    Ok(Json(read(&state, user.id).await?))
}

pub async fn set_account_mode(State(state): State<AppState>, user: AuthUser, Json(request): Json<SetAccountModeRequest>) -> ApiResult<StatusCode> {
    let account = request.account.trim();

    if account.is_empty() {
        return Err(ApiError::bad_request("account_required", "Choose the account to change."));
    }

    if let Some(mode) = &request.mode {
        valid_mode(request.agent, &offered_modes(&state, request.agent).await?, mode)?;
    }

    sqlx::query(
        "insert into account_settings (owner, agent, account, default_mode) values ($1, $2, $3, $4)
         on conflict (owner, agent, account) do update set default_mode = excluded.default_mode",
    )
    .bind(user.id)
    .bind(enum_text(&request.agent))
    .bind(account)
    .bind(&request.mode)
    .execute(&state.pool)
    .await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn default_mode(state: &AppState, owner: Uuid, agent: AgentId, account: Option<&str>) -> ApiResult<Option<String>> {
    let overridden = match account {
        Some(account) => sqlx::query_scalar::<_, Option<String>>("select default_mode from account_settings where owner = $1 and agent = $2 and account = $3").bind(owner).bind(enum_text(&agent)).bind(account).fetch_optional(&state.pool).await?.flatten(),
        None => None,
    };

    if overridden.is_some() {
        return Ok(overridden);
    }

    let column = match agent {
        AgentId::Claude => "default_mode_claude",
        AgentId::Codex => "default_mode_codex",
        AgentId::Vibe => "default_mode_vibe",
    };
    let chosen = sqlx::query_scalar::<_, Option<String>>(sqlx::AssertSqlSafe(format!("select {column} from user_settings where owner = $1"))).bind(owner).fetch_optional(&state.pool).await?.flatten();

    Ok(chosen)
}

pub async fn apply_session_mode(state: &AppState, row: &crate::store::ConversationRow, chosen: Option<&str>) -> ApiResult<()> {
    let (owner, conversation_id) = (row.owner, row.id);

    if row.options.as_ref().and_then(|options| options["modes"]["availableModes"].as_array()).is_none() {
        return Ok(());
    }

    let offered = |mode: &str| row.options.as_ref().and_then(|options| options["modes"]["availableModes"].as_array()).is_some_and(|modes| modes.iter().any(|offer| offer["id"].as_str() == Some(mode)));
    let carried = chosen.filter(|mode| offered(mode)).map(str::to_string);

    if let Some(chosen) = chosen.filter(|_| carried.is_none()) {
        tracing::warn!("the mode {chosen} chosen for conversation {conversation_id} is not offered by its session");
    }

    let wanted = match carried {
        Some(carried) => carried,
        None => {
            if row.side_kind.as_deref() == Some("subagent") {
                return Ok(());
            }

            let Ok(agent) = parse_enum::<AgentId>(&row.agent) else {
                return Ok(());
            };
            let Some(default) = default_mode(state, owner, agent, row.account.as_deref()).await? else {
                return Ok(());
            };

            if !offered(&default) {
                tracing::warn!("the default mode {default} for conversation {conversation_id} is not offered by its session");

                return Ok(());
            }

            default
        }
    };

    if row.mode.as_deref() == Some(wanted.as_str()) {
        return Ok(());
    }

    crate::prompts::set_config(state, owner, conversation_id, mycelium_proto::api::ConfigRequest { mode: Some(wanted), model: None, config: None }).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_must_be_one_the_agent_offers() {
        let offered = [HarnessModel { id: "read-only".into(), name: "Read-only".into() }, HarnessModel { id: "agent".into(), name: "Auto review".into() }];

        assert!(valid_mode(AgentId::Codex, &offered, "agent").is_ok());
        assert_eq!(valid_mode(AgentId::Codex, &offered, "plan").unwrap_err().message(), "Choose Read-only or Auto review as the default mode for Codex.");
    }

    #[test]
    fn an_any_model_entry_names_one_kind_of_choice() {
        let both = ModelChoice { agent: Some(AgentId::Claude), provider_id: Some(Uuid::nil()), model: None, account: None, any_model: false };
        let neither = ModelChoice { agent: None, provider_id: None, model: None, account: None, any_model: false };

        assert!(valid_entry(&both).is_err());
        assert!(valid_entry(&neither).is_err());
    }
}
