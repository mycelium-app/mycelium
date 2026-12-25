use crate::common::{self, NodeLink, Server, call_tool};
use crate::group_connections::{connect, group, queue, text, working_conversation};
use mycelium_proto::stream::StreamMessage;
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

const PERSONAL_OFF: &str = "The Swarm is off for Personal. Turn it on in Settings, Swarm.";

struct Rig {
    server: Server,
    link: NodeLink,
    swarm: Uuid,
    slop: Uuid,
    personal: Uuid,
    slop_chat: Uuid,
    personal_chat: Uuid,
    overseer: Uuid,
    overseer_chat: Uuid,
}

async fn groups(server: &Server) -> Vec<Value> {
    let (status, groups) = server.user.json(server.user.get("/api/v1/groups")).await;
    assert_eq!(status, 200, "{groups}");

    groups.as_array().unwrap().clone()
}

async fn swarm_group(server: &Server) -> Uuid {
    let groups = groups(server).await;
    let swarm = groups.iter().find(|group| group["builtin_key"] == "swarm").expect("a built-in Swarm group");

    swarm["id"].as_str().unwrap().parse().unwrap()
}

async fn rig() -> Rig {
    let server = Server::start().await;
    let mut link = server.online_node("willow").await;
    let slop = group(&server, "Slop", "/work/slop").await;
    let personal = group(&server, "Personal", "/work/personal").await;
    let slop_chat = working_conversation(&server, &mut link, "Plan the release", "/work/slop/app").await;
    let personal_chat = working_conversation(&server, &mut link, "Book the dentist", "/work/personal/notes").await;
    let overseer_chat = working_conversation(&server, &mut link, "Overseer", "/work/overseer").await;
    let overseer: Uuid = sqlx::query_scalar("insert into assistants (owner, name, description, group_id, conversation_id) select owner, 'Overseer', '', $2, id from conversations where id = $1 returning id")
        .bind(overseer_chat)
        .bind(slop)
        .fetch_one(&server.pool)
        .await
        .unwrap();
    sqlx::query("update conversations set assistant_id = $2 where id = $1").bind(overseer_chat).bind(overseer).execute(&server.pool).await.unwrap();
    let swarm = swarm_group(&server).await;
    let rig = Rig { server, link, swarm, slop, personal, slop_chat, personal_chat, overseer, overseer_chat };
    rig.duty(overseer, true).await;
    rig.enable(&[slop]).await;

    rig
}

impl Rig {
    async fn duty(&self, assistant: Uuid, overseer: bool) {
        let (status, duty) = self.server.user.json(self.server.user.put(&format!("/api/v1/assistants/{assistant}/duty")).json(&json!({"text": "Keep the swarm running", "swarm_overseer": overseer}))).await;
        assert_eq!(status, 200, "{duty}");
    }

    async fn enable(&self, groups: &[Uuid]) {
        let (status, settings) = self.server.user.json(self.server.user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 5_000_000, "enabled_groups": groups}))).await;
        assert_eq!(status, 200, "{settings}");
    }

    async fn read(&self, from: Uuid, to: Uuid) -> (bool, String) {
        let reply = call_tool(&self.server, &self.link.token, from, "read_conversation", json!({"conversation": to.to_string()})).await;

        (reply["isError"] == json!(false), text(&reply))
    }

    async fn send(&self, from: Uuid, to: Uuid) -> String {
        let reply = call_tool(&self.server, &self.link.token, from, "send_to_conversation", json!({"conversation": to.to_string(), "message": "Carry on with atlas", "reason": "It stopped"})).await;
        assert_eq!(reply["isError"], false, "{reply}");

        text(&reply)
    }

    async fn connections(&self) -> Vec<Value> {
        let (status, connections) = self.server.user.json(self.server.user.get("/api/v1/group-connections")).await;
        assert_eq!(status, 200, "{connections}");

        connections.as_array().unwrap().clone()
    }

    async fn assistant_group(&self, assistant: Uuid) -> Value {
        let (_, assistant) = self.server.user.json(self.server.user.get(&format!("/api/v1/assistants/{assistant}"))).await;

        assistant["group_id"].clone()
    }
}

#[tokio::test]
async fn the_overseer_reads_and_messages_agents_only_in_groups_the_swarm_is_on_for() {
    let rig = rig().await;

    let (readable, read) = rig.read(rig.overseer_chat, rig.slop_chat).await;
    assert!(readable, "{read}");
    rig.send(rig.overseer_chat, rig.slop_chat).await;
    assert_eq!(queue(&rig.server, rig.slop_chat).await.len(), 1);

    assert_eq!(rig.read(rig.overseer_chat, rig.personal_chat).await, (false, format!("Nothing was read. {PERSONAL_OFF}")));
    let waiting = rig.send(rig.overseer_chat, rig.personal_chat).await;
    assert!(waiting.starts_with("Waiting for the person to approve") && waiting.ends_with(PERSONAL_OFF), "{waiting}");
    assert!(queue(&rig.server, rig.personal_chat).await.is_empty());
}

#[tokio::test]
async fn switching_a_group_off_cuts_the_overseer_off_from_it_at_once() {
    let rig = rig().await;
    let mut stream = rig.server.user.stream().await;

    rig.enable(&[]).await;

    assert_eq!(rig.read(rig.overseer_chat, rig.slop_chat).await, (false, "Nothing was read. The Swarm is off for Slop. Turn it on in Settings, Swarm.".to_string()));
    rig.send(rig.overseer_chat, rig.slop_chat).await;
    assert!(queue(&rig.server, rig.slop_chat).await.is_empty());
    assert_eq!(rig.connections().await, Vec::<Value>::new());
    let ended = stream.until(|message| match message {
        StreamMessage::GroupConnection(connection) => Some(connection),
        _ => None,
    }).await;
    assert_eq!((ended.source_group_id, ended.target_group_id, ended.revoked_at.is_some()), (rig.swarm, rig.slop, true));
}

#[tokio::test]
async fn an_agent_in_an_enabled_group_cannot_read_or_message_the_overseer() {
    let rig = rig().await;

    let (readable, refused) = rig.read(rig.slop_chat, rig.overseer_chat).await;
    assert_eq!((readable, refused.as_str()), (false, "Nothing was read. Slop is not allowed to reach Swarm. The Swarm's own connections only go one way."));

    rig.send(rig.slop_chat, rig.overseer_chat).await;
    assert!(queue(&rig.server, rig.overseer_chat).await.is_empty());
}

#[tokio::test]
async fn the_swarms_connections_are_listed_one_way_and_cannot_be_changed_by_hand() {
    let rig = rig().await;
    let user = &rig.server.user;

    let listed = rig.connections().await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    let connection = &listed[0];
    assert_eq!(
        (&connection["source_group_id"], &connection["target_group_id"], &connection["both_ways"], &connection["from_swarm"]),
        (&json!(rig.swarm), &json!(rig.slop), &json!(false), &json!(true))
    );

    let (revoked, _) = user.json(user.delete(&format!("/api/v1/group-connections/{}", connection["id"].as_str().unwrap()))).await;
    let (by_hand, refused) = connect(&rig.server, rig.swarm, rig.personal).await;
    let (other_way, _) = connect(&rig.server, rig.slop, rig.swarm).await;
    assert_eq!((revoked, by_hand, other_way, refused["error"].clone()), (404, 409, 409, json!("group_built_in")));
    assert_eq!(rig.connections().await.len(), 1);

    let (_, set) = connect(&rig.server, rig.slop, rig.personal).await;
    assert_eq!(set["from_swarm"], false);
}

#[tokio::test]
async fn the_swarm_group_cannot_be_renamed_deleted_joined_or_switched_on() {
    let rig = rig().await;
    let user = &rig.server.user;
    let path = format!("/api/v1/groups/{}", rig.swarm);

    let refusals = [
        user.json(user.patch(&path).json(&json!({"name": "Hive"}))).await,
        user.json(user.delete(&path)).await,
        user.json(user.post(&format!("{path}/folders")).json(&json!({"prefix": "/work/slop/app"}))).await,
        user.json(user.post("/api/v1/assistants").json(&json!({"name": "Scout", "group_id": rig.swarm}))).await,
        user.json(user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 1000, "enabled_groups": [rig.swarm]}))).await,
    ];

    for (status, body) in refusals {
        assert_eq!((status, body["error"].clone()), (409, json!("group_built_in")), "{body}");
        assert!(body["message"].as_str().unwrap().starts_with("Swarm is a built-in group"), "{body}");
    }

    assert_eq!(swarm_group(&rig.server).await, rig.swarm);
}

#[tokio::test]
async fn the_overseer_stays_in_the_swarm_group_and_goes_back_to_its_own_once_another_takes_over() {
    let mut rig = rig().await;
    let user = rig.server.user.clone();
    assert_eq!(rig.assistant_group(rig.overseer).await, json!(rig.swarm));
    assert_eq!(rig.server.conversation(rig.overseer_chat).await["group_id"], json!(rig.swarm));

    let (moved, refused) = user.json(user.patch(&format!("/api/v1/assistants/{}", rig.overseer)).json(&json!({"group_id": rig.personal}))).await;
    assert_eq!((moved, refused["error"].clone()), (409, json!("overseer_group")), "{refused}");
    let (kept, _) = user.json(user.patch(&format!("/api/v1/assistants/{}", rig.overseer)).json(&json!({"description": "Runs the swarm", "group_id": rig.swarm}))).await;
    assert_eq!(kept, 200);

    let steward_chat = working_conversation(&rig.server, &mut rig.link, "Steward", "/work/personal/steward").await;
    let steward: Uuid = sqlx::query_scalar("insert into assistants (owner, name, description, conversation_id) select owner, 'Steward', '', id from conversations where id = $1 returning id").bind(steward_chat).fetch_one(&rig.server.pool).await.unwrap();
    rig.duty(steward, true).await;

    assert_eq!((rig.assistant_group(rig.overseer).await, rig.assistant_group(steward).await), (json!(rig.slop), json!(rig.swarm)));

    let (removed, _) = user.json(user.delete(&format!("/api/v1/assistants/{steward}/duty"))).await;
    assert_eq!((removed, rig.assistant_group(steward).await), (204, Value::Null));
}

#[tokio::test]
async fn a_new_person_has_the_swarm_group_and_nobody_else_sees_it() {
    let server = Server::start().await;
    let other = server.second_user("other@example.com").await;

    let (_, theirs) = other.json(other.get("/api/v1/groups")).await;

    assert_eq!((theirs.as_array().unwrap().len(), theirs[0]["name"].clone(), theirs[0]["builtin_key"].clone()), (1, json!("Swarm"), json!("swarm")));
    assert_ne!(theirs[0]["id"], json!(swarm_group(&server).await));
}

#[tokio::test]
async fn an_overseer_from_before_the_swarm_group_moves_into_it_and_a_group_called_swarm_keeps_its_name() {
    let database = common::create_database().await;
    let mut connection = PgConnection::connect(&database).await.unwrap();
    let migrations = sqlx::migrate!("./migrations");
    migrations.run_to(238, &mut connection).await.unwrap();
    let owner: Uuid = sqlx::query_scalar("insert into users (subject, email, name) values ('dev:willow', 'willow@example.com', 'Willow') returning id").fetch_one(&mut connection).await.unwrap();
    let own: Uuid = sqlx::query_scalar("insert into groups (owner, name) values ($1, 'swarm') returning id").bind(owner).fetch_one(&mut connection).await.unwrap();
    let overseer: Uuid = sqlx::query_scalar("insert into assistants (owner, name, description, group_id) values ($1, 'Overseer', '', $2) returning id").bind(owner).bind(own).fetch_one(&mut connection).await.unwrap();
    sqlx::query("insert into duties (assistant_id, owner, text, wake_reason, branch_prefix, swarm_overseer) values ($1, $2, 'Keep the swarm running', 'started', 'team/', true)").bind(overseer).bind(owner).execute(&mut connection).await.unwrap();

    migrations.run(&mut connection).await.unwrap();

    let place: (String, Option<String>) = sqlx::query_as("select g.name, g.builtin_key from assistants a join groups g on g.id = a.group_id where a.id = $1").bind(overseer).fetch_one(&mut connection).await.unwrap();
    assert_eq!(place, ("Swarm-2".to_string(), Some("swarm".to_string())));
    let kept: (String, Option<String>) = sqlx::query_as("select name, builtin_key from groups where id = $1").bind(own).fetch_one(&mut connection).await.unwrap();
    assert_eq!(kept, ("swarm".to_string(), None));
}
