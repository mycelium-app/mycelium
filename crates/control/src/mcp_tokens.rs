use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, hash_token, new_token};
use axum::Json;
use axum::extract::State;
use crate::mcp::call::Caller;
use crate::mcp::{Surface, tools_given};
use mycelium_proto::conversation::{AgentId, EventKind};
use mycelium_proto::link::ToolFingerprints;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

pub const SESSION_TOKEN_PREFIX: &str = "myc_session_";
const IDLE_DAYS: i32 = 30;
const VIBE_KEEPS_TOOLS_HOURS: i32 = 24;
const FINGERPRINT_BYTES: usize = 8;
const FINGERPRINT_PATIENCE: Duration = Duration::from_secs(5);
const NO_TOOLS_NOTICE: &str = "This session started without Mycelium's tools. Start a new session to get them back.";

#[derive(Debug, Deserialize)]
pub struct RevokeRequest {
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub conversation_id: Option<Uuid>,
}

pub async fn mint(state: &AppState, node_id: Uuid, conversation_id: Uuid) -> ApiResult<(String, Option<ToolFingerprints>)> {
    let secret = new_token();
    let agent = sqlx::query_scalar::<_, String>("select agent from conversations where id = $1").bind(conversation_id).fetch_one(&state.pool).await?;
    let by_address = agent == AgentId::Vibe.as_str();

    crate::firewall::introduce(state, node_id, conversation_id).await?;
    crate::mcp::tool_changes::forget_without_session(state, conversation_id).await?;
    let token_id = sqlx::query_scalar::<_, Uuid>("insert into mcp_session_tokens (token_hash, conversation_id, node_id) values ($1, $2, $3) returning id").bind(hash_token(&secret)).bind(conversation_id).bind(node_id).fetch_one(&state.pool).await?;
    sqlx::query("delete from mcp_session_tokens where conversation_id = $1 and created_at < now() - make_interval(days => $2)").bind(conversation_id).bind(IDLE_DAYS).execute(&state.pool).await?;

    tokio::spawn(warn_if_tools_never_listed(state.clone(), node_id, conversation_id, token_id));

    let fingerprints = match by_address {
        true => {
            crate::mcp::tool_changes::loaded(state, &hash_token(&secret)).await?;

            Some(fingerprints(state, node_id, conversation_id).await?)
        }
        false => None,
    };

    Ok((format!("{SESSION_TOKEN_PREFIX}{secret}"), fingerprints))
}

async fn fingerprints(state: &AppState, node_id: Uuid, conversation_id: Uuid) -> ApiResult<ToolFingerprints> {
    let headers = axum::http::HeaderMap::new();
    let caller = Caller { state, node_id, conversation_id: Some(conversation_id), user: None, group: None, headers: &headers };
    let of = |tools: Vec<Value>| hash_token(&Value::Array(tools).to_string()).iter().take(FINGERPRINT_BYTES).map(|byte| format!("{byte:02x}")).collect::<String>();
    let integrations = tokio::time::timeout(FINGERPRINT_PATIENCE, tools_given(&caller, Surface::Integrations)).await;

    Ok(ToolFingerprints {
        mycelium: of(tools_given(&caller, Surface::Own).await?),
        integrations: match integrations {
            Ok(tools) => of(tools?),
            Err(_) => Uuid::new_v4().simple().to_string(),
        },
    })
}

pub async fn mark_tools_listed(state: &AppState, token_hash: &[u8]) -> ApiResult<()> {
    sqlx::query("update mcp_session_tokens set listed_tools_at = coalesce(listed_tools_at, now()) where token_hash = $1").bind(token_hash).execute(&state.pool).await?;

    crate::mcp::tool_changes::loaded(state, token_hash).await
}

async fn warn_if_tools_never_listed(state: AppState, node_id: Uuid, conversation_id: Uuid, token_id: Uuid) {
    tokio::time::sleep(state.config.tools_listing_grace).await;

    let waiting = sqlx::query_scalar::<_, bool>(
        "select exists (
             select 1 from mcp_session_tokens t join conversations c on c.id = t.conversation_id
             where t.id = $1 and t.listed_tools_at is null and not (c.agent = $2 and exists (
                 select 1 from mcp_session_tokens other join conversations oc on oc.id = other.conversation_id
                 where other.node_id = t.node_id and oc.agent = c.agent and oc.account is not distinct from c.account
                   and other.tool_list = t.tool_list and other.listed_tools_at > t.created_at - make_interval(hours => $3))))",
    )
    .bind(token_id)
    .bind(AgentId::Vibe.as_str())
    .bind(VIBE_KEEPS_TOOLS_HOURS)
    .fetch_one(&state.pool)
    .await;

    if !matches!(waiting, Ok(true)) {
        return;
    }

    tracing::warn!("the session of {conversation_id} never asked for its Mycelium tools");

    let payload = json!({"setting": "mycelium_tools", "requested": "listed", "message": NO_TOOLS_NOTICE});
    let recorded = crate::link::record(&state, node_id, conversation_id, None, EventKind::SessionNotice, payload, None).await;

    if let Err(error) = recorded {
        let cause = error.into_cause();
        tracing::warn!("could not record the missing tools notice of {conversation_id}: {}", cause);
    }
}

pub async fn revoke(State(state): State<AppState>, user: AuthUser, Json(request): Json<RevokeRequest>) -> ApiResult<Json<Value>> {
    let revoked = match (request.sha256.as_deref(), request.conversation_id) {
        (Some(digest), None) => {
            let Some(token_hash) = decode_sha256(digest) else {
                return Err(ApiError::bad_request("invalid_sha256", "Enter the SHA-256 of the token without its myc_session_ prefix, as 64 hexadecimal characters."));
            };

            sqlx::query("delete from mcp_session_tokens t using conversations c where c.id = t.conversation_id and c.owner = $1 and t.token_hash = $2").bind(user.id).bind(token_hash).execute(&state.pool).await?
        }
        (None, Some(conversation_id)) => {
            crate::store::find_owned(&state.pool, conversation_id, user.id).await?;

            sqlx::query("delete from mcp_session_tokens where conversation_id = $1").bind(conversation_id).execute(&state.pool).await?
        }
        _ => return Err(ApiError::bad_request("revoke_target", "Give either sha256 or conversation_id, not both.")),
    };

    Ok(Json(json!({"revoked": revoked.rows_affected()})))
}

fn decode_sha256(digest: &str) -> Option<Vec<u8>> {
    if digest.len() != 64 {
        return None;
    }

    (0..64).step_by(2).map(|at| u8::from_str_radix(digest.get(at..at + 2)?, 16).ok()).collect()
}
