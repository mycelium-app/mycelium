use crate::api_access::insert_token;
use crate::common::{NodeLink, Server, StreamClient, call_tool, eventually, serve};
use crate::forges::{GITLAB_TOKEN, connect_without_mcp, fake_gitlab};
use crate::group_connections::working_conversation;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use chrono::{DateTime, TimeZone, Utc};
use mycelium_proto::firewall::{EventKind, FirewallAction, FirewallEvent, KnownSecret, MASK, RuleKind, Way};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use mycelium_proto::stream::StreamMessage;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const SECRET: &str = "ghp_0123456789abcdef";
const REFUSAL: &str = "Mycelium's firewall held back this call: Agent secrets.";

#[derive(Clone, Default)]
struct Atlas {
    answer: Arc<Mutex<String>>,
    received: Arc<Mutex<Vec<Value>>>,
}

async fn atlas(State(atlas): State<Atlas>, Json(body): Json<Value>) -> Response {
    if body.get("id").is_none() {
        return axum::http::StatusCode::ACCEPTED.into_response();
    }

    let result = match body["method"].as_str().unwrap_or_default() {
        "initialize" => json!({"protocolVersion": "2025-11-25", "capabilities": {"tools": {}}, "serverInfo": {"name": "atlas", "version": "1"}}),
        "tools/list" => json!({"tools": [{"name": "search", "description": "Search the atlas.", "inputSchema": {"type": "object"}, "annotations": {"readOnlyHint": true}}]}),
        _ => {
            atlas.received.lock().unwrap().push(body["params"]["arguments"].clone());

            json!({"content": [{"type": "text", "text": atlas.answer.lock().unwrap().clone()}]})
        }
    };

    Json(json!({"jsonrpc": "2.0", "id": body["id"], "result": result})).into_response()
}

struct Rig {
    server: Server,
    link: NodeLink,
    atlas: Atlas,
    assistant: Uuid,
    conversation: Uuid,
}

fn noon() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 25, 12, 0, 0).unwrap()
}

async fn rig() -> Rig {
    let server = Server::start_with(|config| config.clock = noon).await;
    let mut link = server.online_node("willow").await;
    let atlas_server = Atlas { answer: Arc::new(Mutex::new("Nothing found".into())), ..Atlas::default() };
    let base = serve(Router::new().route("/mcp", post(atlas)).with_state(atlas_server.clone())).await;
    let (status, added) = server.user.json(server.user.post("/api/v1/chat-tool-servers").json(&json!({"name": "Atlas", "url": format!("{base}/mcp")}))).await;
    assert_eq!(status, 201, "{added}");
    let conversation = working_conversation(&server, &mut link, "Chart the coast", "/work/orion").await;
    let assistant: Uuid = sqlx::query_scalar("insert into assistants (owner, name, description, conversation_id) select owner, 'Orion', '', id from conversations where id = $1 returning id").bind(conversation).fetch_one(&server.pool).await.unwrap();
    sqlx::query("update conversations set assistant_id = $2 where id = $1").bind(conversation).bind(assistant).execute(&server.pool).await.unwrap();
    let (status, saved) = server.user.json(server.user.put(&format!("/api/v1/assistants/{assistant}/secrets/HUB_SECRET")).json(&json!({"value": SECRET}))).await;
    assert_eq!(status, 200, "{saved}");

    Rig { server, link, atlas: atlas_server, assistant, conversation }
}

impl Rig {
    async fn search(&self, query: &str) -> (bool, String) {
        let result = call_tool(&self.server, &self.link.token, self.conversation, "atlas__search", json!({"query": query})).await;

        (result["isError"].as_bool().unwrap(), result["content"][0]["text"].as_str().unwrap().to_string())
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.server.user.json(self.server.user.get(&format!("/api/v1/firewall/{path}"))).await;
        assert_eq!(status, 200, "{body}");

        body
    }

    async fn create(&self, rule: Value) -> Value {
        let (status, body) = self.server.user.json(self.server.user.post("/api/v1/firewall/rules").json(&rule)).await;
        assert_eq!(status, 201, "{body}");

        body
    }

    async fn change(&self, rule: &Value, change: Value) -> (u16, Value) {
        self.server.user.json(self.server.user.patch(&format!("/api/v1/firewall/rules/{}", rule["id"].as_str().unwrap())).json(&change)).await
    }

    async fn delete(&self, rule: &Value) -> (u16, Value) {
        self.server.user.json(self.server.user.delete(&format!("/api/v1/firewall/rules/{}", rule["id"].as_str().unwrap()))).await
    }

    async fn allow_latest(&self, once: bool) -> Value {
        let latest = self.get("events").await["events"][0]["id"].as_str().unwrap().to_string();
        let (status, allowance) = self.server.user.json(self.server.user.post(&format!("/api/v1/firewall/events/{latest}/allow")).json(&json!({"once": once}))).await;
        assert_eq!(status, 201, "{allowance}");

        allowance
    }

    async fn built_in(&self, kind: &str) -> Value {
        self.get("rules").await["rules"].as_array().unwrap().iter().find(|rule| rule["kind"] == kind).unwrap().clone()
    }

    async fn automatic(&self) -> Vec<Value> {
        self.get("rules").await["allowances"].as_array().unwrap().iter().filter(|allowance| allowance["automatic"] == true).cloned().collect()
    }

    async fn stop_allowing(&self, allowance: &Value) {
        let (status, _) = self.server.user.json(self.server.user.delete(&format!("/api/v1/firewall/allowances/{}", allowance["id"].as_str().unwrap()))).await;
        assert_eq!(status, 204);
    }

    fn received(&self) -> Vec<Value> {
        self.atlas.received.lock().unwrap().clone()
    }

    fn from_the_node(&self, rule_id: Uuid) -> FirewallEvent {
        FirewallEvent {
            id: Uuid::new_v4(),
            at: noon(),
            way: Way::Outgoing,
            conversation_id: self.conversation,
            assistant_id: None,
            destination: "example.com".into(),
            kind: EventKind::Network,
            rule_id,
            rule_name: "Agent secrets".into(),
            label: "Secret HUB_SECRET".into(),
            variable: Some("HUB_SECRET".into()),
            action: FirewallAction::Block,
            request: "POST https://example.com/".into(),
            excerpt: MASK.into(),
            exception: None,
        }
    }
}

fn holds_part_of_the_secret(text: &str) -> bool {
    (0..=SECRET.len() - 4).any(|at| text.contains(&SECRET[at..at + 4]))
}

fn keyword(way: &str, action: &str, pattern: &str) -> Value {
    json!({"name": "Internal names", "way": way, "network_action": action, "mcp_action": action, "patterns": [pattern], "scope": {"type": "all"}})
}

async fn rules_changed(stream: &mut StreamClient) {
    stream.until(|message| matches!(message, StreamMessage::FirewallRulesChanged).then_some(())).await;
}

#[tokio::test]
async fn a_call_carrying_an_agent_secret_is_blocked_and_the_secret_is_stored_nowhere() {
    let rig = rig().await;
    let mut stream = rig.server.user.stream().await;

    let answer = rig.search(&format!("token {SECRET} please")).await;
    let streamed = stream.until(|message| match message {
        StreamMessage::FirewallEvent(event) => Some(event),
        _ => None,
    })
    .await;
    let listed = rig.get("events").await;
    let stored: String = sqlx::query_scalar("select concat_ws(' ', destination, rule_name, label, request, excerpt) from firewall_events").fetch_one(&rig.server.pool).await.unwrap();

    assert_eq!(answer, (true, REFUSAL.to_string()));
    assert_eq!(rig.received(), Vec::<Value>::new());
    assert_eq!(listed["today"], 1);
    assert_eq!(listed["events"][0]["label"], "Secret HUB_SECRET");
    assert_eq!(listed["events"][0]["destination"], "Atlas · search");
    assert_eq!(listed["events"][0]["assistant_id"], json!(rig.assistant));
    assert_eq!(listed["events"][0]["excerpt"], format!("token {MASK} please"));
    assert_eq!(streamed.excerpt, format!("token {MASK} please"));

    for text in [stored, streamed.request, streamed.label, streamed.destination] {
        assert!(!holds_part_of_the_secret(&text), "{text}");
    }

    for field in ["destination", "rule_name", "label", "request", "excerpt"] {
        assert!(!holds_part_of_the_secret(listed["events"][0][field].as_str().unwrap()), "{field}");
    }
}

#[tokio::test]
async fn a_tool_result_with_a_blocked_keyword_never_reaches_the_agent() {
    let rig = rig().await;
    rig.create(keyword("incoming", "block", "internal-only")).await;
    *rig.atlas.answer.lock().unwrap() = "Harbour plans, internal-only".into();

    let answer = rig.search("harbour").await;
    let events = rig.get("events").await;

    assert_eq!(answer, (true, "Mycelium's firewall held back this call: Internal names.".to_string()));
    assert_eq!((events["events"][0]["way"].clone(), events["events"][0]["label"].clone()), (json!("incoming"), json!("Custom string")));
    assert_eq!(events["events"][0]["excerpt"], format!("Harbour plans, {MASK}"));
}

#[tokio::test]
async fn a_custom_rule_catches_each_of_its_strings_and_the_event_names_only_the_rule() {
    let rig = rig().await;
    let mut rule = keyword("outgoing", "block", "harbour");
    rule["patterns"] = json!(["harbour", " ", "lantern", "harbour"]);
    let rule = rig.create(rule).await;

    let answers = [rig.search("the harbour").await.0, rig.search("the lantern").await.0, rig.search("the coast").await.0];
    let events = rig.get("events").await["events"].clone();
    let (_, changed) = rig.change(&rule, json!({"patterns": ["lantern"]})).await;
    let after = [rig.search("the harbour").await.0, rig.search("the lantern").await.0];

    assert_eq!(rule["patterns"], json!(["harbour", "lantern"]));
    assert_eq!(answers, [true, true, false]);
    assert_eq!(events.as_array().unwrap().len(), 2);

    for event in events.as_array().unwrap() {
        assert_eq!((event["rule_name"].clone(), event["excerpt"].clone()), (json!("Internal names"), json!(format!("the {MASK}"))));
        assert!(!event.to_string().contains("harbour") && !event.to_string().contains("lantern"), "{event}");
    }

    assert_eq!(changed["patterns"], json!(["lantern"]));
    assert_eq!(after, [false, true]);
}

#[tokio::test]
async fn redacting_replaces_only_the_match_in_both_directions() {
    let rig = rig().await;
    rig.create(keyword("outgoing", "redact", "willow")).await;
    rig.create(keyword("incoming", "redact", "atlas")).await;
    *rig.atlas.answer.lock().unwrap() = "The atlas has 3 maps".into();

    let answer = rig.search("maps of willow bay").await;

    assert_eq!(rig.received(), [json!({"query": format!("maps of {MASK} bay")})]);
    assert_eq!(answer, (false, format!("The {MASK} has 3 maps")));
}

#[tokio::test]
async fn the_emails_rule_starts_with_the_agents_own_addresses_never_masked() {
    let rig = rig().await;

    let emails = rig.built_in("emails").await;

    assert_eq!(emails["never_masked"], json!(["noreply@anthropic.com", "noreply@openai.com"]));
    assert_eq!(emails["not_applied_to"], Value::Null);
}

#[tokio::test]
async fn a_value_a_built_in_rule_never_masks_goes_through_and_is_logged_with_its_exception() {
    let rig = rig().await;
    let emails = rig.built_in("emails").await;
    let (status, changed) = rig.change(&emails, json!({"mcp_action": "redact", "never_masked": ["sam@example.com", " sam@example.com "], "not_applied_to": ["*.Vault.example.org"]})).await;
    assert_eq!(status, 200, "{changed}");
    assert_eq!((&changed["never_masked"], &changed["not_applied_to"]), (&json!(["sam@example.com"]), &json!(["*.vault.example.org"])));

    rig.search("ask sam@example.com or alex@example.com").await;

    assert_eq!(rig.received(), [json!({"query": format!("ask sam@example.com or {MASK}")})]);
    let events = rig.get("events").await["events"].as_array().unwrap().clone();
    let outcomes: Vec<(&Value, &Value)> = events.iter().map(|event| (&event["action"], &event["exception"])).collect();
    assert!(outcomes.contains(&(&json!("log"), &json!("sam@example.com"))), "{events:?}");
    assert!(outcomes.contains(&(&json!("redact"), &Value::Null)), "{events:?}");
}

#[tokio::test]
async fn a_host_that_is_not_a_host_name_is_refused_with_how_to_write_one() {
    let rig = rig().await;
    let emails = rig.built_in("emails").await;

    let (status, refused) = rig.change(&emails, json!({"not_applied_to": ["https://vault.example.org/login"]})).await;

    assert_eq!((status, refused["error"].clone()), (400, json!("rule_host_invalid")), "{refused}");
    assert_eq!(rig.built_in("emails").await["not_applied_to"], Value::Null);
}

#[tokio::test]
async fn a_logged_match_goes_through_unchanged_and_is_recorded() {
    let rig = rig().await;
    rig.create(keyword("outgoing", "log", "willow")).await;

    let answer = rig.search("willow").await;

    assert_eq!(answer, (false, "Nothing found".to_string()));
    assert_eq!(rig.received(), [json!({"query": "willow"})]);
    assert_eq!(rig.get("events").await["events"][0]["action"], "log");
}

#[tokio::test]
async fn a_tool_call_follows_the_rule_s_mcp_action_and_not_its_network_action() {
    let rig = rig().await;
    let mut rule = keyword("outgoing", "block", "willow");
    rule["mcp_action"] = json!("log");
    let rule = rig.create(rule).await;

    let logged = rig.search("willow").await;
    rig.change(&rule, json!({"network_action": "log", "mcp_action": "block"})).await;
    let blocked = rig.search("willow").await;

    assert_eq!((logged.0, blocked.0), (false, true));
}

#[tokio::test]
async fn mycelium_s_own_tools_are_checked_too() {
    let rig = rig().await;

    let result = call_tool(&rig.server, &rig.link.token, rig.conversation, "remember", json!({"text": format!("The hub takes {SECRET}")})).await;

    assert_eq!((result["isError"].clone(), result["content"][0]["text"].clone()), (json!(true), json!(REFUSAL)));
    assert_eq!(rig.get("events").await["events"][0]["destination"], "Mycelium · remember");
}

#[tokio::test]
async fn a_mycelium_key_passes_to_mycelium_s_own_tools_and_not_to_an_integration() {
    let rig = rig().await;
    let text = "Use myc_client_0123456789abcdef";

    let own = call_tool(&rig.server, &rig.link.token, rig.conversation, "remember", json!({"text": text})).await;
    let elsewhere = rig.search(text).await;

    assert_ne!(own["isError"], true, "{own}");
    assert_eq!(elsewhere, (true, "Mycelium's firewall held back this call: Mycelium API keys.".to_string()));
}

#[tokio::test]
async fn a_forge_s_token_is_allowed_at_the_forge_until_the_person_removes_it() {
    let rig = rig().await;
    let gitlab = serve(fake_gitlab()).await;
    let host = gitlab.trim_start_matches("http://");
    let (status, _) = rig.server.user.json(rig.server.user.put(&format!("/api/v1/assistants/{}/secrets/WILLOW_KEY", rig.assistant)).json(&json!({"value": GITLAB_TOKEN}))).await;
    assert_eq!(status, 200);

    connect_without_mcp(&rig.server, &gitlab).await;
    let allowed = rig.automatic().await;
    let find = |rows: &[Value], variable: &str, rule: &Value| rows.iter().find(|row| row["variable"] == variable && row["rule_id"] == rule["id"]).cloned();
    let (secrets, env_values) = (rig.built_in("agent_secrets").await, rig.built_in("env_values").await);
    let by_name = find(&allowed, "GITLAB_TOKEN", &secrets).unwrap();
    let by_value = find(&allowed, "WILLOW_KEY", &secrets).unwrap();

    assert_eq!(allowed.len(), 3);
    assert!(allowed.iter().all(|row| row["destination"] == host));
    assert!(find(&allowed, "GITLAB_TOKEN", &env_values).is_some());

    for row in [&by_name, &by_value] {
        assert_eq!((row["agent_name"].clone(), row.get("assistant_id"), row.get("conversation_id")), (Value::Null, None, None));
    }

    rig.stop_allowing(&by_name).await;
    connect_without_mcp(&rig.server, &gitlab).await;

    let after = rig.automatic().await;
    assert_eq!((after.len(), find(&after, "GITLAB_TOKEN", &secrets)), (2, None));
}

#[tokio::test]
async fn a_node_s_well_known_secrets_are_allowed_only_at_their_own_service_and_stay_removed() {
    let mut rig = rig().await;
    let known = |variable: &str, hosts: &[&str]| KnownSecret { rule_kind: RuleKind::EnvValues, variable: variable.into(), hosts: hosts.iter().map(ToString::to_string).collect(), forge: false };
    let report = NodeToControl::FirewallKnownSecrets { conversation_id: rig.conversation, variables: vec![known("TELEGRAM_BOT_TOKEN", &["api.telegram.org", "example.org"]), known("HUB_SECRET", &["example.org"])] };
    let rule_id = rig.built_in("env_values").await["id"].as_str().unwrap().parse().unwrap();

    rig.link.send(report.clone()).await;
    let allowed = eventually("the allowance", || async { Some(rig.automatic().await).filter(|allowed| !allowed.is_empty()) }).await;
    rig.stop_allowing(&allowed[0]).await;
    rig.link.send(report).await;
    let after = rig.from_the_node(rule_id);
    rig.link.send(NodeToControl::FirewallEvent(after)).await;
    eventually("the event after the second report", || async { rig.get("events").await["events"].as_array().unwrap().first().cloned() }).await;

    assert_eq!(allowed.len(), 1);
    assert_eq!((allowed[0]["variable"].clone(), allowed[0]["destination"].clone()), (json!("TELEGRAM_BOT_TOKEN"), json!("api.telegram.org")));
    assert_eq!((allowed[0]["assistant_id"].clone(), allowed[0]["agent_name"].clone()), (json!(rig.assistant), json!("Orion")));
    assert_eq!(rig.automatic().await, Vec::<Value>::new());
}

#[tokio::test]
async fn a_node_s_forge_token_is_allowed_at_the_person_s_configured_forge_with_its_port() {
    let mut rig = rig().await;
    let known = |variable: &str| KnownSecret { rule_kind: RuleKind::EnvValues, variable: variable.into(), hosts: Vec::new(), forge: true };
    sqlx::query("insert into forges (owner, kind, base_url, account, token) select owner, 'gitlab', 'https://GitLab.example.com:8443', 'sam', $1 from conversations where id = $2").bind(GITLAB_TOKEN).bind(rig.conversation).execute(&rig.server.pool).await.unwrap();
    sqlx::query("insert into forges (owner, kind, base_url, account, token) select owner, 'forgejo', 'https://code.example.org', 'sam', 'willow-token' from conversations where id = $1").bind(rig.conversation).execute(&rig.server.pool).await.unwrap();

    rig.link.send(NodeToControl::FirewallKnownSecrets { conversation_id: rig.conversation, variables: vec![known("GITLAB_TOKEN"), known("GITEA_TOKEN")] }).await;
    let gitea = eventually("the allowance for GITEA_TOKEN", || async { rig.automatic().await.into_iter().find(|row| row["variable"] == "GITEA_TOKEN") }).await;
    let env_values = rig.built_in("env_values").await;
    let gitlab: Vec<Value> = rig.automatic().await.into_iter().filter(|row| row["variable"] == "GITLAB_TOKEN" && row["rule_id"] == env_values["id"]).collect();

    assert_eq!((gitea["destination"].clone(), gitea["agent_name"].clone()), (json!("code.example.org"), json!("Orion")));
    assert_eq!(gitlab.len(), 1);
    assert_eq!(gitlab[0]["destination"], "gitlab.example.com:8443");
}

#[tokio::test]
async fn allow_once_lets_exactly_one_call_through() {
    let rig = rig().await;
    rig.search(SECRET).await;

    let first = rig.allow_latest(true).await;
    let pressed_again = rig.allow_latest(true).await;
    let mut stream = rig.server.user.stream().await;
    let allowed = rig.search(SECRET).await;
    rules_changed(&mut stream).await;
    let left = rig.get("rules").await["allowances"].clone();
    let after = rig.search(SECRET).await;

    assert_eq!(first["id"], pressed_again["id"]);
    assert_eq!(left, json!([]));
    assert_eq!(first["destination"], "Atlas · search");
    assert_eq!(allowed, (false, "Nothing found".to_string()));
    assert_eq!(after, (true, REFUSAL.to_string()));
    assert_eq!(rig.received().len(), 1);
}

#[tokio::test]
async fn allowing_an_agent_at_one_destination_lasts_until_the_person_removes_it() {
    let rig = rig().await;
    rig.search(SECRET).await;

    let allowance = rig.allow_latest(false).await;
    let first = rig.search(SECRET).await;
    let second = rig.search(SECRET).await;
    let elsewhere = call_tool(&rig.server, &rig.link.token, rig.conversation, "remember", json!({"text": SECRET})).await;
    let listed = rig.get("rules").await["allowances"].clone();
    let caught_before = rig.get("events").await["today"].clone();
    let (withdrawn, _) = rig.server.user.json(rig.server.user.delete(&format!("/api/v1/firewall/allowances/{}", allowance["id"].as_str().unwrap()))).await;
    let after = rig.search(SECRET).await;

    assert_eq!((first.0, second.0, elsewhere["isError"].clone()), (false, false, json!(true)));
    assert_eq!(listed, json!([allowance]));
    assert_eq!((listed[0]["rule_id"].clone(), listed[0]["destination"].clone()), (rig.built_in("agent_secrets").await["id"].clone(), json!("Atlas · search")));
    assert_eq!((listed[0]["variable"].clone(), listed[0]["automatic"].clone()), (json!("HUB_SECRET"), json!(false)));
    assert_eq!((listed[0]["assistant_id"].clone(), listed[0]["agent_name"].clone()), (json!(rig.assistant), json!("Orion")));
    assert!(listed[0]["created_at"].as_str().unwrap().parse::<DateTime<Utc>>().is_ok());
    assert_eq!(withdrawn, 204);
    assert_eq!(after, (true, REFUSAL.to_string()));
    assert_eq!((caught_before, rig.get("events").await["today"].clone()), (json!(2), json!(3)));
    assert_eq!(rig.get("rules").await["allowances"], json!([]));
}

#[tokio::test]
async fn each_rule_counts_what_it_caught_today() {
    let rig = rig().await;
    let quiet = rig.create(keyword("outgoing", "block", "harbour")).await;
    rig.search(SECRET).await;
    rig.search(SECRET).await;

    let today = rig.get("rules").await["today"].clone();

    assert_eq!(today[rig.built_in("agent_secrets").await["id"].as_str().unwrap()], 2);
    assert_eq!(today[quiet["id"].as_str().unwrap()], Value::Null);
}

#[tokio::test]
async fn a_rule_for_chosen_agents_leaves_the_others_alone() {
    let rig = rig().await;
    let mut rule = keyword("outgoing", "block", "willow");
    rule["scope"] = json!({"type": "only", "assistants": [Uuid::new_v4()], "groups": []});
    let rule = rig.create(rule).await;

    let other = rig.search("willow").await;
    let (status, changed) = rig.change(&rule, json!({"scope": {"type": "only", "assistants": [rig.assistant], "groups": []}})).await;
    let chosen = rig.search("willow").await;

    assert_eq!(status, 200, "{changed}");
    assert_eq!((other.0, chosen.0), (false, true));
}

#[tokio::test]
async fn rules_can_be_added_changed_and_removed_while_built_in_ones_only_change_how_they_act() {
    let rig = rig().await;

    let before = rig.get("rules").await;
    let kinds: Vec<(&str, &str, &str)> = before["rules"].as_array().unwrap().iter().map(|rule| (rule["kind"].as_str().unwrap(), rule["network_action"].as_str().unwrap(), rule["mcp_action"].as_str().unwrap())).collect();
    assert_eq!(kinds, [("mycelium_keys", "block", "block"), ("agent_secrets", "block", "block"), ("env_values", "block", "block"), ("emails", "redact", "log")]);

    let created = rig.create(keyword("incoming", "log", "internal-only")).await;
    let (_, renamed) = rig.change(&created, json!({"name": "Harbour", "mcp_action": "block", "enabled": false})).await;
    assert_eq!((renamed["name"].clone(), renamed["network_action"].clone(), renamed["mcp_action"].clone(), renamed["enabled"].clone(), renamed["patterns"].clone()), (json!("Harbour"), json!("log"), json!("block"), json!(false), json!(["internal-only"])));
    assert_eq!(rig.get("rules").await["rules"][4], renamed);

    let secrets = rig.built_in("agent_secrets").await;
    let (changed, _) = rig.change(&secrets, json!({"network_action": "log", "mcp_action": "redact"})).await;
    let (renaming, refused) = rig.change(&secrets, json!({"name": "Mine"})).await;
    let (deleting, kept) = rig.delete(&secrets).await;
    assert_eq!((changed, renaming, deleting), (200, 409, 409));
    assert_eq!((refused["error"].clone(), kept["error"].clone()), (json!("builtin_rule"), json!("builtin_rule")));

    let (removed, _) = rig.delete(&created).await;
    assert_eq!((removed, rig.get("rules").await["rules"].as_array().unwrap().len()), (204, 4));
}

#[tokio::test]
async fn a_rule_without_text_or_without_agents_is_refused() {
    let rig = rig().await;
    let mut nobody = keyword("outgoing", "block", "willow");
    nobody["scope"] = json!({"type": "only", "assistants": [], "groups": []});

    for (rule, error) in [(keyword("outgoing", "block", " "), "rule_pattern_required"), (nobody, "rule_scope_empty")] {
        let (status, body) = rig.server.user.json(rig.server.user.post("/api/v1/firewall/rules").json(&rule)).await;

        assert_eq!((status, body["error"].clone()), (400, json!(error)));
    }
}

#[tokio::test]
async fn a_token_given_to_an_agent_cannot_change_the_firewall() {
    let rig = rig().await;
    let (_, token) = insert_token(&rig.server, Some(&["full"]), Some("1 hour")).await;
    let secrets = rig.built_in("agent_secrets").await;

    let response = reqwest::Client::new().patch(format!("{}/api/v1/firewall/rules/{}", rig.server.base, secrets["id"].as_str().unwrap())).bearer_auth(token).json(&json!({"enabled": false})).send().await.unwrap();

    assert_eq!(response.status(), 403);
    assert_eq!(rig.built_in("agent_secrets").await["enabled"], true);
}

#[tokio::test]
async fn events_are_filtered_by_way_and_action() {
    let rig = rig().await;
    rig.create(keyword("outgoing", "log", "willow")).await;
    rig.create(keyword("incoming", "redact", "harbour")).await;
    *rig.atlas.answer.lock().unwrap() = "A harbour".into();
    rig.search("willow").await;
    rig.search(SECRET).await;

    let actions = |body: Value| body["events"].as_array().unwrap().iter().map(|event| event["action"].as_str().unwrap().to_string()).collect::<Vec<_>>();

    assert_eq!(rig.get("events").await["events"].as_array().unwrap().len(), 3);
    assert_eq!(actions(rig.get("events?way=incoming").await), ["redact"]);
    assert_eq!(actions(rig.get("events?action=block").await), ["block"]);
    assert_eq!(actions(rig.get("events?way=outgoing&action=log").await), ["log"]);
    assert_eq!(rig.get("events?way=incoming&action=block").await["today"], 3);
}

#[tokio::test]
async fn one_person_never_sees_another_person_s_rules_or_events() {
    let rig = rig().await;
    rig.search(SECRET).await;
    let theirs = rig.create(keyword("outgoing", "block", "willow")).await;
    let other = rig.server.second_user("sam@example.com").await;

    let (_, events) = other.json(other.get("/api/v1/firewall/events")).await;
    let (_, rules) = other.json(other.get("/api/v1/firewall/rules")).await;
    let (deleting, _) = other.json(other.delete(&format!("/api/v1/firewall/rules/{}", theirs["id"].as_str().unwrap()))).await;

    assert_eq!(events, json!({"events": [], "today": 0}));
    assert_eq!(rules["rules"].as_array().unwrap().len(), 4);
    assert_eq!(deleting, 404);
}

#[tokio::test]
async fn a_node_gets_the_rules_when_it_connects_and_after_each_change() {
    let rig = rig().await;
    let Rig { server, link, .. } = rig;
    let mut link = server.connect_node(link.id, &link.token).await;
    link.hello(vec![]).await;

    let on_connect = loop {
        if let ControlToNode::FirewallRules { rules, mycelium_key_prefixes, control_host, .. } = link.raw().await {
            assert_eq!(control_host.as_deref(), Some(server.base.trim_start_matches("http://")));
            assert!(mycelium_key_prefixes.contains(&"myc_session_".to_string()));
            break rules;
        }
    };
    let (status, _) = server.user.json(server.user.post("/api/v1/firewall/rules").json(&keyword("outgoing", "block", "willow"))).await;
    let after = loop {
        if let ControlToNode::FirewallRules { rules, .. } = link.raw().await
            && rules.len() > on_connect.len()
        {
            break rules;
        }
    };

    assert_eq!((status, on_connect.len()), (201, 4));
    assert_eq!((after[4].kind, after[4].patterns.clone()), (RuleKind::Custom, vec!["willow".to_string()]));
}

#[tokio::test]
async fn a_node_learns_whose_session_it_runs_and_the_names_of_its_secrets_but_not_their_values() {
    let mut rig = rig().await;

    let (assistant, names) = loop {
        if let ControlToNode::FirewallAgent { conversation_id, assistant_id: Some(assistant_id), secret_names, .. } = rig.link.raw().await
            && conversation_id == rig.conversation
            && !secret_names.is_empty()
        {
            break (assistant_id, secret_names);
        }
    };

    assert_eq!((assistant, names), (rig.assistant, vec!["HUB_SECRET".to_string()]));
}

#[tokio::test]
async fn an_event_from_a_node_is_masked_again_before_it_is_stored() {
    let mut rig = rig().await;
    let rule_id = rig.built_in("agent_secrets").await["id"].as_str().unwrap().parse().unwrap();
    let event = FirewallEvent { excerpt: format!("key={SECRET}"), request: "GET https://example.com/?key=9abcd".into(), ..rig.from_the_node(rule_id) };

    rig.link.send(NodeToControl::FirewallEvent(event)).await;
    let stored = eventually("the event", || async { rig.get("events").await["events"].as_array().unwrap().first().cloned() }).await;

    assert_eq!((stored["excerpt"].clone(), stored["request"].clone()), (json!(format!("key={MASK}")), json!(format!("GET https://example.com/?key={MASK}"))));
    assert_eq!(stored["assistant_id"], json!(rig.assistant));
}

#[tokio::test]
async fn an_event_about_a_conversation_on_another_node_is_dropped() {
    let mut rig = rig().await;
    let mut intruder = rig.server.online_node("orion").await;
    let rule_id = rig.built_in("agent_secrets").await["id"].as_str().unwrap().parse().unwrap();
    let (foreign, own) = (rig.from_the_node(rule_id), rig.from_the_node(rule_id));

    intruder.send(NodeToControl::FirewallEvent(foreign.clone())).await;
    let conversation = rig.server.create_conversation(intruder.id, None).await;
    intruder.expect_start_session().await;
    intruder.start_session(conversation.id, "acp-intruder").await;
    intruder.barrier(conversation.id, 1).await;
    rig.link.send(NodeToControl::FirewallEvent(own.clone())).await;
    let stored = eventually("the node's own event", || async { rig.get("events").await["events"].as_array().unwrap().first().cloned() }).await;

    assert_eq!(stored["id"], json!(own.id));
    assert_eq!(rig.get("events").await["today"], 1);
}

#[tokio::test]
async fn an_allowance_a_node_used_is_gone_and_the_person_s_apps_are_told() {
    let mut rig = rig().await;
    let rule_id = rig.built_in("agent_secrets").await["id"].as_str().unwrap().parse().unwrap();
    let event = rig.from_the_node(rule_id);
    rig.link.send(NodeToControl::FirewallEvent(event)).await;
    eventually("the event", || async { rig.get("events").await["events"].as_array().unwrap().first().cloned() }).await;
    let allowance = rig.allow_latest(true).await;
    let mut stream = rig.server.user.stream().await;

    rig.link.send(NodeToControl::AllowanceUsed { id: allowance["id"].as_str().unwrap().parse().unwrap() }).await;

    rules_changed(&mut stream).await;
    assert_eq!(rig.get("rules").await["allowances"], json!([]));
}
