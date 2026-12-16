use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::model_providers::{self, ProviderRow};
use crate::routing::Candidate;
use crate::state::AppState;
use axum::Json;
use axum::extract::State;
use mycelium_proto::api::{ChooseOpencodeProvidersRequest, HarnessModel, ModelProvider, ModelProviderKind};
use mycelium_proto::conversation::AgentId;
use mycelium_proto::link::AgentProvider;
use serde_json::Value;
use std::collections::HashSet;
use uuid::Uuid;

const KNOWN_WORDS: [(&str, &str); 4] = [("subq", "SubQ"), ("gpt", "GPT"), ("glm", "GLM"), ("ai", "AI")];

pub async fn choose_providers(State(state): State<AppState>, user: AuthUser, Json(request): Json<ChooseOpencodeProvidersRequest>) -> ApiResult<Json<Vec<ModelProvider>>> {
    let owned = model_providers::list_owned(&state, user.id).await?;
    let mut names = HashSet::new();

    for id in &request.provider_ids {
        let provider = owned.iter().find(|provider| provider.id == *id).ok_or_else(|| ApiError::not_found("That model provider"))?;

        if !names.insert(provider.name.as_str()) {
            return Err(ApiError::bad_request("provider_name_taken", format!("Two of these providers are called {}. Rename one in Chat models, then choose them again.", provider.name)));
        }
    }

    let mut tx = state.pool.begin().await?;
    sqlx::query("delete from opencode_providers where owner = $1").bind(user.id).execute(&mut *tx).await?;
    sqlx::query("insert into opencode_providers (provider_id, owner) select distinct unnest($1::uuid[]), $2").bind(&request.provider_ids).bind(user.id).execute(&mut *tx).await?;
    tx.commit().await?;
    offer(&state, user.id).await?;

    model_providers::list(State(state), user).await
}

pub async fn chosen(state: &AppState, owner: Uuid) -> ApiResult<HashSet<Uuid>> {
    Ok(sqlx::query_scalar::<_, Uuid>("select provider_id from opencode_providers where owner = $1").bind(owner).fetch_all(&state.pool).await?.into_iter().collect())
}

pub async fn require_free_name(state: &AppState, owner: Uuid, id: Uuid, name: &str) -> ApiResult<()> {
    let chosen = chosen(state, owner).await?;

    if chosen.contains(&id) && model_providers::list_owned(state, owner).await?.iter().any(|provider| provider.id != id && chosen.contains(&provider.id) && provider.name == name) {
        return Err(ApiError::bad_request("provider_name_taken", format!("OpenCode already uses a provider called {name}. Enter another name.")));
    }

    Ok(())
}

pub async fn renamed(state: &AppState, owner: Uuid, from: &str, to: &str) -> ApiResult<()> {
    for statement in [
        "update conversations set account = $3 where owner = $1 and agent = 'opencode' and account = $2",
        "update account_settings set account = $3 where owner = $1 and agent = 'opencode' and account = $2",
    ] {
        sqlx::query(statement).bind(owner).bind(from).bind(to).execute(&state.pool).await?;
    }

    Ok(())
}

pub async fn offer(state: &AppState, owner: Uuid) -> ApiResult<()> {
    let chosen = chosen(state, owner).await?;
    let mut providers = model_providers::list_owned(state, owner).await?;
    providers.retain(|provider| chosen.contains(&provider.id));

    let names: Vec<&str> = providers.iter().map(|provider| provider.name.as_str()).collect();
    let mut tx = state.pool.begin().await?;
    let nodes = sqlx::query_scalar::<_, Uuid>("select n.id from nodes n join agents a on a.node_id = n.id and a.agent = 'opencode' where n.created_by = $1 and n.revoked_at is null for update of n").bind(owner).fetch_all(&mut *tx).await?;

    for table in ["logins", "harness_models"] {
        sqlx::query(sqlx::AssertSqlSafe(format!("delete from {table} where agent = 'opencode' and node_id in (select id from nodes where created_by = $1) and not (node_id = any($2) and account = any($3))")))
            .bind(owner)
            .bind(&nodes)
            .bind(&names)
            .execute(&mut *tx)
            .await?;
    }

    for provider in &providers {
        let models: Vec<HarnessModel> = provider.models.iter().map(|model| HarnessModel { id: format!("{}/{model}", id_of(provider)), name: shown_name(model) }).collect();

        sqlx::query(
            "insert into logins (node_id, agent, account, method, state, usage_windows, managed) select unnest($1::uuid[]), 'opencode', $2, 'provider', 'signed_in', '[]'::jsonb, false
             on conflict (node_id, agent, coalesce(account, '')) do nothing",
        )
        .bind(&nodes)
        .bind(&provider.name)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "insert into harness_models (node_id, agent, account, models, reported_at) select unnest($1::uuid[]), 'opencode', $2, $3, now()
             on conflict (node_id, agent, account) do update set models = excluded.models, reported_at = now()",
        )
        .bind(&nodes)
        .bind(&provider.name)
        .bind(sqlx::types::Json(&models))
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    for node_id in nodes {
        crate::store::publish_node(state, node_id).await?;
    }

    Ok(())
}

pub async fn offer_on(state: &AppState, node_id: Uuid) -> ApiResult<()> {
    let owner = sqlx::query_scalar::<_, Option<Uuid>>("select created_by from nodes where id = $1").bind(node_id).fetch_optional(&state.pool).await?.flatten();

    match owner {
        Some(owner) => offer(state, owner).await,
        None => Ok(()),
    }
}

pub async fn provider_for(state: &AppState, conversation_id: Uuid, agent: AgentId, account: Option<&str>) -> ApiResult<Option<AgentProvider>> {
    if agent != AgentId::Opencode {
        return Ok(None);
    }

    let owner = sqlx::query_scalar::<_, Uuid>("select owner from conversations where id = $1").bind(conversation_id).fetch_one(&state.pool).await?;
    let chosen = chosen(state, owner).await?;
    let providers = model_providers::list_owned(state, owner).await?;
    let Some(provider) = providers.into_iter().find(|provider| chosen.contains(&provider.id) && account.is_none_or(|account| provider.name == account)) else {
        return Ok(None);
    };

    Ok(Some(AgentProvider {
        id: id_of(&provider),
        kind: provider.parsed_kind()?,
        address: provider.address()?,
        models: provider.models.clone(),
        key: provider.api_key.as_deref().map(str::to_string),
        name: provider.name,
    }))
}

pub async fn key_changed(state: &AppState, owner: Uuid, name: &str) -> ApiResult<()> {
    let conversations = sqlx::query_scalar::<_, Uuid>("select id from conversations where owner = $1 and agent = 'opencode' and account = $2").bind(owner).bind(name).fetch_all(&state.pool).await?;

    for conversation_id in conversations {
        state.hub.mark_provider_stale(conversation_id);
    }

    Ok(())
}

pub async fn startable(state: &AppState, node_id: Uuid, agent: &str) -> ApiResult<Option<bool>> {
    let available = sqlx::query_scalar::<_, bool>("select available from agents where node_id = $1 and agent = $2").bind(node_id).bind(agent).fetch_optional(&state.pool).await?;

    Ok(if agent == AgentId::Opencode.as_str() { Some(available.is_some()) } else { available })
}

pub async fn first_account(state: &AppState, node_id: Uuid, model: Option<&str>) -> ApiResult<String> {
    if let Some(account) = account_serving(state, node_id, model.unwrap_or_default()).await? {
        return Ok(account);
    }

    let account = sqlx::query_scalar::<_, String>("select account from logins where node_id = $1 and agent = 'opencode' order by account limit 1").bind(node_id).fetch_optional(&state.pool).await?;

    account.ok_or_else(|| ApiError::conflict("provider_required", "OpenCode has no provider to use. Choose its providers in Settings, Accounts and nodes."))
}

pub async fn account_serving(state: &AppState, node_id: Uuid, model: &str) -> ApiResult<Option<String>> {
    Ok(sqlx::query_scalar::<_, String>("select account from harness_models where node_id = $1 and agent = 'opencode' and models @> jsonb_build_array(jsonb_build_object('id', $2::text)) order by account limit 1").bind(node_id).bind(model).fetch_optional(&state.pool).await?)
}

pub async fn keep_serving(state: &AppState, agent: AgentId, model: Option<&str>, found: &mut Vec<Candidate>) -> ApiResult<()> {
    let Some(model) = model.filter(|_| agent == AgentId::Opencode) else {
        return Ok(());
    };
    let serving = sqlx::query_as::<_, (Uuid, String)>("select node_id, account from harness_models where agent = 'opencode' and models @> jsonb_build_array(jsonb_build_object('id', $1::text))").bind(model).fetch_all(&state.pool).await?;

    if !serving.is_empty() {
        found.retain(|candidate| serving.iter().any(|(node_id, account)| *node_id == candidate.node_id && *account == candidate.account));
    }

    Ok(())
}

pub async fn first_model(state: &AppState, node_id: Uuid, account: &str) -> ApiResult<Option<String>> {
    Ok(sqlx::query_scalar::<_, Option<String>>("select models -> 0 ->> 'id' from harness_models where node_id = $1 and agent = 'opencode' and account = $2").bind(node_id).bind(account).fetch_optional(&state.pool).await?.flatten())
}

pub async fn offered_models(state: &AppState, node_id: Uuid) -> ApiResult<Vec<Value>> {
    Ok(sqlx::query_scalar::<_, Value>("select distinct jsonb_build_object('modelId', model ->> 'id', 'name', model ->> 'name') from harness_models, jsonb_array_elements(models) model where node_id = $1 and agent = 'opencode'").bind(node_id).fetch_all(&state.pool).await?)
}

fn id_of(provider: &ProviderRow) -> String {
    let host = provider.base_url.as_deref().and_then(|base| url::Url::parse(base).ok()).and_then(|url| url.host_str().map(str::to_string));

    match (provider.parsed_kind().ok(), host.as_deref()) {
        (Some(ModelProviderKind::Anthropic), None) => "anthropic".to_string(),
        (Some(ModelProviderKind::OpenaiCompatible), Some("openrouter.ai")) => "openrouter".to_string(),
        (Some(ModelProviderKind::OpenaiCompatible), Some("api.subq.ai")) => "subq".to_string(),
        _ => format!("mycelium-{}", &provider.id.simple().to_string()[..8]),
    }
}

pub fn shown_name(model: &str) -> String {
    let name = model.rsplit('/').next().unwrap_or(model);
    let words = name.split('-').filter(|word| !word.is_empty()).map(|word| match KNOWN_WORDS.iter().find(|(known, _)| *known == word) {
        Some((_, shown)) => shown.to_string(),
        None => word.chars().next().map(|first| first.to_uppercase().chain(word.chars().skip(1)).collect()).unwrap_or_default(),
    });

    words.collect::<Vec<String>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_shown_by_a_readable_name() {
        assert_eq!(shown_name("subq-savant-1.4"), "SubQ Savant 1.4");
        assert_eq!(shown_name("example/large-model"), "Large Model");
    }
}
