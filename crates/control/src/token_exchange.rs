use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, hash_token, new_token};
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{DecodingKey, Validation};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

pub const EXCHANGED_SCOPES: [&str; 5] = ["models:read", "conversations:read", "conversations:write", "tools:read", "tools:call"];

#[derive(Deserialize)]
pub struct ExchangeRequest {
    access_token: String,
}

#[derive(Serialize)]
pub struct ExchangedToken {
    access_token: String,
    token_type: &'static str,
    expires_at: chrono::DateTime<chrono::Utc>,
    expires_in: i64,
    scopes: Vec<String>,
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    sub: String,
    exp: i64,
    #[serde(default)]
    aud: Option<Value>,
    #[serde(default)]
    azp: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    email_verified: Option<bool>,
}

fn refused(message: &str) -> ApiError {
    ApiError::new(StatusCode::UNAUTHORIZED, "invalid_token", message)
}

fn unverified_issuer(token: &str) -> Option<String> {
    use base64::Engine;

    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload).ok()?;
    let claims: Value = serde_json::from_slice(&bytes).ok()?;

    claims["iss"].as_str().map(str::to_string)
}

async fn signing_keys(state: &AppState, issuer: &str) -> ApiResult<JwkSet> {
    let discovery_url = format!("{}/.well-known/openid-configuration", issuer.trim_end_matches('/'));
    let discovery: Value = crate::traces::send(state.http.get(discovery_url)).await.map_err(ApiError::internal)?.json().await.map_err(ApiError::internal)?;

    if discovery["issuer"].as_str() != Some(issuer) {
        return Err(refused("The token's issuer does not publish itself under that name."));
    }

    let jwks_uri = discovery["jwks_uri"].as_str().ok_or_else(|| refused("The token's issuer publishes no signing keys."))?;

    crate::traces::send(state.http.get(jwks_uri)).await.map_err(ApiError::internal)?.json().await.map_err(ApiError::internal)
}

async fn verified(state: &AppState, token: &str) -> ApiResult<Claims> {
    let accepted = &state.config.token_exchange;
    let issuer = unverified_issuer(token).ok_or_else(|| refused("The token is not a signed JWT from an identity provider."))?;

    if !accepted.issuers.contains(&issuer) {
        return Err(refused("The token's issuer is not one this control plane accepts."));
    }

    let header = jsonwebtoken::decode_header(token).map_err(|_| refused("The token is not a signed JWT from an identity provider."))?;
    let keys = signing_keys(state, &issuer).await?;
    let jwk = match &header.kid {
        Some(kid) => keys.find(kid),
        None => keys.keys.first(),
    }
    .ok_or_else(|| refused("The token was signed with a key its issuer does not publish."))?;
    let key = DecodingKey::from_jwk(jwk).map_err(|_| refused("The token was signed with a key its issuer does not publish."))?;
    let mut validation = Validation::new(header.alg);
    validation.set_issuer(&[&issuer]);
    validation.validate_aud = false;
    let claims = jsonwebtoken::decode::<Claims>(token, &key, &validation).map_err(|_| refused("The token's signature or expiry did not check out. Sign in again."))?.claims;
    let audiences: Vec<String> = match &claims.aud {
        Some(Value::String(one)) => vec![one.clone()],
        Some(Value::Array(many)) => many.iter().filter_map(|value| value.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    };
    let issued_to_client = accepted.client_ids.iter().any(|client| audiences.contains(client) || claims.azp.as_ref() == Some(client));

    if !issued_to_client {
        return Err(refused("The token was not issued to a client this control plane accepts."));
    }

    Ok(claims)
}

async fn linked_user(state: &AppState, claims: &Claims) -> ApiResult<Uuid> {
    let found: Option<Uuid> = sqlx::query_scalar("select user_id from user_identities where issuer = $1 and subject = $2").bind(&claims.iss).bind(&claims.sub).fetch_optional(&state.pool).await?;

    if let Some(user_id) = found {
        return Ok(user_id);
    }

    let unlinked = || ApiError::new(StatusCode::FORBIDDEN, "no_linked_user", "No Mycelium user is linked to this sign-in. Sign in to Mycelium with the same verified email address first.");
    let email = claims.email.as_deref().filter(|_| claims.email_verified == Some(true)).ok_or_else(unlinked)?;
    let user_id: Uuid = sqlx::query_scalar("select id from users where lower(email) = lower($1)").bind(email).fetch_optional(&state.pool).await?.ok_or_else(unlinked)?;

    sqlx::query("insert into user_identities (issuer, subject, user_id) values ($1, $2, $3) on conflict (issuer, subject) do nothing").bind(&claims.iss).bind(&claims.sub).bind(user_id).execute(&state.pool).await?;

    Ok(user_id)
}

pub async fn exchange(State(state): State<AppState>, Json(request): Json<ExchangeRequest>) -> ApiResult<Json<ExchangedToken>> {
    let claims = verified(&state, request.access_token.trim()).await?;
    let user_id = linked_user(&state, &claims).await?;
    let expires_at = chrono::DateTime::from_timestamp(claims.exp, 0).ok_or_else(|| refused("The token's expiry did not check out. Sign in again."))?;
    let token = new_token();
    let scopes: Vec<String> = EXCHANGED_SCOPES.iter().map(|scope| scope.to_string()).collect();
    let label = format!("{} (token exchange)", claims.azp.as_deref().unwrap_or("Platform app"));

    sqlx::query("insert into client_tokens (user_id, label, token_hash, scopes, expires_at) values ($1, $2, $3, $4, $5)")
        .bind(user_id)
        .bind(&label)
        .bind(hash_token(&token))
        .bind(&scopes)
        .bind(expires_at)
        .execute(&state.pool)
        .await?;

    Ok(Json(ExchangedToken { access_token: format!("myc_client_{token}"), token_type: "Bearer", expires_at, expires_in: (expires_at - chrono::Utc::now()).num_seconds().max(0), scopes }))
}
