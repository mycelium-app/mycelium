use crate::api_access::insert_token;
use crate::chat_tools::{Model, Reply, openai_model, script};
use crate::common::{Server, eventually, hash, serve};
use crate::mcp_live_tools::fake_server;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

const CHATS_SCOPES: [&str; 5] = ["models:read", "conversations:read", "conversations:write", "tools:read", "tools:call"];

struct Chats {
    server: Server,
    model: Arc<Model>,
    provider: String,
    token: String,
}

async fn chats(replies: Vec<Reply>) -> Chats {
    chats_with(replies, Duration::from_secs(300)).await
}

async fn chats_with(replies: Vec<Reply>, timeout: Duration) -> Chats {
    let server = Server::start_with(|config| config.client_tool_timeout = timeout).await;
    let model = script(replies, false);
    let base = serve(openai_model(model.clone())).await;
    let (status, provider) = server.user.json(server.user.post("/api/v1/model-providers").json(&json!({"kind": "openai_compatible", "name": "Ollama", "base_url": format!("{base}/v1")}))).await;
    assert_eq!(status, 201, "{provider}");
    let (_, token) = insert_token(&server, Some(&CHATS_SCOPES), None).await;

    Chats { server, model, provider: provider["id"].as_str().unwrap().to_string(), token }
}

impl Chats {
    fn as_chats(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        reqwest::Client::new().request(method, format!("{}{path}", self.server.base)).bearer_auth(&self.token)
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Value) -> (u16, Value) {
        let response = self.as_chats(method, path).json(&body).send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();

        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn start(&self, body: Value) -> Value {
        let (status, chat) = self.call(reqwest::Method::POST, "/api/v1/chats", body).await;
        assert_eq!(status, 201, "{chat}");

        chat
    }

    async fn add_server(&self, name: &str) -> String {
        let base = serve(fake_server()).await;
        let (status, added) = self.server.user.json(self.server.user.post("/api/v1/chat-tool-servers").json(&json!({"name": name, "url": format!("{base}/mcp")}))).await;
        assert_eq!(status, 201, "{added}");

        added["id"].as_str().unwrap().to_string()
    }

    async fn stream(&self, id: &str) -> Stream {
        let response = self.as_chats(reqwest::Method::GET, &format!("/api/v1/conversations/{id}/stream")).send().await.unwrap();
        assert_eq!(response.status(), 200);

        Stream { response, buffer: String::new() }
    }

    async fn turn_ended(&self, id: &str) {
        eventually("the turn to end", || async { (self.server.conversation(id.parse().unwrap()).await["status"] == "review").then_some(()) }).await;
    }
}

struct Stream {
    response: reqwest::Response,
    buffer: String,
}

impl Stream {
    async fn next(&mut self) -> (String, Value) {
        loop {
            if let Some((frame, rest)) = self.buffer.split_once("\n\n") {
                let frame = frame.to_string();
                self.buffer = rest.to_string();
                let field = |name: &str| frame.lines().find_map(|line| line.strip_prefix(&format!("{name}:")).map(|value| value.trim().to_string()));

                if let (Some(event), Some(data)) = (field("event"), field("data")) {
                    return (event, serde_json::from_str(&data).unwrap());
                }

                continue;
            }

            let chunk = tokio::time::timeout(Duration::from_secs(30), self.response.chunk()).await.expect("an event on the stream").unwrap().expect("the stream to stay open");
            self.buffer.push_str(&String::from_utf8_lossy(&chunk));
        }
    }

    async fn until(&mut self, wanted: &str) -> Value {
        loop {
            let (event, data) = self.next().await;

            if event == wanted {
                return data;
            }
        }
    }
}

fn search_notes() -> Value {
    json!({"name": "search_notes", "description": "Search the notes kept in Chats", "input_schema": {"type": "object", "properties": {"query": {"type": "string"}}}})
}

fn last_content(request: &Value) -> Value {
    request["messages"].as_array().unwrap().last().unwrap()["content"].clone()
}

#[tokio::test]
async fn a_chat_started_with_a_scoped_token_keeps_its_instructions_and_only_its_chosen_tool_servers_and_gives_its_address() {
    let chats = chats(vec![Reply::Say("Bonjour.")]).await;
    let lab = chats.add_server("Lab").await;
    chats.add_server("Notes").await;

    let chat = chats.start(json!({"provider_id": chats.provider, "prompt": "Hello", "system": "Answer in French.", "tools": [lab]})).await;
    let id = chat["id"].as_str().unwrap().to_string();
    chats.turn_ended(&id).await;
    chats.call(reqwest::Method::POST, &format!("/api/v1/conversations/{id}/prompt"), json!({"text": "Again"})).await;
    chats.turn_ended(&id).await;
    let (_, shown) = chats.call(reqwest::Method::GET, &format!("/api/v1/conversations/{id}"), Value::Null).await;
    let (_, listed) = chats.call(reqwest::Method::GET, "/api/v1/conversations", Value::Null).await;

    let address = format!("{}/?chat={id}", chats.server.base);
    let instructions: Vec<String> = (0..2).map(|turn| chats.model.request(turn)["messages"][0]["content"].as_str().unwrap().to_string()).collect();
    assert!(instructions.iter().all(|text| text.contains("Answer in French.")), "{instructions:?}");
    assert!(instructions[0].contains("- Lab: get_weather") && !instructions[0].contains("Notes"), "{}", instructions[0]);
    assert_eq!((chat["url"].clone(), shown["url"].clone()), (json!(address), json!(address)));
    assert_eq!(listed.as_array().unwrap().iter().find(|listed| listed["id"] == id.as_str()).unwrap()["url"], json!(address));
}

#[tokio::test]
async fn a_chat_refuses_a_tool_server_the_person_does_not_have_and_a_routing_it_does_not_know() {
    let chats = chats(Vec::new()).await;

    let (unknown_server, _) = chats.call(reqwest::Method::POST, "/api/v1/chats", json!({"provider_id": chats.provider, "tools": [Uuid::new_v4()]})).await;
    let (unknown_routing, refused) = chats.call(reqwest::Method::POST, "/api/v1/chats", json!({"routing": "fastest"})).await;

    assert_eq!((unknown_server, unknown_routing), (400, 400));
    assert_eq!(refused["error"], "routing_invalid");
}

#[tokio::test]
async fn a_tool_that_chats_runs_is_called_on_the_stream_and_its_result_reaches_the_model() {
    let chats = chats(vec![Reply::Call("client__search_notes", json!({"query": "garden"})), Reply::Say("You have three notes.")]).await;

    let chat = chats.start(json!({"provider_id": chats.provider, "prompt": "What did I write about the garden?", "client_tools": [search_notes()]})).await;
    let id = chat["id"].as_str().unwrap().to_string();
    let mut stream = chats.stream(&id).await;
    let call = stream.until("tool_call").await;
    let results = format!("/api/v1/conversations/{id}/tool-results");
    let (answered, _) = chats.call(reqwest::Method::POST, &results, json!({"call_id": call["call_id"], "content": [{"type": "text", "text": "Three notes about tomatoes."}], "is_error": false})).await;
    let (again, _) = chats.call(reqwest::Method::POST, &results, json!({"call_id": call["call_id"], "content": []})).await;
    let ended = stream.until("turn_end").await;

    assert_eq!((call["name"].clone(), call["arguments"].clone()), (json!("search_notes"), json!({"query": "garden"})));
    assert_eq!((answered, again), (204, 404));
    assert!(chats.model.request(0)["tools"].as_array().unwrap().iter().any(|tool| tool["function"]["name"] == "client__search_notes"));
    assert_eq!(last_content(&chats.model.request(1)), "Three notes about tomatoes.");
    assert_eq!((ended["agent"].clone(), ended["model"].clone(), ended["provider_id"].clone(), ended["account"].clone()), (json!("chat"), json!("qwen3:8b"), json!(chats.provider), Value::Null));
}

#[tokio::test]
async fn a_later_prompt_without_chats_tools_no_longer_offers_them() {
    let chats = chats(vec![Reply::Say("Hi."), Reply::Say("Hi again.")]).await;

    let chat = chats.start(json!({"provider_id": chats.provider, "prompt": "Hello", "client_tools": [search_notes()]})).await;
    let id = chat["id"].as_str().unwrap().to_string();
    chats.turn_ended(&id).await;
    chats.call(reqwest::Method::POST, &format!("/api/v1/conversations/{id}/prompt"), json!({"text": "Hello again"})).await;
    chats.turn_ended(&id).await;
    eventually("the second reply", || async { (chats.model.request_count() == 2).then_some(()) }).await;

    let offered = |turn: usize| chats.model.request(turn)["tools"].as_array().unwrap().iter().any(|tool| tool["function"]["name"] == "client__search_notes");
    assert_eq!((offered(0), offered(1)), (true, false));
}

#[tokio::test]
async fn a_chats_tool_that_does_not_answer_in_time_gives_the_model_an_error_and_the_stream_says_it_expired() {
    let chats = chats_with(vec![Reply::Call("client__search_notes", json!({"query": "garden"})), Reply::Say("I could not search.")], Duration::from_millis(300)).await;

    let chat = chats.start(json!({"provider_id": chats.provider, "prompt": "Search my notes", "client_tools": [search_notes()]})).await;
    let id = chat["id"].as_str().unwrap().to_string();
    let mut stream = chats.stream(&id).await;
    let call = stream.until("tool_call").await;
    let expired = stream.until("tool_call_expired").await;
    let (late, refused) = chats.call(reqwest::Method::POST, &format!("/api/v1/conversations/{id}/tool-results"), json!({"call_id": call["call_id"], "content": [{"type": "text", "text": "Too late."}]})).await;
    chats.turn_ended(&id).await;

    assert_eq!(expired["call_id"], call["call_id"]);
    assert_eq!((late, refused["error"].clone()), (409, json!("tool_call_expired")));
    assert!(last_content(&chats.model.request(1)).as_str().unwrap().contains("did not answer"), "{}", chats.model.request(1));
}

#[tokio::test]
async fn an_agent_conversation_offers_the_tools_chats_declared_on_its_mycelium_mcp_server() {
    let chats = chats(Vec::new()).await;
    let (node, _) = chats.server.join("node", "atlas").await;
    let owner = sqlx::query_scalar::<_, Uuid>("select created_by from nodes where id = $1").bind(node).fetch_one(&chats.server.pool).await.unwrap();
    let conversation = sqlx::query_scalar::<_, Uuid>("insert into conversations (owner, node_id, agent, cwd, title, status, client_tools) values ($1, $2, 'claude', '/work', 'Notes', 'working', $3) returning id")
        .bind(owner)
        .bind(node)
        .bind(json!([search_notes()]))
        .fetch_one(&chats.server.pool)
        .await
        .unwrap();
    sqlx::query("insert into mcp_session_tokens (token_hash, conversation_id, node_id) values ($1, $2, $3)").bind(hash("agent-session")).bind(conversation).bind(node).execute(&chats.server.pool).await.unwrap();
    let agent = |body: Value| {
        let request = reqwest::Client::new().post(format!("{}/api/v1/mcp", chats.server.base)).bearer_auth("myc_session_agent-session").json(&body);

        async move { request.send().await.unwrap().json::<Value>().await.unwrap() }
    };

    let listed = agent(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await;
    let mut stream = chats.stream(&conversation.to_string()).await;
    let called = tokio::spawn(agent(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "client__search_notes", "arguments": {"query": "roses"}}})));
    let call = stream.until("tool_call").await;
    let (answered, _) = chats.call(reqwest::Method::POST, &format!("/api/v1/conversations/{conversation}/tool-results"), json!({"call_id": call["call_id"], "content": [{"type": "text", "text": "One note about roses."}]})).await;
    let result = called.await.unwrap();

    let tool = listed["result"]["tools"].as_array().unwrap().iter().find(|tool| tool["name"] == "client__search_notes").cloned();
    assert_eq!(tool.map(|tool| tool["description"].clone()), Some(json!("Search the notes kept in Chats")));
    assert_eq!((call["name"].clone(), answered), (json!("search_notes"), 204));
    assert_eq!(result["result"]["content"][0]["text"], "One note about roses.");
}

#[tokio::test]
async fn a_scoped_token_lists_and_calls_integration_tools_without_a_conversation_and_only_where_access_allows() {
    let chats = chats(Vec::new()).await;
    chats.add_server("Lab").await;
    let blocked = chats.add_server("Blocked").await;
    let (status, _) = chats.server.user.json(chats.server.user.put(&format!("/api/v1/chat-tool-servers/{blocked}/access")).json(&json!({"scope": {"kind": "cloud"}, "allowed": false}))).await;
    assert_eq!(status, 200);
    let (_, reader) = insert_token(&chats.server, Some(&["tools:read"]), None).await;
    let mcp = |token: &str, body: Value| {
        let request = reqwest::Client::new().post(format!("{}/api/v1/mcp", chats.server.base)).bearer_auth(token).json(&body);

        async move {
            let response = request.send().await.unwrap();

            (response.status().as_u16(), response.json::<Value>().await.unwrap())
        }
    };
    let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "lab__get_weather", "arguments": {"city": "Oslo"}}});

    let (_, listed) = mcp(&chats.token, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await;
    let (called_status, called) = mcp(&chats.token, call.clone()).await;
    let (refused_status, refused) = mcp(&reader, call).await;
    let (blocked_status, blocked_call) = mcp(&chats.token, json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "blocked__get_weather", "arguments": {"city": "Oslo"}}})).await;

    let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["lab__get_weather"]);
    assert_eq!((called_status, called["result"]["content"][0]["text"].clone()), (200, json!("Sunny in Oslo")));
    assert_eq!((refused_status, refused["error"].clone()), (403, json!("scope_not_granted")));
    assert_eq!((blocked_status, blocked_call["result"]["isError"].clone()), (200, json!(true)));
}

#[tokio::test]
async fn chats_scopes_reach_only_their_own_routes() {
    let chats = chats(Vec::new()).await;
    let (_, writer) = insert_token(&chats.server, Some(&["conversations:write"]), None).await;
    let (_, reader) = insert_token(&chats.server, Some(&["conversations:read"]), None).await;
    let conversation = chats.start(json!({"provider_id": chats.provider})).await["id"].as_str().unwrap().to_string();
    let status = |token: String, method: reqwest::Method, path: String, body: Value| {
        let request = reqwest::Client::new().request(method, format!("{}{path}", chats.server.base)).bearer_auth(token).json(&body);

        async move { request.send().await.unwrap().status().as_u16() }
    };

    let started = status(writer.clone(), reqwest::Method::POST, "/api/v1/chats".into(), json!({"provider_id": chats.provider})).await;
    let not_started = status(reader.clone(), reqwest::Method::POST, "/api/v1/chats".into(), json!({"provider_id": chats.provider})).await;
    let streamed = status(reader, reqwest::Method::GET, format!("/api/v1/conversations/{conversation}/stream"), Value::Null).await;
    let answered = status(writer, reqwest::Method::POST, format!("/api/v1/conversations/{conversation}/tool-results"), json!({"call_id": "call_1", "content": []})).await;
    let unknown_call = status(chats.token.clone(), reqwest::Method::POST, format!("/api/v1/conversations/{conversation}/tool-results"), json!({"call_id": "call_1", "content": []})).await;

    assert_eq!((started, not_started, streamed), (201, 403, 200));
    assert_eq!((answered, unknown_call), (403, 404));
}

async fn failing_provider(chats: &Chats) -> String {
    async fn refuse() -> (axum::http::StatusCode, &'static str) {
        (axum::http::StatusCode::INTERNAL_SERVER_ERROR, "overloaded")
    }

    async fn models() -> axum::Json<Value> {
        axum::Json(json!({"data": [{"id": "orion-1"}]}))
    }

    let base = serve(axum::Router::new().route("/v1/models", axum::routing::get(models)).route("/v1/chat/completions", axum::routing::post(refuse))).await;
    let (status, provider) = chats.server.user.json(chats.server.user.post("/api/v1/model-providers").json(&json!({"kind": "openai_compatible", "name": "Down", "base_url": format!("{base}/v1")}))).await;
    assert_eq!(status, 201, "{provider}");

    provider["id"].as_str().unwrap().to_string()
}

fn shown_messages(events: &[Value]) -> usize {
    events.iter().filter(|event| event["kind"] == "user_message" && event["payload"].get("redelivery_of").is_none()).count()
}

#[tokio::test]
async fn the_access_list_gives_each_server_the_prefix_its_tools_carry_in_the_bearer_tool_list() {
    let chats = chats(Vec::new()).await;
    let lab = chats.add_server("Lab").await;

    let (_, access) = chats.call(reqwest::Method::GET, "/api/v1/chat-tool-servers/access", Value::Null).await;
    let (_, listed) = chats.call(reqwest::Method::POST, "/api/v1/mcp", json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await;

    let entry = access.as_array().unwrap().iter().find(|entry| entry["server_id"] == lab.as_str()).unwrap().clone();
    let prefix = entry["tool_prefix"].as_str().unwrap();
    assert_eq!(listed["result"]["tools"][0]["name"], json!(format!("{prefix}__get_weather")));
}

#[tokio::test]
async fn each_conversation_names_its_project_or_gives_null() {
    let chats = chats(Vec::new()).await;
    let chat = chats.start(json!({"provider_id": chats.provider})).await;
    let id = chat["id"].as_str().unwrap().to_string();
    let (node, _) = chats.server.join("node", "atlas").await;
    let project = sqlx::query_scalar::<_, Uuid>("insert into projects (owner, node_id, name, path) values ((select id from users limit 1), $1, 'Garden planner', '/work/garden') returning id").bind(node).fetch_one(&chats.server.pool).await.unwrap();
    let in_project = sqlx::query_scalar::<_, Uuid>("insert into conversations (owner, node_id, agent, cwd, title, status, project_id) values ((select id from users limit 1), $1, 'claude', '/work/garden', 'Beds', 'done', $2) returning id")
        .bind(node)
        .bind(project)
        .fetch_one(&chats.server.pool)
        .await
        .unwrap();

    let (_, shown) = chats.call(reqwest::Method::GET, &format!("/api/v1/conversations/{in_project}"), Value::Null).await;
    let (_, without) = chats.call(reqwest::Method::GET, &format!("/api/v1/conversations/{id}"), Value::Null).await;
    let (_, sidebar) = chats.call(reqwest::Method::GET, "/api/v1/conversations?view=sidebar", Value::Null).await;

    let listed = sidebar["conversations"].as_array().unwrap().iter().find(|listed| listed["id"] == json!(in_project)).unwrap().clone();
    assert_eq!((shown["project"].clone(), listed["project"].clone()), (json!("Garden planner"), json!("Garden planner")));
    assert_eq!(without.get("project"), Some(&Value::Null));
}

#[tokio::test]
async fn retrying_a_chat_that_failed_before_replying_answers_the_same_message_on_the_chosen_model() {
    let chats = chats(vec![Reply::Say("Plant them in spring.")]).await;
    let down = failing_provider(&chats).await;
    let chat = chats.start(json!({"provider_id": down, "model": "orion-1", "prompt": "When should I plant tulips?"})).await;
    let id = chat["id"].as_str().unwrap().to_string();
    eventually("the failed turn", || async { chats.server.events(id.parse().unwrap()).await.iter().any(|event| event["kind"] == "error").then_some(()) }).await;
    chats.turn_ended(&id).await;

    let (status, _) = chats.call(reqwest::Method::POST, &format!("/api/v1/conversations/{id}/retry"), json!({"model": {"provider_id": chats.provider, "model": "qwen3:8b"}, "client_tools": [search_notes()]})).await;
    eventually("the answer", || async { (chats.model.request_count() == 1).then_some(()) }).await;
    chats.turn_ended(&id).await;
    let events = chats.server.events(id.parse().unwrap()).await;

    assert_eq!(status, 204);
    assert_eq!(shown_messages(&events), 1);
    assert_eq!(last_content(&chats.model.request(0)), "When should I plant tulips?");
    assert!(chats.model.request(0)["tools"].as_array().unwrap().iter().any(|tool| tool["function"]["name"] == "client__search_notes"));
    assert_eq!(chats.server.conversation(id.parse().unwrap()).await["provider_id"], json!(chats.provider));
}

#[tokio::test]
async fn retrying_with_a_body_when_the_last_message_has_a_reply_says_there_is_nothing_to_retry() {
    let chats = chats(vec![Reply::Say("Hello.")]).await;
    let (_, writer) = insert_token(&chats.server, Some(&["conversations:write"]), None).await;
    let chat = chats.start(json!({"provider_id": chats.provider, "prompt": "Hi"})).await;
    let id = chat["id"].as_str().unwrap().to_string();
    chats.turn_ended(&id).await;

    let response = reqwest::Client::new().post(format!("{}/api/v1/conversations/{id}/retry", chats.server.base)).bearer_auth(writer).json(&json!({"model": {"provider_id": chats.provider}})).send().await.unwrap();
    let status = response.status().as_u16();
    let refused: Value = response.json().await.unwrap();

    assert_eq!((status, refused["error"].clone()), (409, json!("nothing_to_retry")));
    assert_eq!(chats.model.request_count(), 1);
}

#[tokio::test]
async fn retrying_without_a_body_keeps_the_old_behaviour_and_answers_204() {
    let chats = chats(vec![Reply::Say("Hello.")]).await;
    let chat = chats.start(json!({"provider_id": chats.provider, "prompt": "Hi"})).await;
    let id = chat["id"].as_str().unwrap().to_string();
    chats.turn_ended(&id).await;

    let status = chats.as_chats(reqwest::Method::POST, &format!("/api/v1/conversations/{id}/retry")).send().await.unwrap().status().as_u16();

    assert_eq!(status, 204);
    assert_eq!(chats.model.request_count(), 1);
}

#[tokio::test]
async fn retrying_a_failed_agent_session_sends_the_last_message_again_without_showing_it_twice() {
    let chats = chats(Vec::new()).await;
    let mut link = chats.server.online_node("atlas").await;
    let conversation = chats.server.create_conversation(link.id, Some("Tidy the beds")).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;
    link.expect_prompt().await;
    link.send(mycelium_proto::link::NodeToControl::SessionFailed { conversation_id: conversation.id, seq: 1, message: "crashed".into() }).await;
    eventually("the failed session", || async { (chats.server.conversation(conversation.id).await["status"] == "failed").then_some(()) }).await;

    let (status, _) = chats.call(reqwest::Method::POST, &format!("/api/v1/conversations/{}/retry", conversation.id), json!({})).await;
    let resent = crate::common::next_matching(&mut link, |message| match message {
        mycelium_proto::link::ControlToNode::Prompt { text, .. } => Some(text.clone()),
        _ => None,
    })
    .await;
    let events = chats.server.events(conversation.id).await;

    assert_eq!((status, resent.as_str()), (204, "Tidy the beds"));
    assert_eq!(shown_messages(&events), 1);
}

#[tokio::test]
async fn retrying_a_failed_agent_session_on_any_model_sends_the_last_message_again_on_the_routed_account() {
    let chats = chats(Vec::new()).await;
    let mut link = chats.server.online_node_as("atlas", crate::common::CURRENT_NODE_VERSION).await;
    crate::continue_elsewhere::allow_any_model_on(&chats.server, &mut link).await;
    let conversation = chats.server.create_conversation(link.id, Some("Tidy the beds")).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;
    crate::continue_elsewhere::expect_prompt(&mut link).await;
    link.send(mycelium_proto::link::NodeToControl::SessionFailed { conversation_id: conversation.id, seq: 1, message: "crashed".into() }).await;
    eventually("the failed session", || async { (chats.server.conversation(conversation.id).await["status"] == "failed").then_some(()) }).await;

    let (status, refused) = chats.call(reqwest::Method::POST, &format!("/api/v1/conversations/{}/retry", conversation.id), json!({"model": {"any_model": true}})).await;
    assert_eq!(status, 204, "{refused}");
    let resent = loop {
        match crate::continue_elsewhere::next_command(&mut link).await {
            mycelium_proto::link::ControlToNode::StartSession { .. } => link.start_session(conversation.id, "acp-2").await,
            mycelium_proto::link::ControlToNode::Prompt { text, .. } => break text,
            _ => {}
        }
    };

    assert_eq!(resent, "Tidy the beds");
    assert_eq!(chats.server.conversation(conversation.id).await["routing"], json!("any_model"));
}

#[tokio::test]
async fn a_scoped_token_lists_the_groups_a_chat_can_act_as() {
    let chats = chats(Vec::new()).await;
    let (_, personal) = chats.server.user.json(chats.server.user.post("/api/v1/groups").json(&json!({"name": "Personal"}))).await;

    let (status, groups) = chats.call(reqwest::Method::GET, "/api/v1/chat-tool-servers/access/groups", Value::Null).await;

    assert_eq!((status, groups), (200, json!([{"id": personal["id"], "name": "Personal"}])));
}

#[tokio::test]
async fn a_chat_acting_as_a_group_follows_that_groups_field_limits_and_refuses_a_group_it_does_not_own() {
    let chats = chats(vec![Reply::Call("mcp__lab__get_weather", json!({"city": "Bergen"})), Reply::Say("Oslo only.")]).await;
    let lab = chats.add_server("Lab").await;
    let (_, personal) = chats.server.user.json(chats.server.user.post("/api/v1/groups").json(&json!({"name": "Personal"}))).await;
    let (limited, _) = chats.server.user.json(chats.server.user.put(&format!("/api/v1/chat-tool-servers/{lab}/limits")).json(&json!({"group_id": personal["id"], "limits": [{"field": "city", "allowed": ["Oslo"], "when_missing": "fill"}]}))).await;
    assert_eq!(limited, 200);

    let (refused, body) = chats.call(reqwest::Method::POST, "/api/v1/chats", json!({"provider_id": chats.provider, "group_id": Uuid::new_v4()})).await;
    let chat = chats.start(json!({"provider_id": chats.provider, "prompt": "Weather in Bergen?", "tools": [lab], "group_id": personal["id"]})).await;
    chats.turn_ended(chat["id"].as_str().unwrap()).await;

    assert_eq!((refused, body["error"].clone()), (400, json!("group_invalid")));
    assert!(last_content(&chats.model.request(1)).to_string().contains("city must be Oslo in Personal."), "{}", last_content(&chats.model.request(1)));
}
