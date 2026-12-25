pub mod authority;
pub mod proxy;

use crate::config::{create_private_directory, write_private_file_at};
use mycelium_proto::firewall::{Allowance, Exchange, Filtered, FirewallEvent, Match, RuleSet, SHORTEST_ENV_VALUE, SessionContext, Verdict, Way};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};
use tokio::sync::mpsc;
use uuid::Uuid;

const RULES_FILE: &str = "rules.json";
const ENV_FILES: [&str; 2] = [".env", ".env.local"];

#[derive(Debug, Default)]
pub struct Engine {
    rules: RuleSet,
    used: HashSet<Uuid>,
}

impl Engine {
    pub fn update(&mut self, rules: RuleSet) {
        let allowances: Vec<Allowance> = rules.allowances.into_iter().filter(|allowance| !self.used.contains(&allowance.id)).collect();

        self.rules = RuleSet { allowances, ..rules };
    }

    pub fn check(&self, context: &SessionContext, way: Way, destination: &str, text: &str) -> Verdict {
        self.rules.check(context, way, destination, text)
    }

    pub fn event(&self, context: &SessionContext, exchange: &Exchange<'_>, found: &Match, text: &str) -> FirewallEvent {
        self.rules.event(context, exchange, found, text)
    }

    pub fn filter(&self, context: &SessionContext, exchange: &Exchange<'_>, value: &Value) -> Filtered {
        self.rules.filter(context, exchange, value)
    }

    pub fn use_allowance(&mut self, id: Uuid) -> bool {
        let held = self.rules.allowances.len();
        self.rules.allowances.retain(|allowance| allowance.id != id);
        self.used.insert(id);

        self.rules.allowances.len() < held
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Session {
    token: String,
    assistant_id: Option<Uuid>,
    group_id: Option<Uuid>,
    secrets: Vec<(String, String)>,
    env_values: Vec<(String, String)>,
    #[serde(default)]
    own_credentials: Vec<(String, String)>,
    #[serde(default)]
    servers: HashMap<String, String>,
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
        let kept = std::fs::read(firewall.dir.join(RULES_FILE)).ok().and_then(|text| serde_json::from_slice(&text).ok());

        if let Some(ControlToNode::FirewallRules { rules, mycelium_key_prefixes, allowances }) = kept {
            writing(&firewall.engine).update(RuleSet { rules, mycelium_key_prefixes, allowances });
        }

        firewall
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn update(&self, rules: RuleSet) {
        let without_once = rules.allowances.iter().filter(|allowance| !allowance.once).cloned().collect();
        let kept = ControlToNode::FirewallRules { rules: rules.rules.clone(), mycelium_key_prefixes: rules.mycelium_key_prefixes.clone(), allowances: without_once };

        writing(&self.engine).update(rules);
        self.keep(RULES_FILE, &kept);
    }

    pub fn start_session(&self, conversation_id: Uuid, secrets: Vec<(String, String)>, folder: Option<&Path>) -> String {
        let token = Uuid::new_v4().simple().to_string();

        self.change(conversation_id, |session| {
            session.token = token.clone();
            session.secrets = secrets;
            session.env_values = folder.map(env_values).unwrap_or_default();
            session.servers.clear();
        });

        token
    }

    pub fn restore_session(&self, conversation_id: Uuid) {
        let kept = std::fs::read(self.dir.join(session_file(conversation_id))).ok().and_then(|text| serde_json::from_slice::<Session>(&text).ok());

        if let Some(session) = kept {
            writing(&self.sessions).insert(conversation_id, session);
        }
    }

    pub fn set_agent(&self, conversation_id: Uuid, assistant_id: Option<Uuid>, group_id: Option<Uuid>) {
        self.change(conversation_id, |session| {
            session.assistant_id = assistant_id;
            session.group_id = group_id;
        });
    }

    pub fn add_secrets(&self, conversation_id: Uuid, secrets: &[(String, String)]) {
        self.change(conversation_id, |session| {
            let added: Vec<(String, String)> = secrets.iter().filter(|secret| !session.secrets.contains(secret)).cloned().collect();
            session.secrets.extend(added);
        });
    }

    pub fn set_servers(&self, conversation_id: Uuid, servers: HashMap<String, String>) {
        self.change(conversation_id, |session| session.servers = servers);
    }

    pub fn end_session(&self, conversation_id: Uuid) {
        writing(&self.sessions).remove(&conversation_id);
        let _ = std::fs::remove_file(self.dir.join(session_file(conversation_id)));
    }

    pub fn context(&self, conversation_id: Uuid) -> Option<SessionContext> {
        reading(&self.sessions).get(&conversation_id).map(|session| SessionContext {
            conversation_id,
            assistant_id: session.assistant_id,
            group_id: session.group_id,
            secrets: session.secrets.clone(),
            env_values: session.env_values.clone(),
        })
    }

    pub fn conversation_of(&self, token: &str) -> Option<Uuid> {
        reading(&self.sessions).iter().find(|(_, session)| !token.is_empty() && session.token == token).map(|(id, _)| *id)
    }

    pub fn server_address(&self, conversation_id: Uuid, server: &str) -> Option<String> {
        reading(&self.sessions).get(&conversation_id)?.servers.get(server).cloned()
    }

    pub fn filter(&self, context: &SessionContext, exchange: &Exchange<'_>, value: &Value) -> Result<Value, String> {
        let mut engine = writing(&self.engine);
        let filtered = engine.filter(context, exchange, value);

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
        change(session);
        self.keep(&session_file(conversation_id), session);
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
        .filter(|(_, value)| value.chars().count() >= SHORTEST_ENV_VALUE)
        .collect()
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
    use mycelium_proto::firewall::{EventKind, FirewallAction, FirewallRule, RuleKind, RuleScope};
    use serde_json::json;

    const SECRET: &str = "ghp_0123456789abcdef";

    fn secrets_rule() -> FirewallRule {
        FirewallRule { id: Uuid::from_u128(1), kind: RuleKind::AgentSecrets, name: "Agent secrets".into(), way: Way::Outgoing, action: FirewallAction::Block, pattern: None, scope: RuleScope::All, enabled: true }
    }

    fn send(firewall: &Firewall, conversation_id: Uuid) -> Result<Value, String> {
        let exchange = Exchange { at: chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap(), way: Way::Outgoing, kind: EventKind::Mcp, destination: "Atlas · search", request: "search" };

        firewall.filter(&firewall.context(conversation_id).unwrap(), &exchange, &json!({"query": SECRET, "again": SECRET}))
    }

    #[test]
    fn allow_once_lets_exactly_one_call_through_even_when_the_same_rules_arrive_again() {
        let folder = tempfile::tempdir().unwrap();
        let (out, mut sent) = mpsc::unbounded_channel();
        let firewall = Firewall::open(folder.path(), out);
        let conversation_id = Uuid::from_u128(7);
        let once = Allowance { id: Uuid::from_u128(2), rule_id: secrets_rule().id, assistant_id: None, conversation_id: Some(conversation_id), destination: Some("Atlas · search".into()), once: true };
        let rules = RuleSet { rules: vec![secrets_rule()], mycelium_key_prefixes: Vec::new(), allowances: vec![once.clone()] };
        firewall.start_session(conversation_id, vec![("HUB_SECRET".into(), SECRET.into())], None);
        firewall.update(rules.clone());

        assert!(send(&firewall, conversation_id).is_ok());
        assert_eq!(send(&firewall, conversation_id).unwrap_err(), "Mycelium's firewall held back this call: Agent secrets.");
        firewall.update(rules);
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
        before.update(RuleSet { rules: vec![secrets_rule()], ..RuleSet::default() });
        before.set_agent(conversation_id, Some(Uuid::from_u128(3)), None);
        let token = before.start_session(conversation_id, vec![("HUB_SECRET".into(), SECRET.into())], None);

        let after = Firewall::open(folder.path(), out);
        after.restore_session(conversation_id);

        assert_eq!(after.conversation_of(&token), Some(conversation_id));
        assert_eq!(after.context(conversation_id).unwrap().assistant_id, Some(Uuid::from_u128(3)));
        assert!(send(&after, conversation_id).is_err());

        after.end_session(conversation_id);
        assert!(after.context(conversation_id).is_none());
        assert!(!folder.path().join("firewall").join(session_file(conversation_id)).exists());
    }

    #[cfg(unix)]
    #[test]
    fn the_kept_session_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let folder = tempfile::tempdir().unwrap();
        let (out, _sent) = mpsc::unbounded_channel();
        let firewall = Firewall::open(folder.path(), out);
        firewall.start_session(Uuid::from_u128(7), vec![("HUB_SECRET".into(), SECRET.into())], None);

        let mode = std::fs::metadata(firewall.dir().join(session_file(Uuid::from_u128(7)))).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn env_values_of_eight_characters_or_more_are_read_under_their_names() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(".env"), "# HUB=commented-out\nexport HUB_SECRET=\"willow # orion\"\r\nPORT=3000\nTOKEN=atlas-0123456 # note\nKEY='first line\nsecond line'\nLAST='plain value'").unwrap();
        std::fs::write(folder.path().join(".env.local"), "LOCAL_KEY=orion-local-key\n").unwrap();

        let expected = [("HUB_SECRET", "willow # orion"), ("TOKEN", "atlas-0123456"), ("KEY", "first line\nsecond line"), ("LAST", "plain value"), ("LOCAL_KEY", "orion-local-key")];
        assert_eq!(env_values(folder.path()), expected.map(|(name, value)| (name.to_string(), value.to_string())));
    }
}
