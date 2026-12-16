use anyhow::{Context, Result};
use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const RELAY_URL_ENV: &str = "MYCELIUM_RELAY_URL";
const LARGEST_REQUEST: usize = 512 * 1024 * 1024;
const HIDDEN_KEY: &str = "[key]";
const NOT_FORWARDED: [HeaderName; 8] = [
    header::HOST,
    header::AUTHORIZATION,
    header::CONTENT_LENGTH,
    header::CONNECTION,
    header::TRANSFER_ENCODING,
    header::ACCEPT_ENCODING,
    header::SET_COOKIE,
    HeaderName::from_static("x-api-key"),
];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyHeader {
    Bearer,
    ApiKey,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Relay {
    pub name: String,
    pub address: String,
    pub key_header: KeyHeader,
    pub key: Option<String>,
}

impl std::fmt::Debug for Relay {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Relay").field("name", &self.name).field("address", &self.address).field("key", &"<hidden>").finish_non_exhaustive()
    }
}

struct Running {
    relay: Relay,
    path: String,
    http: reqwest::Client,
}

pub async fn serve(relay: Relay) -> Result<String> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.context("open the provider relay")?;
    let path = format!("/{}", uuid::Uuid::new_v4().simple());
    let url = format!("http://{}{path}", listener.local_addr()?);
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().context("prepare the provider relay")?;
    let router = Router::new().fallback(forward).with_state(Arc::new(Running { relay, path, http }));

    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, router).await {
            tracing::error!("the provider relay stopped: {error}");
        }
    });

    Ok(url)
}

fn passed_on(headers: &HeaderMap) -> HeaderMap {
    headers.iter().filter(|(name, _)| !NOT_FORWARDED.contains(name)).map(|(name, value)| (name.clone(), value.clone())).collect()
}

async fn forward(State(running): State<Arc<Running>>, request: Request) -> Response {
    let Running { relay, path, http } = &*running;
    let (parts, body) = request.into_parts();
    let asked = parts.uri.path_and_query().map(|asked| asked.as_str()).unwrap_or_default();
    let Some(rest) = asked.strip_prefix(path.as_str()).filter(|rest| rest.starts_with('/')) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(body) = to_bytes(body, LARGEST_REQUEST).await else {
        return (StatusCode::PAYLOAD_TOO_LARGE, "This request is too large to send to the provider.").into_response();
    };

    let request = http.request(parts.method, format!("{}{rest}", relay.address)).headers(passed_on(&parts.headers)).body(body);
    let request = match (&relay.key, relay.key_header) {
        (Some(key), KeyHeader::Bearer) => request.bearer_auth(key),
        (Some(key), KeyHeader::ApiKey) => request.header("x-api-key", key),
        (None, _) => request,
    };
    let answer = match request.send().await {
        Ok(answer) => answer,
        Err(error) => {
            let reason = if error.is_timeout() { "did not answer in time" } else { "could not be reached from this node" };

            return (StatusCode::BAD_GATEWAY, format!("{} {reason}. Check its address in Settings, Chat models.", relay.name)).into_response();
        }
    };
    let (status, headers) = (answer.status(), passed_on(answer.headers()));

    if !status.is_success() {
        let said = answer.bytes().await.unwrap_or_default();

        return (status, headers, without_key(&said, relay.key.as_deref())).into_response();
    }

    let pieces = futures_util::stream::unfold(answer, |mut answer| async move {
        match answer.chunk().await {
            Ok(Some(piece)) => Some((Ok::<Bytes, reqwest::Error>(piece), answer)),
            Ok(None) => None,
            Err(error) => Some((Err(error), answer)),
        }
    });

    (status, headers, Body::from_stream(pieces)).into_response()
}

fn without_key(said: &[u8], key: Option<&str>) -> String {
    let said = String::from_utf8_lossy(said);

    match key.filter(|key| !key.is_empty()) {
        Some(key) => said.replace(key, HIDDEN_KEY),
        None => said.into_owned(),
    }
}
