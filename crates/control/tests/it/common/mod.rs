#![allow(dead_code)]

pub mod memories;

use tracing_subscriber::Layer as _;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use futures_util::{SinkExt, StreamExt};
use mycelium_control::Config;
use mycelium_proto::conversation::{AgentId, AgentInfo, Conversation};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use mycelium_proto::stream::StreamMessage;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Connection, PgConnection};
use std::future::Future;
use std::net::SocketAddr;
use std::time::Duration;
use tempfile::TempDir;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use uuid::Uuid;

pub const TEST_SECRET_KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
pub const WAIT: Duration = Duration::from_secs(60);
const TEST_DATABASE_IDLE_SECONDS: i64 = 60;
const TEMPLATE_LOCK_KEY: i64 = 7_741_001;
static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub async fn eventually<T, F, Fut>(what: &str, mut attempt: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let deadline = tokio::time::Instant::now() + WAIT;

    loop {
        if let Some(found) = attempt().await {
            return found;
        }

        assert!(tokio::time::Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub async fn create_database() -> String {
    create_database_from(None).await
}

pub async fn create_migrated_database() -> String {
    create_database_from(Some(migrated_template().await)).await
}

async fn migrated_template() -> String {
    let admin = std::env::var("MYCELIUM_TEST_DATABASE_URL").unwrap();
    let mut digest = Sha256::new();

    for migration in MIGRATOR.iter() {
        digest.update(migration.version.to_le_bytes());
        digest.update(&*migration.checksum);
    }

    let name = format!("template_mycelium_{}", digest.finalize()[..6].iter().map(|byte| format!("{byte:02x}")).collect::<String>());
    let mut connection = PgConnection::connect(&admin).await.unwrap();
    sqlx::query("select pg_advisory_lock($1)").bind(TEMPLATE_LOCK_KEY).execute(&mut connection).await.unwrap();
    let built: bool = sqlx::query_scalar("select exists (select 1 from pg_database where datname = $1)").bind(&name).fetch_one(&mut connection).await.unwrap();

    if !built {
        let building = format!("{name}_building");
        sqlx::query(sqlx::AssertSqlSafe(format!("drop database if exists {building} with (force)"))).execute(&mut connection).await.unwrap();
        sqlx::query(sqlx::AssertSqlSafe(format!("create database {building}"))).execute(&mut connection).await.unwrap();
        let (base, _) = admin.rsplit_once('/').unwrap();
        let mut template = PgConnection::connect(&format!("{base}/{building}")).await.unwrap();
        MIGRATOR.run(&mut template).await.unwrap();
        template.close().await.unwrap();
        sqlx::query(sqlx::AssertSqlSafe(format!("alter database {building} rename to {name}"))).execute(&mut connection).await.unwrap();
    }

    sqlx::query("select pg_advisory_unlock($1)").bind(TEMPLATE_LOCK_KEY).execute(&mut connection).await.unwrap();

    name
}

async fn create_database_from(template: Option<String>) -> String {
    let Ok(admin) = std::env::var("MYCELIUM_TEST_DATABASE_URL") else {
        if std::env::var("MYCELIUM_TEST_SKIP_DATABASE").is_ok_and(|skip| skip == "1") {
            eprintln!("SKIPPED: MYCELIUM_TEST_SKIP_DATABASE is set.");
            std::process::exit(0);
        }

        panic!("MYCELIUM_TEST_DATABASE_URL is not set, so these tests cannot run. Start the test database with `mise run test-db`, then run them with `mise run test-rust`, or set MYCELIUM_TEST_DATABASE_URL=postgres://postgres:pw@127.0.0.1:55499/postgres. To skip them on purpose, set MYCELIUM_TEST_SKIP_DATABASE=1.");
    };
    let now = chrono::Utc::now().timestamp();
    let name = format!("test_{}_{now}_{}", std::process::id(), Uuid::new_v4().simple());
    let mut connection = PgConnection::connect(&admin).await.unwrap();
    let existing: Vec<(String, i32)> = sqlx::query_as("select d.datname::text, coalesce(s.numbackends, 0) from pg_database d left join pg_stat_database s on s.datname = d.datname where d.datname ~ '^test_[0-9]+_'")
        .fetch_all(&mut connection)
        .await
        .unwrap();
    let finished = existing
        .into_iter()
        .filter(|(database, connected)| {
            let mut parts = database.split('_').skip(1);
            let creator = parts.next().unwrap_or_default();
            let created = parts.next().and_then(|part| part.parse::<i64>().ok());
            let creator_gone = !std::path::Path::new("/proc").join(creator).exists();
            let ours_and_idle = creator == std::process::id().to_string() && *connected == 0 && created.is_some_and(|created| now - created > TEST_DATABASE_IDLE_SECONDS);

            creator_gone || ours_and_idle
        })
        .map(|(database, _)| database);

    for stale in finished {
        sqlx::query(sqlx::AssertSqlSafe(format!("drop database if exists {stale} with (force)"))).execute(&mut connection).await.ok();
    }

    let from = template.map(|template| format!(" template {template}")).unwrap_or_default();
    sqlx::query(sqlx::AssertSqlSafe(format!("create database {name}{from}"))).execute(&mut connection).await.unwrap();

    let (base, _) = admin.rsplit_once('/').unwrap();

    format!("{base}/{name}")
}

pub fn hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

#[derive(Clone)]
pub struct Client {
    pub base: String,
    pub cookie: String,
    pub http: reqwest::Client,
    pub pool: Option<sqlx::PgPool>,
}

impl Client {
    fn authorised(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if self.cookie.is_empty() { request } else { request.header("cookie", &self.cookie) }
    }

    pub fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.authorised(self.http.get(format!("{}{path}", self.base)))
    }

    pub fn post(&self, path: &str) -> reqwest::RequestBuilder {
        self.authorised(self.http.post(format!("{}{path}", self.base)))
    }

    pub fn put(&self, path: &str) -> reqwest::RequestBuilder {
        self.authorised(self.http.put(format!("{}{path}", self.base)))
    }

    pub fn patch(&self, path: &str) -> reqwest::RequestBuilder {
        self.authorised(self.http.patch(format!("{}{path}", self.base)))
    }

    pub fn delete(&self, path: &str) -> reqwest::RequestBuilder {
        self.authorised(self.http.delete(format!("{}{path}", self.base)))
    }

    async fn as_the_agent_session(&self, request: &mut reqwest::Request) {
        let Some(pool) = &self.pool else {
            return;
        };

        if !matches!(request.url().path(), "/api/v1/mcp" | "/api/v1/mcp/integrations") {
            return;
        }

        let node_secret = request.headers().get("authorization").and_then(|value| value.to_str().ok()).and_then(|value| value.strip_prefix("Bearer myc_node_")).map(str::to_string);
        let Some(node_secret) = node_secret else {
            return;
        };
        let node = sqlx::query_as::<_, (Uuid, Uuid)>("select id, created_by from nodes where token_hash = $1").bind(hash(&node_secret)).fetch_optional(pool).await.unwrap();
        let Some((node_id, owner)) = node else {
            return;
        };
        let named = request.headers_mut().remove("x-mycelium-conversation").and_then(|value| value.to_str().ok().and_then(|text| text.parse::<Uuid>().ok()));
        let conversation_id = match named {
            Some(conversation_id) => conversation_id,
            None => sqlx::query_scalar::<_, Uuid>("insert into conversations (owner, node_id, agent, cwd, title, status) values ($1, $2, 'claude', '/work/app', 'Agent', 'done') returning id").bind(owner).bind(node_id).fetch_one(pool).await.unwrap(),
        };
        let secret = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());

        sqlx::query("insert into mcp_session_tokens (token_hash, conversation_id, node_id) values ($1, $2, $3)").bind(hash(&secret)).bind(conversation_id).bind(node_id).execute(pool).await.unwrap();
        request.headers_mut().insert("authorization", format!("Bearer myc_session_{secret}").parse().unwrap());
    }

    pub async fn send(&self, builder: reqwest::RequestBuilder) -> reqwest::Response {
        let mut request = builder.build().unwrap();

        self.as_the_agent_session(&mut request).await;

        self.http.execute(request).await.unwrap()
    }

    pub async fn json(&self, response: reqwest::RequestBuilder) -> (u16, Value) {
        let mut request = response.build().unwrap();

        self.as_the_agent_session(&mut request).await;

        let response = self.http.execute(request).await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();

        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    pub async fn stream(&self) -> StreamClient {
        let url = format!("{}/api/v1/stream", self.base.replacen("http", "ws", 1));
        let mut request = url.into_client_request().unwrap();

        request.headers_mut().insert("cookie", self.cookie.parse().unwrap());

        let (socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();

        StreamClient { socket }
    }
}

pub struct StreamClient {
    socket: Socket,
}

impl StreamClient {
    pub async fn closed(&mut self) -> bool {
        loop {
            let frame = tokio::time::timeout(WAIT, self.socket.next()).await.expect("timed out waiting for the stream to close");

            match frame {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return true,
                Some(Ok(_)) => {}
            }
        }
    }

    pub async fn pinged(&mut self) -> bool {
        loop {
            let frame = tokio::time::timeout(WAIT, self.socket.next()).await.expect("timed out waiting for a ping");

            match frame {
                Some(Ok(Message::Ping(_))) => return true,
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return false,
                Some(Ok(_)) => {}
            }
        }
    }

    pub async fn close_code(&mut self) -> Option<u16> {
        loop {
            let frame = tokio::time::timeout(WAIT, self.socket.next()).await.expect("timed out waiting for the stream to close");

            match frame {
                Some(Ok(Message::Close(close))) => return close.map(|close| u16::from(close.code)),
                None | Some(Err(_)) => return None,
                Some(Ok(_)) => {}
            }
        }
    }

    pub async fn next(&mut self) -> StreamMessage {
        loop {
            let frame = tokio::time::timeout(WAIT, self.socket.next()).await.expect("timed out waiting for a stream message").unwrap().unwrap();

            if let Message::Text(text) = frame {
                return serde_json::from_str(&text).unwrap();
            }
        }
    }

    pub async fn text_within(&mut self, wait: Duration) -> Option<String> {
        loop {
            match tokio::time::timeout(wait, self.socket.next()).await {
                Ok(Some(Ok(Message::Text(text)))) => return Some(text.to_string()),
                Ok(Some(Ok(_))) => {}
                _ => return None,
            }
        }
    }

    pub async fn until<T>(&mut self, mut pick: impl FnMut(StreamMessage) -> Option<T>) -> T {
        let found = async {
            loop {
                let message = self.next().await;

                if let Some(found) = pick(message) {
                    return found;
                }
            }
        };

        tokio::time::timeout(WAIT, found).await.expect("timed out waiting for the expected stream message")
    }

    pub async fn conversation_with_status(&mut self, status: &str) -> Conversation {
        let status = status.to_string();

        self.until(|message| match message {
            StreamMessage::Conversation(conversation) if serde_json::to_value(conversation.status).unwrap() == json!(status) => Some(conversation),
            _ => None,
        })
        .await
    }
}

pub async fn next_matching<T>(link: &mut NodeLink, pick: impl Fn(&ControlToNode) -> Option<T>) -> T {
    loop {
        let message = link.next().await;

        if let Some(found) = pick(&message) {
            return found;
        }
    }
}

pub struct NodeLink {
    pub id: Uuid,
    pub token: String,
    pub runs_command: bool,
    socket: Socket,
}

impl NodeLink {
    pub async fn send(&mut self, message: NodeToControl) {
        self.socket.send(Message::Text(serde_json::to_string(&message).unwrap().into())).await.unwrap();
    }

    pub async fn try_send(&mut self, message: NodeToControl) -> bool {
        self.socket.send(Message::Text(serde_json::to_string(&message).unwrap().into())).await.is_ok()
    }

    pub async fn next(&mut self) -> ControlToNode {
        loop {
            let message = self.raw().await;

            match message {
                ControlToNode::Ack { .. } | ControlToNode::ErrorReporting { .. } | ControlToNode::FirewallRules { .. } | ControlToNode::FirewallAgent { .. } => {}
                ControlToNode::Git { request_id, command: mycelium_proto::link::GitCommand::FindLogo, .. } => {
                    self.send(NodeToControl::GitResult { request_id, ok: true, output: Value::Null, error: None }).await;
                }
                ControlToNode::FindRunningCommand { request_id, .. } => {
                    self.send(NodeToControl::RunningCommand { request_id, running: self.runs_command }).await;
                }
                other => return other,
            }
        }
    }

    pub async fn raw(&mut self) -> ControlToNode {
        loop {
            let frame = tokio::time::timeout(WAIT, self.socket.next()).await.expect("timed out waiting for a node message").expect("link closed").expect("link error");

            if let Message::Text(text) = frame {
                let message: ControlToNode = serde_json::from_str(&text).unwrap();

                if message != ControlToNode::Ping {
                    return message;
                }
            }
        }
    }

    pub async fn answers_a_ping(&mut self) -> bool {
        self.socket.send(Message::Ping(Vec::new().into())).await.unwrap();

        loop {
            match tokio::time::timeout(WAIT, self.socket.next()).await {
                Ok(Some(Ok(Message::Pong(_)))) => return true,
                Ok(Some(Ok(_))) => {}
                Ok(None) | Ok(Some(Err(_))) | Err(_) => return false,
            }
        }
    }

    pub async fn closed(&mut self) -> bool {
        loop {
            match tokio::time::timeout(WAIT, self.socket.next()).await {
                Ok(Some(Ok(Message::Close(_)))) | Ok(None) | Ok(Some(Err(_))) => return true,
                Ok(Some(Ok(_))) => {}
                Err(_) => return false,
            }
        }
    }

    pub async fn close_code(&mut self) -> Option<u16> {
        loop {
            match tokio::time::timeout(WAIT, self.socket.next()).await {
                Ok(Some(Ok(Message::Close(frame)))) => return frame.map(|frame| u16::from(frame.code)),
                Ok(Some(Ok(_))) => {}
                _ => return None,
            }
        }
    }

    pub async fn hello(&mut self, sessions: Vec<(Uuid, i64)>) {
        self.hello_as(env!("CARGO_PKG_VERSION"), sessions).await;
    }

    pub async fn hello_as(&mut self, version: &str, sessions: Vec<(Uuid, i64)>) {
        self.send(NodeToControl::Hello {
            version: version.into(),
            hostname: "laptop".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            agents: vec![AgentInfo { agent: AgentId::Claude, version: Some("2.1.308".into()), available: true, update_available: None, cli_version: None }],
            sessions: sessions.into_iter().map(|(conversation_id, last_seq)| mycelium_proto::conversation::SessionPosition { conversation_id, last_seq, live: true, failure_follows: false }).collect(),
            kubernetes: None,
            queues_agent_updates: true,
        })
        .await;
    }

    pub async fn expect_start_session(&mut self) -> Uuid {
        loop {
            match self.next().await {
                ControlToNode::StartSession { conversation_id, .. } => return conversation_id,
                ControlToNode::Instructions { .. } => {}
                other => panic!("expected start_session, got {other:?}"),
            }
        }
    }

    pub async fn start_session(&mut self, conversation_id: Uuid, acp_session_id: &str) {
        self.send(NodeToControl::SessionStarted { conversation_id, acp_session_id: acp_session_id.into(), modes: None, models: None, config_options: None }).await;
    }

    pub async fn expect_prompt(&mut self) -> (Uuid, String) {
        match self.next().await {
            ControlToNode::Prompt { prompt_id, text, .. } => (prompt_id, text),
            other => panic!("expected prompt, got {other:?}"),
        }
    }

    pub async fn expect_ack(&mut self) -> (Uuid, i64) {
        loop {
            match self.raw().await {
                ControlToNode::Ack { conversation_id, seq } => return (conversation_id, seq),
                ControlToNode::ErrorReporting { .. } | ControlToNode::FirewallRules { .. } | ControlToNode::FirewallAgent { .. } => {}
                other => panic!("expected ack, got {other:?}"),
            }
        }
    }

    pub async fn barrier(&mut self, conversation_id: Uuid, seq: i64) {
        self.send(NodeToControl::AcpUpdate { conversation_id, seq, update: json!({"sessionUpdate": "barrier"}) }).await;

        loop {
            if let ControlToNode::Ack { seq: acknowledged, .. } = self.raw().await
                && acknowledged >= seq
            {
                return;
            }
        }
    }
}

pub const CURRENT_NODE_VERSION: &str = "0.21.0";

pub struct Server {
    pub user: Client,
    pub base: String,
    pub address: SocketAddr,
    pub database_url: String,
    pub data_dir: std::path::PathBuf,
    pub web_dir: std::path::PathBuf,
    pub pool: sqlx::PgPool,
    _directory: TempDir,
}

impl Server {
    pub async fn start() -> Server {
        Server::start_with(|_| {}).await
    }

    pub async fn start_with(configure: impl FnOnce(&mut Config)) -> Server {
        let database_url = create_migrated_database().await;
        Server::start_on(database_url, configure).await
    }

    pub async fn start_on(database_url: String, configure: impl FnOnce(&mut Config)) -> Server {
        let logs = tracing_subscriber::fmt::layer().with_test_writer().with_filter(tracing_subscriber::filter::LevelFilter::WARN);
        let _ = tracing_subscriber::registry().with(logs).with(mycelium_control::recorder()).with(sentry::integrations::tracing::ErrorLayer::new().with_filter(tracing_subscriber::filter::LevelFilter::ERROR)).try_init();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let directory = TempDir::new().unwrap();
        let web_dir = directory.path().join("web");
        let data_dir = directory.path().join("data");
        std::fs::create_dir_all(&web_dir).unwrap();

        let base = format!("http://127.0.0.1:{}", address.port());
        let mut config = Config {
            database_url: database_url.clone(),
            listen: address,
            public_url: base.clone(),
            extra_origins: Vec::new(),
            data_dir: data_dir.clone(),
            secret_key: Some(TEST_SECRET_KEY.into()),
            previous_secret_keys: Vec::new(),
            oidc: None,
            token_exchange: Default::default(),
            dev_login: Some("dev@example.com".into()),
            allowed_emails: Vec::new(),
            operators: Vec::new(),
            web_dir: web_dir.clone(),
            editor_dir: directory.path().join("editor"),
            artifact_domain: None,
            artifact_host_token: None,
            typst_binary: "typst".into(),
            ffmpeg_binary: "ffmpeg".into(),
            prometheus_url: None,
            browser_url: None,
            skip_migrations: false,
            trusted_proxies: Vec::new(),
            device_code_lifetime: mycelium_control::DEVICE_CODE_LIFETIME,
            release_url: "http://127.0.0.1:1/latest".into(),
            npm_registry_url: "http://127.0.0.1:1".into(),
            pypi_url: "http://127.0.0.1:1".into(),
            crates_io_url: "http://127.0.0.1:1".into(),
            opencode_release_url: "http://127.0.0.1:1".into(),
            huggingface_url: "http://127.0.0.1:1".into(),
            local_speech_url: None,
            nyt_games_url: "http://127.0.0.1:1".into(),
            exchange_rates_url: "http://127.0.0.1:1".into(),
            releases_url: "http://127.0.0.1:1".into(),
            version_check_interval: mycelium_control::VERSION_CHECK_INTERVAL,
            agent_update_retry: mycelium_control::AGENT_UPDATE_RETRY,
            update_hook_url: None,
            mcp_keep_alive: mycelium_control::MCP_KEEP_ALIVE,
            update_hook_token: None,
            scheduler_tick: mycelium_control::SCHEDULER_TICK,
            forge_watch_interval: mycelium_control::FORGE_WATCH_INTERVAL,
            dependency_check_interval: mycelium_control::DEPENDENCY_CHECK_INTERVAL,
            duty_digest_interval: mycelium_control::DUTY_DIGEST_INTERVAL,
            forge_sync_interval: mycelium_control::FORGE_SYNC_INTERVAL,
            github_api_url: "http://127.0.0.1:1".into(),
            forge_cache_ttl: mycelium_control::FORGE_CACHE_TTL,
            steer_timeout: mycelium_control::STEER_TIMEOUT,
            stop_deadline: mycelium_control::STOP_DEADLINE,
            lost_session_grace: mycelium_control::LOST_SESSION_GRACE,
            tools_listing_grace: mycelium_control::TOOLS_LISTING_GRACE,
            client_tool_timeout: mycelium_control::CLIENT_TOOL_TIMEOUT,
            database_pool_size: 2,
            database_acquire_timeout: std::time::Duration::from_secs(30),
            stream_recheck_interval: mycelium_control::STREAM_RECHECK_INTERVAL,
            stream_heartbeat_interval: mycelium_control::STREAM_HEARTBEAT_INTERVAL,
            stream_capacity: mycelium_control::STREAM_CAPACITY,
            environment: "test".into(),
            trace_kept_in_full: mycelium_control::TRACE_KEPT_IN_FULL,
            git_timeout: mycelium_control::GIT_TIMEOUT,
            clock: chrono::Utc::now,
            public_fetch: Default::default(),
        };
        configure(&mut config);
        let has_dev_login = config.dev_login.is_some();

        tokio::spawn(mycelium_control::run(config, listener));

        let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        let pool = sqlx::PgPool::connect(&database_url).await.unwrap();
        let anonymous = Client { base: base.clone(), cookie: String::new(), http: http.clone(), pool: Some(pool.clone()) };

        let probe = anonymous.clone();
        eventually("readyz", || async { (probe.get("/readyz").send().await.unwrap().status() == 200).then_some(()) }).await;

        let cookie = if has_dev_login { session_cookie(&anonymous.get("/auth/login").send().await.unwrap()) } else { String::new() };

        Server { user: Client { base: base.clone(), cookie, http, pool: Some(pool.clone()) }, base, address, database_url, data_dir, web_dir, pool, _directory: directory }
    }

    pub fn anonymous(&self) -> Client {
        Client { base: self.base.clone(), cookie: String::new(), http: self.user.http.clone(), pool: Some(self.pool.clone()) }
    }

    pub async fn second_user(&self, email: &str) -> Client {
        let user_id = sqlx::query_scalar::<_, Uuid>("insert into users (subject, email, name) values ($1, $2, $2) returning id").bind(format!("test:{email}")).bind(email).fetch_one(&self.pool).await.unwrap();
        let token = Uuid::new_v4().to_string();

        sqlx::query("insert into web_sessions (user_id, token_hash, expires_at) values ($1, $2, now() + interval '1 day')").bind(user_id).bind(hash(&token)).execute(&self.pool).await.unwrap();

        Client { base: self.base.clone(), cookie: format!("myc_session={token}"), http: self.user.http.clone(), pool: Some(self.pool.clone()) }
    }

    pub async fn join(&self, kind: &str, label: &str) -> (Uuid, String) {
        let anonymous = self.anonymous();
        let (_, started) = anonymous.json(anonymous.post("/api/v1/device").json(&json!({"kind": kind, "label": label, "hostname": label, "os": "linux", "arch": "x86_64"}))).await;
        let user_code = started["user_code"].as_str().unwrap().to_string();

        let (status, _) = self.user.json(self.user.post(&format!("/api/v1/device/{user_code}/approve"))).await;
        assert_eq!(status, 204);

        let (status, token) = anonymous.json(anonymous.post("/api/v1/device/token").json(&json!({"device_code": started["device_code"]}))).await;
        assert_eq!(status, 200, "{token}");

        (token["id"].as_str().unwrap().parse().unwrap(), token["token"].as_str().unwrap().to_string())
    }

    pub async fn connect_node(&self, id: Uuid, token: &str) -> NodeLink {
        let socket = self.try_connect_node(token).await.unwrap();

        NodeLink { id, token: token.to_string(), runs_command: false, socket }
    }

    pub async fn try_connect_node(&self, token: &str) -> Result<Socket, tokio_tungstenite::tungstenite::Error> {
        let url = format!("ws://127.0.0.1:{}/api/v1/node/connect", self.address.port());
        let mut request = url.into_client_request().unwrap();

        request.headers_mut().insert("authorization", format!("Bearer {token}").parse().unwrap());

        tokio_tungstenite::connect_async(request).await.map(|(socket, _)| socket)
    }

    pub async fn online_node(&self, name: &str) -> NodeLink {
        self.online_node_as(name, env!("CARGO_PKG_VERSION")).await
    }

    pub async fn online_node_as(&self, name: &str, version: &str) -> NodeLink {
        self.online_node_with_token(name, version).await.0
    }

    pub async fn online_node_with_token(&self, name: &str, version: &str) -> (NodeLink, String) {
        let (id, token) = self.join("node", name).await;
        let mut link = self.connect_node(id, &token).await;

        link.hello_as(version, vec![]).await;

        let user = self.user.clone();
        eventually("node agents", || async {
            let (_, nodes) = user.json(user.get("/api/v1/nodes")).await;

            nodes.as_array().unwrap().iter().any(|node| node["id"] == json!(id) && node["online"] == true && node["agents"].as_array().is_some_and(|agents| !agents.is_empty())).then_some(())
        })
        .await;

        (link, token)
    }

    pub async fn create_conversation(&self, node_id: Uuid, prompt: Option<&str>) -> Conversation {
        let (status, body) = self.user.json(self.user.post("/api/v1/conversations").json(&json!({"node_id": node_id, "agent": "claude", "cwd": "/work/app", "prompt": prompt}))).await;
        assert_eq!(status, 201, "{body}");

        serde_json::from_value(body).unwrap()
    }

    pub async fn long_history(&self, conversation: Uuid) {
        sqlx::query(
            "insert into events (conversation_id, seq, kind, payload, created_at)
             select $1, -n, 'acp_update', '{\"update\": {\"sessionUpdate\": \"agent_message_chunk\", \"content\": {\"type\": \"text\", \"text\": \"Watered.\"}}}', now() - interval '1 day' from generate_series(1, 20000) n",
        )
        .bind(conversation)
        .execute(&self.pool)
        .await
        .unwrap();
        sqlx::query("analyze events").execute(&self.pool).await.unwrap();
    }

    pub async fn event_rows_read(&self) -> i64 {
        self.counted("select coalesce(seq_tup_read, 0) + coalesce(idx_tup_fetch, 0) from pg_stat_user_tables where relname = 'events'").await
    }

    pub async fn long_values_read(&self, table: &str) -> i64 {
        self.counted(&format!("select coalesce(toast_blks_read, 0) + coalesce(toast_blks_hit, 0) from pg_statio_user_tables where relname = '{table}'")).await
    }

    async fn counted(&self, statistic: &str) -> i64 {
        let mut reader = self.pool.acquire().await.unwrap();
        let others: Vec<i32> = sqlx::query_scalar(
            "with others as materialized (select pid from pg_stat_activity where datname = current_database() and backend_type = 'client backend' and pid <> pg_backend_pid())
             select pid from others where pg_terminate_backend(pid)",
        ).fetch_all(&mut *reader).await.unwrap();

        while sqlx::query_scalar::<_, bool>("select exists (select 1 from pg_stat_activity where pid = any($1))").bind(&others).fetch_one(&mut *reader).await.unwrap() {
            tokio::task::yield_now().await;
        }

        sqlx::query_scalar(sqlx::AssertSqlSafe(statistic.to_string())).fetch_one(&mut *reader).await.unwrap()
    }

    pub async fn node_conversation(&self, token: &str) -> Uuid {
        let node = sqlx::query_scalar::<_, Uuid>("select id from nodes where token_hash = $1").bind(hash(token.strip_prefix("myc_node_").unwrap())).fetch_one(&self.pool).await.unwrap();

        self.create_conversation(node, None).await.id
    }

    pub async fn integration_tools(&self, token: &str) -> Value {
        let anonymous = self.anonymous();
        let request = anonymous.post("/api/v1/mcp/integrations").header("authorization", format!("Bearer {token}")).json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
        let (status, body) = anonymous.json(request).await;
        assert_eq!(status, 200, "{body}");

        body
    }

    pub async fn agent_mcp(&self, token: &str, conversation_id: Uuid, body: Value) -> Value {
        let anonymous = self.anonymous();
        let request = anonymous.post("/api/v1/mcp").header("authorization", format!("Bearer {token}")).header("x-mycelium-conversation", conversation_id.to_string()).json(&body);
        let (status, body) = anonymous.json(request).await;
        assert_eq!(status, 200, "{body}");

        body
    }

    pub async fn open_request(&self, conversation_id: Uuid) -> Value {
        eventually("a permission request", || async {
            let events = self.events(conversation_id).await;
            let open = events.iter().find(|event| event["kind"] == "permission_request" && !events.iter().any(|other| other["kind"] == "permission_resolved" && other["payload"]["request_id"] == event["payload"]["request_id"]));

            open.map(|event| event["payload"].clone())
        })
        .await
    }

    pub async fn answer(&self, conversation_id: Uuid, request: &Value, option: &str) {
        let (status, body) = self.user.json(self.user.post(&format!("/api/v1/conversations/{conversation_id}/permission")).json(&json!({"request_id": request["request_id"], "option_id": option}))).await;
        assert_eq!(status, 204, "{body}");
    }

    pub async fn approved_agent_mcp(&self, token: &str, body: Value) -> Value {
        let conversation_id = self.node_conversation(token).await;
        let (reply, ()) = tokio::join!(self.agent_mcp(token, conversation_id, body), async {
            let request = self.open_request(conversation_id).await;

            self.answer(conversation_id, &request, "approve").await;
        });

        reply
    }

    pub async fn events(&self, conversation_id: Uuid) -> Vec<Value> {
        let (_, events) = self.user.json(self.user.get(&format!("/api/v1/conversations/{conversation_id}/events"))).await;

        events.as_array().unwrap().clone()
    }

    pub async fn conversation(&self, conversation_id: Uuid) -> Value {
        let (_, conversation) = self.user.json(self.user.get(&format!("/api/v1/conversations/{conversation_id}"))).await;

        conversation
    }
}

pub async fn serve(router: axum::Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();

    tokio::spawn(async move { axum::serve(listener, router).await });

    format!("http://127.0.0.1:{}", address.port())
}

pub fn session_cookie(response: &reqwest::Response) -> String {
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with("myc_session=") && !value.starts_with("myc_session=;"))
        .map(|value| value.split(';').next().unwrap().to_string())
        .expect("no session cookie was set")
}

pub async fn call_tool(server: &Server, token: &str, conversation: Uuid, tool: &str, arguments: Value) -> Value {
    let anonymous = server.anonymous();
    let request = anonymous
        .post("/api/v1/mcp")
        .header("authorization", format!("Bearer {token}"))
        .header("x-mycelium-conversation", conversation.to_string())
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": arguments}}));
    let (status, body) = anonymous.json(request).await;
    assert_eq!(status, 200, "{body}");

    body["result"].clone()
}

pub async fn caller_on_a_recent_node(server: &Server, link: &mut NodeLink) -> Uuid {
    let conversation = server.create_conversation(link.id, Some("Plan the release")).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, &format!("acp-{}", conversation.id)).await;

    loop {
        match link.next().await {
            ControlToNode::Prompt { .. } => return conversation.id,
            ControlToNode::Git { request_id, command: mycelium_proto::link::GitCommand::Head, .. } => {
                link.send(NodeToControl::GitResult { request_id, ok: false, output: Value::Null, error: Some("Not a git repository.".into()) }).await;
            }
            _ => {}
        }
    }
}

pub async fn answer_existing_worktrees(link: &mut NodeLink, worktrees: Value) {
    loop {
        if let ControlToNode::Git { request_id, command: mycelium_proto::link::GitCommand::ExistingWorktrees, .. } = link.next().await {
            link.send(NodeToControl::GitResult { request_id, ok: true, output: json!({"worktrees": worktrees}), error: None }).await;

            return;
        }
    }
}
