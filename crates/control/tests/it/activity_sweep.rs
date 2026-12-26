use crate::common;
use base64::Engine;
use crate::common::{NodeLink, Server};
use mycelium_proto::conversation::ConversationStatus;
use mycelium_proto::link::{ControlToNode, NodeToControl};
use mycelium_proto::stream::StreamMessage;
use serde_json::json;
use std::time::Duration;
use uuid::Uuid;

async fn sweeping_server() -> Server {
    Server::start_with(|config| config.scheduler_tick = Duration::from_millis(50)).await
}

async fn prompted_conversation(server: &Server, link: &mut NodeLink) -> Uuid {
    let conversation = server.create_conversation(link.id, Some("run it")).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;
    link.expect_prompt().await;

    conversation.id
}

async fn end_turn(link: &mut NodeLink, id: Uuid, seq: i64) {
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq, stop_reason: "end_turn".into(), usage: None }).await;
}

async fn wait_for(server: &Server, id: Uuid, status: &str, agent_active: bool) {
    common::eventually("the conversation to reach the expected state", || async {
        let conversation = server.conversation(id).await;

        (conversation["status"] == status && conversation["agent_active"] == agent_active).then_some(())
    })
    .await;
}

async fn start_agent(link: &mut NodeLink, id: Uuid, agent: &str) {
    link.send(NodeToControl::Workflow { conversation_id: id, run_id: "run-1".into(), line: json!({"type": "started", "agentId": agent}) }).await;
}

async fn mirror_agent_transcript(server: &Server, link: &mut NodeLink, agent: &str) {
    let path = format!(".claude/projects/-work-app/acp-1/subagents/agent-{agent}.jsonl");
    let data = base64::engine::general_purpose::STANDARD.encode("{}\n");
    link.send(NodeToControl::Transcript { path: path.clone(), offset: 0, data, size: Some(3) }).await;

    common::eventually("the transcript to be stored", || async {
        sqlx::query_scalar::<_, bool>("select exists (select 1 from transcripts where path = $1)").bind(&path).fetch_one(&server.pool).await.unwrap().then_some(())
    })
    .await;
}

async fn age_workflow_events(server: &Server, id: Uuid) {
    sqlx::query("update events set created_at = now() - interval '20 minutes' where conversation_id = $1 and kind = 'workflow'").bind(id).execute(&server.pool).await.unwrap();
}

async fn age_transcripts(server: &Server, agent: &str) {
    sqlx::query("update transcripts set updated_at = now() - interval '20 minutes' where path like $1").bind(format!("%/agent-{agent}.jsonl")).execute(&server.pool).await.unwrap();
}

async fn age_agent_activity(server: &Server, id: Uuid) {
    sqlx::query("update conversations set last_activity_at = now() - interval '1 minute' where id = $1").bind(id).execute(&server.pool).await.unwrap();
}

#[tokio::test]
async fn the_agent_is_active_from_a_prompt_until_its_turn_ends() {
    let server = sweeping_server().await;
    let mut link = server.online_node("laptop").await;
    let id = prompted_conversation(&server, &mut link).await;

    wait_for(&server, id, "working", true).await;

    end_turn(&mut link, id, 1).await;

    wait_for(&server, id, "review", false).await;
}

#[tokio::test]
async fn agent_output_after_a_turn_has_ended_makes_the_conversation_working_until_it_goes_quiet() {
    let server = sweeping_server().await;
    let mut link = server.online_node("laptop").await;
    let id = prompted_conversation(&server, &mut link).await;
    end_turn(&mut link, id, 1).await;
    wait_for(&server, id, "review", false).await;
    sqlx::query("update events set created_at = now() - interval '10 seconds' where conversation_id = $1 and kind = 'turn_end'").bind(id).execute(&server.pool).await.unwrap();

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 2, update: json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Background task finished."}}}) }).await;

    wait_for(&server, id, "working", true).await;

    age_agent_activity(&server, id).await;

    wait_for(&server, id, "review", false).await;
}

#[tokio::test]
async fn output_trailing_just_after_a_turn_ends_leaves_the_conversation_in_review() {
    let server = sweeping_server().await;
    let mut link = server.online_node("laptop").await;
    let id = prompted_conversation(&server, &mut link).await;
    end_turn(&mut link, id, 1).await;
    wait_for(&server, id, "review", false).await;

    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 2, update: json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "late"}}}) }).await;
    common::eventually("the trailing chunk to be stored", || async { server.events(id).await.iter().any(|event| event["payload"]["update"]["content"]["text"] == "late").then_some(()) }).await;

    let conversation = server.conversation(id).await;
    assert_eq!((conversation["status"].clone(), conversation["agent_active"].clone()), (json!("review"), json!(false)));
}

#[tokio::test]
async fn a_workflow_agent_without_recent_news_no_longer_keeps_the_conversation_working() {
    let server = sweeping_server().await;
    let mut link = server.online_node("laptop").await;
    let quiet = prompted_conversation(&server, &mut link).await;
    start_agent(&mut link, quiet, "quiet").await;
    end_turn(&mut link, quiet, 1).await;
    wait_for(&server, quiet, "working", false).await;

    let live = prompted_conversation(&server, &mut link).await;
    start_agent(&mut link, live, "live").await;
    mirror_agent_transcript(&server, &mut link, "live").await;
    end_turn(&mut link, live, 1).await;
    wait_for(&server, live, "working", false).await;

    age_workflow_events(&server, quiet).await;
    age_workflow_events(&server, live).await;

    wait_for(&server, quiet, "review", false).await;

    assert_eq!(server.conversation(live).await["status"], "working");
}

#[tokio::test]
async fn a_workflow_agent_whose_transcript_went_quiet_no_longer_keeps_the_conversation_working() {
    let server = sweeping_server().await;
    let mut link = server.online_node("laptop").await;
    let id = prompted_conversation(&server, &mut link).await;
    start_agent(&mut link, id, "stalled").await;
    mirror_agent_transcript(&server, &mut link, "stalled").await;
    end_turn(&mut link, id, 1).await;
    wait_for(&server, id, "working", false).await;

    age_transcripts(&server, "stalled").await;

    wait_for(&server, id, "review", false).await;
}

#[tokio::test]
async fn a_cancelled_turn_stays_stopped_even_with_a_live_workflow_agent() {
    let server = sweeping_server().await;
    let mut link = server.online_node("laptop").await;
    let id = prompted_conversation(&server, &mut link).await;
    start_agent(&mut link, id, "live").await;
    link.send(NodeToControl::TurnEnd { conversation_id: id, seq: 1, stop_reason: "cancelled".into(), usage: None }).await;

    wait_for(&server, id, "review", false).await;
}

#[tokio::test]
async fn stopping_after_the_turn_has_ended_clears_agent_active_even_with_the_node_offline() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let id = prompted_conversation(&server, &mut link).await;
    end_turn(&mut link, id, 1).await;
    wait_for(&server, id, "review", false).await;
    sqlx::query("update events set created_at = now() - interval '10 seconds' where conversation_id = $1 and kind = 'turn_end'").bind(id).execute(&server.pool).await.unwrap();
    link.send(NodeToControl::AcpUpdate { conversation_id: id, seq: 2, update: json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Background task finished."}}}) }).await;
    wait_for(&server, id, "working", true).await;
    let node = link.id;
    drop(link);
    common::eventually("the node to go offline", || async {
        let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;

        nodes.as_array().unwrap().iter().any(|candidate| candidate["id"] == json!(node) && candidate["online"] == false).then_some(())
    })
    .await;

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/cancel"))).await;

    assert_eq!(status, 204);
    assert_eq!(server.conversation(id).await["agent_active"], false);
}

#[tokio::test]
async fn a_failed_session_clears_agent_active() {
    let server = sweeping_server().await;
    let mut link = server.online_node("laptop").await;
    let id = prompted_conversation(&server, &mut link).await;
    wait_for(&server, id, "working", true).await;

    link.send(NodeToControl::SessionFailed { conversation_id: id, seq: 1, message: "boom".into() }).await;

    common::eventually("agent_active to clear", || async { (server.conversation(id).await["agent_active"] == false).then_some(()) }).await;
}

#[tokio::test]
async fn archiving_a_conversation_clears_agent_active() {
    let server = sweeping_server().await;
    let mut link = server.online_node("laptop").await;
    let id = prompted_conversation(&server, &mut link).await;
    wait_for(&server, id, "working", true).await;

    let url = format!("/api/v1/conversations/{id}");
    server.user.json(server.user.patch(&url).json(&json!({"archived": true}))).await;

    assert_eq!(server.conversation(id).await["agent_active"], false);
}

async fn add_history(tx: &mut sqlx::PgConnection, owner: Uuid, node: Uuid, conversations: i32) {
    sqlx::query(
        "with added as (
             insert into conversations (owner, node_id, agent, cwd, title, status, created_at, updated_at)
             select $1, $2, 'claude', '/work/app', 'History', 'done', now() - interval '30 days', now() - interval '30 days' from generate_series(1, $3)
             returning id
         )
         insert into events (conversation_id, seq, kind, payload, created_at)
         select added.id, turn.seq,
                case when turn.seq % 20 = 1 then 'user_message' when turn.seq % 20 = 0 then 'turn_end' when turn.seq % 50 = 7 then 'permission_request' when turn.seq % 50 = 8 then 'permission_resolved'
                     when turn.seq % 50 = 9 then 'review_request' when turn.seq % 50 = 10 then 'review_resolved' when turn.seq % 30 = 3 then 'workflow' else 'acp_update' end,
                jsonb_build_object('request_id', turn.seq::text, 'line', jsonb_build_object('type', 'started', 'agentId', 'agent-' || turn.seq), 'update', jsonb_build_object('sessionUpdate', 'agent_message_chunk', 'content', jsonb_build_object('text', repeat('history ', 200)))),
                now() - interval '30 days'
         from added, generate_series(1, 60) as turn(seq)",
    )
    .bind(owner)
    .bind(node)
    .bind(conversations)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("analyze conversations, events").execute(&mut *tx).await.unwrap();
}

async fn add_sweep_candidates(tx: &mut sqlx::PgConnection, owner: Uuid, node: Uuid) {
    sqlx::query(
        "with manager as (select id from conversations where owner = $1 limit 1),
              added as (
             insert into conversations (owner, node_id, agent, cwd, title, status, agent_active, last_activity_at, managed_by, routing, created_at, updated_at)
             select $1, $2, 'claude', '/work/app', 'Candidate', (array['working', 'review', 'done', 'failed'])[n % 4 + 1], n % 4 = 1, now() - interval '10 days',
                    case when n % 4 = 2 then (select id from manager) end, case when n % 4 = 3 then 'any_model' end, now() - interval '10 days', now() - interval '10 days'
             from generate_series(1, 40) as n
             returning id
         )
         insert into events (conversation_id, seq, kind, payload, created_at)
         select added.id, turn.seq, case turn.seq when 1 then 'user_message' when 2 then 'error' else 'turn_end' end, jsonb_build_object('usage_limit', true), now() - interval '10 days'
         from added, generate_series(1, 3) as turn(seq)",
    )
    .bind(owner)
    .bind(node)
    .execute(&mut *tx)
    .await
    .unwrap();
}

fn plan_nodes(plan: &serde_json::Value) -> Vec<&serde_json::Value> {
    let children = plan["Plans"].as_array().into_iter().flatten().flat_map(plan_nodes);

    std::iter::once(plan).chain(children).collect()
}

struct Plan {
    cost: f64,
    scans_events: bool,
    events_rows_read: i64,
}

async fn explain(tx: &mut sqlx::PgConnection, statement: &str, node: Uuid) -> Plan {
    sqlx::query("savepoint explained").execute(&mut *tx).await.unwrap();
    let mut query = sqlx::query_scalar::<_, serde_json::Value>(sqlx::AssertSqlSafe(format!("explain (analyze, format json) {statement}")));

    if statement.contains("$1") {
        query = query.bind(node).bind(3);
    }

    let explained = query.fetch_one(&mut *tx).await.unwrap();
    sqlx::query("rollback to savepoint explained").execute(&mut *tx).await.unwrap();
    let plan = &explained[0]["Plan"];
    let on_events: Vec<_> = plan_nodes(plan).into_iter().filter(|node| node["Relation Name"] == "events").collect();
    let value = |node: &serde_json::Value, field: &str| node[field].as_f64().unwrap_or_default();

    Plan {
        cost: value(plan, "Total Cost"),
        scans_events: on_events.iter().any(|node| node["Node Type"] == "Seq Scan"),
        events_rows_read: on_events.iter().map(|node| ((value(node, "Actual Rows") + value(node, "Rows Removed by Filter")) * value(node, "Actual Loops")) as i64).sum(),
    }
}

fn recurring_statements() -> Vec<String> {
    let mut statements = mycelium_control::conversation_sweeps().to_vec();
    statements.push(mycelium_control::CONVERSATIONS_WAITING_FOR_A_NODE.to_string());

    statements
}

#[tokio::test]
async fn sweeping_conversations_reads_only_the_candidates_events_however_long_the_history() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let owner = server.create_conversation(link.id, None).await.owner;
    let mut tx = server.pool.begin().await.unwrap();
    add_history(&mut tx, owner, link.id, 2000).await;
    add_sweep_candidates(&mut tx, owner, link.id).await;
    let jit_above_cost = sqlx::query_scalar::<_, String>("show jit_above_cost").fetch_one(&mut *tx).await.unwrap().parse::<f64>().unwrap();
    let mut before = Vec::new();

    for statement in recurring_statements() {
        before.push(explain(&mut tx, &statement, link.id).await);
    }

    add_history(&mut tx, owner, link.id, 2000).await;

    for (statement, before) in recurring_statements().iter().zip(before) {
        let after = explain(&mut tx, statement, link.id).await;
        let named = statement.split_whitespace().take(8).collect::<Vec<_>>().join(" ");

        assert!(!before.scans_events && !after.scans_events, "{named} scans every event");
        assert!(after.cost < jit_above_cost, "{named} is planned to cost {}, above jit_above_cost", after.cost);
        assert_eq!(before.events_rows_read, after.events_rows_read, "{named} reads more events as the history grows");
    }
}

async fn recovering_server() -> Server {
    Server::start_with(|config| {
        config.scheduler_tick = Duration::from_millis(50);
        config.lost_session_grace = Duration::from_millis(300);
    })
    .await
}

async fn wait_for_status(server: &Server, id: Uuid, status: &str) {
    common::eventually("the conversation to reach the expected status", || async { (server.conversation(id).await["status"] == status).then_some(()) }).await;
}

async fn queued_texts(server: &Server, id: Uuid) -> Vec<String> {
    let (_, queue) = server.user.json(server.user.get(&format!("/api/v1/conversations/{id}/queue"))).await;

    queue.as_array().unwrap().iter().map(|queued| queued["text"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn a_turn_whose_session_the_node_lost_in_a_restart_ends_and_puts_its_message_back_in_the_queue() {
    let server = recovering_server().await;
    let mut link = server.online_node("laptop").await;
    let id = prompted_conversation(&server, &mut link).await;

    link.hello(vec![]).await;
    age_agent_activity(&server, id).await;

    wait_for_status(&server, id, "failed").await;
    assert_eq!(queued_texts(&server, id).await, vec!["run it".to_string()]);
}

#[tokio::test]
async fn a_client_sees_a_lost_turns_message_back_in_the_queue_before_it_sees_the_turn_failed() {
    let server = recovering_server().await;
    let mut link = server.online_node("laptop").await;
    let id = prompted_conversation(&server, &mut link).await;
    let mut stream = server.user.stream().await;

    link.hello(vec![]).await;
    age_agent_activity(&server, id).await;
    let first = stream
        .until(|message| match message {
            StreamMessage::Queue { conversation_id, queue } if conversation_id == id && !queue.is_empty() => Some("queue"),
            StreamMessage::Conversation(conversation) if conversation.id == id && conversation.status == ConversationStatus::Failed => Some("failed"),
            _ => None,
        })
        .await;

    assert_eq!(first, "queue");
}

#[tokio::test]
async fn a_session_that_never_starts_after_it_was_requested_stops_the_conversation_working() {
    let server = recovering_server().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("run it")).await;
    link.expect_start_session().await;

    age_agent_activity(&server, conversation.id).await;

    wait_for_status(&server, conversation.id, "failed").await;
}

#[tokio::test]
async fn a_session_the_node_is_still_starting_keeps_its_turn_past_the_grace() {
    let server = recovering_server().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("run it")).await;
    link.expect_start_session().await;

    for _ in 0..12 {
        link.send(NodeToControl::SessionsStarting { conversation_ids: vec![conversation.id] }).await;
        age_agent_activity(&server, conversation.id).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    assert_eq!(server.conversation(conversation.id).await["status"], "working");
    assert_eq!(queued_texts(&server, conversation.id).await, vec!["run it".to_string()]);
}

#[tokio::test]
async fn a_start_the_control_plane_gives_up_on_is_closed_on_the_node() {
    let server = recovering_server().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("run it")).await;
    link.expect_start_session().await;

    age_agent_activity(&server, conversation.id).await;

    let closed = loop {
        if let ControlToNode::CloseSession { conversation_id } = link.next().await {
            break conversation_id;
        }
    };
    assert_eq!(closed, conversation.id);
}
