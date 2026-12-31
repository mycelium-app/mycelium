use crate::artefacts_cards;
use crate::artefacts_client::{ArtefactsClient, ArtefactsError, CLIENT_ID, ImportKinds, NamedItem, host_of};
use crate::artefacts_live;
use crate::artefacts_move;
use crate::artifacts::ArtifactHost;
use crate::assistants;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::instructions;
use crate::mcp_oauth::{CallbackQuery, ClientCredentials, authorised_code, page, refuse};
use crate::secrets::Sealed;
use crate::state::{AppState, MovedTo, OAuthOutcome, PendingOAuth, new_token};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use mycelium_proto::api::{ArtefactsApp, ArtefactsProblem, ArtefactsRow, OAuthStart};
use mycelium_proto::stream::StreamMessage;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const NAME: &str = "Artefacts";
const URL_INVALID: &str = "Enter the address of Artefacts, for example https://artefacts.example.com.";
const MOST_TEXT_UNITS: usize = 1_000_000;
const MOST_SYNC_BYTES: usize = 30 * 1024 * 1024;

#[derive(sqlx::FromRow)]
pub(crate) struct StoredConnection {
    pub origin: Option<String>,
    pub network: Uuid,
    pub public_key: Value,
    pub person_token: Option<Sealed>,
    pub network_token: Option<Sealed>,
    pub refused_at: Option<DateTime<Utc>>,
    pub in_use_since: Option<DateTime<Utc>>,
    pub move_state: String,
    pub move_error: Option<String>,
    pub move_progress: Option<Value>,
}

impl StoredConnection {
    pub fn client(&self, state: &AppState) -> Option<ArtefactsClient> {
        Some(ArtefactsClient { http: state.http.clone(), origin: self.origin.clone()?, person_token: self.person_token.as_deref()?.to_string() })
    }
}

#[derive(Deserialize)]
pub struct ConnectRequest {
    origin: String,
}

pub(crate) async fn stored_connection(state: &AppState, owner: Uuid) -> ApiResult<Option<StoredConnection>> {
    let stored = sqlx::query_as::<_, StoredConnection>("select origin, network, public_key, person_token, network_token, refused_at, in_use_since, move_state, move_error, move_progress from artefacts_connections where owner = $1")
        .bind(owner)
        .fetch_optional(&state.pool)
        .await?;

    Ok(stored)
}

pub(crate) async fn in_use(state: &AppState, owner: Uuid) -> ApiResult<Option<StoredConnection>> {
    Ok(stored_connection(state, owner).await?.filter(|stored| stored.in_use_since.is_some()))
}

pub(crate) async fn refuse_old_copies(State(state): State<AppState>, user: AuthUser, request: Request, next: Next) -> ApiResult<Response> {
    if in_use(&state, user.id).await?.is_some() {
        return Err(ApiError::moved_to_artefacts());
    }

    Ok(next.run(request).await)
}

pub(crate) async fn refused(state: &AppState, owner: Uuid, error: ArtefactsError) -> ApiError {
    if matches!(error, ArtefactsError::Disconnected(_)) {
        let marked = sqlx::query("update artefacts_connections set refused_at = now() where owner = $1").bind(owner).execute(&state.pool).await;

        if let Err(cause) = marked {
            return ApiError::from(cause);
        }

        state.publish(Some(owner), StreamMessage::ArtefactsAppChanged);
    }

    ApiError::from(error)
}

fn within_limits(groups: &[NamedItem], mut assistants: Vec<NamedItem>) -> Vec<NamedItem> {
    for assistant in &mut assistants {
        assistant.text.take_if(|text| text.encode_utf16().count() > MOST_TEXT_UNITS);
    }

    if json!({"groups": groups, "assistants": &assistants}).to_string().len() > MOST_SYNC_BYTES {
        for assistant in &mut assistants {
            assistant.text = None;
        }
    }

    assistants
}

pub(crate) async fn sync_groups(state: &AppState, owner: Uuid) -> ApiResult<()> {
    let Some(stored) = stored_connection(state, owner).await? else {
        return Ok(());
    };
    let (Some(client), Some(network_token)) = (stored.client(state), stored.network_token.as_deref()) else {
        return Ok(());
    };
    let groups: Vec<NamedItem> = sqlx::query_as::<_, (Uuid, String)>("select id, name from groups where owner = $1 order by lower(name), id")
        .bind(owner)
        .fetch_all(&state.pool)
        .await?
        .into_iter()
        .map(|(id, name)| NamedItem { id, name, text: None })
        .collect();
    let listed = sqlx::query_as::<_, (Uuid, String)>("select id, name from assistants where owner = $1 and archived_at is null order by lower(name), id")
        .bind(owner)
        .fetch_all(&state.pool)
        .await?;
    let mut assistants = Vec::new();

    for (id, name) in listed {
        let text = match stored.in_use_since {
            Some(_) => Some(assistants::stored_instructions(state, id).await?),
            None => None,
        };

        assistants.push(NamedItem { id, name, text });
    }

    let assistants = within_limits(&groups, assistants);

    let replaced = client.replace_groups(network_token, &groups, &assistants).await;

    match replaced {
        Ok(()) => Ok(()),
        Err(error) => Err(refused(state, owner, error).await),
    }
}

pub(crate) fn sync_later(state: &AppState, owner: Uuid) {
    let state = state.clone();

    tokio::spawn(async move {
        let synced = sync_groups(&state, owner).await;

        if let Err(error) = synced {
            tracing::warn!("could not send the groups to Artefacts, the next change sends them again: {}", error.message());
        }
    });
}

pub(crate) fn follow_again(state: &AppState, owner: Uuid) {
    artefacts_cards::follow_again(state, owner);
    artefacts_live::follow_again(state, owner);
}

pub(crate) async fn resume(state: AppState) {
    let connected = sqlx::query_as::<_, (Uuid, bool)>("select owner, in_use_since is not null from artefacts_connections where network_token is not null").fetch_all(&state.pool).await;
    let connected = match connected {
        Ok(connected) => connected,
        Err(cause) => {
            tracing::error!("could not find the connections to Artefacts: {cause}");

            return;
        }
    };

    for (owner, in_use) in connected {
        sync_later(&state, owner);

        if in_use {
            follow_again(&state, owner);
        }
    }
}

pub async fn host_forward(State(state): State<AppState>, _host: ArtifactHost, Path(slug): Path<String>) -> ApiResult<Response> {
    let connection = sqlx::query_as::<_, (String, Sealed)>(
        "select origin, network_token from artefacts_connections
         where in_use_since is not null and origin is not null and network_token is not null
           and (owner = (select owner from artifacts where slug = $1)
                or (not exists (select 1 from artifacts where slug = $1)
                    and (select count(*) from artefacts_connections where in_use_since is not null) = 1
                    and not exists (select 1 from artifacts where owner <> artefacts_connections.owner)))",
    )
    .bind(slug)
    .fetch_optional(&state.pool)
    .await?;

    Ok(match connection {
        Some((origin, token)) => Json(json!({"origin": origin, "token": &*token})).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}

fn redirect_uri(state: &AppState) -> String {
    format!("{}/api/v1/artefacts/callback", state.config.public_url)
}

pub async fn get(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<ArtefactsApp>> {
    user.require_full_access()?;

    let stored = stored_connection(&state, user.id).await?;
    let read_only_since = sqlx::query_scalar::<_, DateTime<Utc>>("select moved_at from moved_to_artefacts where owner = $1")
        .bind(user.id)
        .fetch_optional(&state.pool)
        .await?;
    let (artefacts, pages, instructions, public_links) = sqlx::query_as::<_, (i64, i64, i64, i64)>(
        "select (select count(*) from artifacts where owner = $1),
                (select count(*) from knowledge_pages p join knowledge_collections c on c.id = p.collection_id where c.owner = $1),
                (select count(*) from (select 'global' as layer union all select id::text from groups where owner = $1) l
                  where (select v.text from instruction_versions v where v.layer = l.layer order by v.seq desc limit 1) <> '')
              + (select count(*) from assistants a join assistant_files f on f.assistant_id = a.id and f.path = 'AGENTS.md' where a.owner = $1 and a.archived_at is null and octet_length(f.content) > 0),
                (select count(*) from artifacts where owner = $1 and public)",
    )
    .bind(user.id)
    .fetch_one(&state.pool)
    .await?;
    let move_state = stored.as_ref().map_or_else(|| "idle".to_string(), |stored| stored.move_state.clone());
    let progress = stored.as_ref().and_then(|stored| stored.move_progress.clone()).and_then(|progress| serde_json::from_value::<ImportKinds>(progress).ok()).unwrap_or_default();
    let mut rows = Vec::new();
    let mut problems = Vec::new();

    for (kind, here, imported) in [("artefacts", artefacts, progress.artefacts), ("pages", pages, progress.pages), ("instructions", instructions, progress.instructions), ("public_links", public_links, progress.public_links)] {
        let row_state = match move_state.as_str() {
            "done" => "imported",
            "moving" if imported.total > 0 && imported.done >= imported.total => "imported",
            "moving" if imported.done > 0 => "importing",
            "moving" => "waiting",
            _ => "none",
        };

        rows.push(ArtefactsRow { kind: kind.to_string(), here, there: imported.done, failed: imported.problems.len() as i64, state: row_state.to_string() });
        problems.extend(imported.problems.into_iter().map(|problem| ArtefactsProblem { row: kind.to_string(), title: problem.title, reason: problem.reason }));
    }

    let origin = stored.as_ref().and_then(|stored| stored.origin.clone());

    Ok(Json(ArtefactsApp {
        host: origin.as_deref().map(host_of),
        origin,
        connected: stored.as_ref().is_some_and(|stored| stored.origin.is_some() && stored.person_token.is_some()),
        sign_in_needed: stored.as_ref().is_some_and(|stored| stored.refused_at.is_some()),
        read_only_since,
        in_use_since: stored.as_ref().and_then(|stored| stored.in_use_since),
        move_state,
        move_error: stored.and_then(|stored| stored.move_error),
        rows,
        problems,
    }))
}

pub async fn connect(State(state): State<AppState>, user: AuthUser, Json(request): Json<ConnectRequest>) -> ApiResult<Json<OAuthStart>> {
    user.require_full_access()?;

    let parsed = url::Url::parse(request.origin.trim()).ok().filter(|url| {
        matches!(url.scheme(), "http" | "https") && url.host_str().is_some() && url.path() == "/" && url.query().is_none() && url.fragment().is_none() && url.username().is_empty() && url.password().is_none()
    });
    let Some(parsed) = parsed else {
        return Err(ApiError::bad_request("url_invalid", URL_INVALID));
    };
    let origin = parsed.origin().ascii_serialization();
    let host = host_of(&origin);
    let stored = stored_connection(&state, user.id).await?;

    if stored.is_some_and(|stored| stored.in_use_since.is_some() && stored.origin.as_deref() != Some(origin.as_str())) {
        return Err(ApiError::conflict("artefacts_in_use", "Go back to Mycelium's copies before you connect another Artefacts."));
    }

    let client = ArtefactsClient { http: state.http.clone(), origin: origin.clone(), person_token: String::new() };

    if !client.is_artefacts().await? {
        return Err(ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "not_artefacts", format!("{host} is not an Artefacts server, or it is older than v0.1.3.")));
    }

    let (signing_key, public_key) = {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).map_err(|_| ApiError::internal("could not make a signing key"))?;
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).map_err(ApiError::internal)?;

        (Sealed::from(STANDARD.encode(pkcs8.as_ref())), json!({"kty": "OKP", "crv": "Ed25519", "x": URL_SAFE_NO_PAD.encode(pair.public_key().as_ref())}))
    };

    sqlx::query("insert into artefacts_connections (owner, signing_key, public_key) values ($1, $2, $3) on conflict (owner) do nothing")
        .bind(user.id)
        .bind(signing_key)
        .bind(sqlx::types::Json(public_key))
        .execute(&state.pool)
        .await?;

    let stored = stored_connection(&state, user.id).await?.ok_or_else(|| ApiError::internal("the Artefacts connection was not saved"))?;
    let verifier = new_token();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let sign_in = new_token();
    let mut authorize = url::Url::parse(&format!("{origin}/oauth/authorize")).map_err(ApiError::internal)?;

    authorize
        .query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", CLIENT_ID)
        .append_pair("redirect_uri", &redirect_uri(&state))
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &sign_in)
        .append_pair("network", &stored.network.to_string())
        .append_pair("public_key", stored.public_key["x"].as_str().unwrap_or_default());

    state.hub.track_oauth(
        sign_in.clone(),
        PendingOAuth {
            owner: user.id,
            name: NAME.to_string(),
            url: origin.clone(),
            settings: json!({}),
            client: ClientCredentials { id: CLIENT_ID.to_string(), secret: None, method: "none".to_string() },
            token_endpoint: format!("{origin}/oauth/token"),
            verifier,
            forge_id: None,
            server: None,
            issuer: origin,
            issuer_identified: true,
            host,
            artefacts: true,
            outcome: OAuthOutcome::Waiting,
            created: std::time::Instant::now(),
        },
    );

    Ok(Json(OAuthStart { authorize_url: authorize.to_string(), sign_in }))
}

pub async fn callback(State(state): State<AppState>, Query(query): Query<CallbackQuery>) -> Response {
    let expired = || page(StatusCode::BAD_REQUEST, "This sign-in has expired. Start it again from Settings, Mycelium Next Migration.");
    let Some(sign_in) = query.state.clone() else {
        return expired();
    };
    let Some(pending) = state.hub.take_oauth(&sign_in, true) else {
        return expired();
    };
    let host = pending.host.clone();
    let not_signed_in = page(StatusCode::BAD_REQUEST, "Artefacts did not sign you in. Start it again from Settings, Mycelium Next Migration.");
    let code = match authorised_code(&pending, query) {
        Ok(code) => code,
        Err(reason) => return refuse(&state, sign_in, pending, reason, not_signed_in),
    };
    let client = ArtefactsClient { http: state.http.clone(), origin: pending.url.clone(), person_token: String::new() };
    let exchanged = client.tokens(&code, &pending.verifier, &redirect_uri(&state)).await;
    let tokens = match exchanged {
        Ok(tokens) => tokens,
        Err(error) => {
            let detail = ApiError::from(error).message().to_string();

            return refuse(&state, sign_in, pending, format!("{host} did not give Mycelium access: {detail}"), not_signed_in);
        }
    };
    let stored = sqlx::query_scalar::<_, Uuid>(
        "update artefacts_connections set origin = $2, person_token = $3, network_token = $4, connected_at = now(), refused_at = null
         where owner = $1 and ((in_use_since is null and move_state <> 'moving') or origin = $2)
         returning network",
    )
    .bind(pending.owner)
    .bind(&pending.url)
    .bind(Sealed::from(tokens.access_token))
    .bind(Sealed::from(tokens.network_token))
    .fetch_optional(&state.pool)
    .await;
    let Ok(Some(network)) = stored else {
        return refuse(&state, sign_in, pending, "Mycelium could not save the connection to Artefacts. Try again.".to_string(), not_signed_in);
    };

    state.hub.mcp_sessions.forget(network);

    let synced = sync_groups(&state, pending.owner).await;

    if let Err(error) = synced {
        tracing::warn!("could not send the groups to Artefacts after the sign-in: {}", error.message());
    }

    follow_again(&state, pending.owner);
    state.publish(Some(pending.owner), StreamMessage::ArtefactsAppChanged);
    state.hub.settle_oauth(sign_in, pending, OAuthOutcome::Connected);

    page(StatusCode::OK, "Artefacts is connected. You can close this tab and return to Mycelium.")
}

pub async fn disconnect(State(state): State<AppState>, user: AuthUser) -> ApiResult<StatusCode> {
    user.require_full_access()?;

    let Some(stored) = stored_connection(&state, user.id).await? else {
        return Ok(StatusCode::NO_CONTENT);
    };

    if stored.in_use_since.is_some() {
        return Err(ApiError::conflict("artefacts_in_use", "Go back to Mycelium's copies before you disconnect Artefacts."));
    }

    if stored.move_state == "moving" {
        return Err(ApiError::conflict("move_running", "The move to Artefacts is running. Wait until it finishes, or cancel it."));
    }

    if let Some(client) = stored.client(&state) {
        let network = stored.network.to_string();
        let listed = client.connections().await;
        let removed = match listed {
            Ok(connections) => match connections.into_iter().find(|connection| connection.network.as_deref() == Some(network.as_str())) {
                Some(connection) => client.delete_connection(connection.id).await,
                None => Ok(()),
            },
            Err(error) => Err(error),
        };

        if let Err(error) = removed {
            tracing::warn!("disconnected without removing Mycelium from Artefacts: {}", ApiError::from(error).message());
        }
    }

    sqlx::query("update artefacts_connections set origin = null, person_token = null, network_token = null, connected_at = null, refused_at = null, move_state = 'idle', move_error = null, move_progress = null where owner = $1")
        .bind(user.id)
        .execute(&state.pool)
        .await?;
    follow_again(&state, user.id);
    state.publish(Some(user.id), StreamMessage::ArtefactsAppChanged);

    Ok(StatusCode::NO_CONTENT)
}

pub async fn start_move(State(state): State<AppState>, user: AuthUser) -> ApiResult<StatusCode> {
    user.require_full_access()?;

    let stored = stored_connection(&state, user.id).await?;

    if stored.is_none_or(|stored| stored.client(&state).is_none()) {
        return Err(ApiError::conflict("not_connected", "Connect Artefacts in Settings, Mycelium Next Migration first."));
    }

    let claimed = sqlx::query("update artefacts_connections set move_state = 'moving', move_error = null, move_progress = null where owner = $1 and move_state <> 'moving'")
        .bind(user.id)
        .execute(&state.pool)
        .await?;

    if claimed.rows_affected() == 0 {
        return Err(ApiError::conflict("move_running", "The move to Artefacts is already running."));
    }

    state.publish(Some(user.id), StreamMessage::ArtefactsAppChanged);
    artefacts_move::start(state, user.id);

    Ok(StatusCode::ACCEPTED)
}

pub async fn cancel_move(State(state): State<AppState>, user: AuthUser) -> ApiResult<StatusCode> {
    user.require_full_access()?;
    state.hub.cancel_move(MovedTo::Artefacts, user.id);

    Ok(StatusCode::NO_CONTENT)
}

pub async fn go_back(State(state): State<AppState>, user: AuthUser) -> ApiResult<StatusCode> {
    user.require_full_access()?;

    let mut tx = state.pool.begin().await?;
    sqlx::query("select pg_advisory_xact_lock(artefact_changes_key($1))").bind(user.id).execute(&mut *tx).await?;
    let held = sqlx::query_as::<_, (String, bool)>("select move_state, in_use_since is not null from artefacts_connections where owner = $1 for update")
        .bind(user.id)
        .fetch_optional(&mut *tx)
        .await?;

    if held.as_ref().is_some_and(|(move_state, _)| move_state == "moving") {
        return Err(ApiError::conflict("move_running", "The move to Artefacts is running. Wait until it finishes, or cancel it."));
    }

    sqlx::query("update artefacts_connections set in_use_since = null, move_state = 'idle', move_error = null where owner = $1").bind(user.id).execute(&mut *tx).await?;
    sqlx::query("delete from moved_to_artefacts where owner = $1").bind(user.id).execute(&mut *tx).await?;
    tx.commit().await?;
    follow_again(&state, user.id);

    if held.is_some_and(|(_, was_in_use)| was_in_use) {
        instructions::went_back(&state, user.id).await?;
    }

    state.publish(Some(user.id), StreamMessage::ArtefactsAppChanged);

    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assistant(text: String) -> NamedItem {
        NamedItem { id: Uuid::nil(), name: "Keeper".to_string(), text: Some(text) }
    }

    fn texts_sent(assistants: Vec<NamedItem>) -> Vec<Option<usize>> {
        within_limits(&[], assistants).into_iter().map(|assistant| assistant.text.map(|text| text.len())).collect()
    }

    #[test]
    fn a_text_artefacts_would_refuse_is_left_out_and_the_others_are_sent() {
        let sent = texts_sent(vec![assistant("a".repeat(MOST_TEXT_UNITS)), assistant("a".repeat(MOST_TEXT_UNITS + 1))]);

        assert_eq!(sent, vec![Some(MOST_TEXT_UNITS), None]);
    }

    #[test]
    fn every_text_is_left_out_of_a_request_that_would_be_too_large() {
        let sent = texts_sent((0..32).map(|_| assistant("a".repeat(MOST_TEXT_UNITS))).collect());

        assert_eq!(sent, vec![None; 32]);
    }
}
