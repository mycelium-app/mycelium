use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::model_providers;
use crate::routing::{self, SignedIn};
use crate::state::AppState;
use axum::Json;
use axum::extract::State;
use mycelium_proto::api::{AvailableModel, HarnessModel, ModelChoice, ModelKind, ModelUnavailable};
use mycelium_proto::conversation::AgentId;
use sqlx::types::Json as Jsonb;
use uuid::Uuid;

pub async fn list(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<AvailableModel>>> {
    let logins = routing::signed_in_logins(&state, user.id, None, None).await?;
    let reported = sqlx::query_as::<_, (Uuid, String, String, Jsonb<Vec<HarnessModel>>)>(
        "select h.node_id, h.agent, h.account, h.models from harness_models h join nodes n on n.id = h.node_id where n.created_by = $1 and n.revoked_at is null order by h.reported_at desc",
    )
    .bind(user.id)
    .fetch_all(&state.pool)
    .await?;
    let mut accounts: Vec<(AgentId, String, Vec<&SignedIn>)> = Vec::new();

    for login in &logins {
        match accounts.iter_mut().find(|(agent, account, _)| *agent == login.agent && *account == login.candidate.account) {
            Some((_, _, nodes)) => nodes.push(login),
            None => accounts.push((login.agent, login.candidate.account.clone(), vec![login])),
        }
    }

    let mut models = Vec::new();

    for (agent, account, nodes) in &accounts {
        let online: Vec<_> = nodes.iter().filter(|login| login.online).map(|login| &login.candidate).collect();
        let available = online.iter().any(|candidate| !candidate.usage.limited);
        let reason = if available {
            None
        } else if online.is_empty() {
            Some(ModelUnavailable::Offline)
        } else if online.iter().all(|candidate| candidate.out_of_credits) {
            Some(ModelUnavailable::NoCredit)
        } else {
            Some(ModelUnavailable::Limited)
        };
        let resets_at = (reason == Some(ModelUnavailable::Limited)).then(|| online.iter().filter(|candidate| !candidate.out_of_credits).filter_map(|candidate| candidate.usage.frees_at).min()).flatten();
        let mut offered: Vec<&HarnessModel> = Vec::new();

        for (node_id, reported_agent, reported_account, list) in &reported {
            let on_these_nodes = nodes.iter().any(|login| login.candidate.node_id == *node_id);
            let for_this_account = reported_account == account || reported_account.is_empty();

            if reported_agent != agent.as_str() || !on_these_nodes || !for_this_account {
                continue;
            }

            for model in &list.0 {
                if !offered.iter().any(|known| known.id == model.id) {
                    offered.push(model);
                }
            }
        }

        let choice = |model: Option<String>| ModelChoice { agent: Some(*agent), provider_id: None, model, account: Some(account.clone()), any_model: false };
        let display = agent.display_name();

        if offered.is_empty() {
            models.push(AvailableModel { id: format!("agent:{}:{account}", agent.as_str()), kind: ModelKind::Agent, label: format!("{display} ({account})"), choice: choice(None), available, reason, resets_at });
        }

        for model in offered {
            let id = format!("agent:{}:{account}:{}", agent.as_str(), model.id);
            models.push(AvailableModel { id, kind: ModelKind::Agent, label: format!("{} ({display}, {account})", model.name), choice: choice(Some(model.id.clone())), available, reason, resets_at });
        }
    }

    for provider in model_providers::list_owned(&state, user.id).await? {
        let listed = if provider.models.is_empty() { provider.default_model.iter().cloned().collect() } else { provider.models.clone() };

        for model in listed {
            let choice = ModelChoice { agent: None, provider_id: Some(provider.id), model: Some(model.clone()), account: None, any_model: false };
            models.push(AvailableModel { id: format!("provider:{}:{model}", provider.id), kind: ModelKind::Provider, label: format!("{model} ({})", provider.name), choice, available: true, reason: None, resets_at: None });
        }
    }

    let available = models.iter().any(|model| model.available);
    let has = |reason: ModelUnavailable| models.iter().any(|model| model.reason == Some(reason));
    let reason = if available {
        None
    } else if has(ModelUnavailable::Limited) {
        Some(ModelUnavailable::Limited)
    } else if has(ModelUnavailable::NoCredit) {
        Some(ModelUnavailable::NoCredit)
    } else {
        Some(ModelUnavailable::Offline)
    };
    let resets_at = (reason == Some(ModelUnavailable::Limited)).then(|| models.iter().filter_map(|model| model.resets_at).min()).flatten();
    let any_model = AvailableModel {
        id: "any_model".to_string(),
        kind: ModelKind::AnyModel,
        label: "Any model".to_string(),
        choice: ModelChoice { agent: None, provider_id: None, model: None, account: None, any_model: true },
        available,
        reason,
        resets_at,
    };
    models.insert(0, any_model);

    Ok(Json(models))
}
