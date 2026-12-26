use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use uuid::Uuid;

pub const MASK: &str = "••••••••••••";
pub const MYCELIUM_KEY_PREFIXES: [&str; 5] = ["myc_session_", "myc_join_", "myc_node_", "myc_client_", "myc_ssh_"];
pub const SHORTEST_SECRET: usize = 4;
pub const SHORTEST_ENV_VALUE: usize = 8;
pub const LONGEST_EXCERPT: usize = 400;
const SHORTEST_KEY_BODY: usize = 12;
const FRAGMENT: usize = 4;
const EXCERPT_LEAD: usize = 120;
const FORGE_VARIABLES: [&str; 3] = ["GITLAB_TOKEN", "GITEA_TOKEN", "FORGEJO_TOKEN"];
const KNOWN_HOSTS: [(&[&str], &[&str]); 24] = [
    (&["GITHUB_TOKEN", "GH_TOKEN"], &["github.com", "api.github.com"]),
    (&["TELEGRAM_*_TOKEN", "TELEGRAM_TOKEN"], &["api.telegram.org"]),
    (&["SLACK_*_TOKEN", "SLACK_TOKEN"], &["slack.com"]),
    (&["DISCORD_*_TOKEN", "DISCORD_TOKEN"], &["discord.com", "gateway.discord.gg"]),
    (&["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN"], &["api.anthropic.com"]),
    (&["OPENAI_API_KEY"], &["api.openai.com"]),
    (&["GEMINI_API_KEY"], &["generativelanguage.googleapis.com"]),
    (&["MISTRAL_API_KEY"], &["api.mistral.ai"]),
    (&["OPENROUTER_API_KEY"], &["openrouter.ai"]),
    (&["DEEPSEEK_API_KEY"], &["api.deepseek.com"]),
    (&["GROQ_API_KEY"], &["api.groq.com"]),
    (&["XAI_API_KEY"], &["api.x.ai"]),
    (&["HF_TOKEN", "HUGGING_FACE_HUB_TOKEN"], &["huggingface.co"]),
    (&["NPM_TOKEN"], &["registry.npmjs.org"]),
    (&["CARGO_REGISTRY_TOKEN"], &["crates.io"]),
    (&["CLOUDFLARE_API_TOKEN"], &["api.cloudflare.com"]),
    (&["DIGITALOCEAN_TOKEN", "DIGITALOCEAN_ACCESS_TOKEN"], &["api.digitalocean.com"]),
    (&["VERCEL_TOKEN"], &["api.vercel.com"]),
    (&["STRIPE_API_KEY", "STRIPE_SECRET_KEY"], &["api.stripe.com"]),
    (&["SENTRY_AUTH_TOKEN"], &["sentry.io"]),
    (&["LINEAR_API_KEY"], &["api.linear.app"]),
    (&["NOTION_TOKEN", "NOTION_API_KEY"], &["api.notion.com"]),
    (&["RESEND_API_KEY"], &["api.resend.com"]),
    (&["SENDGRID_API_KEY"], &["api.sendgrid.com"]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownService {
    pub hosts: &'static [&'static str],
    pub forge: bool,
}

pub fn known_hosts(variable: &str) -> Option<KnownService> {
    if FORGE_VARIABLES.contains(&variable) {
        return Some(KnownService { hosts: &[], forge: true });
    }

    let names = |pattern: &str| match pattern.split_once('*') {
        Some((start, end)) => variable.strip_prefix(start).and_then(|rest| rest.strip_suffix(end)).is_some_and(|middle| !middle.is_empty()),
        None => variable == pattern,
    };

    KNOWN_HOSTS.iter().find(|(patterns, _)| patterns.iter().any(|pattern| names(pattern))).map(|(_, hosts)| KnownService { hosts, forge: false })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    Outgoing,
    Incoming,
}

impl Way {
    pub fn as_str(self) -> &'static str {
        match self {
            Way::Outgoing => "outgoing",
            Way::Incoming => "incoming",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirewallAction {
    Log,
    Redact,
    Block,
}

impl FirewallAction {
    pub fn as_str(self) -> &'static str {
        match self {
            FirewallAction::Log => "log",
            FirewallAction::Redact => "redact",
            FirewallAction::Block => "block",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    MyceliumKeys,
    AgentSecrets,
    EnvValues,
    Emails,
    Custom,
}

impl RuleKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RuleKind::MyceliumKeys => "mycelium_keys",
            RuleKind::AgentSecrets => "agent_secrets",
            RuleKind::EnvValues => "env_values",
            RuleKind::Emails => "emails",
            RuleKind::Custom => "custom",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Network,
    Mcp,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Network => "network",
            EventKind::Mcp => "mcp",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuleScope {
    All,
    Only {
        #[serde(default)]
        assistants: Vec<Uuid>,
        #[serde(default)]
        groups: Vec<Uuid>,
    },
}

impl RuleScope {
    pub fn covers(&self, assistant_id: Option<Uuid>, group_id: Option<Uuid>) -> bool {
        match self {
            RuleScope::All => true,
            RuleScope::Only { assistants, groups } => assistant_id.is_some_and(|id| assistants.contains(&id)) || group_id.is_some_and(|id| groups.contains(&id)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallRule {
    pub id: Uuid,
    pub kind: RuleKind,
    pub name: String,
    pub way: Way,
    pub network_action: FirewallAction,
    pub mcp_action: FirewallAction,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patterns: Vec<String>,
    pub scope: RuleScope,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub never_masked: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_applied_to: Vec<String>,
}

impl FirewallRule {
    pub fn action_on(&self, kind: EventKind) -> FirewallAction {
        match kind {
            EventKind::Network => self.network_action,
            EventKind::Mcp => self.mcp_action,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Allowance {
    pub id: Uuid,
    pub rule_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assistant_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variable: Option<String>,
    pub once: bool,
    #[serde(default)]
    pub automatic: bool,
}

impl Allowance {
    fn lets_through(&self, rule_id: Uuid, context: &SessionContext, variable: Option<&str>, destination: &str, stored_destination: &str) -> bool {
        let names_agent = self.assistant_id.is_some() || self.conversation_id.is_some();

        (names_agent || self.automatic)
            && self.rule_id == rule_id
            && self.assistant_id.is_none_or(|id| context.assistant_id == Some(id))
            && self.conversation_id.is_none_or(|id| context.conversation_id == id)
            && self.variable.as_deref().is_none_or(|allowed| variable == Some(allowed))
            && self.destination.as_deref().is_none_or(|allowed| allowed == destination || allowed == stored_destination)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallEvent {
    pub id: Uuid,
    pub at: DateTime<Utc>,
    pub way: Way,
    pub conversation_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assistant_id: Option<Uuid>,
    pub destination: String,
    pub kind: EventKind,
    pub rule_id: Uuid,
    pub rule_name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variable: Option<String>,
    pub action: FirewallAction,
    pub request: String,
    pub excerpt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exception: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListedAllowance {
    #[serde(flatten)]
    pub allowance: Allowance,
    pub agent_name: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FirewallRules {
    pub rules: Vec<FirewallRule>,
    pub allowances: Vec<ListedAllowance>,
    pub today: BTreeMap<Uuid, i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateFirewallRuleRequest {
    pub name: String,
    pub way: Way,
    pub network_action: FirewallAction,
    pub mcp_action: FirewallAction,
    pub patterns: Vec<String>,
    pub scope: RuleScope,
    #[serde(default)]
    pub never_masked: Vec<String>,
    #[serde(default)]
    pub not_applied_to: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateFirewallRuleRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_action: Option<FirewallAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_action: Option<FirewallAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<RuleScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patterns: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub never_masked: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_applied_to: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FirewallEvents {
    pub events: Vec<FirewallEvent>,
    pub today: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AllowFirewallEventRequest {
    pub once: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownSecret {
    pub rule_kind: RuleKind,
    pub variable: String,
    #[serde(default)]
    pub hosts: Vec<String>,
    #[serde(default)]
    pub forge: bool,
}

#[derive(Clone, Default)]
pub struct SessionContext {
    pub conversation_id: Uuid,
    pub assistant_id: Option<Uuid>,
    pub group_id: Option<Uuid>,
    pub secrets: Vec<(String, String)>,
    pub env_values: Vec<(String, String)>,
}

impl std::fmt::Debug for SessionContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("SessionContext").field("conversation_id", &self.conversation_id).field("assistant_id", &self.assistant_id).field("group_id", &self.group_id).finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Exchange<'a> {
    pub at: DateTime<Utc>,
    pub way: Way,
    pub kind: EventKind,
    pub destination: &'a str,
    pub request: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub rule_id: Uuid,
    pub rule_name: String,
    pub label: String,
    pub variable: Option<String>,
    pub action: FirewallAction,
    pub range: Range<usize>,
    pub exception: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verdict {
    pub action: Option<FirewallAction>,
    pub matches: Vec<Match>,
    pub allowances: Vec<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocked {
    pub rule_name: String,
}

impl Blocked {
    pub fn message(&self) -> String {
        format!("Mycelium's firewall held back this call: {}.", self.rule_name)
    }
}

#[derive(Debug, Clone)]
pub struct Filtered {
    pub outcome: Result<Value, Blocked>,
    pub events: Vec<FirewallEvent>,
    pub allowances: Vec<Uuid>,
}

#[derive(Debug, Clone, Default)]
pub struct RuleSet {
    pub rules: Vec<FirewallRule>,
    pub mycelium_key_prefixes: Vec<String>,
    pub control_host: Option<String>,
    pub allowances: Vec<Allowance>,
}

impl RuleSet {
    pub fn check(&self, context: &SessionContext, way: Way, kind: EventKind, destination: &str, text: &str) -> Verdict {
        let mut matches = Vec::new();
        let mut allowances: Vec<Uuid> = Vec::new();

        for rule in self.rules.iter().filter(|rule| rule.enabled && rule.way == way && rule.scope.covers(context.assistant_id, context.group_id)) {
            let found = self.found(rule, context, text);

            let to_control = rule.kind == RuleKind::MyceliumKeys && self.control_host.as_deref() == Some(destination);

            if found.is_empty() || to_control {
                continue;
            }

            let stored_destination = self.masked(context, destination);
            let excepted_host = rule.not_applied_to.iter().find(|host| host_matches(host, destination));

            for (variable, label, range) in found {
                let exception = excepted_host.or_else(|| rule.never_masked.iter().find(|value| value.to_lowercase() == text[range.clone()].to_lowercase()));

                if let Some(exception) = exception {
                    matches.push(Match { rule_id: rule.id, rule_name: rule.name.clone(), label, variable, action: FirewallAction::Log, range, exception: Some(exception.clone()) });

                    continue;
                }

                let applying: Vec<&Allowance> = self.allowances.iter().filter(|allowance| allowance.lets_through(rule.id, context, variable.as_deref(), destination, &stored_destination)).collect();

                match applying.iter().find(|allowance| !allowance.once).or(applying.first()) {
                    Some(allowance) if allowance.once && !allowances.contains(&allowance.id) => allowances.push(allowance.id),
                    Some(_) => {}
                    None => matches.push(Match { rule_id: rule.id, rule_name: rule.name.clone(), label, variable, action: rule.action_on(kind), range, exception: None }),
                }
            }
        }

        let action = matches.iter().map(|found| found.action).max();

        if action == Some(FirewallAction::Block) {
            allowances.clear();
        }

        Verdict { action, matches, allowances }
    }

    pub fn event(&self, context: &SessionContext, exchange: &Exchange<'_>, found: &Match, text: &str) -> FirewallEvent {
        let hidden = |text: &str| {
            let patterns = self.rules.iter().filter(|rule| rule.enabled).flat_map(|rule| &rule.patterns);

            self.sensitive(context, text).into_iter().chain(patterns.flat_map(|pattern| written_forms(pattern)).flat_map(|form| occurrences_ignoring_case(text, &form))).collect::<Vec<_>>()
        };

        FirewallEvent {
            id: Uuid::new_v4(),
            at: exchange.at,
            way: exchange.way,
            conversation_id: context.conversation_id,
            assistant_id: context.assistant_id,
            destination: self.masked(context, exchange.destination),
            kind: exchange.kind,
            rule_id: found.rule_id,
            rule_name: found.rule_name.clone(),
            label: found.label.clone(),
            variable: found.variable.clone(),
            action: found.action,
            request: mask(exchange.request, &hidden(exchange.request)),
            excerpt: excerpt(text, hidden(text), &found.range),
            exception: found.exception.clone(),
        }
    }

    pub fn filter(&self, context: &SessionContext, exchange: &Exchange<'_>, value: &Value) -> Filtered {
        let mut reported: Vec<FirewallEvent> = Vec::new();
        let mut allowances: Vec<Uuid> = Vec::new();
        let mut blocked = None;
        let filtered = rewrite(value, &mut |text: &str| {
            let verdict = self.check(context, exchange.way, exchange.kind, exchange.destination, text);

            for found in &verdict.matches {
                if !reported.iter().any(|event| event.rule_id == found.rule_id && event.label == found.label && event.action == found.action && event.exception == found.exception) {
                    reported.push(self.event(context, exchange, found, text));
                }
            }

            for id in &verdict.allowances {
                if !allowances.contains(id) {
                    allowances.push(*id);
                }
            }

            match apply(&verdict, text) {
                Ok(redacted) => redacted,
                Err(refusal) => {
                    if blocked.is_none() {
                        blocked = Some(refusal);
                    }

                    String::new()
                }
            }
        });

        match blocked {
            Some(refusal) => {
                reported.retain(|event| event.action == FirewallAction::Block);

                Filtered { outcome: Err(refusal), events: reported, allowances: Vec::new() }
            }
            None => Filtered { outcome: Ok(filtered), events: reported, allowances },
        }
    }

    fn found(&self, rule: &FirewallRule, context: &SessionContext, text: &str) -> Vec<(Option<String>, String, Range<usize>)> {
        let named = |values: &[(String, String)], shortest: usize, what: &str| named_ranges(text, values, shortest).into_iter().map(|(name, range)| (Some(name.to_string()), format!("{what} {name}"), range)).collect();

        match rule.kind {
            RuleKind::MyceliumKeys => self.key_ranges(text).into_iter().map(|range| (None, "Mycelium API key".to_string(), range)).collect(),
            RuleKind::AgentSecrets => named(&context.secrets, SHORTEST_SECRET, "Secret"),
            RuleKind::EnvValues => named(&context.env_values, SHORTEST_ENV_VALUE, ".env value"),
            RuleKind::Emails => email_ranges(text).into_iter().map(|range| (None, format!("Email {MASK}"), range)).collect(),
            RuleKind::Custom => rule.patterns.iter().flat_map(|pattern| written_forms(pattern)).flat_map(|form| occurrences_ignoring_case(text, &form)).map(|range| (None, "Custom string".to_string(), range)).collect(),
        }
    }

    fn key_ranges(&self, text: &str) -> Vec<Range<usize>> {
        self.mycelium_key_prefixes
            .iter()
            .flat_map(|prefix| {
                occurrences(text, prefix).into_iter().filter_map(|range| {
                    let body = text[range.end..].bytes().take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')).count();

                    (body >= SHORTEST_KEY_BODY).then_some(range.start..range.end + body)
                })
            })
            .collect()
    }

    fn sensitive(&self, context: &SessionContext, text: &str) -> Vec<Range<usize>> {
        let secrets: Vec<&str> = context.secrets.iter().map(|(_, value)| value.as_str()).collect();
        let named = named_ranges(text, &context.secrets, SHORTEST_SECRET).into_iter().chain(named_ranges(text, &context.env_values, SHORTEST_ENV_VALUE)).map(|(_, range)| range);

        named.chain(fragment_ranges(text, &secrets)).chain(self.key_ranges(text)).chain(email_ranges(text)).collect()
    }

    fn masked(&self, context: &SessionContext, text: &str) -> String {
        mask(text, &self.sensitive(context, text))
    }
}

pub fn apply(verdict: &Verdict, text: &str) -> Result<String, Blocked> {
    if let Some(found) = verdict.matches.iter().find(|found| found.action == FirewallAction::Block) {
        return Err(Blocked { rule_name: found.rule_name.clone() });
    }

    let redacted: Vec<Range<usize>> = verdict.matches.iter().filter(|found| found.action == FirewallAction::Redact).map(|found| found.range.clone()).collect();

    Ok(mask(text, &redacted))
}

pub fn mask(text: &str, ranges: &[Range<usize>]) -> String {
    let mut masked = String::with_capacity(text.len());
    let mut copied = 0;

    for range in merged(text, ranges) {
        masked.push_str(&text[copied..range.start]);
        masked.push_str(MASK);
        copied = range.end;
    }

    masked.push_str(&text[copied..]);

    masked
}

pub fn mask_fragments(text: &str, secrets: &[&str]) -> String {
    mask(text, &fragment_ranges(text, secrets))
}

fn merged(text: &str, ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut sorted: Vec<Range<usize>> = ranges.iter().map(|range| text.floor_char_boundary(range.start)..text.ceil_char_boundary(range.end)).filter(|range| range.start < range.end).collect();
    let mut merged: Vec<Range<usize>> = Vec::new();

    sorted.sort_by_key(|range| (range.start, range.end));

    for range in sorted {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }

    merged
}

fn excerpt(text: &str, mut ranges: Vec<Range<usize>>, found: &Range<usize>) -> String {
    ranges.push(found.clone());

    let masked = mask(text, &ranges);
    let at = merged(text, &ranges).into_iter().take_while(|range| range.start <= found.start).fold((0, 0), |(length, copied), range| (length + text[copied..range.start].chars().count() + if range.end > found.start { 0 } else { MASK.chars().count() }, range.end)).0;

    masked.chars().skip(at.saturating_sub(EXCERPT_LEAD)).take(LONGEST_EXCERPT).collect()
}

fn host_matches(pattern: &str, destination: &str) -> bool {
    let host = destination.rsplit_once(':').filter(|(_, port)| port.bytes().all(|byte| byte.is_ascii_digit())).map_or(destination, |(host, _)| host).to_ascii_lowercase();
    let pattern = pattern.to_ascii_lowercase();

    match pattern.strip_prefix("*.") {
        Some(parent) => host.strip_suffix(parent).is_some_and(|sub| sub.ends_with('.') && sub.len() > 1),
        None => host == pattern,
    }
}

fn occurrences(text: &str, wanted: &str) -> Vec<Range<usize>> {
    if wanted.is_empty() {
        return Vec::new();
    }

    text.match_indices(wanted).map(|(start, found)| start..start + found.len()).collect()
}

fn occurrences_ignoring_case(text: &str, wanted: &str) -> Vec<Range<usize>> {
    if wanted.is_empty() {
        return Vec::new();
    }

    let mut lowered = String::with_capacity(text.len());
    let mut starts: Vec<usize> = Vec::with_capacity(text.len());
    let mut ends: Vec<usize> = Vec::with_capacity(text.len());

    for (at, character) in text.char_indices() {
        let before = lowered.len();
        lowered.extend(character.to_lowercase());
        starts.resize(lowered.len(), at);
        ends.resize(lowered.len(), at + character.len_utf8());
        starts[before] = at;
    }

    lowered.match_indices(&wanted.to_lowercase()).map(|(start, found)| starts[start]..ends[start + found.len() - 1]).collect()
}

fn named_ranges<'a>(text: &str, named: &'a [(String, String)], shortest: usize) -> Vec<(&'a str, Range<usize>)> {
    let mut found = Vec::new();

    for (name, value) in named {
        let value = value.trim();

        if value.chars().count() < shortest {
            continue;
        }

        for form in written_forms(value) {
            for range in occurrences(text, &form) {
                found.push((name.as_str(), range));
            }
        }
    }

    found
}

fn written_forms(value: &str) -> Vec<String> {
    let mut forms = vec![value.to_string()];
    let json = Value::from(value).to_string();
    let percent: String = value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect();

    for form in [json[1..json.len() - 1].to_string(), percent.replace("%20", "+"), percent] {
        if !forms.contains(&form) {
            forms.push(form);
        }
    }

    forms
}

fn fragment_ranges(text: &str, secrets: &[&str]) -> Vec<Range<usize>> {
    let mut fragments: HashSet<Vec<char>> = HashSet::new();

    for secret in secrets {
        let characters: Vec<char> = secret.trim().chars().collect();

        fragments.extend(characters.windows(FRAGMENT).map(|window| window.to_vec()));
    }

    if fragments.is_empty() {
        return Vec::new();
    }

    let (starts, characters): (Vec<usize>, Vec<char>) = text.char_indices().unzip();

    characters
        .windows(FRAGMENT)
        .enumerate()
        .filter(|(_, window)| fragments.contains(*window))
        .map(|(at, _)| starts[at]..starts.get(at + FRAGMENT).copied().unwrap_or(text.len()))
        .collect()
}

fn email_ranges(text: &str) -> Vec<Range<usize>> {
    text.match_indices('@')
        .filter_map(|(at, _)| {
            let bytes = text.as_bytes();
            let local = bytes[..at].iter().rev().take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'%' | b'+' | b'-')).count();
            let taken = bytes[at + 1..].iter().take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-')).count();
            let domain = text[at + 1..at + 1 + taken].trim_end_matches(['.', '-']);
            let (_, top_level) = domain.rsplit_once('.')?;
            let valid = local > 0 && top_level.len() >= 2 && top_level.bytes().all(|byte| byte.is_ascii_alphabetic()) && !domain.starts_with(['.', '-']);
            let is_git_remote = &text[at - local..at] == "git";

            (valid && !is_git_remote).then_some(at - local..at + 1 + domain.len())
        })
        .collect()
}

fn rewrite(value: &Value, change: &mut impl FnMut(&str) -> String) -> Value {
    match value {
        Value::String(text) => Value::String(change(text)),
        Value::Number(number) => {
            let written = number.to_string();
            let changed = change(&written);

            if changed == written { value.clone() } else { Value::String(changed) }
        }
        Value::Array(items) => Value::Array(items.iter().map(|item| rewrite(item, change)).collect()),
        Value::Object(fields) => Value::Object(fields.iter().map(|(name, field)| (change(name), rewrite(field, change))).collect::<Map<String, Value>>()),
        Value::Null | Value::Bool(_) => value.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SECRET: &str = "ghp_0123456789abcdef";

    fn rule(kind: RuleKind, way: Way, action: FirewallAction, patterns: &[&str]) -> FirewallRule {
        FirewallRule { id: Uuid::new_v4(), kind, name: "A rule".into(), way, network_action: action, mcp_action: action, patterns: patterns.iter().map(|pattern| pattern.to_string()).collect(), scope: RuleScope::All, enabled: true, never_masked: Vec::new(), not_applied_to: Vec::new() }
    }

    fn rules(rules: Vec<FirewallRule>) -> RuleSet {
        RuleSet { rules, mycelium_key_prefixes: MYCELIUM_KEY_PREFIXES.map(String::from).to_vec(), control_host: Some("mycelium.example.com".into()), allowances: Vec::new() }
    }

    fn session() -> SessionContext {
        SessionContext { conversation_id: Uuid::new_v4(), assistant_id: Some(Uuid::new_v4()), secrets: vec![("HUB_SECRET".into(), SECRET.into())], ..SessionContext::default() }
    }

    fn exchange(way: Way) -> Exchange<'static> {
        Exchange { at: DateTime::from_timestamp(1_800_000_000, 0).unwrap(), way, kind: EventKind::Mcp, destination: "Atlas · search", request: "search" }
    }

    fn holds_part_of_the_secret(text: &str) -> bool {
        SECRET.as_bytes().windows(4).any(|part| text.contains(std::str::from_utf8(part).unwrap()))
    }

    #[test]
    fn overlapping_and_touching_ranges_become_one_mask() {
        assert_eq!(mask("willow atlas orion", &[7..10, 9..12, 0..3]), format!("{MASK}low {MASK} orion"));
        assert_eq!(mask("é1", &[1..2]), format!("{MASK}1"));
    }

    #[test]
    fn a_secret_blocks_the_call_and_never_reaches_the_event() {
        let rules = rules(vec![rule(RuleKind::AgentSecrets, Way::Outgoing, FirewallAction::Block, &[])]);
        let filtered = rules.filter(&session(), &Exchange { request: "GET https://example.com/?key=ghp_0123", ..exchange(Way::Outgoing) }, &json!({"body": [format!("token={SECRET}"), "9abc"]}));

        assert!(filtered.outcome.is_err());
        assert_eq!(filtered.events.len(), 1);
        assert_eq!(filtered.events[0].label, "Secret HUB_SECRET");
        assert_eq!(filtered.events[0].excerpt, format!("token={MASK}"));
        assert!(!holds_part_of_the_secret(&serde_json::to_string(&filtered.events[0].request).unwrap()));
    }

    #[test]
    fn a_secret_is_found_when_json_or_a_url_has_escaped_it() {
        let rules = rules(vec![rule(RuleKind::AgentSecrets, Way::Outgoing, FirewallAction::Block, &[])]);
        let context = SessionContext { secrets: vec![("PHRASE".into(), "wil\"low/42".into())], ..session() };

        assert_eq!(rules.check(&context, Way::Outgoing, EventKind::Mcp, "example.com", r#"{"a":"wil\"low/42"}"#).action, Some(FirewallAction::Block));
        assert_eq!(rules.check(&context, Way::Outgoing, EventKind::Mcp, "example.com", "?a=wil%22low%2F42").action, Some(FirewallAction::Block));
    }

    #[test]
    fn redacting_replaces_only_the_match() {
        let rules = rules(vec![rule(RuleKind::Emails, Way::Outgoing, FirewallAction::Redact, &[])]);
        let filtered = rules.filter(&session(), &exchange(Way::Outgoing), &json!({"text": "Ask sam@example.com. Clone git@example.com:atlas", "count": 3}));

        assert_eq!(filtered.outcome, Ok(json!({"text": format!("Ask {MASK}. Clone git@example.com:atlas"), "count": 3})));
    }

    #[test]
    fn a_value_the_rule_never_masks_reaches_the_model_unmasked_and_is_logged_with_its_exception() {
        let emails = FirewallRule { never_masked: vec!["noreply@anthropic.com".into()], ..rule(RuleKind::Emails, Way::Outgoing, FirewallAction::Redact, &[]) };
        let rules = rules(vec![emails]);
        let sent = json!({"system": "Co-Authored-By: Claude <noreply@anthropic.com>. Ask sam@example.com"});

        let filtered = rules.filter(&session(), &Exchange { kind: EventKind::Network, destination: "api.anthropic.com", ..exchange(Way::Outgoing) }, &sent);

        assert_eq!(filtered.outcome, Ok(json!({"system": format!("Co-Authored-By: Claude <noreply@anthropic.com>. Ask {MASK}")})));
        let excepted: Vec<(FirewallAction, Option<&str>)> = filtered.events.iter().map(|event| (event.action, event.exception.as_deref())).collect();
        assert_eq!(excepted, vec![(FirewallAction::Log, Some("noreply@anthropic.com")), (FirewallAction::Redact, None)]);
    }

    #[test]
    fn a_host_the_rule_is_not_applied_to_is_left_untouched_including_its_subdomains() {
        let emails = FirewallRule { not_applied_to: vec!["*.passwords.example".into(), "vault.example.org".into()], ..rule(RuleKind::Emails, Way::Outgoing, FirewallAction::Block, &[]) };
        let rules = rules(vec![emails]);
        let sent = |destination: &str| rules.check(&session(), Way::Outgoing, EventKind::Network, destination, "{\"email\":\"sam@example.com\"}");

        let excepted = |destination: &str| sent(destination).matches.iter().map(|found| (found.action, found.exception.clone())).collect::<Vec<_>>();

        assert_eq!(sent("team.passwords.example").action, Some(FirewallAction::Log));
        assert_eq!(excepted("team.passwords.example:443"), vec![(FirewallAction::Log, Some("*.passwords.example".to_string()))]);
        assert_eq!(sent("vault.example.org").action, Some(FirewallAction::Log));
        assert_eq!(sent("passwords.example.com").action, Some(FirewallAction::Block));
        assert_eq!(sent("old.vault.example.org").action, Some(FirewallAction::Block));
    }

    #[test]
    fn a_custom_string_is_masked_whatever_its_case_and_however_it_is_written() {
        let rules = rules(vec![rule(RuleKind::Custom, Way::Outgoing, FirewallAction::Redact, &["Sam \"Example\" Ünal"])]);
        let masked = |text: &str| apply(&rules.check(&session(), Way::Outgoing, EventKind::Network, "example.com", text), text).unwrap();

        assert_eq!(masked("to SAM \"EXAMPLE\" ÜNAL today"), format!("to {MASK} today"));
        assert_eq!(masked(r#"{"to":"sam \"example\" ünal"}"#), format!(r#"{{"to":"{MASK}"}}"#));
        assert_eq!(masked("?to=SAM+%22example%22+%C3%9Cnal&x=1"), format!("?to={MASK}&x=1"));
    }

    #[test]
    fn a_secret_still_matches_only_in_the_case_it_was_saved_in() {
        let rules = rules(vec![rule(RuleKind::AgentSecrets, Way::Outgoing, FirewallAction::Block, &[])]);
        let context = SessionContext { secrets: vec![("PHRASE".into(), "Willow-Orion-42".into())], ..session() };

        assert_eq!(rules.check(&context, Way::Outgoing, EventKind::Network, "example.com", "Willow-Orion-42").action, Some(FirewallAction::Block));
        assert_eq!(rules.check(&context, Way::Outgoing, EventKind::Network, "example.com", "willow-orion-42").action, None);
    }

    #[test]
    fn exceptions_compare_without_case() {
        let emails = FirewallRule { never_masked: vec!["NoReply@Anthropic.com".into()], not_applied_to: vec!["Vault.Example.org".into()], ..rule(RuleKind::Emails, Way::Outgoing, FirewallAction::Redact, &[]) };
        let rules = rules(vec![emails]);

        assert_eq!(rules.check(&session(), Way::Outgoing, EventKind::Network, "example.com", "noreply@anthropic.com").action, Some(FirewallAction::Log));
        assert_eq!(rules.check(&session(), Way::Outgoing, EventKind::Network, "VAULT.example.org", "sam@example.com").action, Some(FirewallAction::Log));
    }

    #[test]
    fn a_rule_acts_on_network_traffic_and_tool_calls_as_each_is_set() {
        let mut emails = rule(RuleKind::Emails, Way::Outgoing, FirewallAction::Redact, &[]);
        emails.mcp_action = FirewallAction::Log;
        let rules = rules(vec![emails]);
        let sent = json!({"to": ["grace@example.com"]});

        let called = rules.filter(&session(), &exchange(Way::Outgoing), &sent);
        let requested = rules.filter(&session(), &Exchange { kind: EventKind::Network, ..exchange(Way::Outgoing) }, &sent);

        assert_eq!((called.outcome, called.events[0].action), (Ok(sent), FirewallAction::Log));
        assert_eq!((requested.outcome, requested.events[0].action), (Ok(json!({"to": [MASK]})), FirewallAction::Redact));
    }

    #[test]
    fn a_mycelium_key_matches_by_its_prefix_and_body() {
        let rules = rules(vec![rule(RuleKind::MyceliumKeys, Way::Outgoing, FirewallAction::Block, &[])]);

        assert_eq!(rules.check(&session(), Way::Outgoing, EventKind::Mcp, "example.com", "Bearer myc_client_0123456789abcdef").action, Some(FirewallAction::Block));
        assert_eq!(rules.check(&session(), Way::Outgoing, EventKind::Mcp, "example.com", "tokens start with myc_client_").action, None);
    }

    #[test]
    fn a_mycelium_key_passes_to_the_control_plane_only() {
        let rules = rules(vec![rule(RuleKind::MyceliumKeys, Way::Outgoing, FirewallAction::Block, &[])]);
        let sent = |destination: &str| rules.check(&session(), Way::Outgoing, EventKind::Network, destination, "Bearer myc_client_0123456789abcdef").action;

        assert_eq!((sent("mycelium.example.com"), sent("example.com")), (None, Some(FirewallAction::Block)));
    }

    #[test]
    fn a_secret_passes_to_its_own_service_and_nowhere_else() {
        let secrets = rule(RuleKind::AgentSecrets, Way::Outgoing, FirewallAction::Block, &[]);
        let own = known_hosts("GITHUB_TOKEN").unwrap().hosts.iter().map(|host| Allowance { id: Uuid::new_v4(), rule_id: secrets.id, assistant_id: None, conversation_id: None, destination: Some(host.to_string()), variable: Some("GITHUB_TOKEN".into()), once: false, automatic: true });
        let rules = RuleSet { allowances: own.collect(), ..rules(vec![secrets]) };
        let context = SessionContext { secrets: vec![("GITHUB_TOKEN".into(), SECRET.into()), ("HUB_SECRET".into(), "willow-orion-42".into())], ..session() };
        let sent = |destination: &str, text: &str| rules.check(&context, Way::Outgoing, EventKind::Network, destination, text);

        assert_eq!(sent("api.github.com", SECRET).action, None);
        assert_eq!(sent("example.org", SECRET).action, Some(FirewallAction::Block));
        assert_eq!(sent("api.github.com", &format!("{SECRET} willow-orion-42")).matches.iter().map(|found| found.variable.as_deref()).collect::<Vec<_>>(), [Some("HUB_SECRET")]);
    }

    #[test]
    fn a_well_known_variable_names_its_service() {
        assert_eq!(known_hosts("GH_TOKEN"), Some(KnownService { hosts: &["github.com", "api.github.com"], forge: false }));
        assert!(["TELEGRAM_BOT_TOKEN", "TELEGRAM_TOKEN", "TELEGRAM_WILLOW_TOKEN"].iter().all(|variable| known_hosts(variable) == Some(KnownService { hosts: &["api.telegram.org"], forge: false })));
        assert!(["GITLAB_TOKEN", "GITEA_TOKEN", "FORGEJO_TOKEN"].iter().all(|variable| known_hosts(variable) == Some(KnownService { hosts: &[], forge: true })));
        assert!(["TELEGRAM_BOT_NAME", "MY_GITHUB_TOKEN", ""].iter().all(|variable| known_hosts(variable).is_none()));
    }

    #[test]
    fn a_scoped_rule_leaves_other_agents_alone() {
        let context = session();
        let mut keyword = rule(RuleKind::Custom, Way::Incoming, FirewallAction::Block, &["internal-only"]);
        keyword.scope = RuleScope::Only { assistants: vec![context.assistant_id.unwrap()], groups: Vec::new() };
        let rules = rules(vec![keyword]);

        assert_eq!(rules.check(&context, Way::Incoming, EventKind::Mcp, "Atlas", "internal-only").action, Some(FirewallAction::Block));
        assert_eq!(rules.check(&session(), Way::Incoming, EventKind::Mcp, "Atlas", "internal-only").action, None);
        assert_eq!(rules.check(&context, Way::Outgoing, EventKind::Mcp, "Atlas", "internal-only").action, None);
    }

    #[test]
    fn a_custom_rule_catches_each_of_its_strings_and_the_event_shows_none_of_them() {
        let rules = rules(vec![rule(RuleKind::Custom, Way::Outgoing, FirewallAction::Block, &["harbour", "lantern"])]);
        let both = rules.filter(&session(), &Exchange { request: "GET https://example.com/lantern", ..exchange(Way::Outgoing) }, &json!("harbour and lantern"));

        for text in ["the harbour", "the lantern"] {
            assert_eq!(rules.check(&session(), Way::Outgoing, EventKind::Mcp, "example.com", text).action, Some(FirewallAction::Block));
        }

        assert_eq!(rules.check(&session(), Way::Outgoing, EventKind::Mcp, "example.com", "the willow").action, None);
        assert_eq!(both.events.len(), 1);
        assert_eq!((both.events[0].rule_name.as_str(), both.events[0].label.as_str()), ("A rule", "Custom string"));
        assert_eq!((both.events[0].request.clone(), both.events[0].excerpt.clone()), (format!("GET https://example.com/{MASK}"), format!("{MASK} and {MASK}")));
    }

    #[test]
    fn an_allowance_is_used_only_when_the_call_goes_through() {
        let context = session();
        let secret = rule(RuleKind::AgentSecrets, Way::Outgoing, FirewallAction::Block, &[]);
        let keyword = rule(RuleKind::Custom, Way::Outgoing, FirewallAction::Block, &["internal-only"]);
        let allowance = Allowance { id: Uuid::new_v4(), rule_id: secret.id, assistant_id: context.assistant_id, conversation_id: None, destination: Some("example.com".into()), variable: Some("HUB_SECRET".into()), once: true, automatic: false };
        let mut rules = rules(vec![secret, keyword]);
        rules.allowances = vec![allowance.clone()];

        let through = rules.check(&context, Way::Outgoing, EventKind::Mcp, "example.com", SECRET);
        assert_eq!((through.action, through.allowances), (None, vec![allowance.id]));

        let held = rules.check(&context, Way::Outgoing, EventKind::Mcp, "example.com", &format!("{SECRET} internal-only"));
        assert_eq!((held.action, held.allowances), (Some(FirewallAction::Block), Vec::new()));
        assert_eq!(rules.check(&context, Way::Outgoing, EventKind::Mcp, "example.org", SECRET).action, Some(FirewallAction::Block));
    }

    #[test]
    fn a_long_text_is_cut_around_the_match_after_masking() {
        let rules = rules(vec![rule(RuleKind::AgentSecrets, Way::Outgoing, FirewallAction::Block, &[])]);
        let filtered = rules.filter(&session(), &exchange(Way::Outgoing), &json!(format!("{}{SECRET}{}", "é".repeat(900), "z".repeat(900))));

        assert_eq!(filtered.events[0].excerpt.chars().count(), LONGEST_EXCERPT);
        assert!(filtered.events[0].excerpt.contains(&format!("é{MASK}z")));
        assert!(!holds_part_of_the_secret(&filtered.events[0].excerpt));
    }
}
