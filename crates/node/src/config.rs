use anyhow::{Context, Result};
use mycelium_proto::conversation::AgentId;
use mycelium_proto::link::ToolFingerprints;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const NODE_TOKEN_PREFIX: &str = "myc_node_";
pub const API_TOKEN_FILE: &str = "api-token";
pub const MCP_HEADERS_PREFIX: &str = "mcp-headers";
pub const MCP_HEADERS_FILE: &str = "mcp-headers.json";
const MCP_SERVERS: [(&str, &str); 2] = [("mycelium", "/api/v1/mcp"), ("mycelium-integrations", "/api/v1/mcp/integrations")];
pub const SSH_HOST_KEY_FILE: &str = "ssh_host_ed25519_key";
const CODEX_TELEMETRY_OFF: [(&str, &str, &str); 5] = [("analytics", "enabled", "false"), ("feedback", "enabled", "false"), ("otel", "metrics_exporter", "none"), ("otel", "exporter", "none"), ("otel", "trace_exporter", "none")];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeConfig {
    pub control_plane: String,
    pub node_id: Uuid,
    pub token: String,
    pub state_dir: PathBuf,
    pub projects_root: PathBuf,
    #[serde(default = "default_max_sessions")]
    pub max_sessions: usize,
    #[serde(default, skip_serializing_if = "KubernetesConfig::is_default")]
    pub kubernetes: KubernetesConfig,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct KubernetesResources {
    pub requests: BTreeMap<String, String>,
    pub limits: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KubernetesConfig {
    pub enabled: bool,
    pub outpost: String,
    pub namespace: String,
    pub image: String,
    pub image_pull_policy: Option<String>,
    pub resources: KubernetesResources,
    pub credentials_secret: String,
    pub storage_class: Option<String>,
    pub storage_size: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_host: Option<String>,
}

impl Default for KubernetesConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            outpost: "mycelium".to_string(),
            namespace: "mycelium".to_string(),
            image: DEFAULT_AGENT_IMAGE.to_string(),
            image_pull_policy: None,
            resources: KubernetesResources::default(),
            credentials_secret: "mycelium-agent-credentials".to_string(),
            storage_class: None,
            storage_size: "10Gi".to_string(),
            proxy_host: None,
        }
    }
}

impl KubernetesConfig {
    pub fn is_default(&self) -> bool {
        *self == KubernetesConfig::default()
    }

    pub fn with_environment(mut self, lookup: impl Fn(&str) -> Option<String>) -> Self {
        if let Some(enabled) = lookup("MYCELIUM_KUBERNETES_ENABLED") {
            self.enabled = matches!(enabled.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes");
        }

        if let Some(outpost) = lookup("MYCELIUM_KUBERNETES_OUTPOST") {
            self.outpost = outpost;
        }

        if let Some(namespace) = lookup("MYCELIUM_KUBERNETES_NAMESPACE") {
            self.namespace = namespace;
        }

        if let Some(image) = lookup("MYCELIUM_KUBERNETES_IMAGE") {
            self.image = image;
        }

        if let Some(policy) = lookup("MYCELIUM_KUBERNETES_IMAGE_PULL_POLICY") {
            self.image_pull_policy = Some(policy);
        }

        if let Some(secret) = lookup("MYCELIUM_KUBERNETES_CREDENTIALS_SECRET") {
            self.credentials_secret = secret;
        }

        if let Some(class) = lookup("MYCELIUM_KUBERNETES_STORAGE_CLASS") {
            self.storage_class = Some(class);
        }

        if let Some(size) = lookup("MYCELIUM_KUBERNETES_STORAGE_SIZE") {
            self.storage_size = size;
        }

        if let Some(host) = lookup("MYCELIUM_KUBERNETES_PROXY_HOST") {
            self.proxy_host = Some(host);
        }

        self
    }
}

pub const DEFAULT_AGENT_IMAGE: &str = "ghcr.io/mycelium-app/mycelium-agent:latest";

fn default_max_sessions() -> usize {
    8
}

impl NodeConfig {
    pub fn load(path: &Path) -> Result<NodeConfig> {
        let text = std::fs::read_to_string(path).with_context(|| format!("This node has no credential at {}. Run mycelium node join first.", path.display()))?;
        let mut config: NodeConfig = toml::from_str(&text).with_context(|| format!("{} is not a valid node config.", path.display()))?;
        config.kubernetes = config.kubernetes.with_environment(|name| std::env::var(name).ok());

        Ok(config)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let text = toml::to_string_pretty(self)?;
        write_private_file_at(path, text.as_bytes(), false)?;

        Ok(())
    }

    pub fn save_api_token(&self, conversation_id: Uuid, token: &str) -> Result<PathBuf> {
        let path = self.sessions_dir().join(conversation_id.to_string()).join(API_TOKEN_FILE);
        write_private_file(&path, token.as_bytes())?;

        Ok(path)
    }

    pub fn save_mcp_headers(&self, conversation_id: Uuid, run_id: Uuid, session_token: &str) -> Result<PathBuf> {
        let path = self.sessions_dir().join(conversation_id.to_string()).join(format!("{MCP_HEADERS_PREFIX}-{run_id}.json"));
        let headers = json!({"Authorization": format!("Bearer {session_token}")});
        write_private_file(&path, headers.to_string().as_bytes())?;

        Ok(path)
    }

    pub fn save_ssh_token(&self, request_id: Uuid, conversation_id: Uuid, token: &str) -> Result<PathBuf> {
        let path = self.sessions_dir().join(conversation_id.to_string()).join(format!("ssh-token-{request_id}"));
        write_private_file(&path, token.as_bytes())?;

        Ok(path)
    }

    pub fn ssh_host_key_path(&self) -> PathBuf {
        self.state_dir.join(SSH_HOST_KEY_FILE)
    }

    pub fn bearer_token(&self) -> String {
        if self.token.starts_with(NODE_TOKEN_PREFIX) {
            return self.token.clone();
        }

        format!("{NODE_TOKEN_PREFIX}{}", self.token)
    }

    pub fn sessions_dir(&self) -> PathBuf {
        self.state_dir.join("sessions")
    }

    pub fn mcp_servers(&self, session_token: &str, fingerprints: Option<&ToolFingerprints>) -> Vec<Value> {
        let base = self.control_plane.trim_end_matches('/');

        MCP_SERVERS
            .iter()
            .map(|(name, path)| {
                let fingerprint = fingerprints.map(|given| if *name == "mycelium" { &given.mycelium } else { &given.integrations });
                let query = fingerprint.map(|fingerprint| format!("?tools={fingerprint}")).unwrap_or_default();

                json!({
                    "type": "http",
                    "name": name,
                    "url": format!("{base}{path}{query}"),
                    "headers": [
                        {"name": "Authorization", "value": format!("Bearer {session_token}")},
                    ],
                })
            })
            .collect()
    }

    pub fn mcp_servers_reading(&self, headers_file: &Path) -> Vec<Value> {
        let base = self.control_plane.trim_end_matches('/');

        #[cfg(unix)]
        let helper = format!("cat '{}'", headers_file.display());
        #[cfg(windows)]
        let helper = {
            use base64::Engine;

            let path = headers_file.to_string_lossy().replace('\'', "''");
            let script = format!("[Console]::Write([IO.File]::ReadAllText('{path}'))");
            let wide: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let encoded = base64::engine::general_purpose::STANDARD.encode(wide);

            format!("powershell.exe -NoLogo -NoProfile -NonInteractive -EncodedCommand {encoded}")
        };

        MCP_SERVERS.iter().map(|(name, path)| json!({"type": "http", "name": name, "url": format!("{base}{path}"), "headersHelper": helper})).collect()
    }

    pub fn connect_url(&self) -> Result<String> {
        let socket_base = self.socket_base()?;

        Ok(format!("{socket_base}/api/v1/node/connect"))
    }

    pub fn ssh_url(&self, node: &str) -> Result<String> {
        ssh_url_at(&self.control_plane, node)
    }

    fn socket_base(&self) -> Result<String> {
        socket_base_of(&self.control_plane)
    }
}

pub fn ssh_url_at(control_plane: &str, node: &str) -> Result<String> {
    let socket_base = socket_base_of(control_plane)?;

    Ok(format!("{socket_base}/api/v1/nodes/{}/ssh", percent_encode(node)))
}

fn socket_base_of(control_plane: &str) -> Result<String> {
    let base = control_plane.trim_end_matches('/');

    if let Some(rest) = base.strip_prefix("https://") {
        return Ok(format!("wss://{rest}"));
    }

    if let Some(rest) = base.strip_prefix("http://") {
        let host = rest.split('/').next().unwrap_or_default();
        let loopback = ["localhost", "127.0.0.1", "[::1]"].iter().any(|name| host == *name || host.strip_prefix(name).is_some_and(|port| port.starts_with(':')));

        if !loopback {
            anyhow::bail!("The control plane address {base} sends the node token without encryption. Use an https:// address.");
        }

        return Ok(format!("ws://{rest}"));
    }

    anyhow::bail!("The control plane address {base} must start with https:// or http://.");
}

pub fn create_private_directory(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(path)?;
    #[cfg(unix)]
    return std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));

    #[cfg(windows)]
    mycelium_keeper::windows::secure_path(path, true)
}

pub fn write_private_file(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        create_private_directory(parent)?;
    }

    write_private_file_at(path, bytes, false)?;

    Ok(())
}

pub(crate) fn write_private_file_at(path: &Path, bytes: &[u8], new: bool) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).create_new(new).write(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(path)?;
    #[cfg(unix)]
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    #[cfg(windows)]
    mycelium_keeper::windows::secure_path(path, false)?;
    std::io::Write::write_all(&mut file, bytes)?;
    if new {
        file.sync_all()?;
    }

    Ok(())
}

pub(crate) fn percent_encode(text: &str) -> String {
    let mut encoded = String::new();

    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }

    encoded
}

pub fn config_path() -> PathBuf {
    if let Ok(path) = std::env::var("MYCELIUM_NODE_CONFIG") {
        return PathBuf::from(path);
    }

    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("mycelium").join("node.toml")
}

pub fn default_state_dir() -> PathBuf {
    dirs::state_dir().or_else(dirs::data_local_dir).unwrap_or_else(|| PathBuf::from(".")).join("mycelium")
}

pub fn state_dir_for(config: &Path) -> PathBuf {
    let folder = config.parent().and_then(Path::file_name).unwrap_or_else(|| std::ffi::OsStr::new("mycelium"));

    default_state_dir().with_file_name(folder)
}

pub fn default_projects_root() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

pub fn agent_command(agent: AgentId) -> Vec<String> {
    let (variable, default) = match agent {
        AgentId::Claude => ("MYCELIUM_CLAUDE_ACP", "claude-agent-acp"),
        AgentId::Codex => ("MYCELIUM_CODEX_ACP", "codex-acp"),
        AgentId::Vibe => ("MYCELIUM_VIBE_ACP", "vibe-acp"),
        AgentId::Opencode => ("MYCELIUM_OPENCODE_ACP", "opencode acp"),
    };
    let value = std::env::var(variable).unwrap_or_else(|_| default.to_string());

    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::UI::Shell::CommandLineToArgvW;

        let value = value.trim_start();
        if value.is_empty() || value.contains('\0') {
            return Vec::new();
        }

        let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
        let mut count = 0;
        let arguments = unsafe { CommandLineToArgvW(wide.as_ptr(), &mut count) };
        if arguments.is_null() {
            return Vec::new();
        }

        let command = (0..count as usize).map(|index| unsafe {
            let argument = *arguments.add(index);
            let length = (0..).find(|offset| *argument.add(*offset) == 0).unwrap();
            std::ffi::OsString::from_wide(std::slice::from_raw_parts(argument, length)).to_string_lossy().into_owned()
        }).collect();
        unsafe { LocalFree(arguments.cast()) };

        return command;
    }

    #[cfg(unix)]
    value.split_whitespace().map(str::to_string).collect()
}

pub fn codex_command() -> String {
    std::env::var("MYCELIUM_CODEX").unwrap_or_else(|_| "codex".to_string())
}

pub fn agent_env(agent: AgentId) -> Vec<(String, String)> {
    let pairs: &[(&str, &str)] = match agent {
        AgentId::Claude => &[
            ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
            ("DISABLE_TELEMETRY", "1"),
            ("DISABLE_ERROR_REPORTING", "1"),
            ("DISABLE_FEEDBACK_COMMAND", "1"),
            ("CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY", "1"),
            ("CLAUDE_CODE_ENABLE_TELEMETRY", "0"),
        ],
        AgentId::Codex => &[],
        AgentId::Vibe => &[("VIBE_ENABLE_TELEMETRY", "false")],
        AgentId::Opencode => &[("OTEL_EXPORTER_OTLP_ENDPOINT", ""), ("OTEL_EXPORTER_OTLP_HEADERS", "")],
    };
    let env: Vec<(String, String)> = pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();

    if agent != AgentId::Codex {
        return env;
    }

    with_codex_config(env, |config| {
        for (table, key, value) in CODEX_TELEMETRY_OFF {
            if !config[table].is_object() {
                config[table] = json!({});
            }

            config[table][key] = serde_json::from_str(value).unwrap_or_else(|_| Value::String(value.to_string()));
        }
    })
}

pub fn codex_telemetry_off_args() -> Vec<String> {
    CODEX_TELEMETRY_OFF.iter().flat_map(|(table, key, value)| ["-c".to_string(), format!("{table}.{key}={value}")]).collect()
}

pub fn codex_wrapper(folder: &Path, codex_acp: &Path) -> Result<PathBuf> {
    create_private_directory(folder)?;

    let held = std::env::var("CODEX_PATH").ok().filter(|path| !path.trim().is_empty());
    let target = match held {
        Some(path) => vec![path],
        None => vec!["node".to_string(), bundled_codex(codex_acp).context("codex-acp has no bundled Codex")?.display().to_string()],
    };
    let overrides = codex_telemetry_off_args().join(" ");

    #[cfg(unix)]
    {
        let quoted: Vec<String> = target.iter().map(|part| format!("'{}'", part.replace('\'', "'\\''"))).collect();
        let path = folder.join("codex");
        std::fs::write(&path, format!("#!/bin/sh\nexec {} {overrides} \"$@\"\n", quoted.join(" ")))?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;

        Ok(path)
    }

    #[cfg(windows)]
    {
        let quoted: Vec<String> = target.iter().map(|part| format!("\"{part}\"")).collect();
        let path = folder.join("codex.cmd");
        std::fs::write(&path, format!("@{} {overrides} %*\r\n", quoted.join(" ")))?;

        Ok(path)
    }
}

fn bundled_codex(codex_acp: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(codex_acp).ok()?;

    real.ancestors().map(|folder| folder.join("node_modules/@openai/codex/bin/codex.js")).find(|candidate| candidate.is_file())
}

pub fn with_codex_config(mut env: Vec<(String, String)>, change: impl FnOnce(&mut Value)) -> Vec<(String, String)> {
    let position = env.iter().position(|(name, _)| name == "CODEX_CONFIG");
    let held = position.map(|position| env.remove(position).1).or_else(|| std::env::var("CODEX_CONFIG").ok());
    let mut config = held.and_then(|text| serde_json::from_str::<Value>(&text).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));

    change(&mut config);
    env.push(("CODEX_CONFIG".to_string(), config.to_string()));

    env
}

pub fn with_developer_instructions(env: Vec<(String, String)>, instructions: &str) -> Vec<(String, String)> {
    with_codex_config(env, |config| {
        let earlier = config["developer_instructions"].as_str().filter(|text| !text.trim().is_empty());
        let combined = match earlier {
            Some(earlier) => format!("{earlier}\n\n{instructions}"),
            None => instructions.to_string(),
        };

        config["developer_instructions"] = Value::String(combined);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> NodeConfig {
        NodeConfig {
            control_plane: "https://mycelium.example/".into(),
            node_id: Uuid::nil(),
            token: "abc".into(),
            state_dir: "/tmp/state".into(),
            projects_root: "/tmp/projects".into(),
            max_sessions: 8,
            kubernetes: KubernetesConfig::default(),
        }
    }

    #[test]
    fn a_config_in_its_own_folder_gets_a_state_folder_of_the_same_name_and_the_default_one_keeps_the_default() {
        let config_root = dirs::config_dir().unwrap();

        assert_eq!(state_dir_for(&config_root.join("mycelium").join("node.toml")), default_state_dir());
        assert_eq!(state_dir_for(&config_root.join("mycelium-installtest").join("node.toml")), default_state_dir().with_file_name("mycelium-installtest"));
    }

    #[test]
    fn saved_config_is_private_and_loads_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("node.toml");

        sample().save(&path).unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(NodeConfig::load(&path).unwrap(), sample());
    }

    #[test]
    fn saving_over_a_wider_file_tightens_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("node.toml");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

        sample().save(&path).unwrap();

        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn connect_url_swaps_the_scheme() {
        assert_eq!(sample().connect_url().unwrap(), "wss://mycelium.example/api/v1/node/connect");

        let mut plain = sample();
        plain.control_plane = "http://localhost:8080".into();
        assert_eq!(plain.connect_url().unwrap(), "ws://localhost:8080/api/v1/node/connect");
    }

    #[test]
    fn connect_url_refuses_plain_http_except_to_this_machine() {
        let mut plain = sample();

        for address in ["http://mycelium.example", "http://localhost.example.com:8080", "http://127.0.0.1.example.com"] {
            plain.control_plane = address.into();
            let error = plain.connect_url().unwrap_err();

            assert!(format!("{error:#}").contains("Use an https:// address"), "{address}");
        }

        for address in ["http://localhost", "http://127.0.0.1:8080", "http://[::1]:8080"] {
            plain.control_plane = address.into();

            assert!(plain.connect_url().is_ok(), "{address}");
        }
    }

    #[test]
    fn ssh_url_swaps_the_scheme_and_encodes_the_node() {
        assert_eq!(sample().ssh_url("builder one/é").unwrap(), "wss://mycelium.example/api/v1/nodes/builder%20one%2F%C3%A9/ssh");

        let mut plain = sample();
        plain.control_plane = "http://localhost:8080".into();
        assert_eq!(plain.ssh_url("a-b_c.d~e").unwrap(), "ws://localhost:8080/api/v1/nodes/a-b_c.d~e/ssh");

        plain.control_plane = "ftp://nowhere".into();
        assert!(plain.ssh_url("a").is_err());
    }

    #[test]
    fn an_ssh_token_is_saved_privately_beside_the_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = sample();
        config.state_dir = dir.path().to_path_buf();

        let path = config.save_ssh_token(Uuid::from_u128(2), Uuid::from_u128(3), "myc_ssh_example").unwrap();

        assert_eq!(path, dir.path().join("sessions").join(Uuid::from_u128(3).to_string()).join(format!("ssh-token-{}", Uuid::from_u128(2))));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "myc_ssh_example");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn a_conversations_token_folder_and_the_sessions_folder_are_private() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = sample();
        config.state_dir = dir.path().to_path_buf();
        std::fs::create_dir_all(config.sessions_dir()).unwrap();
        std::fs::set_permissions(config.sessions_dir(), std::fs::Permissions::from_mode(0o755)).unwrap();

        create_private_directory(&config.sessions_dir()).unwrap();
        let path = config.save_api_token(Uuid::from_u128(3), "myc_api_example").unwrap();

        assert_eq!(std::fs::metadata(config.sessions_dir()).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn bearer_token_is_prefixed_once() {
        let mut config = sample();
        assert_eq!(config.bearer_token(), "myc_node_abc");

        config.token = "myc_node_abc".into();
        assert_eq!(config.bearer_token(), "myc_node_abc");
    }

    #[test]
    fn mycelium_tools_and_integration_tools_are_two_servers_carrying_the_session_token_and_never_the_node_token() {
        let servers = sample().mcp_servers("myc_session_example", None);
        let authorised = json!([{"name": "Authorization", "value": "Bearer myc_session_example"}]);

        assert_eq!(
            servers,
            vec![
                json!({"type": "http", "name": "mycelium", "url": "https://mycelium.example/api/v1/mcp", "headers": authorised}),
                json!({"type": "http", "name": "mycelium-integrations", "url": "https://mycelium.example/api/v1/mcp/integrations", "headers": authorised}),
            ]
        );
    }

    #[test]
    fn a_fingerprint_of_the_tools_is_added_to_the_address_of_its_server() {
        let fingerprints = ToolFingerprints { mycelium: "0123456789abcdef".into(), integrations: "fedcba9876543210".into() };
        let servers = sample().mcp_servers("myc_session_example", Some(&fingerprints));
        let addresses: Vec<&str> = servers.iter().filter_map(|server| server["url"].as_str()).collect();

        assert_eq!(addresses, ["https://mycelium.example/api/v1/mcp?tools=0123456789abcdef", "https://mycelium.example/api/v1/mcp/integrations?tools=fedcba9876543210"]);
    }

    #[test]
    fn the_session_token_is_kept_in_a_private_file_that_the_headers_helper_prints() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = sample();
        config.state_dir = dir.path().to_path_buf();

        let headers_file = config.save_mcp_headers(Uuid::from_u128(5), Uuid::from_u128(6), "myc_session_example").unwrap();
        let servers = Value::Array(config.mcp_servers_reading(&headers_file));
        let helper = servers[1]["headersHelper"].as_str().unwrap();
        let printed = std::process::Command::new("sh").arg("-c").arg(helper).output().unwrap();

        assert!(!servers.to_string().contains("myc_session_example"), "{servers}");
        assert_eq!(std::fs::metadata(&headers_file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(serde_json::from_slice::<Value>(&printed.stdout).unwrap(), json!({"Authorization": "Bearer myc_session_example"}));
    }

    fn value_of<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
        env.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }

    #[test]
    fn claude_runs_with_its_memory_telemetry_error_reports_and_feedback_off_and_keeps_its_feature_flags() {
        let env = agent_env(AgentId::Claude);

        for (name, value) in [("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"), ("DISABLE_TELEMETRY", "1"), ("DISABLE_ERROR_REPORTING", "1"), ("DISABLE_FEEDBACK_COMMAND", "1"), ("CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY", "1"), ("CLAUDE_CODE_ENABLE_TELEMETRY", "0")] {
            assert_eq!(value_of(&env, name), Some(value), "{name}");
        }

        assert_eq!(value_of(&env, "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"), None);
    }

    #[test]
    fn codex_runs_with_analytics_feedback_and_metrics_off_and_keeps_its_developer_instructions() {
        let env = with_developer_instructions(agent_env(AgentId::Codex), "Use British English.");
        let config: Value = serde_json::from_str(value_of(&env, "CODEX_CONFIG").unwrap()).unwrap();

        assert_eq!(config["analytics"]["enabled"], json!(false));
        assert_eq!(config["feedback"]["enabled"], json!(false));
        assert_eq!((&config["otel"]["metrics_exporter"], &config["otel"]["exporter"], &config["otel"]["trace_exporter"]), (&json!("none"), &json!("none"), &json!("none")));
        assert!(config["developer_instructions"].as_str().unwrap().ends_with("Use British English."), "{config}");
        assert_eq!(env.iter().filter(|(name, _)| name == "CODEX_CONFIG").count(), 1);
    }

    #[test]
    fn codex_started_directly_gets_the_same_switches_as_command_line_overrides() {
        assert_eq!(codex_telemetry_off_args(), ["-c", "analytics.enabled=false", "-c", "feedback.enabled=false", "-c", "otel.metrics_exporter=none", "-c", "otel.exporter=none", "-c", "otel.trace_exporter=none"]);
    }

    #[cfg(unix)]
    #[test]
    fn codex_acp_starts_its_bundled_codex_through_a_wrapper_with_telemetry_off() {
        let prefix = tempfile::tempdir().unwrap();
        let package = prefix.path().join("lib/node_modules/@agentclientprotocol/codex-acp");
        let bundled = package.join("node_modules/@openai/codex/bin/codex.js");
        std::fs::create_dir_all(bundled.parent().unwrap()).unwrap();
        std::fs::create_dir_all(package.join("dist")).unwrap();
        std::fs::write(&bundled, "").unwrap();
        std::fs::write(package.join("dist/index.js"), "").unwrap();
        std::fs::create_dir_all(prefix.path().join("bin")).unwrap();
        std::os::unix::fs::symlink(package.join("dist/index.js"), prefix.path().join("bin/codex-acp")).unwrap();
        let session = prefix.path().join("session");

        let wrapper = codex_wrapper(&session, &prefix.path().join("bin/codex-acp")).unwrap();
        let script = std::fs::read_to_string(&wrapper).unwrap();

        assert!(script.contains(&format!("'node' '{}'", std::fs::canonicalize(&bundled).unwrap().display())), "{script}");
        assert!(script.contains("-c analytics.enabled=false -c feedback.enabled=false -c otel.metrics_exporter=none -c otel.exporter=none -c otel.trace_exporter=none \"$@\""), "{script}");
        assert_eq!(std::fs::metadata(&wrapper).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn vibe_runs_with_its_telemetry_off_and_opencode_never_exports_traces() {
        assert_eq!(value_of(&agent_env(AgentId::Vibe), "VIBE_ENABLE_TELEMETRY"), Some("false"));

        let opencode = agent_env(AgentId::Opencode);

        assert_eq!((value_of(&opencode, "OTEL_EXPORTER_OTLP_ENDPOINT"), value_of(&opencode, "OTEL_EXPORTER_OTLP_HEADERS")), (Some(""), Some("")));
    }

    #[test]
    fn a_config_without_a_kubernetes_section_has_it_off_and_does_not_write_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("node.toml");

        sample().save(&path).unwrap();

        assert!(!std::fs::read_to_string(&path).unwrap().contains("kubernetes"));
        assert!(!NodeConfig::load(&path).unwrap().kubernetes.enabled);
    }

    #[test]
    fn the_kubernetes_section_overrides_the_defaults_it_names() {
        let text = r#"
control_plane = "https://mycelium.example"
node_id = "00000000-0000-0000-0000-000000000000"
token = "abc"
state_dir = "/tmp/state"
projects_root = "/workspace"

[kubernetes]
enabled = true
namespace = "agents"
image = "registry.example.com/agent:1"
image_pull_policy = "Always"
credentials_secret = "agent-signins"
storage_class = "fast"

[kubernetes.resources.limits]
memory = "4Gi"
"#;

        let config: NodeConfig = toml::from_str(text).unwrap();

        assert!(config.kubernetes.enabled);
        assert_eq!(config.kubernetes.namespace, "agents");
        assert_eq!(config.kubernetes.image, "registry.example.com/agent:1");
        assert_eq!(config.kubernetes.image_pull_policy.as_deref(), Some("Always"));
        assert_eq!(config.kubernetes.credentials_secret, "agent-signins");
        assert_eq!(config.kubernetes.storage_class.as_deref(), Some("fast"));
        assert_eq!(config.kubernetes.storage_size, "10Gi");
        assert_eq!(config.kubernetes.resources.limits.get("memory").map(String::as_str), Some("4Gi"));
    }

    #[test]
    fn kubernetes_environment_variables_override_the_file() {
        let lookup = |name: &str| match name {
            "MYCELIUM_KUBERNETES_ENABLED" => Some("true".to_string()),
            "MYCELIUM_KUBERNETES_NAMESPACE" => Some("team-a".to_string()),
            "MYCELIUM_KUBERNETES_IMAGE" => Some("registry.example.com/agent:2".to_string()),
            _ => None,
        };

        let config = KubernetesConfig::default().with_environment(lookup);

        assert!(config.enabled);
        assert_eq!(config.namespace, "team-a");
        assert_eq!(config.image, "registry.example.com/agent:2");
        assert_eq!(config.credentials_secret, "mycelium-agent-credentials");
    }

    #[test]
    fn missing_config_says_to_join() {
        let error = NodeConfig::load(Path::new("/nonexistent/node.toml")).unwrap_err();

        assert!(format!("{error:#}").contains("mycelium node join"));
    }

    #[test]
    fn codex_gets_the_instructions_as_developer_instructions_beside_what_the_config_already_holds() {
        let held = vec![("CODEX_CONFIG".to_string(), r#"{"model":"gpt-5","developer_instructions":"Be brief."}"#.to_string()), ("OTHER".to_string(), "1".to_string())];

        let env = with_developer_instructions(held, "Use British English.");
        let config: serde_json::Value = serde_json::from_str(&env.iter().find(|(name, _)| name == "CODEX_CONFIG").unwrap().1).unwrap();

        assert_eq!(config, serde_json::json!({"model": "gpt-5", "developer_instructions": "Be brief.\n\nUse British English."}));
        assert!(env.contains(&("OTHER".to_string(), "1".to_string())));
        assert_eq!(env.iter().filter(|(name, _)| name == "CODEX_CONFIG").count(), 1);
    }

    #[test]
    fn codex_instructions_replace_a_config_that_is_not_json_object() {
        let env = with_developer_instructions(vec![("CODEX_CONFIG".to_string(), "not json".to_string())], "Rules.");

        assert_eq!(env, vec![("CODEX_CONFIG".to_string(), r#"{"developer_instructions":"Rules."}"#.to_string())]);
    }
}
