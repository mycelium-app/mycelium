pub mod authority;
pub mod proxy;
pub mod relay;
pub mod servers;

use crate::config::{create_private_directory, write_private_file_at};
use mycelium_proto::firewall::{Allowance, EventKind, Exchange, Filtered, FirewallEvent, KnownSecret, Match, RuleKind, RuleScope, RuleSet, SHORTEST_ENV_VALUE, SessionContext, Verdict, Way, known_hosts};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};
use tokio::sync::mpsc;
use uuid::Uuid;

const RULES_PREFIX: &str = "rules-";
const RECORDED_FILE: &str = "recorded.json";
const ENV_FILES: [&str; 2] = [".env", ".env.local"];
const SECRET_NAMES: [&str; 8] = ["KEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "CREDENTIAL", "PRIVATE", "AUTH"];
const ORDINARY_VALUES: [&str; 3] = ["production", "development", "true"];
const SHORTEST_GENERATED_VALUE: usize = 16;

#[derive(Debug, Default)]
pub struct Engine {
    rules: HashMap<Uuid, RuleSet>,
    owners: HashMap<Uuid, Uuid>,
    used: HashSet<Uuid>,
    recorded: HashSet<(Uuid, Uuid, String)>,
}

impl Engine {
    pub fn update(&mut self, owner: Uuid, rules: RuleSet) {
        let allowances: Vec<Allowance> = rules.allowances.into_iter().filter(|allowance| !self.used.contains(&allowance.id)).collect();

        self.rules.insert(owner, RuleSet { allowances, ..rules });
    }

    pub fn check(&self, context: &SessionContext, way: Way, kind: EventKind, destination: &str, text: &str) -> Verdict {
        self.rules_for(context).map(|rules| rules.check(context, way, kind, destination, text)).unwrap_or_default()
    }

    pub fn event(&self, context: &SessionContext, exchange: &Exchange<'_>, found: &Match, text: &str) -> FirewallEvent {
        self.rules_for(context).unwrap_or(&RuleSet::default()).event(context, exchange, found, text)
    }

    pub fn filter(&self, context: &SessionContext, exchange: &Exchange<'_>, only: Option<RuleKind>, value: &Value) -> Filtered {
        let mut rules = self.rules_for(context).cloned().unwrap_or_default();

        for rule in rules.rules.iter_mut().filter(|rule| only.is_some_and(|kind| rule.kind != kind)) {
            rule.scope = RuleScope::Only { assistants: Vec::new(), groups: Vec::new() };
        }

        rules.filter(context, exchange, value)
    }

    pub fn use_allowance(&mut self, id: Uuid) -> bool {
        let mut spent = false;

        for rules in self.rules.values_mut() {
            let held = rules.allowances.len();
            rules.allowances.retain(|allowance| allowance.id != id);
            spent |= rules.allowances.len() < held;
        }

        self.used.insert(id);

        spent
    }

    fn rules_for(&self, context: &SessionContext) -> Option<&RuleSet> {
        self.rules.get(self.owners.get(&context.conversation_id)?)
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Session {
    token: String,
    owner: Uuid,
    assistant_id: Option<Uuid>,
    group_id: Option<Uuid>,
    #[serde(default)]
    secret_names: Vec<String>,
    environment: Vec<(String, String)>,
    env_values: Vec<(String, String)>,
    #[serde(default)]
    own_credentials: Vec<(String, String)>,
    #[serde(default)]
    model_hosts: Vec<String>,
    #[serde(default)]
    servers: HashMap<String, String>,
}

impl Session {
    fn secrets(&self) -> Vec<(String, String)> {
        self.environment.iter().filter(|(name, _)| self.secret_names.contains(name)).cloned().collect()
    }

    fn known_secrets(&self) -> Vec<KnownSecret> {
        let mut known: Vec<KnownSecret> = Vec::new();

        for (rule_kind, variables) in [(RuleKind::AgentSecrets, self.secrets()), (RuleKind::EnvValues, self.env_values.clone())] {
            for (variable, _) in variables {
                let Some(service) = known_hosts(&variable) else {
                    continue;
                };

                if !known.iter().any(|secret| secret.rule_kind == rule_kind && secret.variable == variable) {
                    known.push(KnownSecret { rule_kind, variable, hosts: service.hosts.iter().map(ToString::to_string).collect(), forge: service.forge });
                }
            }
        }

        known
    }
}

#[derive(Clone)]
pub struct Firewall {
    pub engine: Arc<RwLock<Engine>>,
    sessions: Arc<RwLock<HashMap<Uuid, Session>>>,
    dir: PathBuf,
    out: mpsc::UnboundedSender<NodeToControl>,
}

fn reading<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn writing<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Firewall {
    pub fn open(state_dir: &Path, out: mpsc::UnboundedSender<NodeToControl>) -> Firewall {
        let firewall = Firewall { engine: Arc::default(), sessions: Arc::default(), dir: state_dir.join("firewall"), out };
        let files = std::fs::read_dir(&firewall.dir).into_iter().flatten().flatten().filter(|entry| entry.file_name().to_string_lossy().starts_with(RULES_PREFIX));

        for kept in files.filter_map(|entry| std::fs::read(entry.path()).ok()).filter_map(|text| serde_json::from_slice(&text).ok()) {
            if let ControlToNode::FirewallRules { owner, rules, mycelium_key_prefixes, control_host, allowances } = kept {
                writing(&firewall.engine).update(owner, RuleSet { rules, mycelium_key_prefixes, control_host, allowances });
            }
        }

        writing(&firewall.engine).recorded = std::fs::read(firewall.dir.join(RECORDED_FILE)).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default();

        for entry in std::fs::read_dir(&firewall.dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let Some(conversation_id) = path.file_stem().and_then(|name| Uuid::parse_str(name.to_str()?).ok()) else {
                continue;
            };
            let Some(session) = std::fs::read(&path).ok().and_then(|text| serde_json::from_slice::<Session>(&text).ok()) else {
                continue;
            };

            writing(&firewall.engine).owners.insert(conversation_id, session.owner);
            writing(&firewall.sessions).insert(conversation_id, session);
        }

        firewall
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn update(&self, owner: Uuid, rules: RuleSet) {
        let without_once = rules.allowances.iter().filter(|allowance| !allowance.once).cloned().collect();
        let kept = ControlToNode::FirewallRules { owner, rules: rules.rules.clone(), mycelium_key_prefixes: rules.mycelium_key_prefixes.clone(), control_host: rules.control_host.clone(), allowances: without_once };

        writing(&self.engine).update(owner, rules);
        self.keep(&format!("{RULES_PREFIX}{owner}.json"), &kept);
    }

    pub fn start_session(&self, conversation_id: Uuid, environment: Vec<(String, String)>, folder: Option<&Path>) -> String {
        let token = Uuid::new_v4().simple().to_string();

        self.change(conversation_id, |session| {
            session.token = token.clone();
            session.environment = environment;
            session.env_values = folder.map(env_values).unwrap_or_default();
            session.servers.clear();
        });

        token
    }

    pub fn set_agent(&self, conversation_id: Uuid, owner: Uuid, assistant_id: Option<Uuid>, group_id: Option<Uuid>, secret_names: Vec<String>) {
        writing(&self.engine).owners.insert(conversation_id, owner);
        self.change(conversation_id, |session| {
            session.owner = owner;
            session.assistant_id = assistant_id;
            session.group_id = group_id;
            session.secret_names.extend(secret_names);
            session.secret_names.sort();
            session.secret_names.dedup();
        });
    }

    pub fn add_environment(&self, conversation_id: Uuid, environment: &[(String, String)]) {
        self.change(conversation_id, |session| {
            let added: Vec<(String, String)> = environment.iter().filter(|variable| !session.environment.contains(variable)).cloned().collect();
            session.environment.extend(added);
        });
    }

    pub fn set_servers(&self, conversation_id: Uuid, servers: HashMap<String, String>) {
        self.change(conversation_id, |session| session.servers = servers);
    }

    pub fn end_session(&self, conversation_id: Uuid) {
        writing(&self.sessions).remove(&conversation_id);
        writing(&self.engine).owners.remove(&conversation_id);
        let _ = std::fs::remove_file(self.dir.join(session_file(conversation_id)));
    }

    pub fn context(&self, conversation_id: Uuid) -> Option<SessionContext> {
        reading(&self.sessions).get(&conversation_id).map(|session| SessionContext {
            conversation_id,
            assistant_id: session.assistant_id,
            group_id: session.group_id,
            secrets: session.secrets(),
            env_values: session.env_values.clone(),
        })
    }

    pub fn conversation_of(&self, token: &str) -> Option<Uuid> {
        reading(&self.sessions).iter().find(|(_, session)| !token.is_empty() && session.token == token).map(|(id, _)| *id)
    }

    pub fn server_address(&self, conversation_id: Uuid, server: &str) -> Option<String> {
        reading(&self.sessions).get(&conversation_id)?.servers.get(server).cloned()
    }

    pub fn filter(&self, context: &SessionContext, exchange: &Exchange<'_>, only: Option<RuleKind>, value: &Value) -> Result<Value, String> {
        let mut engine = writing(&self.engine);
        let filtered = engine.filter(context, exchange, only, value);

        for event in filtered.events {
            let _ = self.out.send(NodeToControl::FirewallEvent(event));
        }

        for id in filtered.allowances {
            if engine.use_allowance(id) {
                let _ = self.out.send(NodeToControl::AllowanceUsed { id });
            }
        }

        filtered.outcome.map_err(|blocked| blocked.message())
    }

    fn change(&self, conversation_id: Uuid, change: impl FnOnce(&mut Session)) {
        let mut sessions = writing(&self.sessions);
        let session = sessions.entry(conversation_id).or_default();
        let (token, reported) = (session.token.clone(), session.known_secrets());
        change(session);
        self.keep(&session_file(conversation_id), session);
        let variables = session.known_secrets();

        if !variables.is_empty() && (session.token != token || variables != reported) {
            let _ = self.out.send(NodeToControl::FirewallKnownSecrets { conversation_id, variables });
        }
    }

    fn keep(&self, name: &str, value: &impl Serialize) {
        let path = self.dir.join(name);
        let staging = self.dir.join(format!("{name}.new"));
        let kept = create_private_directory(&self.dir)
            .and_then(|()| serde_json::to_vec(value).map_err(std::io::Error::other))
            .and_then(|bytes| write_private_file_at(&staging, &bytes, false))
            .and_then(|()| std::fs::rename(&staging, &path));

        if let Err(error) = kept {
            tracing::warn!("could not keep the firewall's {name}: {error}");
        }
    }
}

fn session_file(conversation_id: Uuid) -> String {
    format!("{conversation_id}.json")
}

fn env_values(folder: &Path) -> Vec<(String, String)> {
    ENV_FILES
        .iter()
        .filter_map(|name| std::fs::read_to_string(folder.join(name)).ok())
        .flat_map(|text| parse_env(&text))
        .filter(|(name, value)| value.chars().count() >= SHORTEST_ENV_VALUE && is_secret(name, value))
        .collect()
}

fn is_secret(name: &str, value: &str) -> bool {
    if ORDINARY_VALUES.iter().any(|ordinary| value.eq_ignore_ascii_case(ordinary)) {
        return false;
    }

    match reqwest::Url::parse(value) {
        Ok(url) if url.has_host() => {
            let in_path = url.path_segments().into_iter().flatten().any(looks_generated);

            url.password().is_some() || looks_generated(url.username()) || in_path || url.query_pairs().any(|(_, given)| looks_generated(&given))
        }
        Err(_) if value.contains("://") && value.contains(',') => value.split(',').any(|part| is_secret(name, part.trim())),
        _ => {
            let name = name.to_ascii_uppercase();

            SECRET_NAMES.iter().any(|part| name.contains(part)) || looks_generated(value)
        }
    }
}

fn looks_generated(value: &str) -> bool {
    value.chars().count() >= SHORTEST_GENERATED_VALUE && !value.contains(char::is_whitespace) && value.contains(char::is_alphabetic) && value.contains(|letter: char| letter.is_ascii_digit())
}

fn parse_env(text: &str) -> Vec<(String, String)> {
    let mut values = Vec::new();
    let mut rest = text;

    while !rest.is_empty() {
        let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
        rest = after;

        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((name, value)) = line.split_once('=').filter(|_| !line.starts_with('#')) else {
            continue;
        };
        let value = value.trim_start();
        let quote = value.chars().next().filter(|first| matches!(first, '"' | '\'' | '`'));
        let value = match quote {
            Some(quote) => match value[1..].split_once(quote) {
                Some((inside, _)) => inside.to_string(),
                None => match after.split_once(quote) {
                    Some((inside, later)) => {
                        rest = later.split_once('\n').map_or("", |(_, next)| next);

                        format!("{}\n{inside}", &value[1..])
                    }
                    None => value.to_string(),
                },
            },
            None => value.split_once(" #").map_or(value, |(before, _)| before).trim_end().to_string(),
        };

        values.push((name.trim().to_string(), value));
    }

    values
}

#[cfg(test)]
mod tests {
    use super::*;
    use mycelium_proto::firewall::{FirewallAction, FirewallRule};
    use serde_json::json;

    const SECRET: &str = "ghp_0123456789abcdef";
    const OWNER: Uuid = Uuid::from_u128(5);

    fn secrets_rule() -> FirewallRule {
        FirewallRule { id: Uuid::from_u128(1), kind: RuleKind::AgentSecrets, name: "Agent secrets".into(), way: Way::Outgoing, network_action: FirewallAction::Block, mcp_action: FirewallAction::Block, patterns: Vec::new(), scope: RuleScope::All, enabled: true, never_masked: Vec::new(), not_applied_to: Vec::new() }
    }

    fn start(firewall: &Firewall, conversation_id: Uuid) -> String {
        firewall.set_agent(conversation_id, OWNER, Some(Uuid::from_u128(3)), None, vec!["HUB_SECRET".into()]);

        firewall.start_session(conversation_id, vec![("HUB_SECRET".into(), SECRET.into()), ("LANGUAGE".into(), "British English".into())], None)
    }

    fn send(firewall: &Firewall, conversation_id: Uuid) -> Result<Value, String> {
        let exchange = Exchange { at: chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap(), way: Way::Outgoing, kind: EventKind::Mcp, destination: "Atlas · search", request: "search" };

        firewall.filter(&firewall.context(conversation_id).unwrap(), &exchange, None, &json!({"query": SECRET, "again": SECRET}))
    }

    #[test]
    fn allow_once_lets_exactly_one_call_through_even_when_the_same_rules_arrive_again() {
        let folder = tempfile::tempdir().unwrap();
        let (out, mut sent) = mpsc::unbounded_channel();
        let firewall = Firewall::open(folder.path(), out);
        let conversation_id = Uuid::from_u128(7);
        let once = Allowance { id: Uuid::from_u128(2), rule_id: secrets_rule().id, assistant_id: None, conversation_id: Some(conversation_id), destination: Some("Atlas · search".into()), variable: None, once: true, automatic: false };
        let rules = RuleSet { rules: vec![secrets_rule()], allowances: vec![once.clone()], ..RuleSet::default() };
        start(&firewall, conversation_id);
        firewall.update(OWNER, rules.clone());

        assert!(send(&firewall, conversation_id).is_ok());
        assert_eq!(send(&firewall, conversation_id).unwrap_err(), "Mycelium's firewall held back this call: Agent secrets.");
        firewall.update(OWNER, rules);
        assert!(send(&firewall, conversation_id).is_err());

        let used = std::iter::from_fn(|| sent.try_recv().ok()).filter(|message| *message == NodeToControl::AllowanceUsed { id: once.id }).count();
        assert_eq!(used, 1);
    }

    #[test]
    fn rules_and_a_running_session_outlive_a_restart_of_the_node() {
        let folder = tempfile::tempdir().unwrap();
        let conversation_id = Uuid::from_u128(7);
        let (out, _sent) = mpsc::unbounded_channel();
        let before = Firewall::open(folder.path(), out.clone());
        before.update(OWNER, RuleSet { rules: vec![secrets_rule()], ..RuleSet::default() });
        let token = start(&before, conversation_id);

        let after = Firewall::open(folder.path(), out);

        assert_eq!(after.conversation_of(&token), Some(conversation_id));
        assert_eq!(after.context(conversation_id).unwrap().assistant_id, Some(Uuid::from_u128(3)));
        assert!(send(&after, conversation_id).is_err());

        after.end_session(conversation_id);
        assert!(after.context(conversation_id).is_none());
        assert!(!folder.path().join("firewall").join(session_file(conversation_id)).exists());
    }

    #[test]
    fn each_person_on_a_node_has_their_own_rules_and_plain_settings_are_not_secrets() {
        let folder = tempfile::tempdir().unwrap();
        let (out, _sent) = mpsc::unbounded_channel();
        let firewall = Firewall::open(folder.path(), out);
        let (theirs, mine) = (Uuid::from_u128(7), Uuid::from_u128(8));
        firewall.update(OWNER, RuleSet { rules: vec![secrets_rule()], ..RuleSet::default() });
        start(&firewall, theirs);
        start(&firewall, mine);
        firewall.set_agent(mine, Uuid::from_u128(6), None, None, Vec::new());

        assert!(send(&firewall, theirs).is_err());
        assert!(send(&firewall, mine).is_ok());
        assert_eq!(firewall.context(theirs).unwrap().secrets, [("HUB_SECRET".to_string(), SECRET.to_string())]);
    }

    #[test]
    fn a_session_reports_the_secrets_whose_own_service_is_known_by_name_only() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(".env"), "TELEGRAM_BOT_TOKEN=0123456789:willow-atlas\nGITLAB_TOKEN=placeholder-gitlab\nHUB_TOKEN=orion-0123456789\n").unwrap();
        let (out, mut sent) = mpsc::unbounded_channel();
        let firewall = Firewall::open(folder.path(), out);
        let conversation_id = Uuid::from_u128(7);
        let known = |rule_kind, variable: &str, host: &[&str]| KnownSecret { rule_kind, variable: variable.into(), hosts: host.iter().map(ToString::to_string).collect(), forge: host.is_empty() };
        let github = known(RuleKind::AgentSecrets, "GITHUB_TOKEN", &["github.com", "api.github.com"]);
        let telegram = known(RuleKind::EnvValues, "TELEGRAM_BOT_TOKEN", &["api.telegram.org"]);
        let gitlab = known(RuleKind::EnvValues, "GITLAB_TOKEN", &[]);
        let names = || vec!["GITHUB_TOKEN".to_string(), "HUB_SECRET".to_string()];
        let environment = vec![("GITHUB_TOKEN".to_string(), SECRET.to_string()), ("HUB_SECRET".to_string(), "willow-secret".to_string()), ("GH_TOKEN".to_string(), "a-plain-setting".to_string())];

        firewall.set_agent(conversation_id, OWNER, None, None, names());
        firewall.start_session(conversation_id, environment, Some(folder.path()));
        assert_eq!(sent.try_recv().unwrap(), NodeToControl::FirewallKnownSecrets { conversation_id, variables: vec![github.clone(), telegram.clone(), gitlab.clone()] });

        firewall.set_agent(conversation_id, OWNER, None, None, names());
        assert!(sent.try_recv().is_err());

        firewall.set_agent(conversation_id, OWNER, None, None, vec!["NOTION_TOKEN".into()]);
        firewall.add_environment(conversation_id, &[("NOTION_TOKEN".into(), "placeholder-notion".into())]);
        let notion = known(RuleKind::AgentSecrets, "NOTION_TOKEN", &["api.notion.com"]);
        assert_eq!(sent.try_recv().unwrap(), NodeToControl::FirewallKnownSecrets { conversation_id, variables: vec![github, notion, telegram, gitlab] });
    }

    #[test]
    fn a_session_without_a_known_secret_reports_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let (out, mut sent) = mpsc::unbounded_channel();
        let firewall = Firewall::open(folder.path(), out);
        start(&firewall, Uuid::from_u128(7));

        assert!(sent.try_recv().is_err());
    }

    #[test]
    fn a_mycelium_key_passes_to_the_control_plane_only_also_after_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let conversation_id = Uuid::from_u128(7);
        let (out, _sent) = mpsc::unbounded_channel();
        let before = Firewall::open(folder.path(), out.clone());
        let keys = FirewallRule { kind: RuleKind::MyceliumKeys, name: "Mycelium API keys".into(), ..secrets_rule() };
        before.update(OWNER, RuleSet { rules: vec![keys], mycelium_key_prefixes: vec!["myc_session_".into()], control_host: Some("mycelium.example.com".into()), allowances: Vec::new() });
        start(&before, conversation_id);

        let after = Firewall::open(folder.path(), out);
        let context = after.context(conversation_id).unwrap();
        let action = |host: &str| reading(&after.engine).check(&context, Way::Outgoing, EventKind::Network, host, &format!("myc_session_{}", "0123456789abcdef".repeat(4))).action;

        assert_eq!(action("mycelium.example.com"), None);
        assert_eq!(action("example.org"), Some(FirewallAction::Block));
    }

    #[cfg(unix)]
    #[test]
    fn the_kept_session_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let folder = tempfile::tempdir().unwrap();
        let (out, _sent) = mpsc::unbounded_channel();
        let firewall = Firewall::open(folder.path(), out);
        start(&firewall, Uuid::from_u128(7));

        let mode = std::fs::metadata(firewall.dir().join(session_file(Uuid::from_u128(7)))).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn secret_env_values_of_eight_characters_or_more_are_read_under_their_names() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(".env"), "# HUB=commented-out\nexport HUB_SECRET=\"willow # orion\"\r\nPORT=3000\nTOKEN=atlas-0123456 # note\nKEY='first line\nsecond line'\nLAST='plain value'").unwrap();
        std::fs::write(folder.path().join(".env.local"), "LOCAL_KEY=orion-local-key\n").unwrap();

        let expected = [("HUB_SECRET", "willow # orion"), ("TOKEN", "atlas-0123456"), ("KEY", "first line\nsecond line"), ("LOCAL_KEY", "orion-local-key")];
        assert_eq!(env_values(folder.path()), expected.map(|(name, value)| (name.to_string(), value.to_string())));
    }

    #[test]
    fn an_env_value_is_a_secret_by_its_name_or_because_it_looks_generated() {
        for (name, value) in [
            ("db_password", "willow-tree"),
            ("SERVICE_CREDENTIALS", "atlas orion"),
            ("BASIC_AUTH", "willow:orion"),
            ("SESSION", "0123456789abcdef"),
            ("DATABASE_URL", "postgres://willow:orion@localhost/atlas"),
            ("REPORT_URL", "https://example.com/hooks/0123456789abcdef"),
            ("STORES", "redis://:orion@one.example.com:6379,redis://two.example.com:6379"),
        ] {
            assert!(is_secret(name, value), "{name}");
        }
    }

    #[test]
    fn ordinary_settings_are_not_secrets() {
        for (name, value) in [
            ("NODE_ENV", "production"),
            ("AUTH_MODE", "production"),
            ("AUTH_ENABLED", "true"),
            ("APP_URL", "http://localhost:3000"),
            ("AUTH_URL", "http://localhost:3000"),
            ("ORIGINS", "http://localhost:3000,http://localhost:5173"),
            ("GREETING", "British English, since 2026"),
            ("LOG_FORMAT", "human-readable-lines"),
            ("BUILD", "20261225143000000"),
            ("REGION", "eu-west-1"),
        ] {
            assert!(!is_secret(name, value), "{name}");
        }
    }
}
