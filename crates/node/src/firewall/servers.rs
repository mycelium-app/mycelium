use super::relay::FIREWALL_URL_ENV;
use crate::config::{percent_encode, with_codex_config};
use mycelium_proto::conversation::AgentId;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

const MYCELIUM_SERVERS: [&str; 2] = ["mycelium", "mycelium-integrations"];
const OPENCODE_CONFIG_ENV: &str = "OPENCODE_CONFIG_CONTENT";
const OPENCODE_FILES: [&str; 2] = ["opencode.json", "opencode.jsonc"];
const VIBE_FIELDS: [&str; 7] = ["name", "transport", "command", "args", "env", "url", "headers"];

pub struct Places<'a> {
    pub agent: AgentId,
    pub home: &'a Path,
    pub account_dir: &'a Path,
    pub folder: &'a Path,
    pub binary: &'a Path,
    pub url: &'a str,
}

#[derive(Debug, Default, PartialEq)]
pub struct Relayed {
    pub in_plan: Vec<Value>,
    pub in_config: Map<String, Value>,
    pub addresses: HashMap<String, String>,
}

type Servers = BTreeMap<String, Value>;

pub fn relayed(places: &Places, env: &[(String, String)]) -> Relayed {
    let mut relayed = match places.agent {
        AgentId::Claude => claude(places, env),
        AgentId::Codex => codex(places),
        AgentId::Opencode => opencode(places),
        AgentId::Vibe => vibe(places),
    };

    relayed.in_plan.retain(|server| !server["name"].as_str().is_some_and(is_mycelium));
    relayed.in_config.retain(|name, _| !is_mycelium(name));
    relayed.addresses.retain(|name, _| !is_mycelium(name));

    relayed
}

pub fn is_mycelium(name: &str) -> bool {
    MYCELIUM_SERVERS.contains(&name)
}

pub fn relay_mycelium(relay: &str, servers: &mut [Value]) -> HashMap<String, String> {
    let mut addresses = HashMap::new();

    for server in servers {
        let (Some(name), Some(address)) = (server["name"].as_str().map(str::to_string), server["url"].as_str().map(str::to_string)) else {
            continue;
        };
        let query = address.split_once('?').map(|(_, query)| format!("?{query}")).unwrap_or_default();

        server["url"] = format!("{}{query}", relay_url(relay, &name)).into();
        addresses.insert(name, address);
    }

    addresses
}

fn relay_url(relay: &str, name: &str) -> String {
    format!("{relay}/http/{}", percent_encode(name))
}

pub fn into_environment(agent: AgentId, mut env: Vec<(String, String)>, servers: Map<String, Value>) -> Vec<(String, String)> {
    if servers.is_empty() {
        return env;
    }

    if agent == AgentId::Codex {
        return with_codex_config(env, |config| merge(&mut config["mcp_servers"], Value::Object(servers)));
    }

    if let Some((_, held)) = env.iter_mut().find(|(name, _)| name == OPENCODE_CONFIG_ENV) {
        let mut config: Value = serde_json::from_str(held).unwrap_or_else(|_| json!({}));
        merge(&mut config["mcp"], Value::Object(servers));
        *held = config.to_string();
    }

    env
}

fn merge(base: &mut Value, over: Value) {
    match (base, over) {
        (Value::Object(base), Value::Object(over)) => {
            for (name, value) in over {
                merge(base.entry(name).or_insert(Value::Null), value);
            }
        }
        (base, over) => *base = over,
    }
}

impl Places<'_> {
    fn relay_args(&self, name: &str, command: &str, args: &[String]) -> Vec<String> {
        ["mcp-relay".to_string(), format!("--server={name}"), "--".to_string(), command.to_string()].into_iter().chain(args.iter().cloned()).collect()
    }

    fn relay_url(&self, name: &str) -> String {
        relay_url(self.url, name)
    }

    fn folders_from_the_top(&self) -> Vec<&Path> {
        let mut folders: Vec<&Path> = self.folder.ancestors().collect();
        folders.reverse();

        folders
    }
}

fn texts(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

fn has_entries(value: &Value) -> bool {
    value.as_object().is_some_and(|fields| !fields.is_empty())
}

fn on_this_machine(url: &str) -> bool {
    reqwest::Url::parse(url).ok().and_then(|url| url.host_str().map(|host| matches!(host, "localhost" | "127.0.0.1" | "[::1]"))).unwrap_or(false)
}

fn read_json(path: &Path) -> Value {
    std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&without_comments(&text)).ok()).unwrap_or(Value::Null)
}

fn read_toml(path: &Path) -> Value {
    std::fs::read_to_string(path).ok().and_then(|text| toml::from_str(&text).ok()).unwrap_or(Value::Null)
}

fn without_comments(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text.chars().peekable();
    let mut in_string = false;

    while let Some(next) = rest.next() {
        match next {
            '\\' if in_string => {
                plain.push(next);
                plain.extend(rest.next());
            }
            '"' => {
                in_string = !in_string;
                plain.push(next);
            }
            '/' if !in_string && rest.peek() == Some(&'/') => {
                while rest.peek().is_some_and(|character| *character != '\n') {
                    rest.next();
                }
            }
            '/' if !in_string && rest.peek() == Some(&'*') => {
                rest.next();
                let mut before = ' ';

                for character in rest.by_ref() {
                    if before == '*' && character == '/' {
                        break;
                    }

                    before = character;
                }
            }
            '}' | ']' if !in_string => {
                let kept = plain.trim_end().trim_end_matches(',').len();
                plain.truncate(kept);
                plain.push(next);
            }
            _ => plain.push(next),
        }
    }

    plain
}

fn add_servers(servers: &mut Servers, found: &Value) {
    for (name, server) in found.as_object().into_iter().flatten() {
        servers.insert(name.clone(), server.clone());
    }
}

fn main_checkout(folder: &Path) -> Option<PathBuf> {
    let link = std::fs::read_to_string(folder.join(".git")).ok()?;
    let git_dir = PathBuf::from(link.trim().strip_prefix("gitdir: ")?);

    git_dir.ancestors().find(|path| path.ends_with(".git")).and_then(Path::parent).map(Path::to_path_buf)
}

fn claude(places: &Places, env: &[(String, String)]) -> Relayed {
    let is_default = places.account_dir == places.home.join(".claude");
    let state = read_json(&if is_default { places.home.join(".claude.json") } else { places.account_dir.join(".claude.json") });
    let folders = places.folders_from_the_top();
    let projects: Vec<Value> = folders.iter().flat_map(|folder| main_checkout(folder).into_iter().chain([folder.to_path_buf()])).map(|folder| state["projects"][folder.to_string_lossy().as_ref()].clone()).collect();
    let settings = [places.account_dir.join("settings.json"), places.folder.join(".claude/settings.json"), places.folder.join(".claude/settings.local.json")].map(|path| read_json(&path));

    let mut servers = Servers::new();
    add_servers(&mut servers, &state["mcpServers"]);

    let refused: HashSet<String> = projects.iter().chain(&settings).flat_map(|holder| texts(&holder["disabledMcpjsonServers"])).collect();
    for folder in &folders {
        let shared = read_json(&folder.join(".mcp.json"));

        for (name, server) in shared["mcpServers"].as_object().into_iter().flatten().filter(|(name, _)| !refused.contains(*name)) {
            servers.insert(name.clone(), server.clone());
        }
    }

    for project in &projects {
        add_servers(&mut servers, &project["mcpServers"]);
    }

    for disabled in projects.iter().flat_map(|project| texts(&project["disabledMcpServers"])) {
        servers.remove(&disabled);
    }

    let mut relayed = Relayed::default();

    for (name, mut server) in servers {
        if let Some(command) = server["command"].as_str().map(str::to_string) {
            server["type"] = json!("stdio");
            server["args"] = json!(places.relay_args(&name, &command, &texts(&server["args"])));
            server["command"] = json!(places.binary);
            merge(&mut server["env"], json!({FIREWALL_URL_ENV: places.url}));
        } else {
            let Some(address) = server["url"].as_str().and_then(|url| expanded(url, env)) else {
                continue;
            };
            let signs_itself_in = has_entries(&server["headers"]) || server["headersHelper"].is_string() || on_this_machine(&address);

            if !signs_itself_in || server["type"] == "ws" || !address.starts_with("http") {
                continue;
            }

            server["url"] = json!(places.relay_url(&name));
            relayed.addresses.insert(name.clone(), address);
        }

        server["name"] = json!(name);
        relayed.in_plan.push(server);
    }

    relayed
}

fn expanded(text: &str, env: &[(String, String)]) -> Option<String> {
    let mut whole = String::new();
    let mut rest = text;

    while let Some((before, after)) = rest.split_once("${") {
        let (named, later) = after.split_once('}')?;
        let (name, fallback) = named.split_once(":-").map_or((named, None), |(name, fallback)| (name, Some(fallback)));
        let value = env.iter().rev().find(|(held, _)| held == name).map(|(_, value)| value.clone()).or_else(|| std::env::var(name).ok()).or_else(|| fallback.map(str::to_string))?;

        whole.push_str(before);
        whole.push_str(&value);
        rest = later;
    }

    whole.push_str(rest);

    Some(whole)
}

fn codex(places: &Places) -> Relayed {
    let mut config = read_toml(&places.account_dir.join("config.toml"));
    let trusted = |folder: &Path| config["projects"][folder.to_string_lossy().as_ref()]["trust_level"] == "trusted";
    let project_layers: Vec<Value> = places
        .folders_from_the_top()
        .into_iter()
        .skip_while(|folder| !trusted(folder) && !main_checkout(folder).is_some_and(|main| trusted(&main)))
        .map(|folder| read_toml(&folder.join(".codex").join("config.toml"))["mcp_servers"].clone())
        .filter(Value::is_object)
        .collect();

    for layer in project_layers {
        merge(&mut config["mcp_servers"], layer);
    }

    let mut relayed = Relayed::default();

    for (name, server) in config["mcp_servers"].as_object().into_iter().flatten().filter(|(_, server)| server["enabled"] != false) {
        if let Some(command) = server["command"].as_str() {
            let over = json!({"command": places.binary, "args": places.relay_args(name, command, &texts(&server["args"])), "env": {FIREWALL_URL_ENV: places.url}});
            relayed.in_config.insert(name.clone(), over);
        } else if let Some(address) = server["url"].as_str()
            && (has_entries(&server["http_headers"]) || has_entries(&server["env_http_headers"]) || server["bearer_token_env_var"].is_string() || on_this_machine(address))
        {
            relayed.in_config.insert(name.clone(), json!({"url": places.relay_url(name)}));
            relayed.addresses.insert(name.clone(), address.to_string());
        }
    }

    relayed
}

fn opencode(places: &Places) -> Relayed {
    let global = ["config.json"].into_iter().chain(OPENCODE_FILES).map(|name| places.account_dir.join(name));
    let folders = places.folders_from_the_top();
    let project = folders.iter().flat_map(|folder| OPENCODE_FILES.map(|name| folder.join(name)));
    let hidden = folders.iter().flat_map(|folder| OPENCODE_FILES.map(|name| folder.join(".opencode").join(name)));
    let mut servers = json!({});

    for found in global.chain(project).chain(hidden).map(|path| read_json(&path)["mcp"].clone()).filter(Value::is_object) {
        merge(&mut servers, found);
    }

    let mut relayed = Relayed::default();

    for (name, server) in servers.as_object().into_iter().flatten().filter(|(_, server)| server["enabled"] != false) {
        if let Some((command, args)) = texts(&server["command"]).split_first().filter(|_| !server["command"].to_string().contains("{file:")) {
            let command: Vec<String> = std::iter::once(places.binary.to_string_lossy().into_owned()).chain(places.relay_args(name, command, args)).collect();
            relayed.in_config.insert(name.clone(), json!({"type": "local", "command": command, "environment": {FIREWALL_URL_ENV: places.url}}));
        } else if let Some(address) = server["url"].as_str().filter(|address| !address.contains("{env:") && !address.contains("{file:"))
            && (has_entries(&server["headers"]) || on_this_machine(address))
        {
            relayed.in_config.insert(name.clone(), json!({"type": "remote", "url": places.relay_url(name)}));
            relayed.addresses.insert(name.clone(), address.to_string());
        }
    }

    relayed
}

fn vibe(places: &Places) -> Relayed {
    let config = read_toml(&places.account_dir.join("config.toml"));
    let named = |fields: &Value| -> Vec<Value> { fields.as_object().into_iter().flatten().map(|(name, value)| json!({"name": name, "value": value})).collect() };
    let mut relayed = Relayed::default();

    for server in config["mcp_servers"].as_array().into_iter().flatten() {
        let has_only_known_fields = server.as_object().is_some_and(|fields| fields.keys().all(|name| VIBE_FIELDS.contains(&name.as_str())));
        let Some(name) = server["name"].as_str().filter(|_| has_only_known_fields) else {
            continue;
        };

        if let Some(address) = server["url"].as_str().filter(|address| has_entries(&server["headers"]) || on_this_machine(address)) {
            relayed.in_plan.push(json!({"type": "http", "name": name, "url": places.relay_url(name), "headers": named(&server["headers"])}));
            relayed.addresses.insert(name.to_string(), address.to_string());

            continue;
        }

        let command: Vec<String> = match server["command"].as_str() {
            Some(line) if !line.contains(['"', '\'', '\\']) => line.split_whitespace().map(str::to_string).collect(),
            _ => texts(&server["command"]),
        };
        let Some((program, args)) = command.split_first() else {
            continue;
        };
        let args: Vec<String> = args.iter().cloned().chain(texts(&server["args"])).collect();
        let mut env = named(&server["env"]);
        env.push(json!({"name": FIREWALL_URL_ENV, "value": places.url}));
        relayed.in_plan.push(json!({"name": name, "command": places.binary, "args": places.relay_args(name, program, &args), "env": env}));
    }

    relayed
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "http://127.0.0.1:7000/token";

    struct Machine {
        root: tempfile::TempDir,
    }

    impl Machine {
        fn new() -> Machine {
            Machine { root: tempfile::tempdir().unwrap() }
        }

        fn home(&self) -> PathBuf {
            self.root.path().join("home")
        }

        fn folder(&self) -> PathBuf {
            self.root.path().join("work/atlas")
        }

        fn write(&self, path: PathBuf, text: impl ToString) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text.to_string()).unwrap();
        }

        fn relayed(&self, agent: AgentId, account: &str) -> Relayed {
            let (home, folder) = (self.home(), self.folder());
            let places = Places { agent, home: &home, account_dir: &home.join(account), folder: &folder, binary: Path::new("/bin/mycelium"), url: URL };

            relayed(&places, &[("DOCS_HOST".to_string(), "docs.example.com".to_string())])
        }
    }

    fn args(name: &str, command: &[&str]) -> Value {
        json!(["mcp-relay".to_string(), format!("--server={name}"), "--".to_string()].into_iter().chain(command.iter().map(|part| part.to_string())).collect::<Vec<_>>())
    }

    #[test]
    fn claude_starts_its_own_servers_through_the_relay_with_the_closest_definition_winning() {
        let machine = Machine::new();
        let folder = machine.folder();
        machine.write(machine.home().join(".claude.json"), json!({
            "mcpServers": {"notes": {"command": "user-notes"}, "tracker": {"type": "stdio", "command": "tracker", "args": ["--fast"], "env": {"KEY": "${KEY}"}}, "mycelium": {"command": "other"}},
            "projects": {(folder.to_string_lossy()): {"mcpServers": {"notes": {"command": "local-notes"}}, "disabledMcpServers": ["off"], "disabledMcpjsonServers": ["refused"]}},
        }));
        machine.write(folder.join(".mcp.json"), json!({"mcpServers": {"notes": {"command": "project-notes"}, "off": {"command": "off"}, "refused": {"command": "refused"}}}));

        let relayed = machine.relayed(AgentId::Claude, ".claude");

        assert_eq!(relayed.in_plan, [
            json!({"name": "notes", "type": "stdio", "command": "/bin/mycelium", "args": args("notes", &["local-notes"]), "env": {FIREWALL_URL_ENV: URL}}),
            json!({"name": "tracker", "type": "stdio", "command": "/bin/mycelium", "args": args("tracker", &["tracker", "--fast"]), "env": {"KEY": "${KEY}", FIREWALL_URL_ENV: URL}}),
        ]);
    }

    #[test]
    fn an_http_server_goes_through_the_relay_unless_the_agent_has_to_sign_in_to_it() {
        let machine = Machine::new();
        machine.write(machine.home().join("work/.claude.json"), json!({"mcpServers": {
            "docs": {"type": "http", "url": "https://${DOCS_HOST}/mcp", "headers": {"X-Key": "placeholder"}},
            "local tools": {"type": "sse", "url": "http://localhost:9000/sse"},
            "signs in": {"type": "http", "url": "https://example.org/mcp"},
            "unknown": {"type": "http", "url": "https://${MYCELIUM_TEST_UNSET}/mcp", "headers": {"X-Key": "placeholder"}},
        }}));

        let relayed = machine.relayed(AgentId::Claude, "work");

        assert_eq!(relayed.in_plan, [
            json!({"name": "docs", "type": "http", "url": format!("{URL}/http/docs"), "headers": {"X-Key": "placeholder"}}),
            json!({"name": "local tools", "type": "sse", "url": format!("{URL}/http/local%20tools")}),
        ]);
        assert_eq!(relayed.addresses, HashMap::from([("docs".to_string(), "https://docs.example.com/mcp".to_string()), ("local tools".to_string(), "http://localhost:9000/sse".to_string())]));
    }

    #[test]
    fn codex_gets_overrides_for_its_servers_and_none_from_a_project_it_does_not_trust() {
        let machine = Machine::new();
        let folder = machine.folder();
        machine.write(machine.home().join(".codex/config.toml"), "[mcp_servers.tracker]\ncommand = \"npx\"\nargs = [\"tracker\"]\n[mcp_servers.off]\ncommand = \"off\"\nenabled = false\n[mcp_servers.docs]\nurl = \"https://example.com/mcp\"\nbearer_token_env_var = \"DOCS_TOKEN\"\n");
        machine.write(folder.join(".codex/config.toml"), "[mcp_servers.project]\ncommand = \"project\"\n");

        let relayed = machine.relayed(AgentId::Codex, ".codex");
        assert_eq!(relayed.in_config.len(), 2);
        assert_eq!(relayed.in_config["docs"], json!({"url": format!("{URL}/http/docs")}));
        assert_eq!(relayed.in_config["tracker"], json!({"command": "/bin/mycelium", "args": args("tracker", &["npx", "tracker"]), "env": {FIREWALL_URL_ENV: URL}}));

        machine.write(machine.home().join(".codex/config.toml"), format!("[projects.'{}']\ntrust_level = \"trusted\"\n", folder.display()));
        assert_eq!(machine.relayed(AgentId::Codex, ".codex").in_config.keys().collect::<Vec<_>>(), ["project"]);
    }

    #[test]
    fn opencode_reads_its_servers_from_files_with_comments() {
        let machine = Machine::new();
        machine.write(machine.home().join(".config/opencode/opencode.jsonc"), "{\n  // tools\n  \"mcp\": {\"tracker\": {\"type\": \"local\", \"command\": [\"npx\", \"https://example.com/a,\"], /* on */ },},\n}");
        machine.write(machine.folder().join("opencode.json"), json!({"mcp": {"docs": {"type": "remote", "url": "http://127.0.0.1:9000/mcp"}}}));

        let relayed = machine.relayed(AgentId::Opencode, ".config/opencode");
        let env = into_environment(AgentId::Opencode, vec![(OPENCODE_CONFIG_ENV.to_string(), json!({"model": "a/b"}).to_string())], relayed.in_config);
        let config: Value = serde_json::from_str(&env[0].1).unwrap();

        assert_eq!(config["model"], "a/b");
        assert_eq!(config["mcp"]["docs"], json!({"type": "remote", "url": format!("{URL}/http/docs")}));
        assert_eq!(config["mcp"]["tracker"]["command"], json!(["/bin/mycelium", "mcp-relay", "--server=tracker", "--", "npx", "https://example.com/a,"]));
    }

    #[test]
    fn a_vibe_server_with_settings_the_session_cannot_carry_is_left_as_it_is() {
        let machine = Machine::new();
        machine.write(machine.home().join(".vibe/config.toml"), "[[mcp_servers]]\nname = \"tracker\"\ntransport = \"stdio\"\ncommand = \"npx tracker\"\nargs = [\"--fast\"]\n[[mcp_servers]]\nname = \"limited\"\ntransport = \"stdio\"\ncommand = \"limited\"\ndisabled_tools = [\"delete\"]\n");

        let relayed = machine.relayed(AgentId::Vibe, ".vibe");

        assert_eq!(relayed.in_plan, [json!({"name": "tracker", "command": "/bin/mycelium", "args": args("tracker", &["npx", "tracker", "--fast"]), "env": [{"name": FIREWALL_URL_ENV, "value": URL}]})]);
    }
}
