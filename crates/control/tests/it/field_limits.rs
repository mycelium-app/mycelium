use crate::api_access::insert_token;
use crate::common::{Server, serve};
use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

type Calls = Arc<Mutex<Vec<Value>>>;

fn tasks_server(calls: Calls) -> Router {
    async fn handle(State(calls): State<Calls>, Json(body): Json<Value>) -> Response {
        if body.get("id").is_none() {
            return StatusCode::ACCEPTED.into_response();
        }

        let result = match body["method"].as_str().unwrap_or_default() {
            "initialize" => json!({"protocolVersion": "2025-11-25", "capabilities": {"tools": {}}, "serverInfo": {"name": "tasks", "version": "1"}}),
            "tools/list" => json!({"tools": [
                {"name": "create_task", "description": "Create a task.", "inputSchema": {"type": "object", "properties": {"lane": {"type": "string"}, "title": {"type": "string"}}, "required": ["lane", "title"]}},
                {"name": "search_tasks", "description": "Search tasks in every lane.", "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}}}}
            ]}),
            "tools/call" => {
                calls.lock().unwrap().push(body["params"].clone());

                json!({"content": [{"type": "text", "text": "Done"}]})
            }
            _ => return StatusCode::NOT_FOUND.into_response(),
        };

        Json(json!({"jsonrpc": "2.0", "id": body["id"], "result": result})).into_response()
    }

    Router::new().route("/mcp", post(handle)).with_state(calls)
}

struct Tasks {
    server: Server,
    id: String,
    personal: String,
    token: String,
    calls: Calls,
}

impl Tasks {
    async fn start() -> Tasks {
        let server = Server::start().await;
        let calls = Calls::default();
        let base = serve(tasks_server(calls.clone())).await;
        let (status, added) = server.user.json(server.user.post("/api/v1/chat-tool-servers").json(&json!({"name": "Tasks", "url": format!("{base}/mcp")}))).await;
        assert_eq!(status, 201, "{added}");
        let (_, group) = server.user.json(server.user.post("/api/v1/groups").json(&json!({"name": "Personal"}))).await;
        let (_, token) = insert_token(&server, Some(&["tools:read", "tools:call"]), None).await;

        Tasks { id: added["id"].as_str().unwrap().to_string(), personal: group["id"].as_str().unwrap().to_string(), server, token, calls }
    }

    async fn limit(&self, body: Value) -> (u16, Value) {
        self.server.user.json(self.server.user.put(&format!("/api/v1/chat-tool-servers/{}/limits", self.id)).json(&body)).await
    }

    async fn limit_lane(&self, allowed: Value, when_missing: &str) {
        let (status, body) = self.limit(json!({"group_id": self.personal, "limits": [{"field": "lane", "allowed": allowed, "when_missing": when_missing}], "blocked_tools": ["search_tasks"]})).await;
        assert_eq!(status, 200, "{body}");
    }

    async fn mcp(&self, group: &str, body: Value) -> (u16, Value) {
        let response = reqwest::Client::new().post(format!("{}/api/v1/mcp?group_id={group}", self.server.base)).bearer_auth(&self.token).json(&body).send().await.unwrap();
        let status = response.status().as_u16();

        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn call(&self, tool: &str, arguments: Value) -> Value {
        let (status, body) = self.mcp(&self.personal, json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": format!("tasks__{tool}"), "arguments": arguments}})).await;
        assert_eq!(status, 200, "{body}");

        body["result"].clone()
    }

    fn forwarded(&self) -> Vec<Value> {
        self.calls.lock().unwrap().iter().map(|params| params["arguments"].clone()).collect()
    }
}

fn text(result: &Value) -> (bool, String) {
    (result["isError"].as_bool().unwrap_or(false), result["content"][0]["text"].as_str().unwrap_or_default().to_string())
}

#[tokio::test]
async fn an_allowed_value_reaches_the_integration() {
    let tasks = Tasks::start().await;
    tasks.limit_lane(json!(["micro"]), "fill").await;

    let result = tasks.call("create_task", json!({"lane": "micro", "title": "Water the plants"})).await;

    assert_eq!(text(&result), (false, "Done".to_string()));
    assert_eq!(tasks.forwarded(), [json!({"lane": "micro", "title": "Water the plants"})]);
}

#[tokio::test]
async fn a_value_outside_the_limit_is_refused_with_the_rule_and_never_reaches_the_integration() {
    let tasks = Tasks::start().await;
    tasks.limit_lane(json!(["micro"]), "fill").await;

    let result = tasks.call("create_task", json!({"lane": "macro", "title": "Plan the year"})).await;

    assert_eq!(text(&result), (true, "lane must be micro in Personal.".to_string()));
    assert!(tasks.forwarded().is_empty());
}

#[tokio::test]
async fn a_missing_field_with_one_allowed_value_is_filled_in() {
    let tasks = Tasks::start().await;
    tasks.limit_lane(json!(["micro"]), "fill").await;

    tasks.call("create_task", json!({"title": "Water the plants"})).await;

    assert_eq!(tasks.forwarded(), [json!({"lane": "micro", "title": "Water the plants"})]);
}

#[tokio::test]
async fn a_missing_field_set_to_refuse_is_refused_and_never_reaches_the_integration() {
    let tasks = Tasks::start().await;
    tasks.limit_lane(json!(["micro", "meso"]), "refuse").await;

    let result = tasks.call("create_task", json!({"title": "Water the plants"})).await;

    assert_eq!(text(&result), (true, "lane must be given in Personal: set it to micro or meso.".to_string()));
    assert!(tasks.forwarded().is_empty());
}

#[tokio::test]
async fn a_tool_blocked_in_the_group_is_refused_with_its_reason() {
    let tasks = Tasks::start().await;
    tasks.limit_lane(json!(["micro"]), "fill").await;

    let result = tasks.call("search_tasks", json!({"query": "plants"})).await;

    assert_eq!(text(&result), (true, "search_tasks is blocked in Personal: it takes no lane, so it could reach values outside the ones allowed there.".to_string()));
    assert!(tasks.forwarded().is_empty());
}

#[tokio::test]
async fn the_tool_list_offers_only_the_allowed_values_and_leaves_out_blocked_tools() {
    let tasks = Tasks::start().await;
    tasks.limit_lane(json!(["micro"]), "fill").await;

    let (_, listed) = tasks.mcp(&tasks.personal, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await;

    let tools = listed["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["tasks__create_task"]);
    assert_eq!(tools[0]["inputSchema"]["properties"]["lane"]["enum"], json!(["micro"]));
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["title"]));
}

#[tokio::test]
async fn without_a_group_the_limits_of_a_group_do_not_apply() {
    let tasks = Tasks::start().await;
    tasks.limit_lane(json!(["micro"]), "fill").await;
    let response = reqwest::Client::new().post(format!("{}/api/v1/mcp", tasks.server.base)).bearer_auth(&tasks.token).json(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "tasks__create_task", "arguments": {"lane": "macro", "title": "Plan the year"}}})).send().await.unwrap();

    let body: Value = response.json().await.unwrap();

    assert_eq!(text(&body["result"]), (false, "Done".to_string()));
    assert_eq!(tasks.forwarded(), [json!({"lane": "macro", "title": "Plan the year"})]);
}

#[tokio::test]
async fn a_group_the_person_does_not_own_is_refused_on_mcp_and_on_the_access_list() {
    let tasks = Tasks::start().await;
    let stranger = Uuid::new_v4();

    let (mcp_status, mcp) = tasks.mcp(&stranger.to_string(), json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await;
    let access = reqwest::Client::new().get(format!("{}/api/v1/chat-tool-servers/access?group_id={stranger}", tasks.server.base)).bearer_auth(&tasks.token).send().await.unwrap();

    assert_eq!((mcp_status, mcp["error"].clone()), (400, json!("group_invalid")));
    assert_eq!(access.status().as_u16(), 400);
}

#[tokio::test]
async fn the_access_list_for_a_group_gives_each_server_its_limits_and_blocked_tools() {
    let tasks = Tasks::start().await;
    tasks.limit_lane(json!(["micro"]), "fill").await;

    let response = reqwest::Client::new().get(format!("{}/api/v1/chat-tool-servers/access?group_id={}", tasks.server.base, tasks.personal)).bearer_auth(&tasks.token).send().await.unwrap();
    let access: Value = response.json().await.unwrap();

    let entry = access.as_array().unwrap().iter().find(|entry| entry["server_id"] == tasks.id.as_str()).unwrap().clone();
    assert_eq!(entry["limits"], json!([{"field": "lane", "allowed": ["micro"], "when_missing": "fill"}]));
    assert_eq!(entry["blocked_tools"], json!(["search_tasks"]));
}

#[tokio::test]
async fn filling_in_a_field_needs_exactly_one_allowed_value() {
    let tasks = Tasks::start().await;

    let (status, body) = tasks.limit(json!({"group_id": tasks.personal, "limits": [{"field": "lane", "allowed": ["micro", "meso"], "when_missing": "fill"}]})).await;

    assert_eq!(status, 400);
    assert_eq!(body["message"], json!("lane can only be filled in when it has one allowed value. Choose Refuse, or keep one value."));
}

#[tokio::test]
async fn an_agent_conversation_in_the_group_follows_its_limits() {
    let tasks = Tasks::start().await;
    tasks.limit_lane(json!(["micro"]), "fill").await;
    let (node, _) = tasks.server.join("node", "atlas").await;
    let owner = sqlx::query_scalar::<_, Uuid>("select created_by from nodes where id = $1").bind(node).fetch_one(&tasks.server.pool).await.unwrap();
    let project = sqlx::query_scalar::<_, Uuid>("insert into projects (owner, node_id, name, path, group_id) values ($1, $2, 'Garden', '/work/garden', $3) returning id").bind(owner).bind(node).bind(tasks.personal.parse::<Uuid>().unwrap()).fetch_one(&tasks.server.pool).await.unwrap();
    let conversation = sqlx::query_scalar::<_, Uuid>("insert into conversations (owner, node_id, agent, cwd, title, status, project_id) values ($1, $2, 'claude', '/work/garden', 'Garden', 'done', $3) returning id").bind(owner).bind(node).bind(project).fetch_one(&tasks.server.pool).await.unwrap();
    sqlx::query("insert into mcp_session_tokens (token_hash, conversation_id, node_id) values ($1, $2, $3)").bind(crate::common::hash("garden-session")).bind(conversation).bind(node).execute(&tasks.server.pool).await.unwrap();

    let response = reqwest::Client::new().post(format!("{}/api/v1/mcp/integrations", tasks.server.base)).bearer_auth("myc_session_garden-session").json(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "tasks__create_task", "arguments": {"lane": "macro", "title": "Plan the year"}}})).send().await.unwrap();
    let body: Value = response.json().await.unwrap();

    assert_eq!(text(&body["result"]), (true, "lane must be micro in Personal.".to_string()));
    assert!(tasks.forwarded().is_empty());
}
