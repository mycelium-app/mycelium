use crate::common::{NodeLink, Server, call_tool, next_matching};
use crate::group_connections::{connect, group, queue, text, working_conversation};
use mycelium_proto::link::ControlToNode;
use mycelium_proto::stream::StreamMessage;
use serde_json::{Value, json};
use uuid::Uuid;

struct Swarm {
    server: Server,
    link: NodeLink,
    slop: Uuid,
    infrastructure: Uuid,
    slop_chat: Uuid,
    infrastructure_chat: Uuid,
}

async fn swarm() -> Swarm {
    let server = Server::start().await;
    let mut link = server.online_node("willow").await;
    let slop = group(&server, "Slop", "/work/slop").await;
    let infrastructure = group(&server, "Infrastructure", "/work/infrastructure").await;
    let slop_chat = working_conversation(&server, &mut link, "Plan the release", "/work/slop/app").await;
    let infrastructure_chat = working_conversation(&server, &mut link, "Fix billing export", "/work/infrastructure/app").await;

    Swarm { server, link, slop, infrastructure, slop_chat, infrastructure_chat }
}

impl Swarm {
    async fn call(&self, conversation: Uuid, tool: &str, arguments: Value) -> Value {
        call_tool(&self.server, &self.link.token, conversation, tool, arguments).await
    }

    async fn assistant(&mut self, name: &str, group: Uuid, folder: &str) -> (Uuid, Uuid) {
        let conversation = working_conversation(&self.server, &mut self.link, name, folder).await;
        let assistant: Uuid = sqlx::query_scalar("insert into assistants (owner, name, description, group_id, conversation_id) select owner, $2, '', $3, id from conversations where id = $1 returning id")
            .bind(conversation)
            .bind(name)
            .bind(group)
            .fetch_one(&self.server.pool)
            .await
            .unwrap();
        sqlx::query("update conversations set assistant_id = $2 where id = $1").bind(conversation).bind(assistant).execute(&self.server.pool).await.unwrap();

        (assistant, conversation)
    }

    async fn overseer(&mut self) -> (Uuid, Uuid) {
        let (assistant, conversation) = self.assistant("Overseer", self.slop, "/work/slop/overseer").await;
        let (status, duty) = self.server.user.json(self.server.user.put(&format!("/api/v1/assistants/{assistant}/duty")).json(&json!({"text": "Keep the swarm running", "swarm_overseer": true}))).await;
        assert_eq!(status, 200, "{duty}");

        (assistant, conversation)
    }

    async fn posts(&self) -> Vec<Value> {
        let (status, posts) = self.server.user.json(self.server.user.get("/api/v1/swarm/posts")).await;
        assert_eq!(status, 200, "{posts}");

        posts.as_array().unwrap().clone()
    }

    async fn sent(&self, from: Uuid, to: Uuid, hours_ago: i32) {
        sqlx::query("insert into message_proposals (owner, conversation_id, target_id, message, reason, state, created_at, decided_at) select owner, $1, $2, 'The schema is ready', 'You asked', 'sent', now() - make_interval(hours => $3), now() - make_interval(hours => $3) from conversations where id = $1")
            .bind(from)
            .bind(to)
            .bind(hours_ago)
            .execute(&self.server.pool)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_slop_agent_reads_infrastructure_posts_on_the_swarm_board_only_once_the_groups_are_connected() {
    let swarm = swarm().await;
    let posted = swarm.call(swarm.infrastructure_chat, "swarm_post", json!({"text": "Rotated the willow certificates"})).await;
    assert_eq!(posted["isError"], false, "{posted}");
    swarm.call(swarm.slop_chat, "swarm_post", json!({"text": "Release notes drafted"})).await;

    let unconnected = text(&swarm.call(swarm.slop_chat, "swarm_read", json!({})).await);

    assert!(unconnected.contains("Release notes drafted"), "{unconnected}");
    assert!(!unconnected.contains("Rotated the willow certificates"), "{unconnected}");

    connect(&swarm.server, swarm.infrastructure, swarm.slop).await;
    let connected = text(&swarm.call(swarm.slop_chat, "swarm_read", json!({})).await);

    assert!(connected.contains("Rotated the willow certificates"), "{connected}");
}

#[tokio::test]
async fn a_message_a_messenger_holds_never_reaches_the_other_group_and_the_board_says_why() {
    let mut swarm = swarm().await;
    let (_, connection) = connect(&swarm.server, swarm.slop, swarm.infrastructure).await;
    let (messenger, messenger_chat) = swarm.assistant("Courier", swarm.slop, "/work/slop/courier").await;
    eprintln!("STEP set");
    let (status, set) = swarm.server.user.json(swarm.server.user.put(&format!("/api/v1/group-connections/{}/messenger", connection["id"].as_str().unwrap())).json(&json!({"assistant_id": messenger}))).await;
    assert_eq!(status, 200, "{set}");

    eprintln!("STEP send");
    let sent = swarm.call(swarm.slop_chat, "send_to_conversation", json!({"conversation": swarm.infrastructure_chat.to_string(), "message": "The atlas export is ready", "reason": "You asked for it"})).await;
    assert_eq!(sent["isError"], false, "{sent}");
    assert!(text(&sent).contains("Courier"), "{sent}");
    let message_id: Uuid = sqlx::query_scalar("select id from message_proposals where messenger_id = $1").bind(messenger).fetch_one(&swarm.server.pool).await.unwrap();

    eprintln!("STEP hold");
    let held = swarm.call(messenger_chat, "messenger_hold", json!({"message_id": message_id.to_string(), "reason": "It names a customer"})).await;

    assert_eq!(held["isError"], false, "{held}");
    let target_events = swarm.server.events(swarm.infrastructure_chat).await;
    assert!(!target_events.iter().any(|event| event.to_string().contains("The atlas export is ready")));
    assert!(queue(&swarm.server, swarm.infrastructure_chat).await.is_empty());
    let posts = swarm.posts().await;
    assert!(posts.iter().any(|post| post["text"] == "Held back a message from Plan the release to Fix billing export: It names a customer" && post["author_name"] == "Courier"), "{posts:?}");
    eprintln!("STEP pass");
    let passed_after_hold = swarm.call(messenger_chat, "messenger_pass", json!({"message_id": message_id.to_string()})).await;
    assert_eq!(passed_after_hold["isError"], true, "{passed_after_hold}");
}

#[tokio::test]
async fn a_swarm_agent_start_over_the_daily_cap_is_refused_and_starts_nothing() {
    let swarm = swarm().await;
    let (status, settings) = swarm.server.user.json(swarm.server.user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 1000}))).await;
    assert_eq!(status, 200, "{settings}");
    sqlx::query("insert into swarm_agents (conversation_id, owner, reason) select id, owner, 'Billing needs it' from conversations where id = $1").bind(swarm.infrastructure_chat).execute(&swarm.server.pool).await.unwrap();
    sqlx::query("insert into usage_turns (conversation_id, owner, node_id, agent, day, input_tokens) select id, owner, node_id, agent, (now() at time zone 'utc')::date, 1200 from conversations where id = $1").bind(swarm.infrastructure_chat).execute(&swarm.server.pool).await.unwrap();
    let before: i64 = sqlx::query_scalar("select count(*) from conversations").fetch_one(&swarm.server.pool).await.unwrap();

    let refused = swarm.call(swarm.slop_chat, "swarm_start_agent", json!({"title": "Triage atlas", "prompt": "Triage the atlas issues", "reason": "Issues are waiting"})).await;

    assert_eq!(refused["isError"], true, "{refused}");
    assert_eq!(text(&refused), "The swarm's daily token cap of 1,000 is used up (1,200 today). It resets at 00:00 UTC.");
    let after: i64 = sqlx::query_scalar("select count(*) from conversations").fetch_one(&swarm.server.pool).await.unwrap();
    assert_eq!(after, before);
}

#[tokio::test]
async fn the_swarm_graph_lists_agents_by_kind_edges_over_the_last_day_and_subagents_beside_their_parent() {
    let mut swarm = swarm().await;
    let (_, connection) = connect(&swarm.server, swarm.slop, swarm.infrastructure).await;
    let (messenger, _) = swarm.assistant("Courier", swarm.slop, "/work/slop/courier").await;
    let (overseer, _) = swarm.overseer().await;
    swarm.server.user.json(swarm.server.user.put(&format!("/api/v1/group-connections/{}/messenger", connection["id"].as_str().unwrap())).json(&json!({"assistant_id": messenger}))).await;
    swarm.sent(swarm.slop_chat, swarm.infrastructure_chat, 1).await;
    swarm.sent(swarm.infrastructure_chat, swarm.slop_chat, 2).await;
    swarm.sent(swarm.slop_chat, swarm.infrastructure_chat, 25).await;
    let subagent = swarm.server.create_conversation(swarm.link.id, None).await.id;
    sqlx::query("update conversations set managed_by = $2, status = 'done' where id = $1").bind(subagent).bind(swarm.slop_chat).execute(&swarm.server.pool).await.unwrap();

    let (status, graph) = swarm.server.user.json(swarm.server.user.get("/api/v1/swarm")).await;

    assert_eq!(status, 200, "{graph}");
    let agents = graph["agents"].as_array().unwrap();
    let agent = |id: Uuid| agents.iter().find(|agent| agent["id"] == json!(id)).unwrap_or_else(|| panic!("{id} is missing from {graph}"));
    assert_eq!(agent(overseer)["kind"], "overseer");
    assert_eq!(agent(messenger)["kind"], "messenger");
    assert_eq!(agent(messenger)["connection"], json!({"a_group": swarm.slop, "b_group": swarm.infrastructure}));
    assert_eq!(agent(swarm.slop_chat)["kind"], "agent");
    assert_eq!(agent(swarm.slop_chat)["group_id"], json!(swarm.slop));
    assert_eq!(agent(swarm.infrastructure_chat)["group_id"], json!(swarm.infrastructure));
    assert!(!agents.iter().any(|agent| agent["id"] == json!(subagent)), "{graph}");
    assert_eq!(graph["overseer_id"], json!(overseer));
    assert_eq!(graph["edges"].as_array().unwrap().len(), 1, "{graph}");
    assert_eq!(graph["edges"][0]["messages"], 2);
    let pair = [graph["edges"][0]["a"].clone(), graph["edges"][0]["b"].clone()];
    assert!(pair.contains(&json!(swarm.slop_chat)) && pair.contains(&json!(swarm.infrastructure_chat)), "{graph}");
    assert_eq!(graph["subagents"], json!([{"id": subagent, "parent_id": swarm.slop_chat, "title": "New conversation", "status": "done"}]));
    assert_eq!(graph["groups"].as_array().unwrap().len(), 2);
    assert_eq!(graph["cap"]["daily_tokens"], 5_000_000);
}

#[tokio::test]
async fn a_person_post_reaches_the_stream_and_only_the_overseer_may_stop_an_agent_it_did_not_start() {
    let mut swarm = swarm().await;
    let (_, overseer_chat) = swarm.overseer().await;
    let mut stream = swarm.server.user.stream().await;

    let (status, post) = swarm.server.user.json(swarm.server.user.post("/api/v1/swarm/posts").json(&json!({"text": "Hold releases until Friday"}))).await;

    assert_eq!(status, 201, "{post}");
    assert_eq!(post["author_kind"], "person");
    let streamed = stream.until(|message| match message {
        StreamMessage::SwarmPost(post) => Some(post),
        _ => None,
    })
    .await;
    assert_eq!(streamed.text, "Hold releases until Friday");

    let refused = swarm.call(swarm.slop_chat, "swarm_stop_agent", json!({"conversation": swarm.infrastructure_chat.to_string()})).await;
    assert_eq!(refused["isError"], true, "{refused}");

    let stopped = swarm.call(overseer_chat, "swarm_stop_agent", json!({"conversation": swarm.infrastructure_chat.to_string()})).await;

    assert_eq!(stopped["isError"], false, "{stopped}");
    let target = swarm.infrastructure_chat;
    next_matching(&mut swarm.link, |message| matches!(message, ControlToNode::Cancel { conversation_id } if *conversation_id == target).then_some(())).await;
    let posts = swarm.posts().await;
    assert!(posts.iter().any(|post| post["text"] == "Stopped Fix billing export." && post["author_name"] == "Overseer"), "{posts:?}");
}
