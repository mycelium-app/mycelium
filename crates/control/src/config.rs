use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

pub const DEVICE_CODE_LIFETIME: Duration = Duration::from_secs(600);
pub const VERSION_CHECK_INTERVAL: Duration = Duration::from_secs(600);
pub const AGENT_UPDATE_RETRY: Duration = Duration::from_secs(60 * 60);
pub const MCP_KEEP_ALIVE: Duration = Duration::from_secs(15);
pub const SCHEDULER_TICK: Duration = Duration::from_secs(15);
pub const ABANDONED_CLAIM: Duration = Duration::from_secs(600);
pub const FORGE_WATCH_INTERVAL: Duration = Duration::from_secs(60);
pub const DEPENDENCY_CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);
pub const DUTY_DIGEST_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
pub const FORGE_SYNC_INTERVAL: Duration = Duration::from_secs(60);
pub const FORGE_SYNC_MOST_DOUBLINGS: u32 = 5;
pub const STEER_TIMEOUT: Duration = Duration::from_secs(5);
pub const STOP_DEADLINE: Duration = Duration::from_secs(30);
pub const LOST_SESSION_GRACE: Duration = Duration::from_secs(120);
pub const TOOLS_LISTING_GRACE: Duration = Duration::from_secs(90);
pub const CLIENT_TOOL_TIMEOUT: Duration = Duration::from_secs(5 * 60);
pub const DATABASE_POOL_SIZE: u32 = 10;
pub const DATABASE_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(3);
pub const BACKGROUND_POOL_DIVISOR: u32 = 4;
pub const BACKGROUND_ACQUIRE_PATIENCE: u32 = 20;
pub const STREAM_RECHECK_INTERVAL: Duration = Duration::from_secs(30);
pub const STREAM_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(25);
pub const STREAM_CAPACITY: usize = 1024;
pub const TRACE_KEPT_IN_FULL: Duration = Duration::from_millis(200);
pub const GIT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Default)]
pub struct TokenExchangeConfig {
    pub issuers: Vec<String>,
    pub client_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct OidcConfig {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cidr {
    network: IpAddr,
    prefix: u8,
}

impl Cidr {
    pub fn parse(text: &str) -> Result<Cidr> {
        let (address, prefix) = match text.trim().split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text.trim(), None),
        };
        let network: IpAddr = address.parse().map_err(|_| anyhow::anyhow!("{text:?} is not an address or a CIDR range."))?;
        let longest = if network.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(prefix) => prefix.parse::<u8>().ok().filter(|prefix| *prefix <= longest).ok_or_else(|| anyhow::anyhow!("{text:?} has a prefix length outside 0 to {longest}."))?,
            None => longest,
        };

        Ok(Cidr { network, prefix })
    }

    pub fn contains(&self, address: IpAddr) -> bool {
        match (self.network, address) {
            (IpAddr::V4(network), IpAddr::V4(address)) => shared_prefix(u128::from(u32::from(network)), u128::from(u32::from(address)), 32, self.prefix),
            (IpAddr::V6(network), IpAddr::V6(address)) => shared_prefix(u128::from(network), u128::from(address), 128, self.prefix),
            _ => false,
        }
    }
}

fn shared_prefix(left: u128, right: u128, width: u8, prefix: u8) -> bool {
    prefix == 0 || (left ^ right) >> (width - prefix) == 0
}

#[derive(Debug, Clone, Default)]
pub struct PublicFetchRouting {
    pub hosts: Vec<(String, std::net::SocketAddr)>,
    pub trusted_root_pem: Option<Vec<u8>>,
    pub allow_loopback: bool,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    pub listen: SocketAddr,
    pub public_url: String,
    pub extra_origins: Vec<String>,
    pub data_dir: PathBuf,
    pub secret_key: Option<String>,
    pub previous_secret_keys: Vec<String>,
    pub oidc: Option<OidcConfig>,
    pub token_exchange: TokenExchangeConfig,
    pub dev_login: Option<String>,
    pub allowed_emails: Vec<String>,
    pub operators: Vec<String>,
    pub web_dir: PathBuf,
    pub editor_dir: PathBuf,
    pub artifact_domain: Option<String>,
    pub artifact_host_token: Option<String>,
    pub typst_binary: String,
    pub ffmpeg_binary: String,
    pub prometheus_url: Option<String>,
    pub browser_url: Option<String>,
    pub skip_migrations: bool,
    pub trusted_proxies: Vec<Cidr>,
    pub device_code_lifetime: Duration,
    pub release_url: String,
    pub npm_registry_url: String,
    pub pypi_url: String,
    pub crates_io_url: String,
    pub opencode_release_url: String,
    pub huggingface_url: String,
    pub local_speech_url: Option<String>,
    pub nyt_games_url: String,
    pub exchange_rates_url: String,
    pub releases_url: String,
    pub version_check_interval: Duration,
    pub agent_update_retry: Duration,
    pub update_hook_url: Option<String>,
    pub mcp_keep_alive: Duration,
    pub update_hook_token: Option<String>,
    pub scheduler_tick: Duration,
    pub forge_watch_interval: Duration,
    pub dependency_check_interval: Duration,
    pub duty_digest_interval: Duration,
    pub forge_sync_interval: Duration,
    pub github_api_url: String,
    pub forge_cache_ttl: Duration,
    pub steer_timeout: Duration,
    pub stop_deadline: Duration,
    pub lost_session_grace: Duration,
    pub tools_listing_grace: Duration,
    pub client_tool_timeout: Duration,
    pub database_pool_size: u32,
    pub database_acquire_timeout: Duration,
    pub stream_recheck_interval: Duration,
    pub stream_heartbeat_interval: Duration,
    pub stream_capacity: usize,
    pub environment: String,
    pub trace_kept_in_full: Duration,
    pub git_timeout: Duration,
    pub clock: fn() -> DateTime<Utc>,
    pub public_fetch: PublicFetchRouting,
}

type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

fn optional(lookup: Lookup, name: &str) -> Option<String> {
    lookup(name).filter(|value| !value.trim().is_empty())
}

fn required(lookup: Lookup, name: &str) -> Result<String> {
    match optional(lookup, name) {
        Some(value) => Ok(value),
        None => bail!("Set {name}."),
    }
}

fn extra_origins(lookup: Lookup) -> Result<Vec<String>> {
    let Some(listed) = optional(lookup, "MYCELIUM_EXTRA_ORIGINS") else {
        return Ok(Vec::new());
    };

    listed
        .split(',')
        .map(str::trim)
        .filter(|origin| !origin.is_empty())
        .map(|origin| match url::Url::parse(origin) {
            Ok(url) if matches!(url.scheme(), "http" | "https") && url.host().is_some() => Ok(url.origin().ascii_serialization()),
            _ => bail!("MYCELIUM_EXTRA_ORIGINS has {origin}, which is not an origin. Give each as scheme and host, such as http://mycelium.example.test."),
        })
        .collect()
}

pub fn is_localhost(public_url: &str) -> bool {
    ["http://localhost", "http://127.0.0.1"].iter().any(|prefix| {
        public_url.strip_prefix(prefix).is_some_and(|rest| rest.is_empty() || rest.starts_with(':') || rest.starts_with('/'))
    })
}

impl Config {
    pub fn from_env() -> Result<Config> {
        Config::from_lookup(&|name| std::env::var(name).ok())
    }

    pub fn from_lookup(lookup: Lookup) -> Result<Config> {
        let public_url = required(lookup, "MYCELIUM_PUBLIC_URL")?.trim_end_matches('/').to_string();
        let dev_login = optional(lookup, "MYCELIUM_DEV_LOGIN");

        if dev_login.is_some() && !is_localhost(&public_url) {
            bail!("MYCELIUM_DEV_LOGIN is refused unless MYCELIUM_PUBLIC_URL is http://localhost or http://127.0.0.1.");
        }

        let oidc = match dev_login {
            Some(_) => None,
            None => Some(OidcConfig {
                issuer: required(lookup, "MYCELIUM_OIDC_ISSUER")?,
                client_id: required(lookup, "MYCELIUM_OIDC_CLIENT_ID")?,
                client_secret: optional(lookup, "MYCELIUM_OIDC_CLIENT_SECRET"),
            }),
        };

        Ok(Config {
            database_url: required(lookup, "MYCELIUM_DATABASE_URL")?,
            listen: optional(lookup, "MYCELIUM_LISTEN").unwrap_or_else(|| "0.0.0.0:8080".into()).parse()?,
            public_url,
            extra_origins: extra_origins(lookup)?,
            data_dir: optional(lookup, "MYCELIUM_DATA_DIR").unwrap_or_else(|| "/var/lib/mycelium".into()).into(),
            secret_key: optional(lookup, "MYCELIUM_SECRET_KEY"),
            previous_secret_keys: optional(lookup, "MYCELIUM_SECRET_KEY_PREVIOUS").map(|keys| keys.split(',').map(|key| key.trim().to_string()).filter(|key| !key.is_empty()).collect()).unwrap_or_default(),
            oidc,
            token_exchange: TokenExchangeConfig {
                issuers: optional(lookup, "MYCELIUM_TOKEN_EXCHANGE_ISSUERS").map(|issuers| issuers.split(',').map(|issuer| issuer.trim().to_string()).filter(|issuer| !issuer.is_empty()).collect()).unwrap_or_default(),
                client_ids: optional(lookup, "MYCELIUM_TOKEN_EXCHANGE_CLIENT_IDS").unwrap_or_else(|| "chats".into()).split(',').map(|client| client.trim().to_string()).filter(|client| !client.is_empty()).collect(),
            },
            dev_login,
            allowed_emails: optional(lookup, "MYCELIUM_ALLOWED_EMAILS").map(|emails| emails.split(',').map(|email| email.trim().to_lowercase()).filter(|email| !email.is_empty()).collect()).unwrap_or_default(),
            operators: optional(lookup, "MYCELIUM_OPERATORS").map(|emails| emails.split(',').map(|email| email.trim().to_lowercase()).filter(|email| !email.is_empty()).collect()).unwrap_or_default(),
            web_dir: optional(lookup, "MYCELIUM_WEB_DIR").unwrap_or_else(|| "/usr/share/mycelium/web".into()).into(),
            editor_dir: optional(lookup, "MYCELIUM_EDITOR_DIR").unwrap_or_else(|| "/usr/share/mycelium/editor".into()).into(),
            artifact_domain: optional(lookup, "MYCELIUM_ARTIFACT_DOMAIN").map(|domain| domain.trim().trim_matches('.').to_lowercase()).filter(|domain| !domain.is_empty()),
            artifact_host_token: optional(lookup, "MYCELIUM_ARTIFACT_HOST_TOKEN"),
            typst_binary: optional(lookup, "MYCELIUM_TYPST").unwrap_or_else(|| "typst".into()),
            ffmpeg_binary: optional(lookup, "MYCELIUM_FFMPEG").unwrap_or_else(|| "ffmpeg".into()),
            prometheus_url: optional(lookup, "MYCELIUM_PROMETHEUS_URL"),
            browser_url: optional(lookup, "MYCELIUM_BROWSER_URL"),
            skip_migrations: optional(lookup, "MYCELIUM_SKIP_MIGRATIONS").is_some_and(|value| value == "true" || value == "1"),
            trusted_proxies: optional(lookup, "MYCELIUM_TRUSTED_PROXIES")
                .map(|ranges| ranges.split(',').map(str::trim).filter(|range| !range.is_empty()).map(Cidr::parse).collect::<Result<Vec<_>>>())
                .transpose()?
                .unwrap_or_default(),
            device_code_lifetime: DEVICE_CODE_LIFETIME,
            release_url: optional(lookup, "MYCELIUM_RELEASE_URL").unwrap_or_else(|| "https://github.com/mycelium-app/mycelium/releases/latest/download/latest".into()),
            npm_registry_url: optional(lookup, "MYCELIUM_NPM_REGISTRY_URL").unwrap_or_else(|| "https://registry.npmjs.org".into()),
            pypi_url: optional(lookup, "MYCELIUM_PYPI_URL").unwrap_or_else(|| "https://pypi.org/pypi".into()),
            crates_io_url: optional(lookup, "MYCELIUM_CRATES_IO_URL").unwrap_or_else(|| "https://crates.io".into()),
            opencode_release_url: optional(lookup, "MYCELIUM_OPENCODE_RELEASE_URL").unwrap_or_else(|| "https://api.github.com/repos/anomalyco/opencode/releases/latest".into()),
            huggingface_url: optional(lookup, "MYCELIUM_HUGGINGFACE_URL").unwrap_or_else(|| "https://huggingface.co".into()).trim_end_matches('/').to_string(),
            local_speech_url: optional(lookup, "MYCELIUM_LOCAL_SPEECH_URL").map(|url| url.trim_end_matches('/').to_string()),
            nyt_games_url: optional(lookup, "MYCELIUM_NYT_GAMES_URL").unwrap_or_else(|| "https://www.nytimes.com".into()),
            exchange_rates_url: optional(lookup, "MYCELIUM_EXCHANGE_RATES_URL").unwrap_or_else(|| "https://api.frankfurter.dev".into()),
            releases_url: optional(lookup, "MYCELIUM_RELEASES_URL").unwrap_or_else(|| "https://github.com/mycelium-app/mycelium/releases/download".into()),
            version_check_interval: VERSION_CHECK_INTERVAL,
            agent_update_retry: AGENT_UPDATE_RETRY,
            update_hook_url: optional(lookup, "MYCELIUM_UPDATE_HOOK_URL"),
            mcp_keep_alive: MCP_KEEP_ALIVE,
            update_hook_token: optional(lookup, "MYCELIUM_UPDATE_HOOK_TOKEN"),
            scheduler_tick: SCHEDULER_TICK,
            forge_watch_interval: FORGE_WATCH_INTERVAL,
            dependency_check_interval: DEPENDENCY_CHECK_INTERVAL,
            duty_digest_interval: DUTY_DIGEST_INTERVAL,
            forge_sync_interval: FORGE_SYNC_INTERVAL,
            github_api_url: optional(lookup, "MYCELIUM_GITHUB_API_URL").unwrap_or_else(|| "https://api.github.com".into()).trim_end_matches('/').to_string(),
            forge_cache_ttl: crate::forge_cache::FORGE_CACHE_TTL,
            steer_timeout: STEER_TIMEOUT,
            stop_deadline: STOP_DEADLINE,
            lost_session_grace: LOST_SESSION_GRACE,
            tools_listing_grace: TOOLS_LISTING_GRACE,
            client_tool_timeout: CLIENT_TOOL_TIMEOUT,
            database_pool_size: optional(lookup, "MYCELIUM_DATABASE_POOL_SIZE").map(|size| size.trim().parse()).transpose()?.unwrap_or(DATABASE_POOL_SIZE),
            database_acquire_timeout: optional(lookup, "MYCELIUM_DATABASE_ACQUIRE_TIMEOUT_SECONDS").map(|seconds| seconds.trim().parse().map(Duration::from_secs)).transpose()?.unwrap_or(DATABASE_ACQUIRE_TIMEOUT),
            stream_recheck_interval: STREAM_RECHECK_INTERVAL,
            stream_heartbeat_interval: STREAM_HEARTBEAT_INTERVAL,
            stream_capacity: STREAM_CAPACITY,
            environment: optional(lookup, "MYCELIUM_ENVIRONMENT").unwrap_or_else(|| "production".into()),
            trace_kept_in_full: TRACE_KEPT_IN_FULL,
            git_timeout: GIT_TIMEOUT,
            clock: Utc::now,
            public_fetch: PublicFetchRouting::default(),
        })
    }

    pub fn is_operator(&self, email: &str) -> bool {
        let email = email.to_lowercase();

        if !self.operators.is_empty() {
            return self.operators.contains(&email);
        }

        let default = self.allowed_emails.first().or(self.dev_login.as_ref());

        default.is_some_and(|operator| operator.to_lowercase() == email)
    }
}
