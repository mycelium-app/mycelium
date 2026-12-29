use super::authority::Authority;
use super::{Firewall, RECORDED_FILE, reading, writing};
use anyhow::{Context as _, Result};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use chrono::Utc;
use futures_util::{Stream, StreamExt};
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyDataStream, BodyExt, Full, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use mycelium_proto::firewall::{EventKind, Exchange, FirewallAction, Match, SessionContext, Verdict, Way};
use mycelium_proto::link::NodeToControl;
use std::collections::HashSet;
use std::convert::Infallible;
use std::io::Read as _;
use std::net::Ipv4Addr;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{Instant, timeout_at};
use tokio_rustls::TlsAcceptor;
use uuid::Uuid;

pub const POD_PROXY_PORT: u16 = 7443;
const PORT_FILE: &str = "proxy-port";
const PROXY_USER: &str = "agent";
const TLS_HANDSHAKE: u8 = 0x16;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const SLOW_STAGE: Duration = Duration::from_secs(30);
const ACCEPT_RETRY: Duration = Duration::from_millis(100);
const LARGEST_WHOLE: usize = 16 * 1024 * 1024;
const LARGEST_DECODED: u64 = 256 * 1024 * 1024;
const WHOLE_WAIT: Duration = Duration::from_secs(2);
const WINDOW: usize = 1024 * 1024;
const OVERLAP: usize = 64 * 1024;
const FLUSH_AFTER: Duration = Duration::from_millis(100);
const LONGEST_REQUEST: usize = 400;
const TRUST_VARIABLES: [&str; 11] = [
    "NODE_EXTRA_CA_CERTS",
    "SSL_CERT_FILE",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
    "GIT_SSL_CAINFO",
    "CODEX_CA_CERTIFICATE",
    "NIX_SSL_CERT_FILE",
    "CARGO_HTTP_CAINFO",
    "PIP_CERT",
    "AWS_CA_BUNDLE",
    "DENO_CERT",
];
const PROVIDER_CREDENTIALS: [(&str, &str); 9] = [
    ("ANTHROPIC_API_KEY", "anthropic.com"),
    ("ANTHROPIC_AUTH_TOKEN", "anthropic.com"),
    ("CLAUDE_CODE_OAUTH_TOKEN", "anthropic.com"),
    ("CLAUDE_CODE_OAUTH_TOKEN", "claude.ai"),
    ("CLAUDE_CODE_OAUTH_TOKEN", "claude.com"),
    ("OPENAI_API_KEY", "openai.com"),
    ("CODEX_API_KEY", "openai.com"),
    ("CODEX_API_KEY", "chatgpt.com"),
    ("MISTRAL_API_KEY", "mistral.ai"),
];
const MODEL_HOSTS: [&str; 7] = ["api.anthropic.com", "api.openai.com", "eu.api.openai.com", "us.api.openai.com", "chatgpt.com", "api.mistral.ai", "codestral.mistral.ai"];
const MODEL_ADDRESS_VARIABLES: [&str; 2] = ["ANTHROPIC_BASE_URL", "OPENAI_BASE_URL"];
const HOP_BY_HOP: [HeaderName; 9] = [
    header::CONNECTION,
    header::PROXY_AUTHORIZATION,
    header::PROXY_AUTHENTICATE,
    header::TE,
    header::TRAILER,
    header::TRANSFER_ENCODING,
    header::UPGRADE,
    HeaderName::from_static("proxy-connection"),
    HeaderName::from_static("keep-alive"),
];

type BoxError = Box<dyn std::error::Error + Send + Sync>;
type Reply = Response<UnsyncBoxBody<Bytes, BoxError>>;
type Pieces = Pin<Box<dyn Stream<Item = Result<Bytes, BoxError>> + Send>>;

pub struct Proxy {
    firewall: Firewall,
    authority: Authority,
    http: reqwest::Client,
    control_host: Option<String>,
    port: u16,
}

#[derive(Clone)]
struct Origin {
    scheme: &'static str,
    authority: String,
    host: String,
    destination: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Treatment {
    Rewrite,
    Keep,
    Refuse,
    Mask,
}

struct Part {
    text: String,
    treatment: Treatment,
}

#[derive(Clone)]
struct Inspector {
    firewall: Firewall,
    context: Arc<SessionContext>,
    way: Way,
    destination: String,
    request: String,
    with_model: bool,
}

enum Gathered {
    Whole(Vec<u8>),
    More(Vec<u8>, Pieces),
}

#[derive(Clone, Copy, PartialEq)]
enum Pace {
    Length,
    Lines,
    Events,
}

struct Checked {
    pieces: Pieces,
    held: Vec<u8>,
    since: Instant,
    ended: bool,
    pace: Pace,
    inspector: Inspector,
    refusal: Arc<Mutex<Option<String>>>,
}

pub fn variables(proxy_url: &str, control_host: Option<&str>, bundle: &str) -> Vec<(String, String)> {
    let direct: Vec<&str> = ["localhost", "127.0.0.1", "::1"].into_iter().chain(control_host).collect();
    let direct = direct.join(",");
    let routed = ["HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy"].map(|name| (name.to_string(), proxy_url.to_string()));
    let unrouted = ["NO_PROXY", "no_proxy"].map(|name| (name.to_string(), direct.clone()));
    let trusted = TRUST_VARIABLES.map(|name| (name.to_string(), bundle.to_string()));

    routed.into_iter().chain(unrouted).chain([("NODE_USE_ENV_PROXY".to_string(), "1".to_string())]).chain(trusted).collect()
}

impl Proxy {
    pub async fn start(firewall: Firewall, authority: Authority, http: reqwest::ClientBuilder, control_plane: &str, reachable_from_pods: bool) -> Result<Arc<Proxy>> {
        let listener = listen(firewall.dir(), reachable_from_pods).await?;
        let http = http
            .redirect(reqwest::redirect::Policy::none())
            .http1_only()
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .context("prepare the firewall's connections")?;
        let control_host = reqwest::Url::parse(control_plane).ok().and_then(|url| url.host_str().map(str::to_string));
        let proxy = Arc::new(Proxy { firewall, authority, http, control_host, port: listener.local_addr()?.port() });

        tokio::spawn(proxy.clone().accept(listener));

        Ok(proxy)
    }

    pub fn environment(&self, token: &str) -> Vec<(String, String)> {
        variables(&self.url("127.0.0.1", token), self.control_host.as_deref(), &self.authority.bundle_file().to_string_lossy())
    }

    pub fn pod_environment(&self, host: &str, bundle: &str, token: &str) -> Vec<(String, String)> {
        variables(&self.url(host, token), self.control_host.as_deref(), bundle)
    }

    pub fn certificate(&self) -> &str {
        self.authority.certificate()
    }

    fn url(&self, host: &str, token: &str) -> String {
        format!("http://{PROXY_USER}:{token}@{host}:{}", self.port)
    }

    async fn accept(self: Arc<Self>, listener: TcpListener) {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    tokio::spawn(self.clone().serve(stream));
                }
                Err(error) => {
                    tracing::warn!("the firewall could not accept a connection: {error}");
                    tokio::time::sleep(ACCEPT_RETRY).await;
                }
            }
        }
    }

    async fn serve(self: Arc<Self>, stream: TcpStream) {
        let service = service_fn(move |request| {
            let proxy = self.clone();

            async move { Ok::<Reply, Infallible>(proxy.answer(request).await) }
        });

        let _ = hyper::server::conn::http1::Builder::new().preserve_header_case(true).serve_connection(TokioIo::new(stream), service).with_upgrades().await;
    }

    async fn answer(self: Arc<Self>, request: Request<Incoming>) -> Reply {
        let Some(conversation_id) = proxy_token(request.headers()).and_then(|token| self.firewall.conversation_of(&token)) else {
            let mut refused = said(StatusCode::PROXY_AUTHENTICATION_REQUIRED, "This proxy is only for agents Mycelium started on this node.".to_string());
            refused.headers_mut().insert(header::PROXY_AUTHENTICATE, HeaderValue::from_static("Basic realm=\"Mycelium\""));

            return refused;
        };
        let Some(authority) = request.uri().authority().map(|authority| authority.to_string()) else {
            return said(StatusCode::BAD_REQUEST, "Send this request through Mycelium's firewall as a proxy request.".to_string());
        };

        if request.method() != Method::CONNECT {
            if request.uri().scheme_str() != Some("http") {
                return said(StatusCode::BAD_REQUEST, "Use CONNECT for an https:// address.".to_string());
            }

            return self.forward(conversation_id, Origin::new("http", &authority), request).await;
        }

        tokio::spawn(async move {
            if let Ok(upgraded) = hyper::upgrade::on(request).await {
                self.tunnel(conversation_id, authority, BufReader::new(TokioIo::new(upgraded))).await;
            }
        });

        Response::new(nothing())
    }

    async fn tunnel<S>(self: Arc<Self>, conversation_id: Uuid, authority: String, mut stream: BufReader<S>)
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let first = stream.fill_buf().await.ok().and_then(|bytes| bytes.first().copied());

        match first {
            None => {}
            Some(TLS_HANDSHAKE) => {
                let origin = Origin::new("https", &authority);
                let config = match self.authority.server_config(&origin.host, Utc::now()) {
                    Ok(config) => config,
                    Err(error) => {
                        tracing::warn!(conversation = %conversation_id, "the firewall could not make a certificate for {}: {error:#}", origin.host);

                        return;
                    }
                };

                match TlsAcceptor::from(config).accept(stream).await {
                    Ok(stream) => self.serve_tunnel(conversation_id, origin, stream).await,
                    Err(error) => tracing::info!(conversation = %conversation_id, "a program did not accept the firewall's certificate for {}: {error}", origin.host),
                }
            }
            Some(_) => self.serve_tunnel(conversation_id, Origin::new("http", &authority), stream).await,
        }
    }

    async fn serve_tunnel(self: Arc<Self>, conversation_id: Uuid, origin: Origin, stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static) {
        let service = service_fn(move |request| {
            let proxy = self.clone();
            let origin = origin.clone();

            async move { Ok::<Reply, Infallible>(proxy.forward(conversation_id, origin, request).await) }
        });

        let _ = hyper::server::conn::http1::Builder::new().preserve_header_case(true).serve_connection(TokioIo::new(stream), service).with_upgrades().await;
    }

    async fn forward(&self, conversation_id: Uuid, origin: Origin, mut request: Request<Incoming>) -> Reply {
        let Some(context) = self.firewall.network_context(conversation_id, &origin.host) else {
            return said(StatusCode::SERVICE_UNAVAILABLE, "Mycelium's firewall does not know this conversation. Start it again.".to_string());
        };
        let upgrading = request.headers().get(header::UPGRADE).cloned();
        let client_side = upgrading.is_some().then(|| hyper::upgrade::on(&mut request));
        let (parts, body) = request.into_parts();
        let target = parts.uri.path_and_query().map_or("/", |target| target.as_str()).to_string();
        let shown: String = format!("{} {}://{}{target}", parts.method, origin.scheme, origin.authority);
        let inspector = Inspector { firewall: self.firewall.clone(), context: Arc::new(context), way: Way::Outgoing, destination: origin.destination.clone(), request: shown, with_model: self.firewall.is_model_host(conversation_id, &origin.host) };
        let length = parts.headers.get(header::CONTENT_LENGTH).cloned();
        let encoding = text_of(&parts.headers, header::CONTENT_ENCODING);
        let is_form = text_of(&parts.headers, header::CONTENT_TYPE).is_some_and(|kind| kind.starts_with("application/x-www-form-urlencoded"));
        let pieces: Pieces = Box::pin(BodyDataStream::new(body).map(|piece| piece.map_err(BoxError::from)));
        let gathered = match origin.timed(conversation_id, "request body", gather(pieces, length.is_none().then_some(WHOLE_WAIT))).await {
            Ok(gathered) => gathered,
            Err(_) => return said(StatusCode::BAD_REQUEST, "The request ended before its body did.".to_string()),
        };

        let to_control_plane = self.control_host.as_deref() == Some(origin.host.as_str());
        let mut headers: Vec<(HeaderName, HeaderValue)> = parts
            .headers
            .iter()
            .filter(|(name, _)| !HOP_BY_HOP.contains(name) && ![header::CONTENT_LENGTH, header::ACCEPT_ENCODING, header::EXPECT].contains(name))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();

        let mut checked = vec![Part { text: origin.authority.clone(), treatment: Treatment::Keep }];
        let target_parts = encoded_parts(&target, false);
        let target_at = checked.len();
        checked.extend(target_parts.iter().map(|(_, decoded)| Part { text: decoded.clone(), treatment: Treatment::Rewrite }));
        checked.push(Part { text: target.clone(), treatment: Treatment::Keep });

        let headers_at = checked.len();
        checked.extend(headers.iter().map(|(name, value)| match to_control_plane && *name == header::AUTHORIZATION {
            true => Part { text: String::new(), treatment: Treatment::Keep },
            false => readable(value.as_bytes()),
        }));
        checked.extend(headers.iter().filter(|(name, _)| *name == header::AUTHORIZATION && !to_control_plane).filter_map(|(_, value)| basic_credentials(value)).map(|text| Part { text, treatment: Treatment::Keep }));

        let body_at = checked.len();
        let whole = match &gathered {
            Gathered::Whole(bytes) => decoded(encoding.as_deref(), bytes),
            Gathered::More(..) => None,
        };
        let body_text = match &gathered {
            Gathered::Whole(bytes) => Some(readable(whole.as_deref().unwrap_or(bytes))),
            Gathered::More(..) => None,
        };
        let (body_parts, encode): (Vec<(String, String)>, fn(&str) -> String) = match body_text.as_ref().filter(|part| part.treatment == Treatment::Rewrite) {
            Some(part) if is_form => (encoded_parts(&part.text, true), crate::config::percent_encode),
            Some(part) => (json_parts(&part.text), json_encode),
            None => (Vec::new(), json_encode),
        };
        let original_body = body_text.as_ref().map(|part| part.text.clone());

        if body_parts.is_empty() {
            checked.extend(body_text);
        } else {
            checked.extend(body_parts.iter().map(|(_, decoded)| Part { text: decoded.clone(), treatment: Treatment::Rewrite }));
            checked.extend(body_text.filter(|_| is_form).map(|part| Part { treatment: Treatment::Keep, ..part }));
        }

        let passed = match origin.timed(conversation_id, "firewall", async { inspector.inspect(&checked) }).await {
            Ok(passed) => passed,
            Err(message) => return said(StatusCode::FORBIDDEN, message),
        };

        let target = rejoined(&target_parts, &passed[target_at..], crate::config::percent_encode);

        for (index, (_, value)) in headers.iter_mut().enumerate() {
            replace_value(value, &checked[headers_at + index], &passed[headers_at + index]);
        }

        let changed_body = match body_parts.is_empty() {
            true => passed.get(body_at).filter(|text| Some(*text) != original_body.as_ref()).cloned(),
            false => Some(rejoined(&body_parts, &passed[body_at..], encode)).filter(|text| Some(text) != original_body.as_ref()),
        };
        let refusal: Arc<Mutex<Option<String>>> = Arc::default();
        let has_body = length.is_some() || parts.headers.contains_key(header::TRANSFER_ENCODING);
        let mut kept_length = None;
        let body = match (changed_body, gathered) {
            (Some(text), _) => {
                headers.retain(|(name, _)| *name != header::CONTENT_ENCODING);

                Some(reqwest::Body::from(text))
            }
            (None, Gathered::Whole(bytes)) => has_body.then(|| reqwest::Body::from(bytes)),
            (None, Gathered::More(held, pieces)) => {
                kept_length = length;
                let pace = if kept_length.is_some() { Pace::Length } else { Pace::Lines };

                Some(reqwest::Body::wrap_stream(checked_pieces(Checked::new(held, pieces, pace, inspector.clone(), refusal.clone()))))
            }
        };

        let Ok(url) = reqwest::Url::parse(&format!("{}://{}{target}", origin.scheme, origin.authority)) else {
            return said(StatusCode::BAD_REQUEST, "Mycelium's firewall could not read this address.".to_string());
        };
        let mut forwarded: HeaderMap = HeaderMap::with_capacity(headers.len() + 3);

        for (name, value) in headers {
            forwarded.append(name, value);
        }

        forwarded.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("identity"));

        if let Some(length) = kept_length {
            forwarded.insert(header::CONTENT_LENGTH, length);
        }

        if let Some(protocol) = upgrading {
            forwarded.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
            forwarded.insert(header::UPGRADE, protocol);
        }

        let mut outgoing = self.http.request(parts.method.clone(), url).headers(forwarded);

        if let Some(body) = body {
            outgoing = outgoing.body(body);
        }

        let answered = origin.timed(conversation_id, "upstream", outgoing.send()).await;
        let refused = refusal.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();

        if let Some(message) = refused {
            return said(StatusCode::FORBIDDEN, message);
        }

        let response = match answered {
            Ok(response) => response,
            Err(error) => return said(StatusCode::BAD_GATEWAY, format!("Mycelium's firewall could not reach {}: {}.", origin.destination, causes(error))),
        };
        let incoming = Inspector { way: Way::Incoming, ..inspector };

        match client_side {
            Some(client_side) if response.status() == StatusCode::SWITCHING_PROTOCOLS => switch_protocols(incoming, response, client_side),
            _ => origin.timed(conversation_id, "response body", pass_back(incoming, response, parts.method == Method::HEAD)).await,
        }
    }
}

async fn listen(dir: &Path, reachable_from_pods: bool) -> Result<TcpListener> {
    if reachable_from_pods {
        return TcpListener::bind((Ipv4Addr::UNSPECIFIED, POD_PROXY_PORT)).await.with_context(|| format!("open the firewall on port {POD_PROXY_PORT}"));
    }

    let kept = std::fs::read_to_string(dir.join(PORT_FILE)).ok().and_then(|text| text.trim().parse::<u16>().ok());
    let before = match kept {
        Some(port) => TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await.ok(),
        None => None,
    };

    if let Some(listener) = before {
        return Ok(listener);
    }

    if let Some(port) = kept {
        tracing::warn!("the firewall's port {port} is taken, so agents that are still running lose their network access until they start again");
    }

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.context("open the firewall on this node")?;
    crate::config::write_private_file(&dir.join(PORT_FILE), listener.local_addr()?.port().to_string().as_bytes())?;

    Ok(listener)
}

impl Origin {
    fn new(scheme: &'static str, authority: &str) -> Origin {
        let parsed = authority.parse::<hyper::http::uri::Authority>().ok();
        let host = parsed.as_ref().map_or(authority, |parsed| parsed.host()).to_ascii_lowercase();
        let port = parsed.as_ref().and_then(|parsed| parsed.port_u16()).filter(|port| ![80, 443].contains(port));
        let destination = port.map_or_else(|| host.clone(), |port| format!("{host}:{port}"));

        Origin { scheme, authority: authority.to_string(), host, destination }
    }

    async fn timed<T>(&self, conversation: Uuid, stage: &str, work: impl Future<Output = T>) -> T {
        let start = Instant::now();
        tokio::pin!(work);

        let result = match timeout_at(start + SLOW_STAGE, &mut work).await {
            Ok(result) => result,
            Err(_) => {
                tracing::warn!(%conversation, host = %self.host, stage, elapsed_ms = start.elapsed().as_millis() as u64, "slow proxy request still waiting");
                work.await
            }
        };

        let elapsed = start.elapsed();

        if elapsed >= SLOW_STAGE {
            tracing::warn!(%conversation, host = %self.host, stage, elapsed_ms = elapsed.as_millis() as u64, "slow proxy stage finished");
        }

        result
    }
}

impl Firewall {
    pub fn trust_provider(&self, conversation_id: Uuid, provider: Option<(&str, Option<&str>)>) {
        let host_of = |address: &str| reqwest::Url::parse(address).ok().and_then(|url| url.host_str().map(str::to_string));
        let host = provider.and_then(|(address, _)| host_of(address));

        self.change(conversation_id, |session| {
            let given = session.environment.iter().filter(|(name, _)| MODEL_ADDRESS_VARIABLES.contains(&name.as_str())).map(|(_, address)| address.clone());
            let inherited = MODEL_ADDRESS_VARIABLES.iter().filter_map(|name| std::env::var(name).ok());
            session.model_hosts = given.chain(inherited).filter_map(|address| host_of(&address)).chain(host.clone()).collect();

            let held = session.environment.iter().chain(&session.env_values);
            session.own_credentials = match (provider, host) {
                (Some((_, Some(key))), Some(host)) => held.filter(|(_, value)| value.trim() == key).map(|(name, _)| (name.clone(), host.clone())).collect(),
                _ => Vec::new(),
            };
        });
    }

    fn is_model_host(&self, conversation_id: Uuid, host: &str) -> bool {
        MODEL_HOSTS.contains(&host) || reading(&self.sessions).get(&conversation_id).is_some_and(|session| session.model_hosts.iter().any(|own| own == host))
    }

    fn network_context(&self, conversation_id: Uuid, host: &str) -> Option<SessionContext> {
        let mut context = self.context(conversation_id)?;
        let own = reading(&self.sessions).get(&conversation_id).map(|session| session.own_credentials.clone()).unwrap_or_default();
        let known = PROVIDER_CREDENTIALS.iter().map(|(name, provider)| (*name, *provider));
        let credentials: Vec<(&str, &str)> = known.chain(own.iter().map(|(name, provider)| (name.as_str(), provider.as_str()))).collect();
        let is_own = |name: &str| credentials.iter().any(|(credential, provider)| *credential == name && (host == *provider || host.strip_suffix(provider).is_some_and(|before| before.ends_with('.'))));
        context.secrets.retain(|(name, _)| !is_own(name));
        context.env_values.retain(|(name, _)| !is_own(name));

        Some(context)
    }

    fn inspect(&self, context: &SessionContext, exchange: &Exchange<'_>, with_model: bool, parts: &[Part]) -> Result<Vec<String>, String> {
        let mut engine = writing(&self.engine);
        let treatment = |part: &Part| match (with_model, exchange.way, part.treatment) {
            (false, _, own) => own,
            (true, Way::Outgoing, Treatment::Rewrite) => Treatment::Mask,
            (true, _, _) => Treatment::Keep,
        };
        let verdicts: Vec<Verdict> = parts.iter().map(|part| treated(engine.check(context, exchange.way, exchange.kind, exchange.destination, &part.text), treatment(part))).collect();
        let passed: Result<Vec<String>, String> = verdicts.iter().zip(parts).map(|(verdict, part)| mycelium_proto::firewall::apply(verdict, &part.text).map_err(|blocked| blocked.message())).collect();
        let mut reported = HashSet::new();
        let recorded_before = engine.recorded.len();

        for (verdict, part) in verdicts.iter().zip(parts) {
            for found in &verdict.matches {
                let happened = passed.is_ok() || found.action == FirewallAction::Block;

                let is_new = happened
                    && match with_model && found.action != FirewallAction::Block {
                        true => engine.recorded.insert((context.conversation_id, found.rule_id, exchange.destination.to_string())),
                        false => reported.insert((found.rule_id, found.label.clone())),
                    };

                if is_new {
                    let start = part.text.floor_char_boundary(found.range.start.saturating_sub(OVERLAP));
                    let end = part.text.ceil_char_boundary(found.range.end + OVERLAP);
                    let near = Match { range: found.range.start - start..found.range.end - start, ..found.clone() };
                    let mut event = engine.event(context, exchange, &near, &part.text[start..end]);
                    event.request = event.request.chars().take(LONGEST_REQUEST).collect();

                    let _ = self.out.send(NodeToControl::FirewallEvent(event));
                }
            }
        }

        if engine.recorded.len() > recorded_before {
            self.keep(RECORDED_FILE, &engine.recorded);
        }

        if passed.is_ok() {
            for id in verdicts.iter().flat_map(|verdict| &verdict.allowances) {
                if engine.use_allowance(*id) {
                    let _ = self.out.send(NodeToControl::AllowanceUsed { id: *id });
                }
            }
        }

        passed
    }
}

fn treated(mut verdict: Verdict, treatment: Treatment) -> Verdict {
    let (from, instead) = match treatment {
        Treatment::Rewrite => return verdict,
        Treatment::Keep => (FirewallAction::Redact, FirewallAction::Log),
        Treatment::Refuse => (FirewallAction::Redact, FirewallAction::Block),
        Treatment::Mask => (FirewallAction::Block, FirewallAction::Redact),
    };

    for found in verdict.matches.iter_mut().filter(|found| found.action == from) {
        found.action = instead;
    }

    verdict
}

impl Inspector {
    fn inspect(&self, parts: &[Part]) -> Result<Vec<String>, String> {
        let exchange = Exchange { at: Utc::now(), way: self.way, kind: EventKind::Network, destination: &self.destination, request: &self.request };

        self.firewall.inspect(&self.context, &exchange, self.with_model, parts)
    }

    fn before_a_match(&self, text: &str, cut: usize) -> usize {
        let verdict = reading(&self.firewall.engine).check(&self.context, self.way, EventKind::Network, &self.destination, text);

        verdict.matches.iter().filter(|found| found.range.start < cut && found.range.end > cut).map(|found| found.range.start).min().unwrap_or(cut)
    }
}

impl Checked {
    fn new(held: Vec<u8>, pieces: Pieces, pace: Pace, inspector: Inspector, refusal: Arc<Mutex<Option<String>>>) -> Checked {
        Checked { pieces, held, since: Instant::now(), ended: false, pace, inspector, refusal }
    }

    async fn next(&mut self) -> Option<Result<Bytes, BoxError>> {
        loop {
            if self.ended && self.held.is_empty() {
                return None;
            }

            if let Some(cut) = self.ready() {
                return Some(self.pass(cut));
            }

            let next = match self.pace == Pace::Lines && !self.held.is_empty() {
                true => timeout_at(self.since + FLUSH_AFTER, self.pieces.next()).await,
                false => Ok(self.pieces.next().await),
            };

            match next {
                Ok(Some(Ok(piece))) => {
                    if self.held.is_empty() {
                        self.since = Instant::now();
                    }

                    self.held.extend_from_slice(&piece);
                }
                Ok(Some(Err(error))) => return Some(Err(error)),
                Ok(None) => self.ended = true,
                Err(_) => {
                    let cut = self.held.iter().rposition(|byte| *byte == b'\n').map_or(self.held.len(), |at| at + 1);

                    return Some(self.pass(cut));
                }
            }
        }
    }

    fn ready(&self) -> Option<usize> {
        if self.ended {
            return Some(self.held.len());
        }

        if self.held.len() >= WINDOW {
            return Some(self.held.len() - OVERLAP);
        }

        if self.pace != Pace::Events {
            return None;
        }

        let ends = [&b"\n\n"[..], &b"\r\n\r\n"[..]].map(|end| self.held.windows(end.len()).rposition(|bytes| bytes == end).map(|at| at + end.len()));

        ends.into_iter().flatten().max()
    }

    fn pass(&mut self, wanted: usize) -> Result<Bytes, BoxError> {
        let mut cut = wanted;

        if cut < self.held.len() {
            cut = self.inspector.before_a_match(&readable(&self.held).text, cut);
        }

        if !self.ended
            && let Err(error) = std::str::from_utf8(&self.held[..cut])
            && error.error_len().is_none()
        {
            cut = error.valid_up_to();
        }

        if cut == 0 {
            cut = self.held.len();
        }

        let piece: Vec<u8> = self.held.drain(..cut).collect();
        self.since = Instant::now();

        let mut part = readable(&piece);

        if part.treatment == Treatment::Rewrite && self.pace == Pace::Length {
            part.treatment = Treatment::Refuse;
        }

        let parts = [part];

        match self.inspector.inspect(&parts) {
            Ok(passed) if parts[0].treatment == Treatment::Rewrite && passed[0] != parts[0].text => Ok(Bytes::from(passed[0].clone())),
            Ok(_) => Ok(Bytes::from(piece)),
            Err(message) => {
                *self.refusal.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(message.clone());

                Err(message.into())
            }
        }
    }
}

fn checked_pieces(checked: Checked) -> Pieces {
    Box::pin(futures_util::stream::unfold(Some(checked), |checked| async move {
        let mut checked = checked?;
        let piece = checked.next().await?;
        let after = piece.is_ok().then_some(checked);

        Some((piece, after))
    }))
}

async fn gather(mut pieces: Pieces, wait: Option<Duration>) -> Result<Gathered, BoxError> {
    let deadline = wait.map(|wait| Instant::now() + wait);
    let mut held = Vec::new();

    loop {
        if held.len() > LARGEST_WHOLE {
            return Ok(Gathered::More(held, pieces));
        }

        let next = match deadline {
            Some(deadline) => timeout_at(deadline, pieces.next()).await,
            None => Ok(pieces.next().await),
        };

        match next {
            Ok(Some(piece)) => held.extend_from_slice(&piece?),
            Ok(None) => return Ok(Gathered::Whole(held)),
            Err(_) => return Ok(Gathered::More(held, pieces)),
        }
    }
}

async fn pass_back(inspector: Inspector, response: reqwest::Response, bodiless: bool) -> Reply {
    let status = response.status();
    let mut headers = response.headers().clone();
    let length = headers.get(header::CONTENT_LENGTH).cloned();

    if let Err(message) = check_headers(&inspector, &mut headers) {
        return said(StatusCode::FORBIDDEN, message);
    }

    if bodiless || status.is_informational() || [StatusCode::NO_CONTENT, StatusCode::NOT_MODIFIED].contains(&status) {
        if let Some(length) = length {
            headers.insert(header::CONTENT_LENGTH, length);
        }

        return with_headers(status, headers, nothing());
    }

    let encoding = text_of(&headers, header::CONTENT_ENCODING);
    let streams_events = text_of(&headers, header::CONTENT_TYPE).is_some_and(|kind| kind.starts_with("text/event-stream"));
    let pieces: Pieces = Box::pin(response.bytes_stream().map(|piece| piece.map_err(BoxError::from)));
    let gathered = match streams_events {
        true => Ok(Gathered::More(Vec::new(), pieces)),
        false => gather(pieces, length.is_none().then_some(WHOLE_WAIT)).await,
    };

    match gathered {
        Err(_) => said(StatusCode::BAD_GATEWAY, format!("{} closed the connection before the whole answer arrived.", inspector.destination)),
        Ok(Gathered::Whole(bytes)) => {
            let plain = decoded(encoding.as_deref(), &bytes);
            let parts = [readable(plain.as_deref().unwrap_or(&bytes))];

            match inspector.inspect(&parts) {
                Err(message) => said(StatusCode::FORBIDDEN, message),
                Ok(passed) if parts[0].treatment == Treatment::Rewrite && passed[0] != parts[0].text => {
                    headers.remove(header::CONTENT_ENCODING);

                    with_headers(status, headers, whole(Bytes::from(passed[0].clone())))
                }
                Ok(_) => with_headers(status, headers, whole(Bytes::from(bytes))),
            }
        }
        Ok(Gathered::More(held, pieces)) => {
            let pace = match (streams_events, length) {
                (true, _) => Pace::Events,
                (false, Some(length)) => {
                    headers.insert(header::CONTENT_LENGTH, length);

                    Pace::Length
                }
                (false, None) => Pace::Lines,
            };
            let checked = checked_pieces(Checked::new(held, pieces, pace, inspector, Arc::default()));

            with_headers(status, headers, StreamBody::new(checked.map(|piece| piece.map(Frame::data))).boxed_unsync())
        }
    }
}

fn switch_protocols(inspector: Inspector, response: reqwest::Response, client_side: hyper::upgrade::OnUpgrade) -> Reply {
    let mut headers = response.headers().clone();
    let protocol = headers.get(header::UPGRADE).cloned();

    if let Err(message) = check_headers(&inspector, &mut headers) {
        return said(StatusCode::FORBIDDEN, message);
    }

    headers.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));

    if let Some(protocol) = protocol {
        headers.insert(header::UPGRADE, protocol);
    }

    tokio::spawn(async move {
        let (Ok(client_side), Ok(mut server_side)) = (client_side.await, response.upgrade().await) else {
            return;
        };

        let _ = tokio::io::copy_bidirectional(&mut TokioIo::new(client_side), &mut server_side).await;
    });

    with_headers(StatusCode::SWITCHING_PROTOCOLS, headers, nothing())
}

fn check_headers(inspector: &Inspector, headers: &mut HeaderMap) -> Result<(), String> {
    let mut kept: Vec<(HeaderName, HeaderValue)> = headers.iter().filter(|(name, _)| !HOP_BY_HOP.contains(name) && **name != header::CONTENT_LENGTH).map(|(name, value)| (name.clone(), value.clone())).collect();
    let parts: Vec<Part> = kept.iter().map(|(_, value)| readable(value.as_bytes())).collect();
    let passed = inspector.inspect(&parts)?;

    headers.clear();

    for (index, (name, mut value)) in kept.drain(..).enumerate() {
        replace_value(&mut value, &parts[index], &passed[index]);
        headers.append(name, value);
    }

    Ok(())
}

fn replace_value(value: &mut HeaderValue, before: &Part, after: &str) {
    if before.treatment == Treatment::Rewrite
        && before.text != after
        && let Ok(changed) = HeaderValue::from_bytes(after.as_bytes())
    {
        *value = changed;
    }
}

fn readable(bytes: &[u8]) -> Part {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Part { text: text.to_string(), treatment: Treatment::Rewrite };
    }

    let mut text = String::with_capacity(bytes.len());

    for chunk in bytes.utf8_chunks() {
        text.push_str(chunk.valid());
        text.extend(chunk.invalid().iter().map(|_| '\u{1a}'));
    }

    Part { text, treatment: Treatment::Keep }
}

fn encoded_parts(text: &str, form: bool) -> Vec<(String, String)> {
    let mut in_query = form;

    text.split_inclusive(['/', '?', '&', '='])
        .flat_map(|piece| {
            let body = piece.trim_end_matches(['/', '?', '&', '=']);
            let delimiter = &piece[body.len()..];
            let decoded = percent_decoded(body, in_query).unwrap_or_else(|| body.to_string());
            in_query |= delimiter == "?";

            [(body.to_string(), decoded), (delimiter.to_string(), String::new())]
        })
        .filter(|(raw, _)| !raw.is_empty())
        .collect()
}

fn json_parts(text: &str) -> Vec<(String, String)> {
    if serde_json::from_str::<serde_json::Value>(text).is_err() {
        return Vec::new();
    }

    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut gap = 0;
    let mut at = 0;

    while at < bytes.len() {
        if bytes[at] != b'"' {
            at += 1;
            continue;
        }

        let open = at;
        at += 1;

        while bytes[at] != b'"' {
            at += if bytes[at] == b'\\' { 2 } else { 1 };
        }

        at += 1;
        let literal = &text[open..at];
        parts.push((text[gap..open].to_string(), text[gap..open].to_string()));
        parts.push((literal.to_string(), serde_json::from_str::<String>(literal).unwrap_or_default()));
        gap = at;
    }

    parts.push((text[gap..].to_string(), text[gap..].to_string()));
    parts.retain(|(raw, _)| !raw.is_empty());

    parts
}

fn json_encode(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

fn rejoined(parts: &[(String, String)], passed: &[String], encode: fn(&str) -> String) -> String {
    parts.iter().zip(passed).map(|((raw, decoded), after)| if decoded == after { raw.clone() } else { encode(after) }).collect()
}

fn percent_decoded(text: &str, plus_is_space: bool) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;

    while at < bytes.len() {
        let escaped = (bytes[at] == b'%').then(|| text.get(at + 1..at + 3)).flatten().and_then(|digits| u8::from_str_radix(digits, 16).ok());

        match escaped {
            Some(byte) => {
                decoded.push(byte);
                at += 3;
            }
            None => {
                decoded.push(if bytes[at] == b'+' && plus_is_space { b' ' } else { bytes[at] });
                at += 1;
            }
        }
    }

    String::from_utf8(decoded).ok()
}

fn decoded(encoding: Option<&str>, bytes: &[u8]) -> Option<Vec<u8>> {
    let reader: Box<dyn std::io::Read + '_> = match encoding?.trim().to_ascii_lowercase().as_str() {
        "gzip" | "x-gzip" => Box::new(flate2::read::MultiGzDecoder::new(bytes)),
        "deflate" => Box::new(flate2::read::ZlibDecoder::new(bytes)),
        "zstd" => Box::new(ruzstd::decoding::StreamingDecoder::new(bytes).ok()?),
        _ => return None,
    };
    let mut plain = Vec::new();
    reader.take(LARGEST_DECODED).read_to_end(&mut plain).ok()?;

    ((plain.len() as u64) < LARGEST_DECODED).then_some(plain)
}

fn proxy_token(headers: &HeaderMap) -> Option<String> {
    let credentials = basic_credentials(headers.get(header::PROXY_AUTHORIZATION)?)?;

    credentials.split_once(':').map(|(_, token)| token.to_string())
}

fn basic_credentials(value: &HeaderValue) -> Option<String> {
    let (scheme, encoded) = value.to_str().ok()?.split_once(' ')?;
    let decoded = scheme.eq_ignore_ascii_case("basic").then(|| STANDARD.decode(encoded.trim()).ok()).flatten()?;

    String::from_utf8(decoded).ok()
}

fn text_of(headers: &HeaderMap, name: HeaderName) -> Option<String> {
    headers.get(name)?.to_str().ok().map(str::to_string)
}

fn causes(error: reqwest::Error) -> String {
    let error = anyhow::Error::from(error.without_url());

    error.chain().last().map(|cause| cause.to_string()).unwrap_or_default()
}

fn nothing() -> UnsyncBoxBody<Bytes, BoxError> {
    whole(Bytes::new())
}

fn whole(bytes: Bytes) -> UnsyncBoxBody<Bytes, BoxError> {
    Full::new(bytes).map_err(|never| match never {}).boxed_unsync()
}

fn with_headers(status: StatusCode, headers: HeaderMap, body: UnsyncBoxBody<Bytes, BoxError>) -> Reply {
    let mut reply = Response::new(body);
    *reply.status_mut() = status;
    *reply.headers_mut() = headers;

    reply
}

fn said(status: StatusCode, message: String) -> Reply {
    let headers = HeaderMap::from_iter([(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"))]);

    with_headers(status, headers, whole(Bytes::from(message)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mycelium_proto::firewall::{Allowance, FirewallEvent, FirewallRule, MASK, RuleKind, RuleScope, RuleSet};
    use std::io::Write as _;
    use tokio::sync::mpsc;

    const SECRET: &str = "ghp_0123456789abcdef";
    const CONVERSATION: Uuid = Uuid::from_u128(1);
    const OWNER: Uuid = Uuid::from_u128(2);
    const HOST: &str = "atlas.example.com";
    const MODEL_HOST: &str = "models.example.org";
    const CONTROL_HOST: &str = "mycelium.example.com";

    #[derive(Clone, Default)]
    struct Answer {
        kind: &'static str,
        body: &'static str,
    }

    struct Received {
        target: String,
        body: String,
    }

    struct Setup {
        proxy: Arc<Proxy>,
        client: reqwest::Client,
        events: mpsc::UnboundedReceiver<NodeToControl>,
        received: Arc<Mutex<Vec<Received>>>,
        address: String,
        proxy_address: String,
        folders: [tempfile::TempDir; 2],
    }

    fn rule(kind: RuleKind, way: Way, action: FirewallAction, pattern: Option<&str>) -> FirewallRule {
        FirewallRule { id: Uuid::new_v4(), kind, name: "Agent secrets".into(), way, network_action: action, mcp_action: FirewallAction::Log, patterns: pattern.into_iter().map(String::from).collect(), scope: RuleScope::All, enabled: true, never_masked: Vec::new(), not_applied_to: Vec::new() }
    }

    async fn setup(scheme: &str, rules: Vec<FirewallRule>, allowances: Vec<Allowance>, answer: Answer) -> Setup {
        let folders = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let site = Authority::open(folders[1].path(), None).unwrap();
        let tls = (scheme == "https").then(|| TlsAcceptor::from(site.server_config(HOST, Utc::now()).unwrap()));
        let received: Arc<Mutex<Vec<Received>>> = Arc::default();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(serve_site(listener, tls, received.clone(), answer));

        let (out, events) = mpsc::unbounded_channel();
        let firewall = Firewall::open(folders[0].path(), out);
        firewall.update(OWNER, RuleSet { rules, mycelium_key_prefixes: vec!["myc_session_".into()], control_host: Some(CONTROL_HOST.into()), allowances });
        firewall.set_agent(CONVERSATION, OWNER, None, None, vec!["HUB_SECRET".into(), "ANTHROPIC_API_KEY".into()]);
        let token = firewall.start_session(CONVERSATION, vec![("HUB_SECRET".into(), SECRET.into())], None);

        let trusted = reqwest::Certificate::from_pem(site.certificate().as_bytes()).unwrap();
        let http = reqwest::Client::builder().no_proxy().tls_certs_only([trusted]);
        let http = [HOST, MODEL_HOST, "api.anthropic.com", "api.github.com", "api.telegram.org", "example.org", CONTROL_HOST].into_iter().fold(http, |http, host| http.resolve(host, (Ipv4Addr::LOCALHOST, port).into()));
        let authority = Authority::open(folders[0].path(), None).unwrap();
        let proxy = Proxy::start(firewall, authority, http, &format!("https://{CONTROL_HOST}"), false).await.unwrap();
        let proxy_address = proxy.url("127.0.0.1", &token);
        let through = reqwest::Proxy::all(&proxy_address).unwrap();
        let node = reqwest::Certificate::from_pem(proxy.certificate().as_bytes()).unwrap();
        let client = reqwest::Client::builder().proxy(through).tls_certs_only([node]).build().unwrap();

        Setup { proxy, client, events, received, address: format!("{scheme}://{HOST}:{port}"), proxy_address, folders }
    }

    async fn serve_site(listener: TcpListener, tls: Option<TlsAcceptor>, received: Arc<Mutex<Vec<Received>>>, answer: Answer) {
        while let Ok((stream, _)) = listener.accept().await {
            let received = received.clone();
            let answer = answer.clone();
            let service = service_fn(move |request: Request<Incoming>| {
                let received = received.clone();
                let answer = answer.clone();

                async move {
                    let target = request.uri().to_string();
                    let body = request.into_body().collect().await.unwrap().to_bytes();
                    received.lock().unwrap().push(Received { target, body: String::from_utf8_lossy(&body).into_owned() });

                    let mut reply = Response::new(Full::new(Bytes::from(answer.body)));
                    reply.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(answer.kind));

                    Ok::<_, Infallible>(reply)
                }
            });
            let tls = tls.clone();

            tokio::spawn(async move {
                let http = hyper::server::conn::http1::Builder::new();

                match tls {
                    Some(tls) => {
                        let _ = http.serve_connection(TokioIo::new(tls.accept(stream).await.unwrap()), service).await;
                    }
                    None => {
                        let _ = http.serve_connection(TokioIo::new(stream), service).await;
                    }
                }
            });
        }
    }

    fn plain() -> Answer {
        Answer { kind: "text/plain", body: "thanks" }
    }

    fn block_secrets() -> FirewallRule {
        rule(RuleKind::AgentSecrets, Way::Outgoing, FirewallAction::Block, None)
    }

    fn automatic(rule: &FirewallRule, variable: &str, host: &str) -> Allowance {
        Allowance { id: Uuid::new_v4(), rule_id: rule.id, assistant_id: None, conversation_id: Some(CONVERSATION), destination: Some(host.into()), variable: Some(variable.into()), once: false, automatic: true }
    }

    impl Setup {
        fn give(&mut self, variable: &str, value: &str) {
            self.proxy.firewall.set_agent(CONVERSATION, OWNER, None, None, vec![variable.into()]);
            self.proxy.firewall.add_environment(CONVERSATION, &[(variable.into(), value.into())]);
            assert!(matches!(self.events.try_recv(), Ok(NodeToControl::FirewallKnownSecrets { .. })));
        }

        fn event(&mut self) -> FirewallEvent {
            match self.events.try_recv() {
                Ok(NodeToControl::FirewallEvent(event)) => event,
                other => panic!("expected a firewall event, got {other:?}"),
            }
        }
    }

    fn leaks(stored: &str) -> bool {
        SECRET.as_bytes().windows(4).any(|part| stored.contains(std::str::from_utf8(part).unwrap()))
    }

    #[tokio::test]
    async fn a_slow_upstream_is_identified_without_logging_the_request_or_interrupting_it() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let setup = setup("http", vec![], vec![], plain()).await;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let log = tempfile::NamedTempFile::new().unwrap();
        let subscriber = tracing_subscriber::fmt().without_time().with_ansi(false).with_writer(log.reopen().unwrap()).finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let request = setup.client.post(format!("http://{HOST}:{port}/private-path?key=private-query")).body("private-body").send();
        let server = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();

            while !bytes.ends_with(b"private-body") {
                assert_ne!(stream.read_buf(&mut bytes).await.unwrap(), 0);
            }

            tokio::time::pause();
            tokio::time::advance(Duration::from_secs(31)).await;
            tokio::task::yield_now().await;
            tokio::time::resume();
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await.unwrap();
        };

        let (answer, ()) = tokio::join!(request, server);
        assert_eq!(answer.unwrap().text().await.unwrap(), "ok");
        let report = std::fs::read_to_string(log.path()).unwrap();

        assert!(report.contains(HOST));
        assert!(report.contains("upstream"));
        assert!(report.contains("elapsed_ms"));
        assert!(!report.contains("private-"));
    }

    #[tokio::test]
    async fn a_request_carrying_an_agent_secret_is_refused_and_its_event_holds_none_of_the_secret() {
        let basic = format!("Basic {}", STANDARD.encode(format!("orion:{SECRET}")));

        for (path, name, value, body) in [("/".to_string(), "x-note", "hello", SECRET.to_string()), (format!("/bot{SECRET}/send?q=1"), "x-note", "hello", String::new()), ("/".to_string(), "x-key", SECRET, String::new()), ("/".to_string(), "authorization", basic.as_str(), String::new())] {
            let mut setup = setup("http", vec![block_secrets()], vec![], plain()).await;
            let answer = setup.client.post(format!("{}{path}", setup.address)).header(name, value).body(body).send().await.unwrap();

            assert_eq!(answer.status(), StatusCode::FORBIDDEN, "{path} {name}");
            assert_eq!(answer.text().await.unwrap(), "Mycelium's firewall held back this call: Agent secrets.");
            assert!(setup.received.lock().unwrap().is_empty());

            let event = setup.event();
            assert_eq!((event.label.as_str(), event.action, event.way), ("Secret HUB_SECRET", FirewallAction::Block, Way::Outgoing));
            assert!([&event.label, &event.request, &event.excerpt, &event.destination].iter().all(|stored| !leaks(stored)), "{event:?}");
        }
    }

    #[tokio::test]
    async fn redact_replaces_only_the_match_in_the_body_and_the_address() {
        let mut setup = setup("http", vec![rule(RuleKind::Emails, Way::Outgoing, FirewallAction::Redact, None)], vec![], plain()).await;
        let answer = setup.client.post(format!("{}/people?to=willow%40example.org&page=a%20b", setup.address)).body("write to willow@example.org, then stop").send().await.unwrap();

        assert_eq!(answer.text().await.unwrap(), "thanks");
        let received = setup.received.lock().unwrap().pop().unwrap();
        assert_eq!(received.body, format!("write to {MASK}, then stop"));
        assert_eq!(received.target, format!("/people?to={}&page=a%20b", "%E2%80%A2".repeat(12)));
        assert_eq!(setup.event().action, FirewallAction::Redact);
    }

    #[tokio::test]
    async fn an_email_reaches_a_model_host_masked_and_is_logged_once() {
        for host in [MODEL_HOST, "api.anthropic.com"] {
            let mut setup = setup("http", vec![rule(RuleKind::Emails, Way::Outgoing, FirewallAction::Redact, None)], vec![], plain()).await;
            setup.proxy.firewall.trust_provider(CONVERSATION, Some(("https://models.example.org/v1", None)));
            let body = "{\"messages\": [\"write to willow@example.org\"]}";
            let model = setup.address.replace(HOST, host);

            for _ in 0..2 {
                setup.client.post(&model).body(body).send().await.unwrap();
                assert_eq!(setup.received.lock().unwrap().pop().unwrap().body, format!("{{\"messages\": [\"write to {MASK}\"]}}"));
            }

            let event = setup.event();
            assert_eq!(event.action, FirewallAction::Redact);
            assert!(event.destination.starts_with(host));
            assert!(setup.events.try_recv().is_err());

            setup.client.post(&setup.address).body(body).send().await.unwrap();

            assert_eq!(setup.received.lock().unwrap().pop().unwrap().body, format!("{{\"messages\": [\"write to {MASK}\"]}}"));
            assert_eq!(setup.event().action, FirewallAction::Redact);
        }
    }

    #[tokio::test]
    async fn an_email_after_an_escaped_line_break_arrives_masked_in_valid_json() {
        for host in ["api.anthropic.com", HOST] {
            let setup = setup("http", vec![rule(RuleKind::Emails, Way::Outgoing, FirewallAction::Redact, None)], vec![], plain()).await;
            let body = "{\"messages\": [\"line one\\nsam@example.org\"], \"system\": \"keep\\tthis\"}";

            setup.client.post(setup.address.replace(HOST, host)).body(body).send().await.unwrap();

            let received = setup.received.lock().unwrap().pop().unwrap().body;
            let sent: serde_json::Value = serde_json::from_str(&received).unwrap();
            assert_eq!(sent["messages"][0], format!("line one\n{MASK}"));
            assert_eq!(sent["system"], "keep\tthis");
        }
    }

    #[tokio::test]
    async fn an_email_the_rule_never_masks_reaches_the_model_unmasked() {
        let emails = FirewallRule { never_masked: vec!["noreply@anthropic.com".into()], ..rule(RuleKind::Emails, Way::Outgoing, FirewallAction::Redact, None) };
        let setup = setup("http", vec![emails], vec![], plain()).await;
        let body = "{\"system\": \"Co-Authored-By: Claude <noreply@anthropic.com>\", \"messages\": [\"ask sam@example.org\"]}";

        setup.client.post(setup.address.replace(HOST, "api.anthropic.com")).body(body).send().await.unwrap();

        let received = setup.received.lock().unwrap().pop().unwrap().body;
        let sent: serde_json::Value = serde_json::from_str(&received).unwrap();
        assert_eq!(sent["system"], "Co-Authored-By: Claude <noreply@anthropic.com>");
        assert_eq!(sent["messages"][0], format!("ask {MASK}"));
    }

    #[tokio::test]
    async fn a_request_to_a_host_the_rule_is_not_applied_to_is_untouched() {
        let emails = FirewallRule { not_applied_to: vec!["example.org".into()], ..rule(RuleKind::Emails, Way::Outgoing, FirewallAction::Redact, None) };
        let setup = setup("http", vec![emails], vec![], plain()).await;
        let body = "{\"email\": \"sam@example.org\"}";

        setup.client.post(setup.address.replace(HOST, "example.org")).body(body).send().await.unwrap();

        assert_eq!(setup.received.lock().unwrap().pop().unwrap().body, body);
    }

    #[tokio::test]
    async fn a_model_host_is_logged_once_even_after_the_node_restarts() {
        let mut setup = setup("http", vec![rule(RuleKind::Emails, Way::Outgoing, FirewallAction::Log, None)], vec![], plain()).await;
        setup.client.post(setup.address.replace(HOST, "api.anthropic.com")).body("willow@example.org").send().await.unwrap();
        let first = setup.event();

        let (out, _events) = mpsc::unbounded_channel();
        let restarted = Firewall::open(setup.folders[0].path(), out);

        assert!(reading(&restarted.engine).recorded.contains(&(CONVERSATION, first.rule_id, first.destination)));
    }

    #[tokio::test]
    async fn a_model_answer_is_passed_on_unchanged() {
        let events = Answer { kind: "text/event-stream", body: "data: one\n\ndata: internal-only two\n\n" };
        let setup = setup("http", vec![rule(RuleKind::Custom, Way::Incoming, FirewallAction::Redact, Some("internal-only"))], vec![], events.clone()).await;
        let answer = setup.client.get(setup.address.replace(HOST, "api.anthropic.com")).send().await.unwrap();

        assert_eq!(answer.text().await.unwrap(), events.body);
    }

    #[tokio::test]
    async fn a_secret_on_its_way_to_a_model_host_arrives_masked_and_is_logged_once() {
        let mut setup = setup("http", vec![block_secrets()], vec![], plain()).await;
        let model = setup.address.replace(HOST, "api.anthropic.com");
        let first = format!("{{\"messages\": [\"use {SECRET}\"]}}");
        let later = format!("{{\"messages\": [\"use {SECRET}\", \"done\", \"next\"]}}");

        for body in [&first, &later] {
            let answer = setup.client.post(&model).body(body.clone()).send().await.unwrap();

            assert_eq!(answer.status(), StatusCode::OK);
            assert_eq!(setup.received.lock().unwrap().pop().unwrap().body, body.replace(SECRET, MASK));
        }

        let event = setup.event();
        assert_eq!(event.action, FirewallAction::Redact);
        assert!(event.destination.starts_with("api.anthropic.com"));
        assert!(setup.events.try_recv().is_err());
    }

    #[tokio::test]
    async fn an_https_request_is_opened_and_checked() {
        let mut setup = setup("https", vec![block_secrets()], vec![], plain()).await;
        let clean = setup.client.post(format!("{}/notes", setup.address)).body("hello").send().await.unwrap();

        assert_eq!(clean.text().await.unwrap(), "thanks");
        assert_eq!(setup.received.lock().unwrap().pop().unwrap().body, "hello");

        let held = setup.client.post(format!("{}/notes", setup.address)).body(format!("{{\"key\":\"{SECRET}\"}}")).send().await.unwrap();

        assert_eq!(held.status(), StatusCode::FORBIDDEN);
        assert!(setup.received.lock().unwrap().is_empty());
        assert!(setup.event().destination.starts_with(HOST));
    }

    #[tokio::test]
    async fn an_openssl_client_trusts_the_certificate_the_proxy_presents() {
        let setup = setup("https", vec![block_secrets()], vec![], plain()).await;
        let authority = setup.folders[0].path().join("authority.pem");
        std::fs::write(&authority, setup.proxy.certificate()).unwrap();

        let curl = tokio::process::Command::new("curl").args(["-sS", "--proxy", &setup.proxy_address, "--cacert"]).arg(&authority).arg(format!("{}/notes", setup.address)).output().await.unwrap();

        assert_eq!(String::from_utf8_lossy(&curl.stderr), "");
        assert_eq!(String::from_utf8_lossy(&curl.stdout), "thanks");
    }

    #[tokio::test]
    async fn a_compressed_body_is_read_before_it_is_sent() {
        let setup = setup("http", vec![block_secrets()], vec![], plain()).await;
        let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        packed.write_all(SECRET.as_bytes()).unwrap();
        let answer = setup.client.post(&setup.address).header("content-encoding", "gzip").body(packed.finish().unwrap()).send().await.unwrap();

        assert_eq!(answer.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn a_keyword_in_an_answer_is_filtered_before_the_agent_sees_it() {
        let blocked = setup("http", vec![rule(RuleKind::Custom, Way::Incoming, FirewallAction::Block, Some("internal-only"))], vec![], Answer { kind: "text/plain", body: "this is internal-only" }).await;
        let answer = blocked.client.get(&blocked.address).send().await.unwrap();

        assert_eq!(answer.status(), StatusCode::FORBIDDEN);
        assert!(!answer.text().await.unwrap().contains("internal-only"));

        let events = Answer { kind: "text/event-stream", body: "data: one\n\ndata: internal-only two\n\ndata: three\n\n" };
        let streamed = setup("http", vec![rule(RuleKind::Custom, Way::Incoming, FirewallAction::Redact, Some("internal-only"))], vec![], events).await;
        let text = streamed.client.get(&streamed.address).send().await.unwrap().text().await.unwrap();

        assert_eq!(text, format!("data: one\n\ndata: {MASK} two\n\ndata: three\n\n"));
    }

    #[tokio::test]
    async fn log_forwards_the_request_unchanged() {
        let mut setup = setup("http", vec![rule(RuleKind::Custom, Way::Outgoing, FirewallAction::Log, Some("orion"))], vec![], plain()).await;
        setup.client.post(&setup.address).body("about orion").send().await.unwrap();

        assert_eq!(setup.received.lock().unwrap().pop().unwrap().body, "about orion");
        assert_eq!(setup.event().label, "Custom string");
    }

    #[tokio::test]
    async fn allow_once_lets_exactly_one_request_through_however_many_parts_match() {
        let held = block_secrets();
        let once = Allowance { id: Uuid::new_v4(), rule_id: held.id, assistant_id: None, conversation_id: Some(CONVERSATION), destination: None, variable: None, once: true, automatic: false };
        let mut setup = setup("http", vec![held], vec![once.clone()], plain()).await;
        let send = || setup.client.post(&setup.address).header("x-key", SECRET).body(SECRET).send();

        assert_eq!(send().await.unwrap().status(), StatusCode::OK);
        assert_eq!(send().await.unwrap().status(), StatusCode::FORBIDDEN);
        assert_eq!(setup.events.try_recv().unwrap(), NodeToControl::AllowanceUsed { id: once.id });
    }

    #[tokio::test]
    async fn a_known_secret_reaches_its_own_service_and_no_other_host() {
        let held = block_secrets();
        let mut setup = setup("http", vec![held.clone()], vec![automatic(&held, "GITHUB_TOKEN", "api.github.com")], plain()).await;
        setup.give("GITHUB_TOKEN", "ghp_fedcba9876543210");
        let send = |host: &str| setup.client.post(format!("http://{host}/user")).header("authorization", "Bearer ghp_fedcba9876543210").send();

        assert_eq!(send("api.github.com").await.unwrap().status(), StatusCode::OK);
        assert_eq!(send("example.org").await.unwrap().status(), StatusCode::FORBIDDEN);
        assert_eq!(setup.received.lock().unwrap().len(), 1);

        let event = setup.event();
        assert_eq!((event.variable.as_deref(), event.destination.as_str()), (Some("GITHUB_TOKEN"), "example.org"));
        assert!(setup.events.try_recv().is_err());
    }

    #[tokio::test]
    async fn another_secret_does_not_travel_with_the_one_a_service_knows() {
        let held = block_secrets();
        let mut setup = setup("http", vec![held.clone()], vec![automatic(&held, "GITHUB_TOKEN", "api.github.com")], plain()).await;
        setup.give("GITHUB_TOKEN", "ghp_fedcba9876543210");
        let answer = setup.client.post("http://api.github.com/user").header("authorization", "Bearer ghp_fedcba9876543210").body(SECRET).send().await.unwrap();

        assert_eq!(answer.status(), StatusCode::FORBIDDEN);
        assert!(setup.received.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_bot_token_in_the_address_reaches_its_own_service_and_no_other_host() {
        let held = block_secrets();
        let mut setup = setup("http", vec![held.clone()], vec![automatic(&held, "TELEGRAM_BOT_TOKEN", "api.telegram.org")], plain()).await;
        setup.give("TELEGRAM_BOT_TOKEN", "123456:placeholder-bot-token");
        let send = |host: &str| setup.client.get(format!("http://{host}/bot123456:placeholder-bot-token/getMe")).send();

        assert_eq!(send("api.telegram.org").await.unwrap().status(), StatusCode::OK);
        assert_eq!(setup.received.lock().unwrap().pop().unwrap().target, "/bot123456:placeholder-bot-token/getMe");
        assert_eq!(send("example.org").await.unwrap().status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn a_mycelium_api_key_reaches_the_control_plane_and_no_other_host() {
        let setup = setup("http", vec![rule(RuleKind::MyceliumKeys, Way::Outgoing, FirewallAction::Block, None)], vec![], plain()).await;
        let send = |host: &str| setup.client.post(format!("http://{host}/api/v1/me")).header("x-api-key", "myc_session_0123456789abcdef0123456789abcdef").send();

        assert_eq!(send(CONTROL_HOST).await.unwrap().status(), StatusCode::OK);
        assert_eq!(send("example.org").await.unwrap().status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn a_program_without_a_sessions_token_cannot_use_the_proxy() {
        let setup = setup("http", vec![], vec![], plain()).await;
        let through = reqwest::Proxy::all(setup.proxy.url("127.0.0.1", "made-up")).unwrap();
        let stranger = reqwest::Client::builder().proxy(through).build().unwrap();

        assert_eq!(stranger.get(&setup.address).send().await.unwrap().status(), StatusCode::PROXY_AUTHENTICATION_REQUIRED);
        assert!(setup.received.lock().unwrap().is_empty());
    }

    #[test]
    fn a_server_whose_certificate_the_node_does_not_trust_answers_502_and_is_not_reported_as_an_error() {
        use tracing_subscriber::layer::SubscriberExt;
        use tracing_subscriber::util::SubscriberInitExt;

        let reported = sentry::test::with_captured_events(|| {
            let _reporting = tracing_subscriber::registry().with(mycelium_reporting::errors()).set_default();

            tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
                let setup = setup("https", vec![], vec![], plain()).await;
                let folder = tempfile::tempdir().unwrap();
                let port = setup.address.rsplit(':').next().unwrap().parse().unwrap();
                let http = reqwest::Client::builder().no_proxy().resolve(HOST, (Ipv4Addr::LOCALHOST, port).into());
                let firewall = setup.proxy.firewall.clone();
                let token = firewall.start_session(CONVERSATION, vec![], None);
                let proxy = Proxy::start(firewall, Authority::open(folder.path(), None).unwrap(), http, &format!("https://{CONTROL_HOST}"), false).await.unwrap();
                let through = reqwest::Proxy::all(proxy.url("127.0.0.1", &token)).unwrap();
                let node = reqwest::Certificate::from_pem(proxy.certificate().as_bytes()).unwrap();
                let client = reqwest::Client::builder().proxy(through).tls_certs_only([node]).build().unwrap();
                let answer = client.get(&setup.address).send().await.unwrap();

                assert_eq!(answer.status(), StatusCode::BAD_GATEWAY);
                assert!(answer.text().await.unwrap().contains("UnknownIssuer"));
                assert!(setup.received.lock().unwrap().is_empty());

                tracing::error!("the firewall relay stopped");
            });
        });
        let reported: Vec<String> = reported.into_iter().map(|event| event.message.unwrap_or_default()).collect();

        assert_eq!(reported, ["the firewall relay stopped"]);
    }

    #[tokio::test]
    async fn the_agents_own_sign_in_reaches_its_provider_and_nobody_else() {
        let setup = setup("http", vec![], vec![], plain()).await;
        let firewall = &setup.proxy.firewall;
        firewall.start_session(CONVERSATION, vec![("ANTHROPIC_API_KEY".into(), "sk-placeholder".into()), ("HUB_SECRET".into(), SECRET.into())], None);
        let names = |host: &str| firewall.network_context(CONVERSATION, host).unwrap().secrets.into_iter().map(|(name, _)| name).collect::<Vec<_>>();

        assert_eq!(names("api.anthropic.com"), ["HUB_SECRET"]);
        assert_eq!(names("anthropic.com.example.org"), ["ANTHROPIC_API_KEY", "HUB_SECRET"]);
        assert_eq!(names("notanthropic.com"), ["ANTHROPIC_API_KEY", "HUB_SECRET"]);

        firewall.trust_provider(CONVERSATION, Some(("https://models.example.org/v1", Some(SECRET))));

        assert_eq!(names("models.example.org"), ["ANTHROPIC_API_KEY"]);
        assert_eq!(names("example.org"), ["ANTHROPIC_API_KEY", "HUB_SECRET"]);
    }

    #[test]
    fn the_agents_environment_names_the_proxy_the_certificates_and_what_goes_direct() {
        let given = variables("http://agent:token@127.0.0.1:7000", Some("mycelium.example.com"), "/state/ca-bundle.pem");
        let value = |wanted: &str| given.iter().find(|(name, _)| name == wanted).map(|(_, value)| value.as_str());

        for name in ["HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy"] {
            assert_eq!(value(name), Some("http://agent:token@127.0.0.1:7000"), "{name}");
        }

        for name in ["NODE_EXTRA_CA_CERTS", "SSL_CERT_FILE", "REQUESTS_CA_BUNDLE", "CURL_CA_BUNDLE"] {
            assert_eq!(value(name), Some("/state/ca-bundle.pem"), "{name}");
        }

        assert_eq!(value("NO_PROXY"), Some("localhost,127.0.0.1,::1,mycelium.example.com"));
    }

    #[test]
    fn a_binary_body_keeps_its_length_as_text_and_is_never_rewritten() {
        let part = readable(&[b'a', 0xff, 0xfe, b'b']);

        assert_eq!(part.text.len(), 4);
        assert!(part.treatment == Treatment::Keep);
    }
}
