use crate::common;
use crate::common::{NodeLink, Server, eventually};
use crate::watches::{end_turn, fast, messages, prompt_for, say, told};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use serde_json::{Value, json};
use uuid::Uuid;

async fn call(server: &Server, link: &NodeLink, conversation: Uuid, tool: &str, arguments: Value) -> Value {
    let anonymous = server.anonymous();
    let request = anonymous
        .post("/api/v1/mcp")
        .header("authorization", format!("Bearer {}", link.token))
        .header("x-mycelium-conversation", conversation.to_string())
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": arguments}}));
    let (status, body) = anonymous.json(request).await;
    assert_eq!(status, 200, "{body}");

    body["result"].clone()
}

fn text(result: &Value) -> String {
    result["content"][0]["text"].as_str().unwrap().to_string()
}

async fn caller(server: &Server, link: &mut NodeLink) -> Uuid {
    let conversation = server.create_conversation(link.id, Some("Plan the release")).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, &format!("acp-{}", conversation.id)).await;
    link.expect_prompt().await;

    conversation.id
}

async fn sign_in(server: &Server, node: Uuid, account: &str) {
    sqlx::query("insert into logins (node_id, agent, account, method, state) values ($1, 'claude', $2, 'oauth', 'signed_in')").bind(node).bind(account).execute(&server.pool).await.unwrap();
}

async fn proposals(server: &Server) -> Vec<Value> {
    let (_, proposals) = server.user.json(server.user.get("/api/v1/start-proposals")).await;

    proposals.as_array().unwrap().clone()
}

async fn workflows(server: &Server) -> Vec<Value> {
    let (_, workflows) = server.user.json(server.user.get("/api/v1/workflows")).await;

    workflows.as_array().unwrap().clone()
}

fn subagent(node: &str) -> Value {
    json!({"step": {"title": "Review the schema", "prompt": "Read the schema", "node": node, "agent": "claude", "cwd": "/tmp"}})
}

#[tokio::test]
async fn start_subagent_proposes_and_creates_nothing() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;

    let result = call(&server, &link, conversation, "start_subagent", subagent("laptop")).await;

    assert_eq!(result["isError"], false, "{result}");
    assert!(text(&result).contains("Waiting for the person to approve"), "{}", text(&result));
    assert!(workflows(&server).await.is_empty());
    let proposals = proposals(&server).await;
    assert_eq!((proposals.len(), proposals[0]["state"].clone(), proposals[0]["steps"][0]["node"]["name"].clone(), proposals[0]["steps"][0]["node"]["online"].clone()), (1, json!("proposed"), json!("laptop"), json!(true)));
    assert_eq!(proposals[0]["steps"][0]["first_message"], "Read the schema");
}

#[tokio::test]
async fn approving_starts_the_workflow() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    call(&server, &link, conversation, "start_subagent", subagent("laptop")).await;
    let id = proposals(&server).await[0]["id"].as_str().unwrap().to_string();

    let (status, approved) = server.user.json(server.user.post(&format!("/api/v1/start-proposals/{id}/approve")).json(&json!({}))).await;

    assert_eq!((status, approved["state"].clone()), (200, json!("started")), "{approved}");
    assert_eq!(workflows(&server).await.len(), 1);
    assert_eq!(approved["workflow_id"], workflows(&server).await[0]["id"]);
    link.expect_start_session().await;
}

#[tokio::test]
async fn create_and_connect_connects_the_caller_to_every_step_conversation() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    call(&server, &link, conversation, "start_subagent", subagent("laptop")).await;
    let id = proposals(&server).await[0]["id"].as_str().unwrap().to_string();

    let (status, approved) = server.user.json(server.user.post(&format!("/api/v1/start-proposals/{id}/connect")).json(&json!({}))).await;
    assert_eq!((status, approved["connect"].clone()), (200, json!(true)), "{approved}");
    link.expect_start_session().await;

    let connected = eventually("connection to the step conversation", || async {
        let (_, connections) = server.user.json(server.user.get("/api/v1/conversation-connections")).await;
        connections.as_array().unwrap().iter().find(|connection| connection["source_id"] == json!(conversation) || connection["target_id"] == json!(conversation)).cloned()
    })
    .await;
    let titles = [connected["source_title"].clone(), connected["target_title"].clone()];
    assert!(titles.contains(&json!("Review the schema")), "{connected}");
}

#[tokio::test]
async fn declining_tells_the_caller_and_starts_nothing() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    call(&server, &link, conversation, "start_subagent", subagent("laptop")).await;
    let id = proposals(&server).await[0]["id"].as_str().unwrap().to_string();

    let (status, declined) = server.user.json(server.user.post(&format!("/api/v1/start-proposals/{id}/decline"))).await;

    assert_eq!((status, declined["state"].clone()), (200, json!("declined")), "{declined}");
    assert!(workflows(&server).await.is_empty());
    let (_, queue) = server.user.json(server.user.get(&format!("/api/v1/conversations/{conversation}/queue"))).await;
    assert!(queue[0]["text"].as_str().unwrap().contains("I declined starting Review the schema"), "{queue}");
}

#[tokio::test]
async fn ambiguous_account_needs_a_choice_before_starting() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    sign_in(&server, link.id, "a@example.com").await;
    sign_in(&server, link.id, "b@example.com").await;
    call(&server, &link, conversation, "start_subagent", subagent("laptop")).await;
    let proposal = proposals(&server).await[0].clone();
    let id = proposal["id"].as_str().unwrap();
    assert_eq!(proposal["steps"][0]["account_choices"], json!(["a@example.com", "b@example.com"]));

    let (status, refused) = server.user.json(server.user.post(&format!("/api/v1/start-proposals/{id}/approve")).json(&json!({}))).await;
    assert_eq!((status, refused["error"].clone()), (409, json!("choice_needed")), "{refused}");
    assert!(workflows(&server).await.is_empty());

    let (status, approved) = server.user.json(server.user.post(&format!("/api/v1/start-proposals/{id}/approve")).json(&json!({"choices": {"subagent": {"account": "b@example.com"}}}))).await;
    assert_eq!((status, approved["state"].clone()), (200, json!("started")), "{approved}");
    assert_eq!(workflows(&server).await[0]["plan"]["steps"][0]["account"], "b@example.com");
}

#[tokio::test]
async fn a_single_signed_in_account_is_filled_in() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    sign_in(&server, link.id, "only@example.com").await;

    call(&server, &link, conversation, "start_subagent", subagent("laptop")).await;

    assert_eq!(proposals(&server).await[0]["steps"][0]["account"], "only@example.com");
}

#[tokio::test]
async fn unknown_node_name_returns_an_error_to_the_agent() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;

    let result = call(&server, &link, conversation, "start_subagent", subagent("desktop")).await;

    assert_eq!(result["isError"], true);
    assert!(text(&result).contains("None of the person's nodes is named desktop"), "{}", text(&result));
    assert!(proposals(&server).await.is_empty());
}

#[tokio::test]
async fn a_call_from_no_conversation_proposes_nothing() {
    let server = Server::start().await;
    let (_, token) = server.join("node", "laptop").await;
    let anonymous = server.anonymous();
    let request = anonymous.post("/api/v1/mcp").header("authorization", format!("Bearer {token}")).json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "start_subagent", "arguments": {"step": {"title": "Pause", "gate": true}}}}));
    let status = request.send().await.unwrap().status().as_u16();

    assert_eq!(status, 401);
    assert!(proposals(&server).await.is_empty());
    assert!(workflows(&server).await.is_empty());
}

#[tokio::test]
async fn start_workflow_proposal_lists_every_step() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    let plan = json!({"title": "Release", "steps": [
        {"key": "build", "title": "Build", "prompt": "Build it", "node": "laptop", "agent": "claude", "cwd": "/tmp"},
        {"key": "sign_off", "title": "Sign off", "gate": true, "depends_on": ["build"]},
    ]});

    call(&server, &link, conversation, "start_workflow", json!({"plan": plan})).await;

    let proposal = proposals(&server).await[0].clone();
    let keys: Vec<&str> = proposal["steps"].as_array().unwrap().iter().map(|step| step["key"].as_str().unwrap()).collect();
    assert_eq!((proposal["kind"].clone(), proposal["title"].clone(), keys), (json!("workflow"), json!("Release"), vec!["build", "sign_off"]));
    assert_eq!(proposal["steps"][1]["depends_on"], json!(["build"]));
    assert!(workflows(&server).await.is_empty());
}

#[tokio::test]
async fn deciding_twice_conflicts() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    call(&server, &link, conversation, "start_subagent", subagent("laptop")).await;
    let id = proposals(&server).await[0]["id"].as_str().unwrap().to_string();
    server.user.json(server.user.post(&format!("/api/v1/start-proposals/{id}/decline"))).await;

    let (status, again) = server.user.json(server.user.post(&format!("/api/v1/start-proposals/{id}/approve")).json(&json!({}))).await;

    assert_eq!((status, again["error"].clone()), (409, json!("proposal_not_proposed")), "{again}");
}

#[tokio::test]
async fn proposals_belong_to_their_owner() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    call(&server, &link, conversation, "start_subagent", subagent("laptop")).await;
    let id = proposals(&server).await[0]["id"].as_str().unwrap().to_string();
    let other = server.second_user("other@example.com").await;

    let (status, _) = other.json(other.post(&format!("/api/v1/start-proposals/{id}/approve")).json(&json!({}))).await;

    assert_eq!(status, 404);
}

#[tokio::test]
async fn list_places_reports_online_nodes_and_signed_in_accounts() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    let (_, _) = server.join("node", "desktop").await;
    sign_in(&server, link.id, "a@example.com").await;

    let result = call(&server, &link, conversation, "list_places", json!({})).await;

    let places: Value = serde_json::from_str(&text(&result)).unwrap();
    let nodes = places["nodes"].as_array().unwrap();
    let laptop = nodes.iter().find(|node| node["name"] == "laptop").unwrap();
    let desktop = nodes.iter().find(|node| node["name"] == "desktop").unwrap();
    assert_eq!((laptop["online"].clone(), desktop["online"].clone()), (json!(true), json!(false)));
    assert_eq!(laptop["signed_in_accounts"], json!([{"agent": "claude", "account": "a@example.com"}]));
}

async fn offer_models(server: &Server, conversation: Uuid) {
    let models = json!({"models": {"currentModelId": "opus", "availableModels": [{"modelId": "opus", "name": "Opus 5.5"}, {"modelId": "sonnet", "name": "Sonnet 5.5"}]}});
    sqlx::query("update conversations set options = $2 where id = $1").bind(conversation).bind(models).execute(&server.pool).await.unwrap();
}

fn subagent_on(model: &str) -> Value {
    let mut step = subagent("laptop");
    step["step"]["model"] = json!(model);

    step
}

#[tokio::test]
async fn a_subagent_model_named_by_its_display_name_is_proposed_with_the_agents_model_id() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    offer_models(&server, conversation).await;

    let result = call(&server, &link, conversation, "start_subagent", subagent_on("Opus 5.5")).await;

    assert_eq!(result["isError"], false, "{result}");
    assert_eq!(proposals(&server).await[0]["steps"][0]["model"], "opus");
}

#[tokio::test]
async fn a_subagent_model_the_agent_does_not_offer_or_that_matches_two_is_refused_before_any_card_with_the_models_it_offers() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    offer_models(&server, conversation).await;

    for model in ["claude-fable-5-1", "5.5"] {
        let result = call(&server, &link, conversation, "start_subagent", subagent_on(model)).await;

        assert_eq!(result["isError"], true, "{result}");
        assert!(text(&result).contains("It offers: opus (Opus 5.5), sonnet (Sonnet 5.5)"), "{}", text(&result));
    }

    assert!(proposals(&server).await.is_empty());
}

#[tokio::test]
async fn the_person_can_start_a_subagent_on_another_offered_model_than_the_one_proposed() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    offer_models(&server, conversation).await;
    call(&server, &link, conversation, "start_subagent", subagent_on("opus")).await;
    let proposal = proposals(&server).await[0].clone();
    let id = proposal["id"].as_str().unwrap();
    assert_eq!(proposal["steps"][0]["model_choices"], json!([{"id": "opus", "name": "Opus 5.5"}, {"id": "sonnet", "name": "Sonnet 5.5"}]));

    let (status, refused) = server.user.json(server.user.post(&format!("/api/v1/start-proposals/{id}/approve")).json(&json!({"choices": {"subagent": {"model": "claude-fable-5-1"}}}))).await;
    assert_eq!((status, refused["error"].clone()), (409, json!("choice_needed")), "{refused}");

    let (status, approved) = server.user.json(server.user.post(&format!("/api/v1/start-proposals/{id}/approve")).json(&json!({"choices": {"subagent": {"model": "sonnet"}}}))).await;
    assert_eq!((status, approved["state"].clone()), (200, json!("started")), "{approved}");
    assert_eq!(workflows(&server).await[0]["plan"]["steps"][0]["model"], "sonnet");
}

async fn report_models(server: &Server, node: Uuid) {
    sqlx::query("insert into harness_models (node_id, agent, account, models) values ($1, 'claude', 'a@example.com', $2)").bind(node).bind(json!([{"id": "opus", "name": "Opus 5.5"}, {"id": "sonnet", "name": "Sonnet 5.5"}])).execute(&server.pool).await.unwrap();
}

#[tokio::test]
async fn a_claude_subagent_with_no_offered_models_is_offered_the_models_its_node_reported() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    report_models(&server, link.id).await;

    let places: Value = serde_json::from_str(&text(&call(&server, &link, conversation, "list_places", json!({})).await)).unwrap();
    assert_eq!(places["nodes"][0]["agent_models"]["claude"], json!([{"model": "opus", "name": "Opus 5.5"}, {"model": "sonnet", "name": "Sonnet 5.5"}]));

    call(&server, &link, conversation, "start_subagent", subagent_on("Opus 5.5")).await;
    let proposal = proposals(&server).await[0].clone();
    let id = proposal["id"].as_str().unwrap();
    assert_eq!((proposal["steps"][0]["model"].clone(), proposal["steps"][0]["model_choices"].clone()), (json!("opus"), json!([{"id": "opus", "name": "Opus 5.5"}, {"id": "sonnet", "name": "Sonnet 5.5"}])));

    let (status, approved) = server.user.json(server.user.post(&format!("/api/v1/start-proposals/{id}/approve")).json(&json!({"choices": {"subagent": {"model": "sonnet"}}}))).await;
    assert_eq!((status, approved["state"].clone()), (200, json!("started")), "{approved}");
    assert_eq!(workflows(&server).await[0]["plan"]["steps"][0]["model"], "sonnet");
}

#[tokio::test]
async fn a_model_the_node_did_not_report_is_refused_before_any_card() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    report_models(&server, link.id).await;

    let result = call(&server, &link, conversation, "start_subagent", subagent_on("claude-fable-5-1")).await;

    assert_eq!(result["isError"], true, "{result}");
    assert!(text(&result).contains("It offers: opus (Opus 5.5), sonnet (Sonnet 5.5)"), "{}", text(&result));
}

#[tokio::test]
async fn list_places_names_the_models_each_agent_last_offered_on_a_node() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = caller(&server, &mut link).await;
    offer_models(&server, conversation).await;

    let places: Value = serde_json::from_str(&text(&call(&server, &link, conversation, "list_places", json!({})).await)).unwrap();

    assert_eq!(places["nodes"][0]["agent_models"]["claude"], json!([{"model": "opus", "name": "Opus 5.5"}, {"model": "sonnet", "name": "Sonnet 5.5"}]));
}

async fn started_subagent(server: &Server, link: &mut NodeLink, parent: Uuid) -> Uuid {
    call(server, link, parent, "start_subagent", subagent("laptop")).await;
    let proposal = proposals(server).await[0]["id"].as_str().unwrap().to_string();
    let (status, approved) = server.user.json(server.user.post(&format!("/api/v1/start-proposals/{proposal}/approve")).json(&json!({}))).await;
    assert_eq!(status, 200, "{approved}");
    let started = loop {
        if let ControlToNode::StartSession { conversation_id, .. } = link.next().await {
            break conversation_id;
        }
    };
    link.start_session(started, &format!("acp-{started}")).await;
    prompt_for(link, started).await;

    started
}

#[tokio::test]
async fn a_native_subagent_that_fails_tells_the_conversation_that_started_it() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let parent = caller(&server, &mut link).await;
    end_turn(&mut link, parent, 1).await;
    let started = started_subagent(&server, &mut link, parent).await;

    link.send(NodeToControl::SessionFailed { conversation_id: started, seq: 1, message: "The agent stopped".into() }).await;

    let wanted = format!("({started}) failed");
    eventually("the parent to be told the subagent failed", || async { messages(&server, parent).await.iter().any(|text| text.contains(&wanted)).then_some(()) }).await;
}

#[tokio::test]
async fn a_native_subagent_that_asks_a_question_tells_the_conversation_that_started_it() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let parent = caller(&server, &mut link).await;
    end_turn(&mut link, parent, 1).await;
    let started = started_subagent(&server, &mut link, parent).await;

    say(&mut link, started, 1, "Should I add the index?").await;
    end_turn(&mut link, started, 2).await;

    let wanted = format!("({started}) is waiting on the person");
    eventually("the parent to be told the subagent is waiting", || async { messages(&server, parent).await.iter().any(|text| text.contains(&wanted)).then_some(()) }).await;
}

#[tokio::test]
async fn a_native_subagent_that_finishes_tells_its_parent_only_through_the_workflow_result() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let parent = caller(&server, &mut link).await;
    end_turn(&mut link, parent, 1).await;
    let started = started_subagent(&server, &mut link, parent).await;

    say(&mut link, started, 1, "The schema is fine.").await;
    end_turn(&mut link, started, 2).await;

    let first = told(&server, parent, 1).await;
    assert!(first.starts_with("Workflow "), "{first}");
}

#[tokio::test]
async fn a_conversation_without_a_group_can_archive_the_subagent_it_started() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let parent = caller(&server, &mut link).await;
    let started = started_subagent(&server, &mut link, parent).await;

    let archived = call(&server, &link, parent, "archive_conversation", json!({"conversation": started.to_string()})).await;

    assert_eq!(archived["isError"], false, "{archived}");
    assert!(server.conversation(started).await["archived_at"].is_string());
}

#[tokio::test]
async fn a_native_subagent_waiting_for_an_answer_accepts_a_reply() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let parent = caller(&server, &mut link).await;
    end_turn(&mut link, parent, 1).await;
    let started = started_subagent(&server, &mut link, parent).await;
    say(&mut link, started, 1, "Should I add the index?").await;
    end_turn(&mut link, started, 2).await;

    let (status, body) = server.user.json(server.user.post(&format!("/api/v1/conversations/{started}/prompt")).json(&json!({"text": "Yes, add it"}))).await;

    assert!(status < 300, "{status} {body}");
    assert_eq!(prompt_for(&mut link, started).await, "Yes, add it");
}

const WORKTREE_READY_NODE: &str = "v0.35.0";

fn subagent_in_worktree(project: Uuid, path: &str) -> Value {
    json!({"step": {"title": "Finish the import", "prompt": "Finish the import", "node": "laptop", "agent": "claude", "project_id": project, "worktree_path": path}})
}

async fn app_project(server: &Server, node: Uuid) -> Uuid {
    let owner = sqlx::query_scalar::<_, Uuid>("select id from users limit 1").fetch_one(&server.pool).await.unwrap();

    sqlx::query_scalar::<_, Uuid>("insert into projects (owner, node_id, name, path) values ($1, $2, 'app', '/work/app') returning id").bind(owner).bind(node).fetch_one(&server.pool).await.unwrap()
}

#[tokio::test]
async fn start_subagent_proposes_an_existing_worktree_and_shows_it_on_the_card() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", WORKTREE_READY_NODE).await;
    let conversation = common::caller_on_a_recent_node(&server, &mut link).await;
    let project = app_project(&server, link.id).await;
    let token = link.token.clone();

    let (result, ()) = tokio::join!(common::call_tool(&server, &token, conversation, "start_subagent", subagent_in_worktree(project, "/elsewhere/app-spike")), common::answer_existing_worktrees(&mut link, json!([{"path": "/elsewhere/app-spike", "branch": "spike", "head": "bbbb222"}])));

    assert_eq!(result["isError"], json!(false), "{result}");
    assert_eq!(proposals(&server).await[0]["steps"][0]["folder"], json!("/elsewhere/app-spike"));
}

#[tokio::test]
async fn start_subagent_refuses_a_path_that_is_not_a_worktree_of_the_project() {
    let server = Server::start().await;
    let mut link = server.online_node_as("laptop", WORKTREE_READY_NODE).await;
    let conversation = common::caller_on_a_recent_node(&server, &mut link).await;
    let project = app_project(&server, link.id).await;
    let token = link.token.clone();

    let (result, ()) = tokio::join!(common::call_tool(&server, &token, conversation, "start_subagent", subagent_in_worktree(project, "/home/sam/private")), common::answer_existing_worktrees(&mut link, json!([])));

    assert_eq!(result["isError"], json!(true), "{result}");
    assert!(text(&result).contains("/home/sam/private is not a worktree of app"), "{result}");
    assert!(proposals(&server).await.is_empty());
}
