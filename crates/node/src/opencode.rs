use crate::config::{create_private_directory, write_private_file_at};
use mycelium_keeper::relay::{KeyHeader, RELAY_URL_ENV, Relay};
use mycelium_proto::api::ModelProviderKind;
use mycelium_proto::link::AgentProvider;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub const RELEASES: &str = "https://github.com/anomalyco/opencode/releases";
pub const KNOWN_PROVIDERS: [&str; 3] = ["anthropic", "openrouter", "subq"];
const CONFIG_ENV: &str = "OPENCODE_CONFIG_CONTENT";
const NO_SELF_UPDATE_ENV: &str = "OPENCODE_DISABLE_AUTOUPDATE";
const KEY_PLACEHOLDER: &str = "held-by-mycelium";

pub fn relay(provider: AgentProvider) -> Relay {
    let key_header = match provider.kind {
        ModelProviderKind::OpenaiCompatible => KeyHeader::Bearer,
        ModelProviderKind::Anthropic => KeyHeader::ApiKey,
    };

    Relay { name: provider.name, address: provider.address, key_header, key: provider.key }
}

pub fn env(provider: &AgentProvider, model: Option<&str>, instructions: Option<&Path>) -> Vec<(String, String)> {
    let known = KNOWN_PROVIDERS.contains(&provider.id.as_str());
    let models: Map<String, Value> = provider.models.iter().map(|model| (model.clone(), if known { json!({}) } else { json!({"name": model}) })).collect();
    let mut settings = json!({"options": {"baseURL": format!("{{env:{RELAY_URL_ENV}}}"), "apiKey": KEY_PLACEHOLDER}, "models": models});

    if known {
        settings["whitelist"] = json!(provider.models);
    } else {
        settings["name"] = json!(provider.name);
        settings["npm"] = match provider.kind {
            ModelProviderKind::OpenaiCompatible => json!("@ai-sdk/openai-compatible"),
            ModelProviderKind::Anthropic => json!("@ai-sdk/anthropic"),
        };
    }

    let offered = |asked: &&str| asked.strip_prefix(&format!("{}/", provider.id)).is_some_and(|name| provider.models.iter().any(|model| model == name));
    let model = model.filter(offered).map(str::to_string).or_else(|| provider.models.first().map(|first| format!("{}/{first}", provider.id)));
    let mut config = json!({"enabled_providers": [provider.id], "provider": {provider.id.clone(): settings}});

    if let Some(model) = model {
        config["model"] = json!(model);
    }

    if let Some(instructions) = instructions {
        config["instructions"] = json!([instructions]);
    }

    vec![(CONFIG_ENV.to_string(), config.to_string()), (NO_SELF_UPDATE_ENV.to_string(), "1".to_string())]
}

pub fn write_instructions(session_dir: &Path, text: &str) -> std::io::Result<PathBuf> {
    create_private_directory(session_dir)?;
    let path = session_dir.join("instructions.md");
    let _ = std::fs::remove_file(&path);
    write_private_file_at(&path, text.as_bytes(), true)?;

    Ok(path)
}

pub fn download(releases: &str, version: &str) -> Result<String, String> {
    let system = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let processor = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => return Err(format!("OpenCode has no build for this node's processor, {other}.")),
    };
    let baseline = if processor == "x64" && !has_avx2() { "-baseline" } else { "" };
    let libc = if system == "linux" && uses_musl() { "-musl" } else { "" };
    let archive = if system == "linux" { "tar.gz" } else { "zip" };
    let release = match version {
        "latest" => "latest/download".to_string(),
        version => format!("download/v{}", version.trim_start_matches('v')),
    };

    Ok(format!("{}/{release}/opencode-{system}-{processor}{baseline}{libc}.{archive}", releases.trim_end_matches('/')))
}

#[cfg(target_arch = "x86_64")]
fn has_avx2() -> bool {
    std::is_x86_feature_detected!("avx2")
}

#[cfg(not(target_arch = "x86_64"))]
fn has_avx2() -> bool {
    false
}

fn uses_musl() -> bool {
    let libraries = std::fs::read_dir("/lib").into_iter().flatten().flatten();

    libraries.filter_map(|entry| entry.file_name().into_string().ok()).any(|name| name.starts_with("ld-musl-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(id: &str) -> AgentProvider {
        AgentProvider { id: id.into(), name: "Example".into(), kind: ModelProviderKind::OpenaiCompatible, address: "https://models.example.com/v1".into(), models: vec!["small".into(), "large".into()], key: Some("placeholder-key".into()) }
    }

    fn config(env: &[(String, String)]) -> Value {
        serde_json::from_str(&env.iter().find(|(name, _)| name == CONFIG_ENV).unwrap().1).unwrap()
    }

    #[test]
    fn opencode_is_told_about_one_provider_and_never_its_key() {
        let env = env(&provider("subq"), Some("subq/large"), None);

        assert!(!format!("{env:?}").contains("placeholder-key"));
        let config = config(&env);
        assert_eq!(config["enabled_providers"], json!(["subq"]));
        assert_eq!(config["model"], "subq/large");
        assert_eq!(config["provider"]["subq"]["options"]["baseURL"], "{env:MYCELIUM_RELAY_URL}");
        assert!(config["provider"]["subq"].get("npm").is_none(), "OpenCode knows how to talk to SubQ itself");
    }

    #[test]
    fn a_provider_opencode_does_not_know_is_described_in_full() {
        let config = config(&env(&provider("mycelium-1"), Some("another/model"), None));

        assert_eq!(config["model"], "mycelium-1/small");
        assert_eq!(config["provider"]["mycelium-1"]["npm"], "@ai-sdk/openai-compatible");
        assert_eq!(config["provider"]["mycelium-1"]["models"]["large"]["name"], "large");
    }

    #[test]
    fn a_version_is_downloaded_from_its_own_release() {
        assert!(download("https://example.com/releases/", "2.5.1").unwrap().starts_with("https://example.com/releases/download/v2.5.1/opencode-"));
        assert!(download("https://example.com/releases", "latest").unwrap().starts_with("https://example.com/releases/latest/download/opencode-"));
    }
}
