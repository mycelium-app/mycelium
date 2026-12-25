use anyhow::{Context, Result};
use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub const RELAY_URL_ENV: &str = "MYCELIUM_RELAY_URL";
const LARGEST_REQUEST: usize = 512 * 1024 * 1024;
const HIDDEN_KEY: &str = "[key]";
const HIDDEN_TOKEN: &str = "[relay]";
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
    stopped: AtomicBool,
}

pub struct Serving {
    pub url: String,
    token: String,
    running: Arc<Running>,
    task: tokio::task::JoinHandle<()>,
}

impl Serving {
    pub fn without_token(&self, said: &str) -> String {
        said.replace(&self.token, HIDDEN_TOKEN)
    }

    pub fn stop(&self) {
        self.running.stopped.store(true, Ordering::Release);
        self.task.abort();
    }
}

pub async fn serve(relay: Relay) -> Result<Serving> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.context("open the provider relay")?;
    let token = uuid::Uuid::new_v4().simple().to_string();
    let path = format!("/{token}");
    let url = format!("http://{}{path}", listener.local_addr()?);
    let trusted = std::env::var_os("NODE_EXTRA_CA_CERTS").and_then(|file| std::fs::read(file).ok()).and_then(|pem| reqwest::Certificate::from_pem_bundle(&pem).ok()).unwrap_or_default();
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).tls_certs_merge(trusted).build().context("prepare the provider relay")?;
    let running = Arc::new(Running { relay, path, http, stopped: AtomicBool::new(false) });
    let router = Router::new().fallback(forward).with_state(running.clone());

    let task = tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, router).await {
            tracing::error!("the provider relay stopped: {error}");
        }
    });

    Ok(Serving { url, token, running, task })
}

fn provider_url(address: &str, rest: &str) -> Option<reqwest::Url> {
    let base = reqwest::Url::parse(address.trim_end_matches('/')).ok()?;
    let asked = reqwest::Url::parse(&format!("{}{rest}", address.trim_end_matches('/'))).ok()?;
    let within = asked.path().starts_with(&format!("{}/", base.path().trim_end_matches('/')));

    (asked.origin() == base.origin() && asked.username() == base.username() && within).then_some(asked)
}

fn passed_on(headers: &HeaderMap) -> HeaderMap {
    headers.iter().filter(|(name, _)| !NOT_FORWARDED.contains(name)).map(|(name, value)| (name.clone(), value.clone())).collect()
}

async fn forward(State(running): State<Arc<Running>>, request: Request) -> Response {
    let Running { relay, path, http, stopped } = &*running;
    let (parts, body) = request.into_parts();
    let asked = parts.uri.path_and_query().map(|asked| asked.as_str()).unwrap_or_default();
    let Some(rest) = asked.strip_prefix(path.as_str()).filter(|rest| rest.starts_with('/') && !stopped.load(Ordering::Acquire)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(url) = provider_url(&relay.address, rest) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(body) = to_bytes(body, LARGEST_REQUEST).await else {
        return (StatusCode::PAYLOAD_TOO_LARGE, "This request is too large to send to the provider.").into_response();
    };

    let request = http.request(parts.method, url).headers(passed_on(&parts.headers)).body(body);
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
    let key = relay.key.clone().unwrap_or_default().into_bytes();
    let status = answer.status();
    let headers: HeaderMap = passed_on(answer.headers()).into_iter().filter_map(|(name, value)| Some((name?, value))).filter(|(_, value)| key.is_empty() || !holds(value.as_bytes(), &key)).collect();

    let pieces = futures_util::stream::unfold((answer, Vec::new(), key, false), |(mut answer, mut held, key, ended)| async move {
        if ended {
            return None;
        }

        match answer.chunk().await {
            Ok(Some(piece)) => {
                held.extend_from_slice(&piece);
                let said = take_without_key(&mut held, &key);

                Some((Ok::<Bytes, reqwest::Error>(said), (answer, held, key, false)))
            }
            Ok(None) => Some((Ok(Bytes::from(std::mem::take(&mut held))), (answer, held, key, true))),
            Err(error) => Some((Err(error), (answer, held, key, true))),
        }
    });

    (status, headers, Body::from_stream(pieces)).into_response()
}

fn holds(said: &[u8], key: &[u8]) -> bool {
    said.windows(key.len()).any(|part| part == key)
}

fn take_without_key(held: &mut Vec<u8>, key: &[u8]) -> Bytes {
    if key.is_empty() {
        return Bytes::from(std::mem::take(held));
    }

    let mut said = Vec::with_capacity(held.len());
    let mut from = 0;

    while let Some(found) = held[from..].windows(key.len()).position(|part| part == key) {
        said.extend_from_slice(&held[from..from + found]);
        said.extend_from_slice(HIDDEN_KEY.as_bytes());
        from += found + key.len();
    }

    let rest = &held[from..];
    let kept = (1..key.len().min(rest.len() + 1)).rev().find(|length| rest.ends_with(&key[..*length])).unwrap_or(0);
    let end = held.len() - kept;
    said.extend_from_slice(&held[from..end]);
    held.drain(..end);

    Bytes::from(said)
}
