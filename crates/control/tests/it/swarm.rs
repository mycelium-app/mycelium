use crate::chats::{add_openai, fake_openai};
use crate::common::{NodeLink, Server, call_tool, eventually, next_matching, serve};
use crate::continue_elsewhere::report_accounts;
use crate::group_connections::{connect, group, queue, text, working_conversation};
use crate::swarm_usage::account;
use crate::team;
use chrono::{DateTime, Utc};
use mycelium_proto::conversation::{AgentId, LoginInfo};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use mycelium_proto::stream::StreamMessage;
use serde_json::{Value, json};
use uuid::Uuid;

const CAP_REFUSAL: &str = "The swarm's daily token cap of 1,000 is used up (1,200 today). It resets at 00:00 UTC.";
const INFRASTRUCTURE_OFF: &str = "The Swarm is off for Infrastructure. Turn it on in Settings, Swarm.";

pub struct Swarm {
    pub server: Server,
    pub link: NodeLink,
    pub slop: Uuid,
    pub infrastructure: Uuid,
    pub slop_chat: Uuid,
    pub infrastructure_chat: Uuid,
}

async fn swarm() -> Swarm {
    swarm_on(Server::start().await).await
}

pub async fn swarm_on(server: Server) -> Swarm {
    let mut link = server.online_node("willow").await;
    let slop = group(&server, "Slop", "/work/slop").await;
    let infrastructure = group(&server, "Infrastructure", "/work/infrastructure").await;
    let slop_chat = working_conversation(&server, &mut link, "Plan the release", "/work/slop/app").await;
    let infrastructure_chat = working_conversation(&server, &mut link, "Fix billing export", "/work/infrastructure/app").await;

    let swarm = Swarm { server, link, slop, infrastructure, slop_chat, infrastructure_chat };
    swarm.enable(&[slop, infrastructure]).await;

    swarm
}

async fn enable_groups(server: &Server, groups: &[Uuid]) -> Value {
    let (status, settings) = server.user.json(server.user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 5_000_000, "enabled_groups": groups}))).await;
    assert_eq!(status, 200, "{settings}");

    settings
}

async fn hand_to_a_manager(server: &Server, node: Uuid, agents: &[Uuid]) {
    let manager = server.create_conversation(node, None).await.id;
    sqlx::query("update conversations set managed_by = $2 where id = any($1)").bind(agents).bind(manager).execute(&server.pool).await.unwrap();
}

impl Swarm {
    pub async fn enable(&self, groups: &[Uuid]) -> Value {
        enable_groups(&self.server, groups).await
    }

    pub async fn call(&self, conversation: Uuid, tool: &str, arguments: Value) -> Value {
        call_tool(&self.server, &self.link.token, conversation, tool, arguments).await
    }

    pub async fn assistant(&mut self, name: &str, group: Uuid, folder: &str) -> (Uuid, Uuid) {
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

    pub async fn overseer(&mut self, name: &str) -> (Uuid, Uuid) {
        let (assistant, conversation) = self.assistant(name, self.slop, "/work/slop/overseer").await;
        let (status, duty) = self.server.user.json(self.server.user.put(&format!("/api/v1/assistants/{assistant}/duty")).json(&json!({"text": "Keep the swarm running", "swarm_overseer": true}))).await;
        assert_eq!(status, 200, "{duty}");

        (assistant, conversation)
    }

    pub async fn graph(&self) -> Value {
        let (status, graph) = self.server.user.json(self.server.user.get("/api/v1/swarm")).await;
        assert_eq!(status, 200, "{graph}");

        graph
    }

    pub async fn both_managed(&self) {
        hand_to_a_manager(&self.server, self.link.id, &[self.slop_chat, self.infrastructure_chat]).await;
    }

    pub async fn managed(&self) -> Uuid {
        let managed = self.server.create_conversation(self.link.id, None).await.id;
        sqlx::query("update conversations set managed_by = $2, status = 'done', cwd = '/work/slop/app' where id = $1").bind(managed).bind(self.slop_chat).execute(&self.server.pool).await.unwrap();

        managed
    }

    pub async fn messenger(&mut self) -> (Uuid, Uuid) {
        let (_, connection) = connect(&self.server, self.slop, self.infrastructure).await;
        let (messenger, messenger_chat) = self.assistant("Courier", self.slop, "/work/slop/courier").await;
        let (status, set) = self.server.user.json(self.server.user.put(&format!("/api/v1/group-connections/{}/messenger", connection["id"].as_str().unwrap())).json(&json!({"assistant_id": messenger}))).await;
        assert_eq!(status, 200, "{set}");

        (messenger, messenger_chat)
    }

    async fn swarm_agent(&mut self, title: &str) -> Uuid {
        let agent = working_conversation(&self.server, &mut self.link, title, "/work/slop/app").await;
        sqlx::query("update conversations set managed_by = $2 where id = $1").bind(agent).bind(self.slop_chat).execute(&self.server.pool).await.unwrap();

        agent
    }

    pub async fn starts(&mut self, starter: Uuid, title: &str) -> Uuid {
        let started = self.call(starter, "swarm_start_agent", json!({"title": title, "prompt": "Triage the atlas issues", "reason": "Issues are waiting"})).await;
        assert_eq!(started["isError"], false, "{started}");
        next_matching(&mut self.link, |message| matches!(message, ControlToNode::StartSession { .. }).then_some(())).await;

        sqlx::query_scalar("select s.conversation_id from swarm_agents s join conversations c on c.id = s.conversation_id where s.started_by_conversation = $1 and c.title = $2").bind(starter).bind(title).fetch_one(&self.server.pool).await.unwrap()
    }

    async fn spend(&self, tokens: i64, cap: i64) {
        let (status, settings) = self.server.user.json(self.server.user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": cap}))).await;
        assert_eq!(status, 200, "{settings}");
        sqlx::query("insert into swarm_agents (conversation_id, owner, reason) select id, owner, 'Billing needs it' from conversations where id = $1").bind(self.infrastructure_chat).execute(&self.server.pool).await.unwrap();
        sqlx::query("insert into usage_turns (conversation_id, owner, node_id, agent, day, input_tokens) select id, owner, node_id, agent, (now() at time zone 'utc')::date, $2 from conversations where id = $1").bind(self.infrastructure_chat).bind(tokens).execute(&self.server.pool).await.unwrap();
    }

    async fn cards(&self) -> Vec<Value> {
        let (_, cards) = self.server.user.json(self.server.user.get("/api/v1/start-proposals")).await;

        cards.as_array().unwrap().clone()
    }

    async fn texts(&self) -> Vec<String> {
        self.posts().await.iter().map(|post| post["text"].as_str().unwrap().to_string()).collect()
    }

    async fn send_across(&self, message: &str) -> Uuid {
        let sent = self.call(self.slop_chat, "send_to_conversation", json!({"conversation": self.infrastructure_chat.to_string(), "message": message, "reason": "You asked for it"})).await;
        assert_eq!(sent["isError"], false, "{sent}");
        assert!(text(&sent).contains("Courier"), "{sent}");

        sqlx::query_scalar("select id from message_proposals where message = $1").bind(message).fetch_one(&self.server.pool).await.unwrap()
    }

    async fn message_cards(&self) -> Value {
        let (status, cards) = self.server.user.json(self.server.user.get("/api/v1/message-proposals")).await;
        assert_eq!(status, 200, "{cards}");

        cards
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
    let (_, messenger_chat) = swarm.messenger().await;
    let message_id = swarm.send_across("The atlas export is ready").await;
    let vetting = queue(&swarm.server, messenger_chat).await;
    assert!(vetting.iter().any(|prompt| prompt.to_string().contains(&message_id.to_string()) && prompt.to_string().contains("The atlas export is ready")), "{vetting:?}");
    assert_eq!(swarm.message_cards().await, json!([]));

    let held = swarm.call(messenger_chat, "messenger_hold", json!({"message_id": message_id.to_string(), "reason": "It names a customer"})).await;

    assert_eq!(held["isError"], false, "{held}");
    let target_events = swarm.server.events(swarm.infrastructure_chat).await;
    assert!(!target_events.iter().any(|event| event.to_string().contains("The atlas export is ready")));
    assert!(queue(&swarm.server, swarm.infrastructure_chat).await.is_empty());
    assert_eq!(swarm.message_cards().await, json!([]));
    let told = queue(&swarm.server, swarm.slop_chat).await;
    assert!(told.iter().any(|prompt| prompt.to_string().contains("Courier held back your message to Fix billing export, so it was not delivered: It names a customer")), "{told:?}");
    let posts = swarm.posts().await;
    assert!(posts.iter().any(|post| post["text"] == "Held back a message from Plan the release to Fix billing export: It names a customer" && post["author_name"] == "Courier"), "{posts:?}");
    let passed_after_hold = swarm.call(messenger_chat, "messenger_pass", json!({"message_id": message_id.to_string()})).await;
    assert_eq!(passed_after_hold["isError"], true, "{passed_after_hold}");
}

#[tokio::test]
async fn a_swarm_agent_start_over_the_daily_cap_is_refused_and_starts_nothing() {
    let swarm = swarm().await;
    swarm.spend(1200, 1000).await;
    let before: i64 = sqlx::query_scalar("select count(*) from conversations").fetch_one(&swarm.server.pool).await.unwrap();

    let refused = swarm.call(swarm.slop_chat, "swarm_start_agent", json!({"title": "Triage atlas", "prompt": "Triage the atlas issues", "reason": "Issues are waiting"})).await;

    assert_eq!(refused["isError"], true, "{refused}");
    assert_eq!(text(&refused), CAP_REFUSAL);
    let after: i64 = sqlx::query_scalar("select count(*) from conversations").fetch_one(&swarm.server.pool).await.unwrap();
    assert_eq!(after, before);
}

#[tokio::test]
async fn the_swarm_graph_lists_agents_by_kind_edges_over_the_last_day_and_workflow_steps_beside_their_parent() {
    let mut swarm = swarm().await;
    swarm.both_managed().await;
    let (messenger, _) = swarm.messenger().await;
    let (overseer, _) = swarm.overseer("Overseer").await;
    swarm.sent(swarm.slop_chat, swarm.infrastructure_chat, 1).await;
    swarm.sent(swarm.infrastructure_chat, swarm.slop_chat, 2).await;
    swarm.sent(swarm.slop_chat, swarm.infrastructure_chat, 25).await;
    let subagent = swarm.server.create_conversation(swarm.link.id, None).await.id;
    sqlx::query("insert into workflows (id, owner, conversation_id, title, status, plan, steps) select $2, owner, $1, 'Survey atlas', 'running', '{}', jsonb_build_array(jsonb_build_object('conversation_id', $3::uuid)) from conversations where id = $1")
        .bind(swarm.slop_chat)
        .bind(Uuid::new_v4())
        .bind(subagent)
        .execute(&swarm.server.pool)
        .await
        .unwrap();
    sqlx::query("update conversations set status = 'working' where id = $1").bind(subagent).execute(&swarm.server.pool).await.unwrap();

    let graph = swarm.graph().await;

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
    assert_eq!(graph["subagents"], json!([{"id": subagent, "parent_id": swarm.slop_chat, "title": "New conversation", "status": "working"}]));
    assert_eq!(graph["groups"].as_array().unwrap().len(), 2);
    assert_eq!(graph["cap"]["daily_tokens"], 5_000_000);
}

#[tokio::test]
async fn a_normal_chat_is_not_on_the_graph_while_it_waits_or_works_or_once_it_has_messaged_an_agent() {
    let mut swarm = swarm().await;
    let scout = swarm.swarm_agent("Atlas scout").await;
    let messaged = swarm.server.create_conversation(swarm.link.id, None).await.id;
    sqlx::query("update conversations set status = 'done', cwd = '/work/slop/app' where id = $1").bind(messaged).execute(&swarm.server.pool).await.unwrap();
    sqlx::query("update conversations set status = 'input' where id = $1").bind(swarm.slop_chat).execute(&swarm.server.pool).await.unwrap();
    swarm.sent(messaged, scout, 1).await;

    let graph = swarm.graph().await;

    let shown: Vec<(&Value, &Value)> = graph["agents"].as_array().unwrap().iter().map(|agent| (&agent["id"], &agent["manager_id"])).collect();
    assert_eq!(shown, [(&json!(scout), &Value::Null)], "{graph}");
    assert_eq!(graph["edges"], json!([]), "{graph}");
}

#[tokio::test]
async fn every_agent_the_swarm_usage_lists_is_on_the_graph_and_in_the_history() {
    let mut swarm = swarm().await;
    let (_, overseer_chat) = swarm.overseer("Overseer").await;
    let triage = swarm.starts(overseer_chat, "Triage atlas").await;
    let started = swarm.call(overseer_chat, "start_subagent", json!({"step": {"title": "Clean up willow", "prompt": "Free some disk space", "agent": "claude", "node": "willow", "cwd": "/work/slop/app", "reason": "The disk is nearly full"}})).await;
    assert_eq!(started["isError"], false, "{started}");
    let pool = swarm.server.pool.clone();
    let housekeeper: Uuid = eventually("the subagent to join the swarm", || async { sqlx::query_scalar("select s.conversation_id from swarm_agents s join conversations c on c.id = s.conversation_id where c.title = 'Clean up willow'").fetch_optional(&pool).await.unwrap() }).await;
    let step_on_duty = swarm.server.create_conversation(swarm.link.id, None).await.id;
    sqlx::query("update conversations set cwd = '/work/slop/app' where id = $1").bind(step_on_duty).execute(&pool).await.unwrap();
    sqlx::query("insert into workflows (id, owner, conversation_id, title, status, plan, steps) select $2, owner, $1, 'Survey atlas', 'running', '{}', jsonb_build_array(jsonb_build_object('conversation_id', $3::uuid)) from conversations where id = $1")
        .bind(overseer_chat)
        .bind(Uuid::new_v4())
        .bind(step_on_duty)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("insert into duties (conversation_id, owner, text, branch_prefix) select id, owner, 'Watch the disks', 'team/' from conversations where id = $1").bind(step_on_duty).execute(&pool).await.unwrap();
    hand_to_a_manager(&swarm.server, swarm.link.id, &[swarm.infrastructure_chat]).await;
    swarm.enable(&[swarm.slop]).await;

    let (_, usage) = swarm.server.user.json(swarm.server.user.get("/api/v1/swarm/usage")).await;
    let graph = swarm.graph().await;
    let (_, history) = swarm.server.user.json(swarm.server.user.get("/api/v1/swarm/history")).await;

    let conversations = |rows: &Value| rows.as_array().unwrap().iter().map(|row| row["conversation_id"].as_str().unwrap().to_string()).collect::<std::collections::BTreeSet<_>>();
    let expected: std::collections::BTreeSet<String> = [overseer_chat, triage, housekeeper, step_on_duty].map(|id| id.to_string()).into();
    assert_eq!(conversations(&graph["agents"]), expected, "{graph}");
    assert_eq!(conversations(&usage["rows"]), expected, "{usage}");
    assert_eq!(conversations(&history["agents"]), expected, "{history}");
    assert_eq!(graph["subagents"], json!([]), "{graph}");
}

#[tokio::test]
async fn an_edge_names_the_sender_and_time_of_its_three_latest_messages_in_either_direction() {
    let swarm = swarm().await;
    swarm.both_managed().await;
    swarm.sent(swarm.slop_chat, swarm.infrastructure_chat, 1).await;
    swarm.sent(swarm.infrastructure_chat, swarm.slop_chat, 2).await;
    swarm.sent(swarm.slop_chat, swarm.infrastructure_chat, 3).await;
    swarm.sent(swarm.infrastructure_chat, swarm.slop_chat, 4).await;
    swarm.sent(swarm.slop_chat, swarm.infrastructure_chat, 0).await;

    let edge = swarm.graph().await["edges"][0].clone();

    let latest = edge["latest"].as_array().unwrap();
    let senders: Vec<Value> = latest.iter().map(|message| message["from"].clone()).collect();
    assert_eq!(senders, [json!(swarm.slop_chat), json!(swarm.slop_chat), json!(swarm.infrastructure_chat)], "{edge}");
    let times: Vec<chrono::DateTime<chrono::Utc>> = latest.iter().map(|message| message["at"].as_str().unwrap().parse().unwrap()).collect();
    assert!(times.is_sorted_by(|newer, older| newer > older), "{edge}");
    assert_eq!(edge["messages"], 5);
    assert!(edge["today"].as_u64().is_some_and(|today| (1..=5).contains(&today)), "{edge}");
}

#[tokio::test]
async fn a_person_post_reaches_the_stream_and_only_the_overseer_may_stop_an_agent_it_did_not_start() {
    let mut swarm = swarm().await;
    let (_, overseer_chat) = swarm.overseer("Overseer").await;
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

#[tokio::test]
async fn a_managed_conversation_is_a_swarm_agent_until_it_is_flagged_or_the_person_writes_in_it() {
    let swarm = swarm().await;
    swarm.both_managed().await;
    let (flagged, written) = (swarm.managed().await, swarm.managed().await);
    let listed = |graph: &Value, id: Uuid| graph["agents"].as_array().unwrap().iter().find(|agent| agent["id"] == json!(id)).cloned();

    let before = swarm.graph().await;

    for id in [flagged, written] {
        let agent = listed(&before, id).unwrap_or_else(|| panic!("{id} is missing from {before}"));
        assert_eq!((agent["kind"].clone(), agent["manager_id"].clone(), agent["status"].clone()), (json!("agent"), json!(swarm.slop_chat), json!("idle")));
    }

    let flag = swarm.call(swarm.slop_chat, "flag_for_person", json!({"conversation": flagged.to_string(), "reason": "Choose the export format"})).await;
    assert_eq!(flag["isError"], false, "{flag}");
    let mut stream = swarm.server.user.stream().await;
    let (status, sent) = swarm.server.user.json(swarm.server.user.post(&format!("/api/v1/conversations/{written}/prompt")).json(&json!({"text": "Use CSV"}))).await;
    assert_eq!(status, 204, "{sent}");
    stream.until(|message| matches!(message, StreamMessage::SwarmChanged).then_some(())).await;

    let after = swarm.graph().await;
    assert_eq!((listed(&after, flagged), listed(&after, written)), (None, None), "{after}");
}

#[tokio::test]
async fn a_message_a_messenger_passes_is_delivered_and_the_board_records_it_with_the_note() {
    let mut swarm = swarm().await;
    let (_, messenger_chat) = swarm.messenger().await;
    let message_id = swarm.send_across("The atlas export is ready").await;
    let second = swarm.send_across("The orion export is ready").await;
    assert!(queue(&swarm.server, swarm.infrastructure_chat).await.is_empty());

    let refused = swarm.call(swarm.slop_chat, "messenger_pass", json!({"message_id": message_id.to_string()})).await;
    assert_eq!(refused["isError"], true, "{refused}");
    let passed = swarm.call(messenger_chat, "messenger_pass", json!({"message_id": message_id.to_string(), "note": "No customer data in it."})).await;
    assert_eq!(passed["isError"], false, "{passed}");

    let waiting = queue(&swarm.server, swarm.infrastructure_chat).await;
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert!(waiting[0].to_string().contains("The atlas export is ready"), "{waiting:?}");
    let posts = swarm.posts().await;
    assert_eq!(posts[0]["text"], "Passed on \"The atlas export is ready\" from Plan the release to Fix billing export. No customer data in it.");
    let also_passed = swarm.call(messenger_chat, "messenger_pass", json!({"message_id": second.to_string()})).await;
    assert_eq!(also_passed["isError"], false, "{also_passed}");
}

#[tokio::test]
async fn a_message_the_messenger_sends_itself_is_delivered_without_vetting() {
    let mut swarm = swarm().await;
    let (_, messenger_chat) = swarm.messenger().await;

    let sent = swarm.call(messenger_chat, "send_to_conversation", json!({"conversation": swarm.infrastructure_chat.to_string(), "message": "The willow notes are ready", "reason": "You asked for them"})).await;

    assert_eq!(sent["isError"], false, "{sent}");
    assert!(!text(&sent).contains("Handed to"), "{sent}");
    let waiting = queue(&swarm.server, swarm.infrastructure_chat).await;
    assert!(waiting.iter().any(|prompt| prompt.to_string().contains("The willow notes are ready")), "{waiting:?}");
    assert!(queue(&swarm.server, messenger_chat).await.is_empty());
}

#[tokio::test]
async fn a_verdict_too_long_for_the_board_is_refused_and_the_message_still_waits_for_the_messenger() {
    let mut swarm = swarm().await;
    let (_, messenger_chat) = swarm.messenger().await;
    let message_id = swarm.send_across("The atlas export is ready").await;
    let long = "a".repeat(4000);

    let passed = swarm.call(messenger_chat, "messenger_pass", json!({"message_id": message_id.to_string(), "note": long})).await;
    let held = swarm.call(messenger_chat, "messenger_hold", json!({"message_id": message_id.to_string(), "reason": long})).await;

    assert_eq!((&passed["isError"], &held["isError"]), (&json!(true), &json!(true)), "{passed} {held}");
    assert!(queue(&swarm.server, swarm.infrastructure_chat).await.is_empty());
    let held_again = swarm.call(messenger_chat, "messenger_hold", json!({"message_id": message_id.to_string(), "reason": "It names a customer"})).await;
    assert_eq!(held_again["isError"], false, "{held_again}");
}

#[tokio::test]
async fn a_swarm_agent_starts_an_agent_without_a_card_and_that_agent_starts_another() {
    let mut swarm = swarm().await;
    let scout = swarm.swarm_agent("Atlas scout").await;

    let child = swarm.starts(scout, "Triage atlas").await;
    let grandchild = swarm.starts(child, "Fix atlas import").await;

    assert_eq!(swarm.cards().await, Vec::<Value>::new());
    let graph = swarm.graph().await;
    let agents = graph["agents"].as_array().unwrap();

    for (id, starter) in [(child, scout), (grandchild, child)] {
        let agent = agents.iter().find(|agent| agent["id"] == json!(id)).unwrap_or_else(|| panic!("{id} is missing from {graph}"));
        assert_eq!((agent["manager_id"].clone(), agent["group_id"].clone()), (json!(starter), json!(swarm.slop)), "{graph}");
        let pair = [json!(id.min(starter)), json!(id.max(starter))];
        assert!(graph["edges"].as_array().unwrap().iter().any(|edge| [edge["a"].clone(), edge["b"].clone()] == pair), "{graph}");
    }

    let posts = swarm.texts().await;
    assert_eq!(posts, ["Triage atlas started Fix atlas import: Issues are waiting", "Atlas scout started Triage atlas: Issues are waiting"]);
}

#[tokio::test]
async fn a_subagent_a_swarm_agent_starts_begins_without_a_card_and_joins_the_swarm() {
    let mut swarm = swarm().await;
    let scout = swarm.swarm_agent("Atlas scout").await;

    let started = swarm.call(scout, "start_subagent", json!({"step": {"title": "Review the schema", "prompt": "Read the schema", "agent": "claude", "cwd": "/work/slop/app", "reason": "The import depends on it"}})).await;

    assert_eq!(started["isError"], false, "{started}");
    let pool = swarm.server.pool.clone();
    let agent: Uuid = eventually("the subagent to join the swarm", || async { sqlx::query_scalar("select conversation_id from swarm_agents where started_by_conversation = $1").bind(scout).fetch_optional(&pool).await.unwrap() }).await;
    eventually("the start to be on the board", || async { (swarm.texts().await == ["Atlas scout started Review the schema: The import depends on it"]).then_some(()) }).await;
    let graph = swarm.graph().await;
    assert!(graph["agents"].as_array().unwrap().iter().any(|shown| shown["id"] == json!(agent) && shown["manager_id"] == json!(scout)), "{graph}");
    assert_eq!(graph["subagents"], json!([]));
    assert_eq!(swarm.cards().await, Vec::<Value>::new());
}

#[tokio::test]
async fn a_swarm_agent_is_refused_a_start_over_the_budget_by_every_start_tool_and_the_board_says_so() {
    let mut swarm = swarm().await;
    let scout = swarm.swarm_agent("Atlas scout").await;
    swarm.spend(1200, 1000).await;
    let conversations = || async { sqlx::query_scalar::<_, i64>("select count(*) from conversations").fetch_one(&swarm.server.pool).await.unwrap() };
    let before = conversations().await;

    let calls = [
        ("swarm_start_agent", json!({"title": "Triage atlas", "prompt": "Triage the atlas issues", "reason": "Issues are waiting"})),
        ("start_subagent", json!({"step": {"title": "Triage atlas", "prompt": "Triage the atlas issues", "agent": "claude", "cwd": "/work/slop/app"}})),
        ("start_conversation", json!({"group": "Slop", "node": "willow", "folder": "/work/slop/app", "title": "Triage atlas", "prompt": "Triage the atlas issues", "reason": "Issues are waiting"})),
    ];

    for (tool, arguments) in calls {
        let refused = swarm.call(scout, tool, arguments).await;
        assert_eq!((refused["isError"].clone(), text(&refused).as_str()), (json!(true), CAP_REFUSAL), "{tool}: {refused}");
    }

    assert_eq!(conversations().await, before);
    assert_eq!(swarm.texts().await, vec![format!("Could not start Triage atlas: {CAP_REFUSAL}"); 3]);
}

#[tokio::test]
async fn stopping_an_agent_stops_what_it_started_and_what_those_started_but_not_one_the_person_took_over() {
    let mut swarm = swarm().await;
    let scout = swarm.swarm_agent("Atlas scout").await;
    let child = swarm.starts(scout, "Triage atlas").await;
    let grandchild = swarm.starts(child, "Fix atlas import").await;
    let taken = swarm.starts(scout, "Draft the notes").await;
    let (status, _) = swarm.server.user.json(swarm.server.user.patch(&format!("/api/v1/conversations/{taken}")).json(&json!({"take_over": true}))).await;
    assert_eq!(status, 200);

    let refused = swarm.call(child, "swarm_stop_agent", json!({"conversation": scout.to_string()})).await;
    assert_eq!(refused["isError"], true, "{refused}");
    let (status, stopped) = swarm.server.user.json(swarm.server.user.post(&format!("/api/v1/swarm/agents/{scout}/stop"))).await;

    assert_eq!(status, 204, "{stopped}");
    let mut cancelled = Vec::new();

    for _ in 0..3 {
        cancelled.push(next_matching(&mut swarm.link, |message| match message {
            ControlToNode::Cancel { conversation_id } => Some(*conversation_id),
            _ => None,
        })
        .await);
    }

    assert_eq!(cancelled, [scout, child, grandchild]);
    assert_eq!(swarm.texts().await[..3], ["Stopped Fix atlas import.", "Stopped Triage atlas.", "Stopped Atlas scout."]);
}

#[tokio::test]
async fn an_agent_may_stop_an_agent_it_started() {
    let mut swarm = swarm().await;
    let scout = swarm.swarm_agent("Atlas scout").await;
    let child = swarm.starts(scout, "Triage atlas").await;

    let stopped = swarm.call(scout, "swarm_stop_agent", json!({"conversation": child.to_string()})).await;

    assert_eq!(stopped["isError"], false, "{stopped}");
    assert_eq!(swarm.texts().await[0], "Stopped Triage atlas.");
}

#[tokio::test]
async fn a_start_from_a_conversation_the_person_works_in_waits_on_a_card_and_joins_the_swarm_once_approved() {
    let swarm = swarm().await;

    let subagent = swarm.call(swarm.slop_chat, "start_subagent", json!({"step": {"title": "Review the schema", "prompt": "Read the schema", "agent": "claude", "cwd": "/work/slop/app"}})).await;
    let agent = swarm.call(swarm.slop_chat, "swarm_start_agent", json!({"title": "Triage atlas", "prompt": "Triage the atlas issues", "reason": "Issues are waiting"})).await;

    assert!(text(&subagent).contains("Waiting for the person to approve"), "{subagent}");
    assert!(text(&agent).contains("Waiting for the person to approve"), "{agent}");
    let cards = swarm.cards().await;
    assert_eq!(cards.iter().filter(|card| card["state"] == "proposed").count(), 2, "{cards:?}");
    assert!(swarm.texts().await.is_empty());

    let card = cards.iter().find(|card| card["title"] == "Triage atlas").unwrap();
    let (status, approved) = swarm.server.user.json(swarm.server.user.post(&format!("/api/v1/start-proposals/{}/approve", card["id"].as_str().unwrap()))).await;

    assert_eq!(status, 200, "{approved}");
    assert_eq!(swarm.texts().await, ["Plan the release started Triage atlas: Issues are waiting"]);
}

#[tokio::test]
async fn a_subagent_started_by_an_agent_shows_in_the_swarm_not_in_workspaces_and_its_starter_can_archive_it() {
    let mut swarm = swarm().await;
    swarm.call(swarm.slop_chat, "start_subagent", json!({"step": {"title": "Review the schema", "prompt": "Read the schema", "agent": "claude", "node": "willow", "cwd": "/work/slop/app"}})).await;
    let card = swarm.cards().await[0]["id"].as_str().unwrap().to_string();
    let (status, approved) = swarm.server.user.json(swarm.server.user.post(&format!("/api/v1/start-proposals/{card}/approve"))).await;
    assert_eq!(status, 200, "{approved}");

    let subagent = swarm.link.expect_start_session().await;

    eventually("the subagent to be managed by its starter", || async { (swarm.server.conversation(subagent).await["managed_by"] == json!(swarm.slop_chat)).then_some(()) }).await;
    let graph = swarm.graph().await;
    assert!(graph["agents"].as_array().unwrap().iter().any(|shown| shown["id"] == json!(subagent)) && !graph["agents"].as_array().unwrap().iter().any(|shown| shown["id"] == json!(swarm.slop_chat)), "{graph}");
    assert_eq!(graph["subagents"], json!([]));

    let archived = swarm.call(swarm.slop_chat, "archive_conversation", json!({"conversation": subagent.to_string()})).await;

    assert_eq!(archived["isError"], false, "{archived}");
    assert!(swarm.server.conversation(subagent).await["archived_at"].is_string());
}

#[tokio::test]
async fn a_swarm_agent_start_waits_while_the_usage_window_is_over_the_limit() {
    let mut swarm = swarm().await;
    team::report_windows(&mut swarm.link, 80.0, 10.0).await;
    swarm.link.barrier(swarm.slop_chat, 90).await;

    let refused = swarm.call(swarm.slop_chat, "swarm_start_agent", json!({"title": "Triage atlas", "prompt": "Triage the atlas issues", "reason": "Issues are waiting"})).await;

    assert_eq!(refused["isError"], true, "{refused}");
    assert!(text(&refused).contains("5-hour window at 80%"), "{refused}");
    let started: i64 = sqlx::query_scalar("select count(*) from swarm_agents").fetch_one(&swarm.server.pool).await.unwrap();
    assert_eq!(started, 0);
}

const TRIAGE_START: &str = r#"{"title": "Triage atlas", "prompt": "Triage the atlas issues", "reason": "Issues are waiting"}"#;

async fn two_claude_accounts(swarm: &mut Swarm, work: f64, backup: f64) -> String {
    report_accounts(&swarm.server, &mut swarm.link, vec![account(AgentId::Claude, "work@example.com", 1.0, 1.0)]).await;
    let accounts = vec![account(AgentId::Claude, "work@example.com", work, 10.0), account(AgentId::Claude, "backup@example.com", backup, 10.0)];
    let resets = accounts[0].windows[0].resets_at.unwrap().format("%-d %b %H:%M UTC").to_string();
    swarm.link.send(NodeToControl::Logins { logins: accounts }).await;
    eventually("both accounts", || async { (sqlx::query_scalar::<_, i64>("select count(*) from logins where agent = 'claude' and account in ('work@example.com', 'backup@example.com')").fetch_one(&swarm.server.pool).await.unwrap() == 2).then_some(()) }).await;

    resets
}

#[tokio::test]
async fn a_swarm_agent_starts_on_the_account_under_the_limit_while_another_is_over_it() {
    let mut swarm = swarm().await;
    let scout = swarm.swarm_agent("Atlas scout").await;
    two_claude_accounts(&mut swarm, 61.0, 24.0).await;

    let started = swarm.starts(scout, "Triage atlas").await;

    let started = swarm.server.conversation(started).await;
    assert_eq!((started["account"].clone(), started["routing"].clone()), (json!("backup@example.com"), json!("claude_any")), "{started}");
}

#[tokio::test]
async fn a_swarm_agent_started_from_the_any_model_list_also_takes_the_account_under_the_limit() {
    let mut swarm = swarm().await;
    let scout = swarm.swarm_agent("Atlas scout").await;
    let (status, saved) = swarm.server.user.json(swarm.server.user.put("/api/v1/agent-settings").json(&json!({"default_modes": {}, "any_model": [{"agent": "claude"}]}))).await;
    assert_eq!(status, 200, "{saved}");
    two_claude_accounts(&mut swarm, 61.0, 24.0).await;

    let started = swarm.starts(scout, "Triage atlas").await;

    let started = swarm.server.conversation(started).await;
    assert_eq!((started["account"].clone(), started["routing"].clone()), (json!("backup@example.com"), json!("any_model")), "{started}");
}

#[tokio::test]
async fn a_swarm_agent_start_with_every_account_over_the_limit_names_each_and_when_it_resets() {
    let mut swarm = swarm().await;
    let scout = swarm.swarm_agent("Atlas scout").await;
    let resets = two_claude_accounts(&mut swarm, 61.0, 75.0).await;

    let refused = swarm.call(scout, "swarm_start_agent", serde_json::from_str(TRIAGE_START).unwrap()).await;

    assert_eq!(refused["isError"], true, "{refused}");
    let refusal = text(&refused);
    assert!(refusal.contains(&format!("Claude 1: 5-hour window at 61%, over the swarm's limit of 50%, resets {resets}")), "{refusal}");
    assert!(refusal.contains(&format!("Claude 2: 5-hour window at 75%, over the swarm's limit of 50%, resets {resets}")), "{refusal}");
    let started: i64 = sqlx::query_scalar("select count(*) from swarm_agents").fetch_one(&swarm.server.pool).await.unwrap();
    assert_eq!(started, 0);
}

#[tokio::test]
async fn the_swarm_settings_change_the_overseers_window_limits_and_every_start_follows_them() {
    let mut swarm = swarm().await;
    let scout = swarm.swarm_agent("Atlas scout").await;
    assert_eq!(swarm.enable(&[swarm.slop]).await["five_hour_limit"], Value::Null);
    let (overseer, _) = swarm.overseer("Overseer").await;
    let settings = swarm.enable(&[swarm.slop]).await;
    assert_eq!((settings["five_hour_limit"].clone(), settings["weekly_limit"].clone()), (json!(50.0), json!(70.0)));
    two_claude_accounts(&mut swarm, 61.0, 75.0).await;

    let (status, saved) = swarm.server.user.json(swarm.server.user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 5_000_000, "five_hour_limit": 70, "weekly_limit": 90}))).await;

    assert_eq!(status, 200, "{saved}");
    assert_eq!((saved["five_hour_limit"].clone(), saved["weekly_limit"].clone()), (json!(70.0), json!(90.0)));
    let (_, duty) = swarm.server.user.json(swarm.server.user.get(&format!("/api/v1/assistants/{overseer}/duty"))).await;
    assert_eq!((duty["five_hour_limit"].clone(), duty["weekly_limit"].clone()), (json!(70.0), json!(90.0)));
    let started = swarm.starts(scout, "Triage atlas").await;
    assert_eq!(swarm.server.conversation(started).await["account"], "work@example.com");
}

#[tokio::test]
async fn a_window_limit_outside_1_to_100_percent_is_refused_and_changes_nothing() {
    let mut swarm = swarm().await;
    swarm.overseer("Overseer").await;

    let (status, refused) = swarm.server.user.json(swarm.server.user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 1_000, "weekly_limit": 101}))).await;

    assert_eq!((status, refused["error"].clone()), (400, json!("weekly_limit_invalid")), "{refused}");
    let (_, settings) = swarm.server.user.json(swarm.server.user.get("/api/v1/settings/swarm")).await;
    assert_eq!((settings["daily_token_cap"].clone(), settings["weekly_limit"].clone()), (json!(5_000_000), json!(70.0)));
}

#[tokio::test]
async fn a_conversation_that_names_no_account_reads_the_windows_of_the_nodes_own_login() {
    let mut swarm = swarm().await;
    let added = LoginInfo { managed: true, ..account(AgentId::Claude, "backup@example.com", 75.0, 10.0) };
    let own = account(AgentId::Claude, "work@example.com", 24.0, 10.0);
    report_accounts(&swarm.server, &mut swarm.link, vec![added, own]).await;
    let goal = format!("/api/v1/conversations/{}/goal", swarm.slop_chat);
    let (status, set) = swarm.server.user.json(swarm.server.user.put(&goal).json(&json!({"text": "Plan the release"}))).await;
    assert_eq!(status, 200, "{set}");

    let (_, shown) = swarm.server.user.json(swarm.server.user.get(&goal)).await;

    assert_eq!(shown["five_hour_used"].as_f64(), Some(24.0), "{shown}");
}

#[tokio::test]
async fn the_overseer_is_set_up_once_and_naming_another_moves_the_role() {
    let mut swarm = swarm().await;

    let (status, overseer) = swarm.server.user.json(swarm.server.user.post("/api/v1/swarm/overseer")).await;
    let (again, _) = swarm.server.user.json(swarm.server.user.post("/api/v1/swarm/overseer")).await;

    assert_eq!((status, again), (201, 409), "{overseer}");
    assert_eq!(overseer["name"], "Overseer");
    assert_eq!(swarm.graph().await["overseer_id"], overseer["id"]);
    let (_, duty) = swarm.server.user.json(swarm.server.user.get(&format!("/api/v1/assistants/{}/duty", overseer["id"].as_str().unwrap()))).await;
    assert_eq!((duty["swarm_overseer"].clone(), duty["daily_token_cap"].clone()), (json!(true), json!(3_000_000)));

    let (successor, _) = swarm.overseer("Steward").await;

    assert_eq!(swarm.graph().await["overseer_id"], json!(successor));
}

#[tokio::test]
async fn a_round_starts_with_the_board_and_the_overseer_also_gets_the_graph() {
    let server = team::fast_server().await;
    let mut link = server.online_node_as("willow", "0.34.170").await;
    let slop = group(&server, "Slop", "/work/slop").await;
    let infrastructure = group(&server, "Infrastructure", "/work/infrastructure").await;
    let agent = team::team_agent(&server, &mut link).await;
    sqlx::query("update assistants set group_id = $2 where id = $1::uuid").bind(&agent.id).bind(slop).execute(&server.pool).await.unwrap();
    let (status, settings) = server.user.json(server.user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 5_000_000, "enabled_groups": [slop]}))).await;
    assert_eq!(status, 200, "{settings}");

    for (group_id, text) in [(slop, "Release notes drafted"), (infrastructure, "Rotated the willow certificates")] {
        let (status, post) = server.user.json(server.user.post("/api/v1/swarm/posts").json(&json!({"text": text, "group_id": group_id}))).await;
        assert_eq!(status, 201, "{post}");
    }

    team::put_duty(&server, &agent, json!({"text": "Prepare patches for open issues"})).await;
    let round = team::next_prompt(&mut link, agent.conversation).await;

    assert!(round.contains("Swarm board") && round.contains("Release notes drafted"), "{round}");
    assert!(!round.contains("Rotated the willow certificates") && !round.contains("The swarm:"), "{round}");

    team::end_turn(&server, &mut link, agent.conversation, "end_turn").await;
    team::put_duty(&server, &agent, json!({"text": "Keep the swarm running", "swarm_overseer": true})).await;
    server.user.json(server.user.post(&format!("/api/v1/assistants/{}/duty/run", agent.id))).await;
    let overseen = team::next_prompt(&mut link, agent.conversation).await;

    assert!(overseen.contains("The swarm:") && overseen.contains("Patch scout (overseer"), "{overseen}");
    assert!(overseen.contains("Rotated the willow certificates"), "{overseen}");
}

#[tokio::test]
async fn changing_a_messenger_the_cap_or_the_overseer_and_stopping_an_agent_are_streamed() {
    let mut swarm = swarm().await;
    let (_, connection) = connect(&swarm.server, swarm.slop, swarm.infrastructure).await;
    let (courier, _) = swarm.assistant("Courier", swarm.slop, "/work/slop/courier").await;
    let user = swarm.server.user.clone();
    let mut stream = user.stream().await;

    let (status, _) = user.json(user.put(&format!("/api/v1/group-connections/{}/messenger", connection["id"].as_str().unwrap())).json(&json!({"assistant_id": courier}))).await;
    assert_eq!(status, 200);
    stream.until(|message| matches!(message, StreamMessage::GroupConnection(connection) if connection.messenger_id == Some(courier)).then_some(())).await;
    stream.until(|message| matches!(message, StreamMessage::SwarmChanged).then_some(())).await;

    let (status, _) = user.json(user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 1000}))).await;
    assert_eq!(status, 200);
    stream.until(|message| matches!(message, StreamMessage::SwarmChanged).then_some(())).await;

    let (status, _) = user.json(user.post("/api/v1/swarm/overseer")).await;
    assert_eq!(status, 201);
    stream.until(|message| matches!(message, StreamMessage::SwarmChanged).then_some(())).await;

    let (status, _) = user.json(user.post(&format!("/api/v1/swarm/agents/{}/stop", swarm.infrastructure_chat))).await;
    assert_eq!(status, 204);
    let stopped = stream.until(|message| match message {
        StreamMessage::SwarmPost(post) => Some(post),
        _ => None,
    })
    .await;
    assert_eq!((stopped.text.as_str(), stopped.author_name.as_str()), ("Stopped Fix billing export.", "Overseer"));
}

pub fn noon() -> DateTime<Utc> {
    DateTime::from_timestamp(1_772_452_800, 0).unwrap()
}

async fn events_were(server: &Server, conversation: Uuid, seconds_ago: i64) {
    sqlx::query("update events set created_at = $2 where conversation_id = $1").bind(conversation).bind(noon() - chrono::Duration::seconds(seconds_ago)).execute(&server.pool).await.unwrap();
}

async fn swarm_agent_of(server: &Server, conversation: Uuid) -> Value {
    let (status, graph) = server.user.json(server.user.get("/api/v1/swarm")).await;
    assert_eq!(status, 200, "{graph}");

    graph["agents"].as_array().unwrap().iter().find(|agent| agent["conversation_id"] == json!(conversation)).unwrap().clone()
}

#[tokio::test]
async fn an_idle_agent_with_uncommitted_changes_shows_how_long_it_has_idled_and_what_is_left_on_its_branch() {
    let server = Server::start_with(|config| {
        config.clock = noon;
        config.scheduler_tick = std::time::Duration::from_millis(50);
    })
    .await;
    let mut link = server.online_node_as("willow", "0.34.170").await;
    let overseer = team::team_agent(&server, &mut link).await;
    let slop = group(&server, "Slop", "/work/slop").await;
    enable_groups(&server, &[slop]).await;
    let idle = server.create_conversation(link.id, Some("Triage the atlas issues")).await.id;
    next_matching(&mut link, |message| matches!(message, ControlToNode::StartSession { conversation_id, .. } if *conversation_id == idle).then_some(())).await;
    link.start_session(idle, "acp-2").await;
    team::next_prompt(&mut link, idle).await;
    sqlx::query("update conversations set title = 'Triage atlas', cwd = '/work/slop/app', managed_by = $2 where id = $1").bind(idle).bind(overseer.conversation).execute(&server.pool).await.unwrap();
    link.send(NodeToControl::WorkingCopy { conversation_id: idle, copy: json!({"branch": "triage-atlas", "head": "0123456789abcdef0123456789abcdef01234567", "changed_files": 3, "unmerged_commits": 2, "patch": "", "bundle": null, "ignored_files": []}) }).await;
    team::end_turn(&server, &mut link, idle, "end_turn").await;
    events_were(&server, idle, 600).await;

    let agent = swarm_agent_of(&server, idle).await;

    assert_eq!((&agent["idle_seconds"], &agent["uncommitted_files"], &agent["unmerged_commits"]), (&json!(600), &json!(3), &json!(2)), "{agent}");
    assert_eq!((&agent["silent_seconds"], &agent["running_command"]), (&Value::Null, &Value::Null), "{agent}");

    team::put_duty(&server, &overseer, json!({"text": "Keep the swarm running", "swarm_overseer": true})).await;
    let round = team::next_prompt(&mut link, overseer.conversation).await;

    let line = round.lines().find(|line| line.starts_with("- Triage atlas")).unwrap();
    assert!(line.ends_with("[idle for 600 s, uncommitted files: 3, unmerged commits: 2, no watch or wake-up]"), "{line}");

    let node = link.id;
    drop(link);
    eventually("the node to go offline", || async {
        let (_, nodes) = server.user.json(server.user.get("/api/v1/nodes")).await;

        nodes.as_array().unwrap().iter().any(|listed| listed["id"] == json!(node) && listed["online"] == false).then_some(())
    })
    .await;
    let offline = swarm_agent_of(&server, idle).await;

    assert_eq!((&offline["idle_seconds"], &offline["uncommitted_files"], &offline["unmerged_commits"]), (&json!(600), &Value::Null, &Value::Null), "{offline}");
}

#[tokio::test]
async fn a_running_turn_shows_how_long_it_has_been_silent_and_the_command_it_is_running() {
    let server = Server::start_with(|config| config.clock = noon).await;
    let mut link = server.online_node("willow").await;
    let slop = group(&server, "Slop", "/work/slop").await;
    enable_groups(&server, &[slop]).await;
    let running = working_conversation(&server, &mut link, "Fix billing export", "/work/slop/app").await;
    hand_to_a_manager(&server, link.id, &[running]).await;
    let updates = [
        json!({"sessionUpdate": "tool_call", "toolCallId": "first", "title": "git fetch", "kind": "execute", "status": "pending", "rawInput": {"command": "git fetch"}}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "first", "status": "completed"}),
        json!({"sessionUpdate": "tool_call", "toolCallId": "second", "title": "Terminal", "kind": "execute", "status": "pending", "rawInput": {}}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "second", "rawInput": {"command": "cargo nextest run"}}),
    ];

    for (seq, update) in (50..).zip(updates) {
        link.send(NodeToControl::AcpUpdate { conversation_id: running, seq, update: json!({"sessionId": "acp-1", "update": update}) }).await;
    }

    link.barrier(running, 60).await;
    events_were(&server, running, 1200).await;

    let agent = swarm_agent_of(&server, running).await;

    assert_eq!((&agent["silent_seconds"], &agent["running_command"]), (&json!(1200), &json!("cargo nextest run")), "{agent}");
    assert_eq!(agent["idle_seconds"], Value::Null, "{agent}");
}

#[tokio::test]
async fn a_new_group_is_off_in_the_swarm_until_the_person_turns_it_on() {
    let swarm = swarm().await;
    let orion = group(&swarm.server, "Orion", "/work/orion").await;
    let user = swarm.server.user.clone();

    let (status, before) = user.json(user.get("/api/v1/settings/swarm")).await;
    assert_eq!((status, before["enabled_groups"].clone()), (200, json!([swarm.slop, swarm.infrastructure])), "{before}");

    let mut stream = user.stream().await;
    let after = swarm.enable(&[swarm.slop, orion]).await;

    assert_eq!(after["enabled_groups"], json!([swarm.slop, orion]));
    assert_eq!(swarm.graph().await["enabled_groups"], json!([swarm.slop, orion]));
    stream.until(|message| matches!(message, StreamMessage::SwarmChanged).then_some(())).await;

    let (_, capped) = user.json(user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 1000}))).await;
    assert_eq!(capped["enabled_groups"], json!([swarm.slop, orion]));
}

#[tokio::test]
async fn a_group_that_is_off_is_absent_from_the_swarm_graph_and_the_overseer_snapshot() {
    let server = team::fast_server().await;
    let mut link = server.online_node_as("willow", "0.34.170").await;
    let slop = group(&server, "Slop", "/work/slop").await;
    let infrastructure = group(&server, "Infrastructure", "/work/infrastructure").await;
    let slop_chat = working_conversation(&server, &mut link, "Plan the release", "/work/slop/app").await;
    let infrastructure_chat = working_conversation(&server, &mut link, "Fix billing export", "/work/infrastructure/app").await;
    let overseer = team::team_agent(&server, &mut link).await;
    let swarm = Swarm { server, link, slop, infrastructure, slop_chat, infrastructure_chat };
    swarm.both_managed().await;
    swarm.sent(slop_chat, infrastructure_chat, 1).await;
    let subagent = swarm.server.create_conversation(swarm.link.id, None).await.id;
    sqlx::query("insert into workflows (id, owner, conversation_id, title, status, plan, steps) select $2, owner, $1, 'Survey atlas', 'running', '{}', jsonb_build_array(jsonb_build_object('conversation_id', $3::uuid)) from conversations where id = $1")
        .bind(infrastructure_chat)
        .bind(Uuid::new_v4())
        .bind(subagent)
        .execute(&swarm.server.pool)
        .await
        .unwrap();
    swarm.enable(&[slop]).await;

    let graph = swarm.graph().await;

    let ids: Vec<&Value> = graph["agents"].as_array().unwrap().iter().map(|agent| &agent["id"]).collect();
    assert!(ids.contains(&&json!(slop_chat)) && !ids.contains(&&json!(infrastructure_chat)), "{graph}");
    assert_eq!((graph["edges"].clone(), graph["subagents"].clone()), (json!([]), json!([])), "{graph}");
    let groups: Vec<&Value> = graph["groups"].as_array().unwrap().iter().map(|group| &group["id"]).collect();
    assert_eq!(groups, [&json!(slop)]);

    let Swarm { server, mut link, .. } = swarm;
    team::put_duty(&server, &overseer, json!({"text": "Keep the swarm running", "swarm_overseer": true})).await;
    let round = team::next_prompt(&mut link, overseer.conversation).await;

    assert!(round.contains("- Plan the release (agent"), "{round}");
    assert!(!round.contains("- Fix billing export (agent"), "{round}");
}

#[tokio::test]
async fn starting_an_agent_in_a_group_that_is_off_is_refused_by_every_start_tool_naming_the_group() {
    let mut swarm = swarm().await;
    let scout = swarm.swarm_agent("Atlas scout").await;
    connect(&swarm.server, swarm.slop, swarm.infrastructure).await;
    swarm.enable(&[swarm.slop]).await;
    let conversations = || async { sqlx::query_scalar::<_, i64>("select count(*) from conversations").fetch_one(&swarm.server.pool).await.unwrap() };
    let before = conversations().await;

    let calls = [
        (swarm.infrastructure_chat, "swarm_start_agent", json!({"title": "Triage atlas", "prompt": "Triage the atlas issues", "reason": "Issues are waiting"})),
        (scout, "start_subagent", json!({"step": {"title": "Triage atlas", "prompt": "Triage the atlas issues", "agent": "claude", "cwd": "/work/infrastructure/app"}})),
        (scout, "start_conversation", json!({"group": "Infrastructure", "node": "willow", "folder": "/work/infrastructure/app", "title": "Triage atlas", "prompt": "Triage the atlas issues", "reason": "Issues are waiting"})),
    ];

    for (starter, tool, arguments) in calls {
        let refused = swarm.call(starter, tool, arguments).await;
        assert_eq!((refused["isError"].clone(), text(&refused).as_str()), (json!(true), INFRASTRUCTURE_OFF), "{tool}: {refused}");
    }

    assert_eq!(conversations().await, before);
    assert_eq!(swarm.cards().await, Vec::<Value>::new());
}

#[tokio::test]
async fn a_subagent_the_overseer_starts_in_a_folder_without_a_group_takes_the_group_of_the_overseers_folder_and_is_on_the_graph() {
    let mut swarm = swarm().await;
    let (_, overseer_chat) = swarm.overseer("Overseer").await;

    let started = swarm.call(overseer_chat, "start_subagent", json!({"step": {"title": "Clean up willow", "prompt": "Free some disk space", "agent": "claude", "node": "willow", "cwd": "/srv/builds", "reason": "The disk is nearly full"}})).await;

    assert_eq!(started["isError"], false, "{started}");
    eventually("the subagent to be on the graph", || async {
        let graph = swarm.graph().await;

        graph["agents"].as_array().unwrap().iter().any(|agent| agent["name"].as_str().unwrap().starts_with("Clean up willow") && agent["group_id"] == json!(swarm.slop)).then_some(())
    })
    .await;
}

#[tokio::test]
async fn a_chat_model_subagent_the_overseer_starts_takes_the_group_of_the_overseers_folder_and_can_be_resumed() {
    let mut swarm = swarm().await;
    let (_, overseer_chat) = swarm.overseer("Overseer").await;
    let provider = add_openai(&swarm.server, &serve(fake_openai(None).0).await, None).await;

    let started = swarm.call(overseer_chat, "start_subagent", json!({"step": {"title": "Summarise the board", "prompt": "Sum up the last day", "provider_id": provider["id"], "model": "llama3.2", "reason": "The person asked for a summary"}})).await;

    assert_eq!(started["isError"], false, "{started}");
    let pool = swarm.server.pool.clone();
    let subagent: Uuid = eventually("the subagent to join the swarm", || async { sqlx::query_scalar("select conversation_id from swarm_agents where started_by_conversation = $1").bind(overseer_chat).fetch_optional(&pool).await.unwrap() }).await;
    eventually("the subagent to be on the graph", || async {
        let graph = swarm.graph().await;

        graph["agents"].as_array().unwrap().iter().any(|agent| agent["id"] == json!(subagent) && agent["group_id"] == json!(swarm.slop)).then_some(())
    })
    .await;
    eventually("the subagent to finish its turn", || async { (swarm.server.conversation(subagent).await["status"] == "review").then_some(()) }).await;

    let resumed = swarm.call(overseer_chat, "swarm_resume_agent", json!({"conversation": subagent.to_string(), "message": "Add yesterday as well", "reason": "Idle with work left"})).await;

    assert_eq!((resumed["isError"].clone(), text(&resumed).as_str()), (json!(false), "Resumed Summarise the board. The resume is on the swarm board."), "{resumed}");
}

#[tokio::test]
async fn an_agent_the_overseer_starts_with_no_group_to_put_it_in_is_refused_by_both_start_tools() {
    let mut swarm = swarm().await;
    let (_, overseer_chat) = swarm.overseer("Overseer").await;
    sqlx::query("update conversations set cwd = '/srv/overseer' where id = $1").bind(overseer_chat).execute(&swarm.server.pool).await.unwrap();
    let provider = add_openai(&swarm.server, &serve(fake_openai(None).0).await, None).await;
    let conversations = || async { sqlx::query_scalar::<_, i64>("select count(*) from conversations").fetch_one(&swarm.server.pool).await.unwrap() };
    let before = conversations().await;

    let calls = [
        ("swarm_start_agent", json!({"title": "Clean up willow", "prompt": "Free some disk space", "reason": "The disk is nearly full"})),
        ("start_subagent", json!({"step": {"title": "Clean up willow", "prompt": "Free some disk space", "agent": "claude", "node": "willow", "cwd": "/srv/builds", "reason": "The disk is nearly full"}})),
        ("start_subagent", json!({"step": {"title": "Summarise the board", "prompt": "Sum up the last day", "provider_id": provider["id"], "model": "llama3.2", "reason": "The person asked for a summary"}})),
    ];

    for (tool, arguments) in calls {
        let refused = swarm.call(overseer_chat, tool, arguments).await;
        assert_eq!((refused["isError"].clone(), text(&refused).as_str()), (json!(true), "Nothing was started. Name a project in a group the Swarm is on for."), "{tool}: {refused}");
    }

    assert_eq!(conversations().await, before);
}

const TRIAGE_WITHOUT_A_PROJECT: &str = r#"{"title": "Triage atlas", "prompt": "Triage the atlas issues", "reason": "Issues are waiting"}"#;

#[tokio::test]
async fn an_agent_a_grouped_chat_without_a_folder_starts_joins_its_group_in_a_private_folder_of_its_own_once_approved() {
    let swarm = swarm().await;
    let private = format!(".mycelium-assistants/{}", swarm.slop_chat);
    sqlx::query("update conversations set cwd = $2, chat_group_id = $3 where id = $1").bind(swarm.slop_chat).bind(&private).bind(swarm.slop).execute(&swarm.server.pool).await.unwrap();

    let proposed = swarm.call(swarm.slop_chat, "swarm_start_agent", serde_json::from_str(TRIAGE_WITHOUT_A_PROJECT).unwrap()).await;
    assert!(text(&proposed).contains("Waiting for the person to approve"), "{proposed}");
    let card = swarm.cards().await.remove(0);
    let (status, approved) = swarm.server.user.json(swarm.server.user.post(&format!("/api/v1/start-proposals/{}/approve", card["id"].as_str().unwrap())).json(&json!({}))).await;

    assert_eq!(status, 200, "{approved}");
    assert_eq!((card["target_group"].clone(), card["steps"][0]["folder"].clone()), (json!("Slop"), Value::Null), "{card}");
    let (started, folder, scratch): (Uuid, String, bool) = sqlx::query_as("select id, cwd, scratch from conversations where managed_by = $1").bind(swarm.slop_chat).fetch_one(&swarm.server.pool).await.unwrap();
    assert_eq!((folder, scratch), (format!(".mycelium-assistants/{started}"), true));
    let graph = swarm.graph().await;
    assert!(graph["agents"].as_array().unwrap().iter().any(|agent| agent["id"] == json!(started) && agent["group_id"] == json!(swarm.slop)), "{graph}");
}

#[tokio::test]
async fn an_assistants_own_chat_starts_an_agent_in_its_group_without_a_card_and_the_board_shows_it() {
    let mut swarm = swarm().await;
    let private = format!(".mycelium-assistants/{}", Uuid::new_v4());
    let (_, librarian) = swarm.assistant("Librarian", swarm.slop, &private).await;

    let started = swarm.starts(librarian, "Triage atlas").await;

    assert_eq!(swarm.cards().await, Vec::<Value>::new());
    assert_eq!(swarm.texts().await, ["Librarian started Triage atlas: Issues are waiting"]);
    let folder: String = sqlx::query_scalar("select cwd from conversations where id = $1").bind(started).fetch_one(&swarm.server.pool).await.unwrap();
    assert_eq!(folder, format!(".mycelium-assistants/{started}"));
    let graph = swarm.graph().await;
    assert!(graph["agents"].as_array().unwrap().iter().any(|agent| agent["id"] == json!(started) && agent["group_id"] == json!(swarm.slop)), "{graph}");
}

#[tokio::test]
async fn an_assistants_own_chat_still_needs_a_card_for_a_subagent_or_another_group_and_stays_under_the_token_cap() {
    let mut swarm = swarm().await;
    let (_, librarian) = swarm.assistant("Librarian", swarm.slop, "/work/slop/librarian").await;

    let calls = [
        ("start_subagent", json!({"step": {"title": "Review the schema", "prompt": "Read the schema", "agent": "claude", "node": "willow", "cwd": "/work/slop/app"}})),
        ("start_conversation", json!({"group": "Infrastructure", "node": "willow", "folder": "/work/infrastructure/app", "title": "Triage atlas", "prompt": "Triage the atlas issues", "reason": "Issues are waiting"})),
    ];

    for (tool, arguments) in calls {
        let proposed = swarm.call(librarian, tool, arguments).await;
        assert!(text(&proposed).contains("Waiting for the person to approve"), "{tool}: {proposed}");
    }

    swarm.spend(1200, 1000).await;
    let refused = swarm.call(librarian, "swarm_start_agent", serde_json::from_str(TRIAGE_WITHOUT_A_PROJECT).unwrap()).await;
    assert_eq!((refused["isError"].clone(), text(&refused).as_str()), (json!(true), CAP_REFUSAL), "{refused}");
}

#[tokio::test]
async fn an_agent_a_swarm_assistant_starts_at_once_without_a_project_never_works_in_the_assistants_private_folder() {
    let mut swarm = swarm().await;
    let private = format!(".mycelium-assistants/{}", Uuid::new_v4());
    let (_, librarian) = swarm.assistant("Librarian", swarm.slop, &private).await;
    hand_to_a_manager(&swarm.server, swarm.link.id, &[librarian]).await;

    let started = swarm.starts(librarian, "Triage atlas").await;

    let folder: String = sqlx::query_scalar("select cwd from conversations where id = $1").bind(started).fetch_one(&swarm.server.pool).await.unwrap();
    assert_eq!(folder, format!(".mycelium-assistants/{started}"));
}

#[tokio::test]
async fn an_assistant_working_in_another_groups_folder_must_name_a_project_of_its_own_group() {
    let mut swarm = swarm().await;
    let (_, librarian) = swarm.assistant("Librarian", swarm.slop, "/work/infrastructure/app").await;

    let refused = swarm.call(librarian, "swarm_start_agent", serde_json::from_str(TRIAGE_WITHOUT_A_PROJECT).unwrap()).await;

    assert_eq!((refused["isError"].clone(), text(&refused).as_str()), (json!(true), "Nothing was started. Name a project in the Slop group for the agent to work in."), "{refused}");
    assert_eq!(swarm.cards().await, Vec::<Value>::new());
}

#[tokio::test]
async fn a_messenger_to_a_group_that_is_off_is_refused_naming_the_group() {
    let mut swarm = swarm().await;
    let (_, connection) = connect(&swarm.server, swarm.slop, swarm.infrastructure).await;
    let (courier, _) = swarm.assistant("Courier", swarm.slop, "/work/slop/courier").await;
    swarm.enable(&[swarm.slop]).await;
    let user = swarm.server.user.clone();
    let path = format!("/api/v1/group-connections/{}/messenger", connection["id"].as_str().unwrap());

    let (status, refused) = user.json(user.put(&path).json(&json!({"assistant_id": courier}))).await;

    assert_eq!((status, refused["message"].clone()), (409, json!(INFRASTRUCTURE_OFF)), "{refused}");
    let (cleared, _) = user.json(user.put(&path).json(&json!({"assistant_id": null}))).await;
    assert_eq!(cleared, 200);
}

#[tokio::test]
async fn a_message_over_a_messenger_connection_to_a_group_that_is_off_waits_on_a_card() {
    let mut swarm = swarm().await;
    swarm.messenger().await;
    swarm.enable(&[swarm.slop]).await;

    let sent = swarm.call(swarm.slop_chat, "send_to_conversation", json!({"conversation": swarm.infrastructure_chat.to_string(), "message": "The atlas export is ready", "reason": "You asked for it"})).await;

    assert_eq!(sent["isError"], false, "{sent}");
    assert!(queue(&swarm.server, swarm.infrastructure_chat).await.is_empty());
    let (_, cards) = swarm.server.user.json(swarm.server.user.get("/api/v1/message-proposals")).await;
    assert_eq!((cards[0]["message"].clone(), cards[0]["state"].clone()), (json!("The atlas export is ready"), json!("proposed")), "{cards}");
}

#[tokio::test]
async fn a_managed_conversation_is_in_the_swarm_only_while_its_group_is_on_and_the_change_is_streamed() {
    let mut swarm = swarm().await;
    let scout = swarm.swarm_agent("Atlas scout").await;
    swarm.enable(&[swarm.infrastructure]).await;
    let off = swarm.server.conversation(scout).await;
    assert_eq!((off["in_swarm"].clone(), off["managed_by"].clone()), (json!(false), json!(swarm.slop_chat)));
    let mut stream = swarm.server.user.stream().await;

    swarm.enable(&[swarm.slop, swarm.infrastructure]).await;

    stream.until(|message| match message {
        StreamMessage::Conversation(conversation) if conversation.id == scout && conversation.in_swarm => Some(conversation),
        _ => None,
    })
    .await;
    assert_eq!(swarm.server.conversation(scout).await["in_swarm"], true);
    assert_eq!(swarm.server.conversation(swarm.slop_chat).await["in_swarm"], false);
}

#[tokio::test]
async fn a_managed_agents_round_starts_with_the_board_posts_its_group_may_read() {
    let mut swarm = swarm().await;

    for (group_id, text) in [(swarm.slop, "Release notes drafted"), (swarm.infrastructure, "Rotated the willow certificates")] {
        let (status, post) = swarm.server.user.json(swarm.server.user.post("/api/v1/swarm/posts").json(&json!({"text": text, "group_id": group_id}))).await;
        assert_eq!(status, 201, "{post}");
    }

    let starter = swarm.swarm_agent("Release scout").await;
    let agent = swarm.starts(starter, "Triage atlas").await;
    swarm.link.start_session(agent, "acp-triage").await;
    let first = team::next_prompt(&mut swarm.link, agent).await;

    assert!(first.contains("Triage the atlas issues") && first.contains("Swarm board") && first.contains("Release notes drafted"), "{first}");
    assert!(first.contains("Post what you find this round with swarm_post"), "{first}");
    assert!(!first.contains("Rotated the willow certificates"), "{first}");
    let shown = swarm.server.events(agent).await;
    assert!(!shown.iter().any(|event| event.to_string().contains("Swarm board")), "{shown:?}");

    connect(&swarm.server, swarm.infrastructure, swarm.slop).await;
    team::end_turn(&swarm.server, &mut swarm.link, agent, "end_turn").await;
    let sent = swarm.call(starter, "send_to_conversation", json!({"conversation": agent.to_string(), "message": "Look at orion next", "reason": "It is waiting"})).await;
    assert_eq!(sent["isError"], false, "{sent}");
    let second = team::next_prompt(&mut swarm.link, agent).await;

    assert!(second.ends_with("Look at orion next") && second.contains("Rotated the willow certificates"), "{second}");

    swarm.enable(&[swarm.infrastructure]).await;
    team::end_turn(&swarm.server, &mut swarm.link, agent, "end_turn").await;
    let sent = swarm.call(starter, "send_to_conversation", json!({"conversation": agent.to_string(), "message": "Then look at willow", "reason": "It is waiting"})).await;
    assert_eq!(sent["isError"], false, "{sent}");
    let switched_off = team::next_prompt(&mut swarm.link, agent).await;

    assert!(switched_off.ends_with("Then look at willow") && !switched_off.contains("Swarm board"), "{switched_off}");
}

#[tokio::test]
async fn the_overseer_posts_the_agents_it_starts_and_stops() {
    let mut swarm = swarm().await;
    let (_, overseer_chat) = swarm.overseer("Overseer").await;

    let started = swarm.call(overseer_chat, "swarm_start_agent", json!({"title": "Triage atlas", "prompt": "Triage the atlas issues", "reason": "Issues are waiting"})).await;
    assert_eq!(started["isError"], false, "{started}");
    let agent: Uuid = sqlx::query_scalar("select conversation_id from swarm_agents where started_by_conversation = $1").bind(overseer_chat).fetch_one(&swarm.server.pool).await.unwrap();
    let stopped = swarm.call(overseer_chat, "swarm_stop_agent", json!({"conversation": agent.to_string()})).await;
    assert_eq!(stopped["isError"], false, "{stopped}");

    let posts = swarm.posts().await;
    let posted: Vec<(&str, &str)> = posts.iter().map(|post| (post["author_name"].as_str().unwrap(), post["text"].as_str().unwrap())).collect();
    assert_eq!(posted, [("Overseer", "Stopped Triage atlas."), ("Overseer", "Overseer started Triage atlas: Issues are waiting")]);
}

#[tokio::test]
async fn naming_another_overseer_also_streams_the_duty_that_lost_the_role() {
    let mut swarm = swarm().await;
    let (successor, _) = swarm.assistant("Steward", swarm.slop, "/work/slop/steward").await;
    let (first, _) = swarm.assistant("Overseer", swarm.slop, "/work/slop/overseer").await;
    sqlx::query("insert into duties (assistant_id, owner, text, state, paused, branch_prefix, swarm_overseer) select id, owner, 'Keep the swarm running', 'paused', true, 'team/', true from assistants where id = $1").bind(first).execute(&swarm.server.pool).await.unwrap();
    let user = swarm.server.user.clone();
    let mut stream = user.stream().await;

    let (status, named) = user.json(user.put(&format!("/api/v1/assistants/{successor}/duty")).json(&json!({"text": "Keep the swarm running", "swarm_overseer": true}))).await;
    assert_eq!(status, 200, "{named}");

    stream.until(|message| matches!(message, StreamMessage::DutyChanged { assistant_id } if assistant_id == first).then_some(())).await;
    let (_, duty) = user.json(user.get(&format!("/api/v1/assistants/{first}/duty"))).await;
    assert_eq!(duty["swarm_overseer"], false);
}

#[tokio::test]
async fn an_overseer_can_be_set_up_again_once_the_last_one_is_archived() {
    let swarm = swarm().await;
    let user = &swarm.server.user;
    let (_, archived) = user.json(user.post("/api/v1/swarm/overseer")).await;
    let (status, body) = user.json(user.patch(&format!("/api/v1/assistants/{}", archived["id"].as_str().unwrap())).json(&json!({"archived": true}))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(swarm.graph().await["overseer_id"], Value::Null);

    let (status, overseer) = user.json(user.post("/api/v1/swarm/overseer")).await;

    assert_eq!(status, 201, "{overseer}");
    assert_eq!(overseer["name"], "Overseer 2");
    assert_eq!(swarm.graph().await["overseer_id"], overseer["id"]);
}

struct Idle {
    server: Server,
    link: NodeLink,
    overseer: team::TeamAgent,
    idle: Uuid,
}

async fn idle_agent_saying(result: &str) -> Idle {
    let server = Server::start_with(|config| {
        config.clock = noon;
        config.scheduler_tick = std::time::Duration::from_millis(50);
    })
    .await;
    let mut link = server.online_node_as("willow", "0.34.170").await;
    let overseer = team::team_agent(&server, &mut link).await;
    let slop = group(&server, "Slop", "/work/slop").await;
    enable_groups(&server, &[slop]).await;
    let idle = server.create_conversation(link.id, Some("Triage the atlas issues")).await.id;
    next_matching(&mut link, |message| matches!(message, ControlToNode::StartSession { conversation_id, .. } if *conversation_id == idle).then_some(())).await;
    link.start_session(idle, "acp-2").await;
    team::next_prompt(&mut link, idle).await;
    sqlx::query("update conversations set title = 'Triage atlas', cwd = '/work/slop/app', managed_by = $2 where id = $1").bind(idle).bind(overseer.conversation).execute(&server.pool).await.unwrap();
    let seq = server.events(idle).await.iter().filter_map(|event| event["seq"].as_i64()).max().unwrap_or(0) + 1;
    link.send(NodeToControl::AcpUpdate { conversation_id: idle, seq, update: json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": result}}}) }).await;
    link.send(NodeToControl::TurnEnd { conversation_id: idle, seq: seq + 1, stop_reason: "end_turn".into(), usage: None }).await;
    link.barrier(idle, seq + 2).await;
    events_were(&server, idle, 1_200).await;

    Idle { server, link, overseer, idle }
}

#[tokio::test]
async fn an_idle_agent_with_work_in_its_latest_result_and_no_wake_up_is_shown_to_the_overseer_and_resumed() {
    let mut swarm = idle_agent_saying("Merged the parser fix. Next is the atlas release notes.").await;

    let agent = swarm_agent_of(&swarm.server, swarm.idle).await;

    assert_eq!((&agent["latest_result"], &agent["has_wake"]), (&json!("Merged the parser fix. Next is the atlas release notes."), &json!(false)), "{agent}");

    team::put_duty(&swarm.server, &swarm.overseer, json!({"text": "Keep the swarm running", "swarm_overseer": true})).await;
    let round = team::next_prompt(&mut swarm.link, swarm.overseer.conversation).await;
    let line = round.lines().find(|line| line.starts_with("- Triage atlas")).unwrap();

    assert!(line.contains("idle for 1200 s") && line.contains("no watch or wake-up") && line.contains("latest result (2 Mar 11:40 UTC): Merged the parser fix. Next is the atlas release notes."), "{line}");
    assert!(round.contains("idle 15 minutes or more") && round.contains("swarm_resume_agent"), "{round}");

    let resumed = call_tool(&swarm.server, &swarm.overseer.token, swarm.overseer.conversation, "swarm_resume_agent", json!({"conversation": swarm.idle.to_string(), "reason": "Idle with the release notes left"})).await;

    assert_eq!(resumed["isError"], json!(false), "{resumed}");
    let prompt = team::next_prompt(&mut swarm.link, swarm.idle).await;
    assert!(prompt.contains("Next is the atlas release notes"), "{prompt}");
    let (_, board) = swarm.server.user.json(swarm.server.user.get("/api/v1/swarm/posts")).await;
    assert!(board.to_string().contains("Resumed Triage atlas: Idle with the release notes left"), "{board}");
}

#[tokio::test]
async fn the_overseers_round_shows_a_result_once_and_the_newest_message_since_it() {
    let mut swarm = idle_agent_saying("Merged the parser fix. Next is the push.").await;

    for (message, minutes_after) in [("Please push it", -5), ("The push is done", 10), ("I am pushing now", 5)] {
        sqlx::query("insert into message_proposals (owner, conversation_id, target_id, message, reason, state, decided_at) select owner, $2, id, $3, 'handoff', 'sent', $4 from conversations where id = $1")
            .bind(swarm.idle)
            .bind(swarm.overseer.conversation)
            .bind(message)
            .bind(noon() - chrono::Duration::minutes(20) + chrono::Duration::minutes(minutes_after))
            .execute(&swarm.server.pool)
            .await
            .unwrap();
    }

    team::put_duty(&swarm.server, &swarm.overseer, json!({"text": "Keep the swarm running", "swarm_overseer": true})).await;
    let round = team::next_prompt(&mut swarm.link, swarm.overseer.conversation).await;
    let line = round.lines().find(|line| line.starts_with("- Triage atlas")).unwrap();

    assert_eq!(line.matches("Merged the parser fix").count(), 1, "{line}");
    assert!(line.contains("newer message (2 Mar 11:50 UTC, received from ") && line.ends_with(": The push is done"), "{line}");
    assert!(!line.contains("Please push it") && !line.contains("I am pushing now"), "{line}");
}

#[tokio::test]
async fn an_idle_agent_with_a_wake_up_pending_shows_it_to_the_overseer() {
    let mut swarm = idle_agent_saying("Waiting for the image build. Next is the rollout check.").await;
    sqlx::query("insert into watches (owner, watcher_id, kind, note, due_at) select owner, id, 'timer', 'Check the image build', now() + interval '10 minutes' from conversations where id = $1").bind(swarm.idle).execute(&swarm.server.pool).await.unwrap();

    let agent = swarm_agent_of(&swarm.server, swarm.idle).await;

    assert_eq!(agent["has_wake"], json!(true), "{agent}");

    team::put_duty(&swarm.server, &swarm.overseer, json!({"text": "Keep the swarm running", "swarm_overseer": true})).await;
    let round = team::next_prompt(&mut swarm.link, swarm.overseer.conversation).await;
    let line = round.lines().find(|line| line.starts_with("- Triage atlas")).unwrap();

    assert!(line.contains("wake-up pending") && !line.contains("no watch or wake-up"), "{line}");
}

#[tokio::test]
async fn only_the_overseer_resumes_and_never_an_agent_in_a_group_that_is_off() {
    let swarm = idle_agent_saying("Next is the atlas release notes.").await;
    let mut link = swarm.link;
    sqlx::query("update assistants set name = 'Overseer' where id = $1::uuid").bind(&swarm.overseer.id).execute(&swarm.server.pool).await.unwrap();
    let other = team::team_agent(&swarm.server, &mut link).await;

    let refused = call_tool(&swarm.server, &other.token, other.conversation, "swarm_resume_agent", json!({"conversation": swarm.idle.to_string(), "reason": "Idle"})).await;

    assert_eq!((refused["isError"].clone(), text(&refused).as_str()), (json!(true), "Nothing changed. Only the overseer can resume swarm agents."), "{refused}");

    team::put_duty(&swarm.server, &swarm.overseer, json!({"text": "Keep the swarm running", "swarm_overseer": true})).await;
    let infrastructure = group(&swarm.server, "Infrastructure", "/work/infrastructure").await;
    enable_groups(&swarm.server, &[infrastructure]).await;

    let off = call_tool(&swarm.server, &swarm.overseer.token, swarm.overseer.conversation, "swarm_resume_agent", json!({"conversation": swarm.idle.to_string(), "reason": "Idle"})).await;

    assert_eq!((off["isError"].clone(), text(&off).as_str()), (json!(true), "Nothing changed. Triage atlas is not in a group that is on in the Swarm."), "{off}");
}

#[tokio::test]
async fn resuming_an_agent_whose_node_is_offline_says_so_and_queues_nothing() {
    let swarm = idle_agent_saying("Next is the atlas release notes.").await;
    team::put_duty(&swarm.server, &swarm.overseer, json!({"text": "Keep the swarm running", "swarm_overseer": true})).await;
    let node = swarm.link.id;
    drop(swarm.link);
    eventually("the node to go offline", || async {
        let (_, nodes) = swarm.server.user.json(swarm.server.user.get("/api/v1/nodes")).await;

        nodes.as_array().unwrap().iter().any(|listed| listed["id"] == json!(node) && listed["online"] == false).then_some(())
    })
    .await;

    let refused = call_tool(&swarm.server, &swarm.overseer.token, swarm.overseer.conversation, "swarm_resume_agent", json!({"conversation": swarm.idle.to_string(), "reason": "Idle"})).await;

    assert_eq!((refused["isError"].clone(), text(&refused).as_str()), (json!(true), "Nothing changed. This node is offline. Start it, then try again."), "{refused}");
    assert_eq!(queue(&swarm.server, swarm.idle).await.len(), 0);
    let (_, board) = swarm.server.user.json(swarm.server.user.get("/api/v1/swarm/posts")).await;
    assert!(!board.to_string().contains("Resumed Triage atlas"), "{board}");
}

#[tokio::test]
async fn a_resume_that_still_waits_in_the_agents_queue_is_not_queued_again() {
    let mut swarm = idle_agent_saying("Next is the atlas release notes.").await;
    team::put_duty(&swarm.server, &swarm.overseer, json!({"text": "Keep the swarm running", "swarm_overseer": true})).await;
    report_accounts(&swarm.server, &mut swarm.link, vec![account(AgentId::Claude, "work@example.com", 100.0, 10.0)]).await;
    sqlx::query("update conversations set account = 'work@example.com' where id = $1").bind(swarm.idle).execute(&swarm.server.pool).await.unwrap();
    let first = call_tool(&swarm.server, &swarm.overseer.token, swarm.overseer.conversation, "swarm_resume_agent", json!({"conversation": swarm.idle.to_string(), "reason": "Idle"})).await;
    assert_eq!(first["isError"], json!(false), "{first}");
    assert_eq!(queue(&swarm.server, swarm.idle).await.len(), 1);

    let second = call_tool(&swarm.server, &swarm.overseer.token, swarm.overseer.conversation, "swarm_resume_agent", json!({"conversation": swarm.idle.to_string(), "message": "Write the notes", "reason": "Still idle"})).await;

    assert_eq!((second["isError"].clone(), text(&second).as_str()), (json!(true), "Nothing changed. A message from you to Triage atlas is already waiting."), "{second}");
    assert_eq!(queue(&swarm.server, swarm.idle).await.len(), 1);
}

#[tokio::test]
async fn an_agent_the_overseer_paused_is_not_resumed_until_the_person_writes_to_it() {
    let mut swarm = idle_agent_saying("Next is the atlas release notes.").await;
    team::put_duty(&swarm.server, &swarm.overseer, json!({"text": "Keep the swarm running", "swarm_overseer": true})).await;
    let paused = call_tool(&swarm.server, &swarm.overseer.token, swarm.overseer.conversation, "swarm_pause_agent", json!({"conversation": swarm.idle.to_string(), "reason": "It repeats the same error"})).await;
    assert_eq!(paused["isError"], json!(false), "{paused}");

    let refused = call_tool(&swarm.server, &swarm.overseer.token, swarm.overseer.conversation, "swarm_resume_agent", json!({"conversation": swarm.idle.to_string(), "reason": "Idle"})).await;

    assert_eq!((refused["isError"].clone(), text(&refused).as_str()), (json!(true), "Nothing changed. Triage atlas is paused. Its messages wait until the person writes to it."), "{refused}");
    assert_eq!(queue(&swarm.server, swarm.idle).await.len(), 0);
    let (_, board) = swarm.server.user.json(swarm.server.user.get("/api/v1/swarm/posts")).await;
    assert!(!board.to_string().contains("Resumed Triage atlas"), "{board}");

    let (written, body) = swarm.server.user.json(swarm.server.user.post(&format!("/api/v1/conversations/{}/prompt", swarm.idle)).json(&json!({"text": "Write the notes"}))).await;
    assert!((200..300).contains(&written), "{body}");
    let prompt = team::next_prompt(&mut swarm.link, swarm.idle).await;
    assert!(prompt.contains("Write the notes"), "{prompt}");
}
