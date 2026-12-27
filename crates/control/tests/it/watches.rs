use crate::common::{NodeLink, Server};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

pub async fn fast() -> Server {
    Server::start_with(|config| config.scheduler_tick = Duration::from_millis(50)).await
}

pub async fn begun(server: &Server, link: &mut NodeLink, prompt: &str) -> Uuid {
    let conversation = server.create_conversation(link.id, Some(prompt)).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, &format!("acp-{}", conversation.id)).await;
    link.expect_prompt().await;

    conversation.id
}

pub async fn end_turn(link: &mut NodeLink, conversation_id: Uuid, seq: i64) {
    link.send(NodeToControl::TurnEnd { conversation_id, seq, stop_reason: "end_turn".into(), usage: None }).await;
    link.barrier(conversation_id, seq + 1).await;
}

pub async fn say(link: &mut NodeLink, conversation_id: Uuid, seq: i64, text: &str) {
    let update = json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}});
    link.send(NodeToControl::AcpUpdate { conversation_id, seq, update }).await;
}

pub async fn prompt_for(link: &mut NodeLink, conversation: Uuid) -> String {
    loop {
        if let ControlToNode::Prompt { conversation_id, text, .. } = link.next().await
            && conversation_id == conversation
        {
            return text;
        }
    }
}

pub async fn messages(server: &Server, conversation: Uuid) -> Vec<String> {
    sqlx::query_scalar::<_, String>("select payload->>'text' from events where conversation_id = $1 and kind = 'user_message' order by seq").bind(conversation).fetch_all(&server.pool).await.unwrap()
}

pub async fn told(server: &Server, conversation: Uuid, nth: usize) -> String {
    for _ in 0..100 {
        let delivered = messages(server, conversation).await;

        if let Some(text) = delivered.get(nth) {
            return text.clone();
        }

        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    panic!("message {nth} never reached {conversation}: {:?}", messages(server, conversation).await);
}

pub async fn still(server: &Server, conversation: Uuid, count: usize) -> bool {
    tokio::time::sleep(Duration::from_millis(700)).await;

    messages(server, conversation).await.len() == count
}

pub async fn quiet_for(link: &mut NodeLink, conversation: Uuid) -> bool {
    let waited = tokio::time::timeout(Duration::from_millis(700), prompt_for(link, conversation)).await;

    waited.is_err()
}

pub async fn connect(server: &Server, a: Uuid, b: Uuid) {
    let owner = sqlx::query_scalar::<_, Uuid>("select owner from conversations where id = $1").bind(a).fetch_one(&server.pool).await.unwrap();
    sqlx::query("insert into conversation_connections (owner, source_id, target_id) values ($1, least($2::uuid, $3::uuid), greatest($2::uuid, $3::uuid))").bind(owner).bind(a).bind(b).execute(&server.pool).await.unwrap();
}

pub async fn tool(server: &Server, link: &NodeLink, conversation: Uuid, name: &str, arguments: Value) -> Value {
    let reply = server.agent_mcp(&link.token, conversation, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}})).await;

    reply["result"].clone()
}

pub fn text(result: &Value) -> String {
    result["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

#[tokio::test]
async fn a_watched_conversation_tells_its_watcher_once_when_its_turn_ends() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let watcher = begun(&server, &mut link, "Plan the release").await;
    end_turn(&mut link, watcher, 1).await;
    let target = begun(&server, &mut link, "Build the release").await;
    connect(&server, watcher, target).await;

    let watched = tool(&server, &link, watcher, "watch_conversation", json!({"conversation": target.to_string()})).await;
    end_turn(&mut link, target, 1).await;
    let told = told(&server, watcher, 1).await;
    link.send(NodeToControl::TurnEnd { conversation_id: target, seq: 1, stop_reason: "end_turn".into(), usage: None }).await;

    assert_eq!(watched["isError"], false, "{watched}");
    assert!(told.contains("finished its turn"), "{told}");
    assert!(still(&server, watcher, 2).await, "the same turn end must not notify twice");
}

async fn prompt(server: &Server, id: Uuid, text: &str) -> u16 {
    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": text}))).await.0
}

#[tokio::test]
async fn a_watched_turn_end_is_told_exactly_once_when_the_same_turn_is_reported_again_after_a_resume() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let watcher = begun(&server, &mut link, "Plan the release").await;
    end_turn(&mut link, watcher, 1).await;
    let target = begun(&server, &mut link, "Build the release").await;
    connect(&server, watcher, target).await;
    tool(&server, &link, watcher, "watch_conversation", json!({"conversation": target.to_string()})).await;

    say(&mut link, target, 1, "Tagged the release.").await;
    end_turn(&mut link, target, 2).await;
    let first = told(&server, watcher, 1).await;
    assert!(first.contains("finished its turn"), "{first}");

    link.send(NodeToControl::TurnEnd { conversation_id: target, seq: 5, stop_reason: "end_turn".into(), usage: None }).await;
    link.barrier(target, 6).await;
    end_turn(&mut link, watcher, 3).await;

    let claims: Vec<(String, String)> = sqlx::query_as("select watch_id::text, key from watch_notifications order by created_at").fetch_all(&server.pool).await.unwrap();
    assert!(still(&server, watcher, 2).await, "the same turn end was told again: {:?} claims: {claims:?}", messages(&server, watcher).await);
}

#[tokio::test]
async fn a_new_turn_of_a_watched_conversation_is_still_told_after_the_queue_drains() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let watcher = begun(&server, &mut link, "Plan the release").await;
    end_turn(&mut link, watcher, 1).await;
    let target = begun(&server, &mut link, "Build the release").await;
    connect(&server, watcher, target).await;
    tool(&server, &link, watcher, "watch_conversation", json!({"conversation": target.to_string()})).await;

    say(&mut link, target, 1, "First result.").await;
    end_turn(&mut link, target, 2).await;
    let first = told(&server, watcher, 1).await;
    assert!(first.contains("finished its turn"), "{first}");

    end_turn(&mut link, watcher, 3).await;
    assert_eq!(prompt(&server, target, "second").await, 204);
    link.expect_prompt().await;
    say(&mut link, target, 4, "Second result.").await;
    end_turn(&mut link, target, 5).await;

    let second = told(&server, watcher, 2).await;
    assert!(second.contains("finished its turn"), "second: {second}");
    assert!(still(&server, watcher, 3).await, "a genuine new turn must be told exactly once: {:?}", messages(&server, watcher).await);
}

async fn queued_texts(server: &Server, conversation: Uuid) -> Vec<String> {
    sqlx::query_scalar::<_, String>("select text from queued_prompts where conversation_id = $1 order by position").bind(conversation).fetch_all(&server.pool).await.unwrap()
}

#[tokio::test]
async fn a_notice_queued_while_the_watcher_works_is_delivered_once_when_the_queue_drains() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let watcher = begun(&server, &mut link, "Plan the release").await;
    let target = begun(&server, &mut link, "Build the release").await;
    connect(&server, watcher, target).await;
    tool(&server, &link, watcher, "watch_conversation", json!({"conversation": target.to_string()})).await;

    say(&mut link, target, 1, "Tagged the release.").await;
    end_turn(&mut link, target, 2).await;

    let queued = queued_texts(&server, watcher).await;
    assert_eq!(queued.len(), 1, "the notice must be queued once while the watcher works: {queued:?}");
    assert!(queued[0].contains("finished its turn"), "{queued:?}");

    end_turn(&mut link, watcher, 1).await;
    let delivered = told(&server, watcher, 1).await;
    let copies = delivered.matches("finished its turn").count();
    assert_eq!(copies, 1, "the drained delivery must contain the notice once: {delivered}");
    assert!(still(&server, watcher, 2).await, "{:?}", messages(&server, watcher).await);
}

#[tokio::test]
async fn a_notice_to_a_busy_chat_watcher_is_queued_once_and_drained_once() {
    use crate::chats::{add_openai, fake_openai, new_chat};
    use crate::common::serve;

    let server = fast().await;
    let (router, _fake) = fake_openai(None);
    let base = serve(router).await;
    let provider = add_openai(&server, &base, None).await;
    let watcher = new_chat(&server, &provider, "wait for the build").await["id"].as_str().unwrap().parse().unwrap();
    let mut link = server.online_node("laptop").await;
    let target = begun(&server, &mut link, "Build the release").await;
    connect(&server, watcher, target).await;
    let owner = sqlx::query_scalar::<_, Uuid>("select owner from conversations where id = $1").bind(watcher).fetch_one(&server.pool).await.unwrap();
    sqlx::query("insert into watches (owner, watcher_id, kind, target_id, skip_finished) values ($1, $2, 'conversation', $3, false)").bind(owner).bind(watcher).bind(target).execute(&server.pool).await.unwrap();

    crate::common::eventually("the chat to be replying", || async {
        (server.conversation(watcher).await["status"] == "working").then_some(())
    }).await;

    say(&mut link, target, 1, "Tagged the release.").await;
    end_turn(&mut link, target, 2).await;

    let queued = queued_texts(&server, watcher).await;
    let notices = queued.iter().filter(|text| text.contains("finished its turn")).count();
    assert_eq!(notices, 1, "the notice must be queued once while the chat works: {queued:?}");
}

#[tokio::test]
async fn a_turn_end_redelivered_after_a_resume_is_told_once_while_the_watcher_works() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let watcher = begun(&server, &mut link, "Plan the release").await;
    let target = begun(&server, &mut link, "Build the release").await;
    connect(&server, watcher, target).await;
    tool(&server, &link, watcher, "watch_conversation", json!({"conversation": target.to_string()})).await;

    end_turn(&mut link, target, 1).await;
    let queued = queued_texts(&server, watcher).await;
    assert_eq!(queued.iter().filter(|text| text.contains("finished its turn")).count(), 1, "first turn end queued once: {queued:?}");

    link.send(NodeToControl::SessionFailed { conversation_id: target, seq: 3, message: "could not resume the session".into() }).await;
    link.barrier(target, 4).await;
    crate::common::eventually("the unanswered message to return to the target's queue", || async {
        (!queued_texts(&server, target).await.is_empty()).then_some(())
    }).await;
    sqlx::query("update conversations set resume_at = now() where id = $1").bind(target).execute(&server.pool).await.unwrap();
    link.expect_start_session().await;
    link.start_session(target, "acp-resumed").await;
    link.expect_prompt().await;
    end_turn(&mut link, target, 6).await;

    let queued = queued_texts(&server, watcher).await;
    let notices = queued.iter().filter(|text| text.contains("finished its turn")).count();
    assert_eq!(notices, 1, "the redelivered turn end must not queue a second notice: {queued:?}");
}

#[tokio::test]
async fn a_turn_that_ends_with_a_question_is_waiting_on_the_person() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let watcher = begun(&server, &mut link, "Plan the release").await;
    end_turn(&mut link, watcher, 1).await;
    let target = begun(&server, &mut link, "Build the release").await;
    connect(&server, watcher, target).await;
    tool(&server, &link, watcher, "watch_conversation", json!({"conversation": target.to_string()})).await;

    say(&mut link, target, 1, "Which version number?").await;
    end_turn(&mut link, target, 2).await;
    let told = told(&server, watcher, 1).await;

    assert!(told.contains("is waiting on the person"), "{told}");
    assert_eq!(server.conversation(target).await["status"], "input");
}

#[tokio::test]
async fn a_question_followed_by_closing_markdown_still_waits_on_the_person() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let target = begun(&server, &mut link, "Build the release").await;

    say(&mut link, target, 1, "Should I tag **version 2?**\n").await;
    end_turn(&mut link, target, 2).await;

    assert_eq!(server.conversation(target).await["status"], "input");
}

#[tokio::test]
async fn a_turn_that_ends_without_a_question_is_ready_for_review() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let target = begun(&server, &mut link, "Build the release").await;

    say(&mut link, target, 1, "Which version? I chose 2.").await;
    end_turn(&mut link, target, 2).await;

    assert_eq!(server.conversation(target).await["status"], "review");
}

#[tokio::test]
async fn a_question_asked_before_the_last_step_of_the_turn_does_not_wait_on_the_person() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let target = begun(&server, &mut link, "Build the release").await;
    let tool_call = json!({"update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Tag"}});

    say(&mut link, target, 1, "Should I tag it?").await;
    link.send(NodeToControl::AcpUpdate { conversation_id: target, seq: 2, update: tool_call }).await;
    say(&mut link, target, 3, "Tagged it.").await;
    end_turn(&mut link, target, 4).await;

    assert_eq!(server.conversation(target).await["status"], "review");
}

#[tokio::test]
async fn a_failed_session_tells_its_watcher_it_failed() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let watcher = begun(&server, &mut link, "Plan the release").await;
    end_turn(&mut link, watcher, 1).await;
    let target = begun(&server, &mut link, "Build the release").await;
    connect(&server, watcher, target).await;
    tool(&server, &link, watcher, "watch_conversation", json!({"conversation": target.to_string()})).await;

    link.send(NodeToControl::SessionFailed { conversation_id: target, seq: 1, message: "The agent stopped".into() }).await;
    let told = told(&server, watcher, 1).await;

    assert!(told.contains("failed"), "{told}");
}

#[tokio::test]
async fn the_same_failure_again_is_told_once_until_the_failure_changes() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let watcher = begun(&server, &mut link, "Plan the release").await;
    end_turn(&mut link, watcher, 1).await;
    let target = begun(&server, &mut link, "Build the release").await;
    connect(&server, watcher, target).await;
    tool(&server, &link, watcher, "watch_conversation", json!({"conversation": target.to_string()})).await;

    link.send(NodeToControl::SessionFailed { conversation_id: target, seq: 1, message: "The agent crashed".into() }).await;
    told(&server, watcher, 1).await;
    end_turn(&mut link, watcher, 3).await;
    link.send(NodeToControl::SessionFailed { conversation_id: target, seq: 2, message: "The agent crashed".into() }).await;
    link.send(NodeToControl::SessionFailed { conversation_id: target, seq: 3, message: "The agent crashed".into() }).await;
    link.barrier(target, 4).await;

    assert!(still(&server, watcher, 2).await, "{:?}", messages(&server, watcher).await);

    link.send(NodeToControl::SessionFailed { conversation_id: target, seq: 5, message: "The agent stopped".into() }).await;

    assert!(told(&server, watcher, 2).await.contains("The agent stopped"));
}

#[tokio::test]
async fn notifications_that_arrive_while_the_watcher_works_come_as_one_turn() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let watcher = begun(&server, &mut link, "Plan the release").await;
    let first = begun(&server, &mut link, "Build the app").await;
    let second = begun(&server, &mut link, "Build the site").await;
    connect(&server, watcher, first).await;
    connect(&server, watcher, second).await;
    tool(&server, &link, watcher, "watch_conversation", json!({"conversation": first.to_string()})).await;
    tool(&server, &link, watcher, "watch_conversation", json!({"conversation": second.to_string()})).await;

    end_turn(&mut link, first, 1).await;
    end_turn(&mut link, second, 1).await;
    end_turn(&mut link, watcher, 1).await;
    let told = told(&server, watcher, 1).await;

    assert!(told.contains(&first.to_string()) && told.contains(&second.to_string()), "{told}");
}

#[tokio::test]
async fn a_turn_started_by_a_notification_does_not_notify_so_two_watchers_cannot_loop() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let a = begun(&server, &mut link, "Plan the release").await;
    end_turn(&mut link, a, 1).await;
    let b = begun(&server, &mut link, "Build the release").await;
    connect(&server, a, b).await;
    tool(&server, &link, a, "watch_conversation", json!({"conversation": b.to_string()})).await;
    tool(&server, &link, b, "watch_conversation", json!({"conversation": a.to_string()})).await;

    end_turn(&mut link, b, 1).await;
    told(&server, a, 1).await;
    end_turn(&mut link, a, 3).await;

    assert!(still(&server, b, 1).await, "a's turn came from a notification, so b must not hear of it");
}

#[tokio::test]
async fn a_turn_started_by_a_wake_up_tells_the_watcher_when_it_ends() {
    let server = fast().await;
    let mut link = server.online_node("atlas").await;
    let watcher = begun(&server, &mut link, "Plan the release").await;
    end_turn(&mut link, watcher, 1).await;
    let target = begun(&server, &mut link, "Build the release").await;
    connect(&server, watcher, target).await;
    end_turn(&mut link, target, 1).await;
    tool(&server, &link, watcher, "watch_conversation", json!({"conversation": target.to_string()})).await;

    tool(&server, &link, target, "wake_at", json!({"in_minutes": 60, "note": "Check the build"})).await;
    sqlx::query("update watches set due_at = now() where watcher_id = $1 and kind = 'timer'").bind(target).execute(&server.pool).await.unwrap();
    prompt_for(&mut link, target).await;
    say(&mut link, target, 3, "The build passed.").await;
    end_turn(&mut link, target, 4).await;
    let told = told(&server, watcher, 1).await;

    assert!(told.contains("finished its turn") && told.contains("The build passed."), "{told}");
    assert!(still(&server, watcher, 2).await, "the turn end must be told once: {:?}", messages(&server, watcher).await);
}

#[tokio::test]
async fn a_turn_started_by_a_notification_and_a_wake_up_together_tells_the_watcher() {
    let server = fast().await;
    let mut link = server.online_node("atlas").await;
    let manager = begun(&server, &mut link, "Plan the release").await;
    end_turn(&mut link, manager, 1).await;
    let owner = begun(&server, &mut link, "Build the release").await;
    let helper = begun(&server, &mut link, "Write the notes").await;
    connect(&server, manager, owner).await;
    connect(&server, owner, helper).await;
    tool(&server, &link, manager, "watch_conversation", json!({"conversation": owner.to_string()})).await;
    tool(&server, &link, owner, "watch_conversation", json!({"conversation": helper.to_string()})).await;

    end_turn(&mut link, helper, 1).await;
    sqlx::query("insert into queued_prompts (conversation_id, position, text, origin) values ($1, 100, 'Check the build', 'event')").bind(owner).execute(&server.pool).await.unwrap();
    assert_eq!(queued_texts(&server, owner).await.len(), 2);

    end_turn(&mut link, owner, 1).await;
    told(&server, manager, 1).await;
    end_turn(&mut link, manager, 3).await;
    let together = told(&server, owner, 1).await;
    end_turn(&mut link, owner, 3).await;
    let second = told(&server, manager, 2).await;

    assert!(together.contains(&helper.to_string()) && together.contains("Check the build"), "{together}");
    assert!(second.contains(&owner.to_string()) && second.contains("finished its turn"), "{second}");
}

#[tokio::test]
async fn a_conversation_without_access_cannot_be_watched() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let watcher = begun(&server, &mut link, "Plan the release").await;
    let target = begun(&server, &mut link, "Somebody else's work").await;

    let refused = tool(&server, &link, watcher, "watch_conversation", json!({"conversation": target.to_string()})).await;
    let listed = tool(&server, &link, watcher, "list_watches", json!({})).await;

    assert_eq!(refused["isError"], true, "{refused}");
    assert!(text(&refused).starts_with("Nothing is watched."), "{refused}");
    assert_eq!(serde_json::from_str::<Value>(&text(&listed)).unwrap()["watches"], json!([]));
}

#[tokio::test]
async fn unwatch_stops_the_notifications() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let watcher = begun(&server, &mut link, "Plan the release").await;
    end_turn(&mut link, watcher, 1).await;
    let target = begun(&server, &mut link, "Build the release").await;
    connect(&server, watcher, target).await;
    tool(&server, &link, watcher, "watch_conversation", json!({"conversation": target.to_string()})).await;

    let stopped = tool(&server, &link, watcher, "unwatch", json!({"watch": target.to_string()})).await;
    end_turn(&mut link, target, 1).await;

    assert_eq!(stopped["isError"], false, "{stopped}");
    assert!(still(&server, watcher, 1).await);
}

#[tokio::test]
async fn a_wake_up_set_before_a_restart_is_delivered_by_the_restarted_control_plane() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let watcher = begun(&server, &mut link, "Plan the release").await;
    let at = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();

    let set = tool(&server, &link, watcher, "wake_at", json!({"at": at, "note": "Check the release run finished"})).await;
    sqlx::query("update watches set due_at = now() where watcher_id = $1").bind(watcher).execute(&server.pool).await.unwrap();
    let restarted = Server::start_on(server.database_url.clone(), |config| config.scheduler_tick = Duration::from_millis(50)).await;

    let mut queued = Vec::new();

    for _ in 0..100 {
        queued = sqlx::query_scalar::<_, String>("select text from queued_prompts where conversation_id = $1").bind(watcher).fetch_all(&restarted.pool).await.unwrap();

        if !queued.is_empty() {
            break;
        }

        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    assert_eq!(set["isError"], false, "{set}");
    assert!(queued.iter().any(|text| text.contains("Check the release run finished")), "{queued:?}");
}

#[tokio::test]
async fn the_person_sees_a_conversations_watches_and_can_end_one() {
    let server = fast().await;
    let mut link = server.online_node("laptop").await;
    let watcher = begun(&server, &mut link, "Plan the release").await;
    tool(&server, &link, watcher, "wake_at", json!({"in_minutes": 60, "note": "Post the release notes"})).await;

    let (_, listed) = server.user.json(server.user.get(&format!("/api/v1/conversations/{watcher}/watches"))).await;
    let watch = listed[0]["id"].as_str().unwrap().to_string();
    let (status, _) = server.user.json(server.user.delete(&format!("/api/v1/watches/{watch}"))).await;
    let (_, after) = server.user.json(server.user.get(&format!("/api/v1/conversations/{watcher}/watches"))).await;

    assert_eq!((listed[0]["kind"].clone(), listed[0]["note"].clone()), (json!("timer"), json!("Post the release notes")));
    assert_eq!(status, 204);
    assert_eq!(after, json!([]));
}
