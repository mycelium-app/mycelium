use crate::common::{self, Server};
use crate::mcp_live_tools::session_token_from_start;
use mycelium_proto::link::NodeToControl;
use serde_json::{Value, json};
use uuid::Uuid;

async fn call(server: &Server, token: &str, conversation: Option<Uuid>, arguments: Value) -> Value {
    let anonymous = server.anonymous();
    let mut request = anonymous.post("/api/v1/mcp").header("authorization", format!("Bearer {token}")).json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "set_todos", "arguments": arguments}}));

    if let Some(conversation) = conversation {
        request = request.header("x-mycelium-conversation", conversation.to_string());
    }

    let (status, body) = anonymous.json(request).await;
    assert_eq!(status, 200, "{body}");

    body
}

async fn latest_plan(server: &Server, conversation: Uuid) -> Value {
    let events = server.events(conversation).await;
    let plan = events.iter().rev().find(|event| event["kind"] == "acp_update" && event["payload"]["update"]["sessionUpdate"] == "plan");

    plan.expect("a plan event")["payload"]["update"]["entries"].clone()
}

#[tokio::test]
async fn set_todos_records_the_whole_list_as_the_conversations_plan() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("Fix the login")).await;
    let todos = json!([{"content": "Write the test", "status": "completed"}, {"content": "Fix the redirect", "status": "in_progress"}, {"content": "Open a merge request", "status": "pending"}]);

    let reply = call(&server, &link.token, Some(conversation.id), json!({"todos": todos})).await;

    assert_eq!(reply["result"]["isError"], false);
    assert_eq!(latest_plan(&server, conversation.id).await, todos);
}

#[tokio::test]
async fn whichever_list_arrives_last_is_the_current_one() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("Fix the login")).await;

    call(&server, &link.token, Some(conversation.id), json!({"todos": [{"content": "From the tool", "status": "pending"}]})).await;
    let plan = json!({"update": {"sessionUpdate": "plan", "entries": [{"content": "From the agent", "status": "in_progress", "priority": "medium"}]}});
    link.send(NodeToControl::AcpUpdate { conversation_id: conversation.id, seq: 10, update: plan }).await;
    link.barrier(conversation.id, 11).await;

    assert_eq!(latest_plan(&server, conversation.id).await[0]["content"], "From the agent");

    call(&server, &link.token, Some(conversation.id), json!({"todos": [{"content": "Back to the tool", "status": "completed"}]})).await;

    assert_eq!(latest_plan(&server, conversation.id).await, json!([{"content": "Back to the tool", "status": "completed"}]));
}

#[tokio::test]
async fn set_todos_refuses_an_unknown_status_and_a_missing_list() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("Fix the login")).await;

    let unknown = call(&server, &link.token, Some(conversation.id), json!({"todos": [{"content": "Fix it", "status": "half done"}]})).await;
    assert_eq!((unknown["result"]["isError"].clone(), unknown["result"]["content"][0]["text"].clone()), (json!(true), json!("set_todos did nothing. todos[0].status must be one of pending, in_progress, completed.")));

    let missing = call(&server, &link.token, Some(conversation.id), json!({})).await;
    assert_eq!(missing["error"]["code"], -32602);
}

async fn save(server: &Server, conversation: Uuid, todos: Value, tell_agent: bool) {
    let (status, body) = server.user.json(server.user.put(&format!("/api/v1/conversations/{conversation}/todos")).json(&json!({"todos": todos, "tell_agent": tell_agent}))).await;
    assert_eq!(status, 204, "{body}");
}

async fn queued(server: &Server, conversation: Uuid) -> Vec<String> {
    let (_, queue) = server.user.json(server.user.get(&format!("/api/v1/conversations/{conversation}/queue"))).await;

    queue.as_array().unwrap().iter().filter_map(|prompt| prompt["text"].as_str().map(str::to_string)).collect()
}

#[tokio::test]
async fn set_todos_keeps_each_items_description() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("Fix the login")).await;
    let todos = json!([{"content": "Fix the redirect", "status": "in_progress", "description": "The callback drops the next parameter."}, {"content": "Open a merge request", "status": "pending"}]);

    call(&server, &link.token, Some(conversation.id), json!({"todos": todos})).await;

    assert_eq!(latest_plan(&server, conversation.id).await, todos);
}

#[tokio::test]
async fn saving_without_telling_the_agent_stores_the_list_and_sends_nothing() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("Fix the login")).await;
    call(&server, &link.token, Some(conversation.id), json!({"todos": [{"content": "Fix the redirect", "status": "pending"}]})).await;
    let edited = json!([{"content": "Fix the redirect", "status": "pending", "description": "Only on Safari."}, {"content": "Ask Sam to review", "status": "pending"}]);

    save(&server, conversation.id, edited.clone(), false).await;

    assert_eq!(latest_plan(&server, conversation.id).await, edited);
    assert_eq!(queued(&server, conversation.id).await, vec!["Fix the login".to_string()]);
}

#[tokio::test]
async fn saving_and_telling_the_agent_sends_what_changed_as_a_message() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("Fix the login")).await;
    call(&server, &link.token, Some(conversation.id), json!({"todos": [{"content": "Fix the redirect", "status": "in_progress"}, {"content": "Commit the change", "status": "pending"}]})).await;

    save(&server, conversation.id, json!([{"content": "Fix the redirect", "status": "in_progress", "description": "Only on Safari."}, {"content": "Ask Sam to review", "status": "pending"}]), true).await;

    assert_eq!(queued(&server, conversation.id).await, vec!["Fix the login".to_string(), "I changed the to-do list:\n- Added: Ask Sam to review\n- Dismissed: Commit the change\n- Changed the details of Fix the redirect: Only on Safari.".to_string()]);
}

#[tokio::test]
async fn an_item_with_no_text_is_refused_with_how_to_fix_it() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("Fix the login")).await;

    let (status, body) = server.user.json(server.user.put(&format!("/api/v1/conversations/{}/todos", conversation.id)).json(&json!({"todos": [{"content": "  ", "status": "pending"}]}))).await;

    assert_eq!((status, body["error"].clone()), (400, json!("todo_content_required")));
}

#[tokio::test]
async fn the_agents_next_list_keeps_the_persons_silent_edits_and_says_so() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("Fix the login")).await;
    call(&server, &link.token, Some(conversation.id), json!({"todos": [{"content": "Fix the redirect", "status": "in_progress"}, {"content": "Commit the change", "status": "pending"}]})).await;
    save(&server, conversation.id, json!([{"content": "Fix the redirect", "status": "in_progress"}, {"content": "Ask Sam to review", "status": "pending"}]), false).await;

    let reply = call(&server, &link.token, Some(conversation.id), json!({"todos": [{"content": "Fix the redirect", "status": "completed"}, {"content": "Commit the change", "status": "in_progress"}]})).await;

    assert_eq!(latest_plan(&server, conversation.id).await, json!([{"content": "Fix the redirect", "status": "completed"}, {"content": "Ask Sam to review", "status": "pending"}]));
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("- Added: Ask Sam to review") && text.contains("- Dismissed: Commit the change"), "{text}");
}

#[tokio::test]
async fn a_harness_plan_keeps_the_persons_silent_edits_until_the_agent_is_told() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("Fix the login")).await;
    let plan = |entries: Value| json!({"update": {"sessionUpdate": "plan", "entries": entries}});
    link.send(NodeToControl::AcpUpdate { conversation_id: conversation.id, seq: 10, update: plan(json!([{"content": "Fix the redirect", "status": "in_progress", "priority": "medium"}])) }).await;
    link.barrier(conversation.id, 11).await;
    save(&server, conversation.id, json!([{"content": "Fix the redirect", "status": "in_progress"}, {"content": "Ask Sam to review", "status": "pending"}]), false).await;

    link.send(NodeToControl::AcpUpdate { conversation_id: conversation.id, seq: 12, update: plan(json!([{"content": "Fix the redirect", "status": "completed", "priority": "medium"}])) }).await;
    link.barrier(conversation.id, 13).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: conversation.id, seq: 14, update: plan(json!([{"content": "Fix the redirect", "status": "completed", "priority": "medium"}])) }).await;
    link.barrier(conversation.id, 15).await;

    assert_eq!(latest_plan(&server, conversation.id).await, json!([{"content": "Fix the redirect", "status": "completed", "priority": "medium"}, {"content": "Ask Sam to review", "status": "pending"}]));
}

async fn until_the_save_waits_for_the_node(server: &Server) {
    common::eventually("the save to wait for the node's transaction", || async {
        let waiting = sqlx::query_scalar::<_, String>("select query from pg_stat_activity where datname = current_database() and wait_event_type = 'Lock'").fetch_all(&server.pool).await.unwrap();

        waiting.iter().any(|query| query.contains("insert into events") || query.contains("for no key update")).then_some(())
    })
    .await;
}

async fn node_update(tx: &mut sqlx::PgTransaction<'_>, conversation: Uuid) {
    sqlx::query("insert into events (conversation_id, seq, kind, payload, node_seq) select $1, coalesce(max(seq), 0) + 1, 'acp_update', $2, 900 from events where conversation_id = $1")
        .bind(conversation)
        .bind(json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Halfway"}}}))
        .execute(&mut **tx)
        .await
        .unwrap();
}

async fn save_while_the_node_writes(node_writes_first: bool) -> (Value, Vec<i64>, Value) {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("Fix the login")).await.id;
    let token = session_token_from_start(&mut link).await;
    let server = &server;
    let mut tx = server.pool.begin().await.unwrap();
    sqlx::query("select id from conversations where id = $1 for update").bind(conversation).execute(&mut *tx).await.unwrap();

    if node_writes_first {
        node_update(&mut tx, conversation).await;
    }

    let saving = call(server, &token, Some(conversation), json!({"todos": [{"content": "Fix it", "status": "pending"}]}));
    let writing = async move {
        until_the_save_waits_for_the_node(server).await;

        if !node_writes_first {
            node_update(&mut tx, conversation).await;
        }

        tx.commit().await.unwrap();
    };
    let (saved, ()) = tokio::join!(saving, writing);
    let node_events = sqlx::query_scalar::<_, i64>("select node_seq from events where conversation_id = $1 and node_seq = 900").bind(conversation).fetch_all(&server.pool).await.unwrap();

    (saved["result"]["isError"].clone(), node_events, latest_plan(server, conversation).await)
}

#[tokio::test]
async fn a_list_saved_while_the_node_is_about_to_write_waits_and_both_are_kept() {
    let kept = save_while_the_node_writes(false).await;

    assert_eq!(kept, (json!(false), vec![900], json!([{"content": "Fix it", "status": "pending"}])));
}

#[tokio::test]
async fn a_list_saved_while_the_node_is_writing_is_not_dropped() {
    let kept = save_while_the_node_writes(true).await;

    assert_eq!(kept, (json!(false), vec![900], json!([{"content": "Fix it", "status": "pending"}])));
}

#[tokio::test]
async fn everything_several_connections_write_to_one_chat_at_once_is_kept_in_order() {
    const CONNECTIONS: usize = 6;
    const LISTS: usize = 5;
    const NODE_UPDATES: i64 = 60;

    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("Fix the login")).await.id;
    let token = link.token.clone();

    let savers = futures_util::future::join_all((0..CONNECTIONS).map(|connection| {
        let (server, token) = (&server, &token);

        async move {
            let mut saved = 0;

            for list in 0..LISTS {
                let reply = call(server, token, Some(conversation), json!({"todos": [{"content": format!("{connection}-{list}"), "status": "pending"}]})).await;
                saved += usize::from(reply["result"]["isError"] == false);
            }

            saved
        }
    }));
    let node = async {
        for step in 0..NODE_UPDATES {
            let update = json!({"update": {"sessionUpdate": "tool_call", "toolCallId": format!("step-{step}"), "title": "Read"}});
            link.send(NodeToControl::AcpUpdate { conversation_id: conversation, seq: 10 + step, update }).await;
            tokio::task::yield_now().await;
        }

        link.barrier(conversation, 10 + NODE_UPDATES).await;
    };
    let (saved, ()) = tokio::join!(savers, node);

    let events = server.events(conversation).await;
    let numbers: Vec<i64> = events.iter().map(|event| event["seq"].as_i64().unwrap()).collect();
    let steps: Vec<&str> = events.iter().filter_map(|event| event["payload"]["update"]["toolCallId"].as_str()).collect();
    let lists: Vec<&str> = events.iter().filter_map(|event| event["payload"]["update"]["entries"][0]["content"].as_str()).collect();

    assert_eq!(saved, [LISTS; CONNECTIONS]);
    assert_eq!(numbers, (1..=events.len() as i64).collect::<Vec<_>>());
    assert_eq!(steps, (0..NODE_UPDATES).map(|step| format!("step-{step}")).collect::<Vec<_>>());

    for connection in 0..CONNECTIONS {
        let own: Vec<&str> = lists.iter().copied().filter(|list| list.starts_with(&format!("{connection}-"))).collect();
        assert_eq!(own, (0..LISTS).map(|list| format!("{connection}-{list}")).collect::<Vec<_>>());
    }
}
