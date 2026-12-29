use crate::Site;
use crate::control::{Connection, ControlClient};
use crate::render::notice;
use crate::serve::bad_gateway;
use crate::session::SESSION_COOKIE;
use anyhow::Result;
use axum::body::{Body, HttpBody};
use axum::extract::{Request, State};
use axum::http::header::{CONNECTION, COOKIE, HOST};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const FORWARDED_HOST: HeaderName = HeaderName::from_static("x-artefacts-host");
const FORWARDED_BY: HeaderName = HeaderName::from_static("x-artefacts-connection");
const HOP_BY_HOP: [&str; 9] = ["connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "proxy-connection", "te", "trailer", "transfer-encoding", "upgrade"];
const APEX_SLUG: &str = "_apex";
const ANSWER_KEPT: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REFUSAL: &str = "Mycelium has to connect to Artefacts again.";
const MOST_REFUSAL_BYTES: usize = 4096;
const REFUSAL_LOGGED_EVERY: Duration = Duration::from_secs(60);

pub struct Forwarder {
    domain: String,
    control: ControlClient,
    http: reqwest::Client,
    answers: Mutex<HashMap<String, (Instant, Option<Connection>)>>,
    refusal_logged: Mutex<Option<Instant>>,
}

impl Forwarder {
    pub fn new(control: ControlClient, domain: String) -> Result<Forwarder> {
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .no_gzip()
            .no_brotli()
            .no_zstd()
            .no_deflate()
            .build()?;

        Ok(Forwarder { domain, control, http, answers: Mutex::default(), refusal_logged: Mutex::default() })
    }

    async fn connection(&self, slug: &str) -> Result<Option<Connection>> {
        let kept = self.answers.lock().unwrap().get(slug).filter(|(asked, _)| asked.elapsed() < ANSWER_KEPT).map(|(_, connection)| connection.clone());

        if let Some(connection) = kept {
            return Ok(connection);
        }

        let asked = Instant::now();
        let connection = self.control.connection(slug).await?;
        let mut answers = self.answers.lock().unwrap();
        answers.retain(|_, (asked, _)| asked.elapsed() < ANSWER_KEPT);
        answers.insert(slug.to_string(), (asked, connection.clone()));

        Ok(connection)
    }

    async fn relay(&self, connection: &Connection, host: &str, request: Request) -> Response {
        let (parts, body) = request.into_parts();
        let url = url::Url::parse(&connection.origin);
        let token = HeaderValue::from_str(&connection.token);
        let host = HeaderValue::from_str(host);
        let (Ok(mut url), Ok(mut token), Ok(host)) = (url, token, host) else {
            tracing::warn!("forwarding to Artefacts at {}: the address, host or connection cannot be sent", connection.origin);

            return unloadable();
        };

        url.set_path(parts.uri.path());
        url.set_query(parts.uri.query());
        token.set_sensitive(true);

        let mut headers = end_to_end(parts.headers);
        headers.remove(HOST);
        without_session(&mut headers);
        headers.insert(FORWARDED_HOST, host);
        headers.insert(FORWARDED_BY, token);

        let mut forwarded = self.http.request(parts.method, url).headers(headers);

        if !body.is_end_stream() {
            forwarded = forwarded.body(reqwest::Body::wrap_stream(body.into_data_stream()));
        }

        let answered = forwarded.send().await;
        let response = match answered {
            Ok(response) => response,
            Err(error) => {
                tracing::warn!("forwarding to Artefacts at {}: {:#}", connection.origin, anyhow::Error::from(error.without_url()));

                return unloadable();
            }
        };
        let may_be_refusal = response.status() == StatusCode::FORBIDDEN && response.content_length().is_some_and(|length| length <= MOST_REFUSAL_BYTES as u64);
        let (parts, body) = axum::http::Response::<reqwest::Body>::from(response).into_parts();
        let mut body = Body::new(body);

        if may_be_refusal {
            let read = axum::body::to_bytes(body, MOST_REFUSAL_BYTES).await;
            let Ok(bytes) = read else {
                return unloadable();
            };

            if String::from_utf8_lossy(&bytes).contains(REFUSAL) {
                self.log_refusal(&connection.origin);

                return unloadable();
            }

            body = Body::from(bytes);
        }

        let mut answer = Response::new(body);
        *answer.status_mut() = parts.status;
        *answer.headers_mut() = end_to_end(parts.headers);

        answer
    }

    fn log_refusal(&self, origin: &str) {
        let mut logged = self.refusal_logged.lock().unwrap();

        if logged.is_none_or(|at| at.elapsed() >= REFUSAL_LOGGED_EVERY) {
            tracing::warn!("Artefacts at {origin} refuses the connection or the host of forwarded pages. Connect it again in Settings, Mycelium Next Migration, and check its domain for public pages.");
            *logged = Some(Instant::now());
        }
    }
}

fn unloadable() -> Response {
    notice(StatusCode::BAD_GATEWAY, "This page could not be loaded", "Artefacts cannot be reached. Try again in a minute.")
}

fn end_to_end(mut headers: HeaderMap) -> HeaderMap {
    let named: Vec<String> = headers.get_all(CONNECTION).iter().filter_map(|value| value.to_str().ok()).flat_map(|value| value.split(',')).map(|name| name.trim().to_lowercase()).collect();

    for name in HOP_BY_HOP.into_iter().chain(named.iter().map(String::as_str)) {
        headers.remove(name);
    }

    headers
}

fn without_session(headers: &mut HeaderMap) {
    let session = format!("{SESSION_COOKIE}=");
    let is_session = |pair: &[u8]| pair.trim_ascii_start().starts_with(session.as_bytes());

    if !headers.get_all(COOKIE).iter().any(|value| value.as_bytes().split(|byte| *byte == b';').any(is_session)) {
        return;
    }

    let kept: Vec<HeaderValue> = headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| {
            let pairs: Vec<&[u8]> = value.as_bytes().split(|byte| *byte == b';').filter(|pair| !is_session(pair)).collect();
            let joined = pairs.join(&b';');

            HeaderValue::from_bytes(joined.trim_ascii()).ok().filter(|value| !value.is_empty())
        })
        .collect();

    headers.remove(COOKIE);

    for value in kept {
        headers.append(COOKIE, value);
    }
}

pub async fn forward(State(forwarder): State<Arc<Forwarder>>, site: Site, mut request: Request, next: Next) -> Response {
    request.headers_mut().remove(FORWARDED_HOST);
    request.headers_mut().remove(FORWARDED_BY);

    let slug = if site.is_apex(&forwarder.domain) { Some(APEX_SLUG) } else { site.slug(&forwarder.domain) };
    let Some(slug) = slug else {
        return next.run(request).await;
    };
    let found = forwarder.connection(slug).await;

    match found {
        Ok(Some(connection)) => forwarder.relay(&connection, &site.host, request).await,
        Ok(None) => next.run(request).await,
        Err(error) => {
            tracing::warn!("asking where {slug} is served: {error}");

            bad_gateway()
        }
    }
}
