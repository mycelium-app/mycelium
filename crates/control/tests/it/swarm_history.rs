use crate::common::{self, Server};
use crate::swarm::{Swarm, noon, swarm_on};
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

const EARLIER_SWARM: &str = "
    insert into users (id, subject, email, name) values ('00000000-0000-0000-0000-000000000001', 'dev:sam', 'sam@example.com', 'Sam');
    insert into nodes (id, created_by, name, hostname, os, arch, token_hash) values ('00000000-0000-0000-0000-000000000002', '00000000-0000-0000-0000-000000000001', 'willow', 'willow', 'linux', 'x86_64', 'willow');
    insert into conversations (id, owner, node_id, agent, cwd, title, status, managed_by, archived_at)
    select id::uuid, '00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-000000000002', 'claude', '/work', title, 'done', manager::uuid, archived::timestamptz
    from (values
        ('00000000-0000-0000-0000-000000000010', 'Manager', null, null),
        ('00000000-0000-0000-0000-000000000011', 'Managed', '00000000-0000-0000-0000-000000000010', null),
        ('00000000-0000-0000-0000-000000000012', 'Started', null, null),
        ('00000000-0000-0000-0000-000000000013', 'Archived before', null, '2026-12-01T12:00:00Z'),
        ('00000000-0000-0000-0000-000000000014', 'Archived since', null, '2026-12-24T12:00:00Z')
    ) earlier(id, title, manager, archived);
    insert into swarm_agents (conversation_id, owner, started_by_conversation, reason, created_at)
    values ('00000000-0000-0000-0000-000000000012', '00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-000000000010', 'Issues are waiting', '2026-12-24T12:00:00Z');
";

async fn swarm() -> Swarm {
    swarm_on(Server::start_with(|config| config.clock = noon).await).await
}

fn minutes_ago(minutes: i64) -> DateTime<Utc> {
    noon() - Duration::minutes(minutes)
}

impl Swarm {
    async fn history(&self) -> Value {
        let (status, history) = self.server.user.json(self.server.user.get("/api/v1/swarm/history")).await;
        assert_eq!(status, 200, "{history}");

        history
    }

    async fn recorded(&self, agent: Uuid) -> Vec<(String, Value)> {
        let history = self.history().await;

        history["events"].as_array().unwrap().iter().filter(|event| event["agent_id"] == json!(agent)).map(|event| (event["kind"].as_str().unwrap().to_string(), event["manager_id"].clone())).collect()
    }

    async fn kinds(&self, agent: Uuid) -> Vec<String> {
        self.recorded(agent).await.into_iter().map(|(kind, _)| kind).collect()
    }

    async fn post_at(&self, at: DateTime<Utc>, text: &str) {
        let (status, post) = self.server.user.json(self.server.user.post("/api/v1/swarm/posts").json(&json!({"text": text}))).await;
        assert_eq!(status, 201, "{post}");
        sqlx::query("update swarm_posts set created_at = $2 where text = $1").bind(text).bind(at).execute(&self.server.pool).await.unwrap();
    }

    async fn message_at(&self, at: DateTime<Utc>, from: Uuid, to: Uuid) {
        sqlx::query("insert into message_proposals (owner, conversation_id, target_id, message, reason, state, created_at, decided_at) select owner, $1, $2, 'The schema is ready', 'You asked', 'sent', $3, $3 from conversations where id = $1").bind(from).bind(to).bind(at).execute(&self.server.pool).await.unwrap();
    }

    async fn turn_at(&self, conversation: Uuid, ended_at: DateTime<Utc>, minutes: i64, output_tokens: i64) {
        sqlx::query("insert into usage_turns (conversation_id, owner, node_id, agent, ended_at, day, working_ms, output_tokens) select id, owner, node_id, agent, $2, ($2 at time zone 'utc')::date, $3, $4 from conversations where id = $1")
            .bind(conversation)
            .bind(ended_at)
            .bind(minutes * 60_000)
            .bind(output_tokens)
            .execute(&self.server.pool)
            .await
            .unwrap();
    }

    async fn give_duty(&self, agent: Uuid) {
        let (status, duty) = self.server.user.json(self.server.user.put(&format!("/api/v1/assistants/{agent}/duty")).json(&json!({"text": "Triage atlas", "wake_every_seconds": 3600}))).await;
        assert_eq!(status, 200, "{duty}");
    }

    async fn change_duty(&self, agent: Uuid, action: &str) {
        let (status, duty) = self.server.user.json(self.server.user.post(&format!("/api/v1/assistants/{agent}/duty/{action}"))).await;
        assert_eq!(status, 200, "{duty}");
    }

    async fn patch(&self, conversation: Uuid, change: Value) {
        let (status, changed) = self.server.user.json(self.server.user.patch(&format!("/api/v1/conversations/{conversation}")).json(&change)).await;
        assert_eq!(status, 200, "{changed}");
    }
}

fn agent_ids(history: &Value) -> Vec<Uuid> {
    history["agents"].as_array().unwrap().iter().map(|agent| agent["id"].as_str().unwrap().parse().unwrap()).collect()
}

fn at(value: &Value) -> DateTime<Utc> {
    value.as_str().unwrap().parse().unwrap()
}

#[tokio::test]
async fn the_history_holds_the_posts_messages_and_turns_since_the_swarm_began() {
    let swarm = swarm().await;
    swarm.both_managed().await;
    swarm.post_at(minutes_ago(120), "Hold releases until Friday").await;
    swarm.message_at(minutes_ago(200), swarm.slop_chat, swarm.infrastructure_chat).await;
    swarm.message_at(minutes_ago(90), swarm.slop_chat, swarm.infrastructure_chat).await;
    swarm.turn_at(swarm.slop_chat, minutes_ago(180), 10, 900).await;
    swarm.turn_at(swarm.slop_chat, minutes_ago(60), 10, 4_000).await;

    let history = swarm.history().await;

    assert_eq!((at(&history["from"]), at(&history["until"])), (minutes_ago(120), noon()), "{history}");
    assert_eq!(history["posts"].as_array().unwrap().iter().map(|post| post["text"].as_str().unwrap()).collect::<Vec<_>>(), ["Hold releases until Friday"]);
    let messages = history["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1, "{history}");
    assert_eq!((&messages[0]["from"], &messages[0]["to"], at(&messages[0]["at"])), (&json!(swarm.slop_chat), &json!(swarm.infrastructure_chat), minutes_ago(90)));
    let ended: Vec<&Value> = history["turns"].as_array().unwrap().iter().filter(|turn| !turn["ended_at"].is_null()).collect();
    assert_eq!(ended.len(), 1, "{history}");
    assert_eq!((&ended[0]["agent_id"], at(&ended[0]["started_at"]), at(&ended[0]["ended_at"]), &ended[0]["output_tokens"]), (&json!(swarm.slop_chat), minutes_ago(70), minutes_ago(60), &json!(4_000)));
    let names: Vec<&str> = history["groups"].as_array().unwrap().iter().map(|group| group["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Slop", "Infrastructure"]);
}

#[tokio::test]
async fn a_swarm_where_nothing_has_happened_has_no_beginning() {
    let swarm = swarm().await;

    let history = swarm.history().await;

    assert_eq!((&history["from"], &history["agents"], &history["events"]), (&Value::Null, &json!([]), &json!([])), "{history}");
}

#[tokio::test]
async fn a_turn_still_running_has_no_end() {
    let swarm = swarm().await;
    swarm.both_managed().await;
    swarm.post_at(minutes_ago(120), "Hold releases until Friday").await;
    sqlx::query("update events set created_at = $2 where conversation_id = $1").bind(swarm.slop_chat).bind(minutes_ago(5)).execute(&swarm.server.pool).await.unwrap();

    let history = swarm.history().await;

    let turn = history["turns"].as_array().unwrap().iter().find(|turn| turn["agent_id"] == json!(swarm.slop_chat)).unwrap_or_else(|| panic!("no turn in {history}"));
    assert_eq!((at(&turn["started_at"]), &turn["ended_at"]), (minutes_ago(5), &Value::Null));
}

#[tokio::test]
async fn an_agents_start_and_stop_are_recorded_with_who_started_it() {
    let mut swarm = swarm().await;
    let (overseer, overseer_chat) = swarm.overseer("Overseer").await;
    let started = swarm.starts(overseer_chat, "Triage atlas").await;
    let (status, _) = swarm.server.user.json(swarm.server.user.post(&format!("/api/v1/swarm/agents/{started}/stop"))).await;
    assert_eq!(status, 204);

    let recorded = swarm.recorded(started).await;

    assert_eq!(recorded, [("manage".to_string(), json!(overseer)), ("start".to_string(), json!(overseer)), ("stop".to_string(), Value::Null)]);
}

#[tokio::test]
async fn archiving_flagging_taking_over_and_a_new_manager_are_each_recorded() {
    let swarm = swarm().await;
    let managed = swarm.managed().await;
    let flagged = swarm.call(swarm.slop_chat, "flag_for_person", json!({"conversation": managed.to_string(), "reason": "The deploy needs a decision"})).await;
    assert_eq!(flagged["isError"], false, "{flagged}");
    swarm.patch(managed, json!({"clear_flag": true})).await;
    swarm.patch(managed, json!({"archived": true})).await;
    swarm.patch(managed, json!({"archived": false})).await;
    swarm.patch(managed, json!({"take_over": true})).await;
    sqlx::query("update conversations set managed_by = $2, left_swarm_at = null where id = $1").bind(managed).bind(swarm.infrastructure_chat).execute(&swarm.server.pool).await.unwrap();

    let recorded = swarm.recorded(managed).await;

    let nobody = |kind: &str| (kind.to_string(), Value::Null);
    assert_eq!(recorded, [("manage".to_string(), json!(swarm.slop_chat)), nobody("flag"), nobody("unflag"), nobody("archive"), nobody("restore"), nobody("leave"), ("manage".to_string(), json!(swarm.infrastructure_chat))]);
}

#[tokio::test]
async fn moving_an_agent_to_another_account_is_recorded_and_naming_its_first_model_is_not() {
    let swarm = swarm().await;
    let managed = swarm.managed().await;
    sqlx::query("update conversations set model = null where id = $1").bind(managed).execute(&swarm.server.pool).await.unwrap();
    sqlx::query("update conversations set model = 'opus' where id = $1").bind(managed).execute(&swarm.server.pool).await.unwrap();
    assert_eq!(swarm.kinds(managed).await, ["manage"]);

    sqlx::query("update conversations set account = 'backup' where id = $1").bind(managed).execute(&swarm.server.pool).await.unwrap();

    assert_eq!(swarm.kinds(managed).await, ["manage", "move"]);
    let runner: Value = sqlx::query_scalar("select runner from swarm_events where kind = 'move'").fetch_one(&swarm.server.pool).await.unwrap();
    assert_eq!((&runner["account"], &runner["model"]), (&json!("backup"), &json!("opus")));
}

#[tokio::test]
async fn pausing_and_resuming_a_duty_and_archiving_its_assistant_are_recorded_on_the_assistant() {
    let mut swarm = swarm().await;
    let (scout, _) = swarm.overseer("Patch scout").await;
    swarm.post_at(minutes_ago(120), "Hold releases until Friday").await;

    for action in ["pause", "pause", "resume"] {
        swarm.change_duty(scout, action).await;
    }

    sqlx::query("update assistants set archived_at = now() where id = $1").bind(scout).execute(&swarm.server.pool).await.unwrap();

    assert_eq!(swarm.kinds(scout).await, ["pause", "resume", "archive"]);
}

#[tokio::test]
async fn pausing_and_resuming_a_swarm_agents_own_duty_is_recorded_on_the_agent() {
    let swarm = swarm().await;
    let managed = swarm.managed().await;
    swarm.give_duty(managed).await;

    for action in ["pause", "resume"] {
        swarm.change_duty(managed, action).await;
    }

    assert_eq!(swarm.kinds(managed).await, ["manage", "pause", "resume"]);
}

#[tokio::test]
async fn an_agent_whose_paused_duty_is_removed_is_not_paused_any_more() {
    let swarm = swarm().await;
    let managed = swarm.managed().await;
    swarm.give_duty(managed).await;
    swarm.change_duty(managed, "pause").await;

    let removed = swarm.server.user.delete(&format!("/api/v1/assistants/{managed}/duty")).send().await.unwrap();

    assert_eq!(removed.status(), 204);
    assert_eq!(swarm.kinds(managed).await, ["manage", "pause", "resume"]);
}

#[tokio::test]
async fn holding_an_agents_queue_is_recorded_once_and_deleting_the_agent_takes_its_history_with_it() {
    let swarm = swarm().await;
    let managed = swarm.managed().await;

    for held in [true, true, false, true] {
        sqlx::query("insert into swarm_holds (conversation_id, holds_queue) values ($1, $2) on conflict (conversation_id) do update set holds_queue = excluded.holds_queue").bind(managed).bind(held).execute(&swarm.server.pool).await.unwrap();
    }

    assert_eq!(swarm.kinds(managed).await, ["manage", "pause", "resume", "pause"]);

    sqlx::query("delete from conversations where id = $1").bind(managed).execute(&swarm.server.pool).await.unwrap();
    let left: i64 = sqlx::query_scalar("select count(*) from swarm_events").fetch_one(&swarm.server.pool).await.unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn an_agent_in_a_group_that_is_off_or_archived_before_the_swarm_began_is_not_in_the_history() {
    let swarm = swarm().await;
    swarm.both_managed().await;
    let archived = swarm.managed().await;
    swarm.post_at(minutes_ago(120), "Hold releases until Friday").await;
    sqlx::query("update conversations set archived_at = $2 where id = $1").bind(archived).bind(minutes_ago(300)).execute(&swarm.server.pool).await.unwrap();
    assert_eq!(agent_ids(&swarm.history().await), [swarm.slop_chat, swarm.infrastructure_chat]);

    swarm.enable(&[swarm.slop]).await;

    assert_eq!(agent_ids(&swarm.history().await), [swarm.slop_chat]);
}

#[tokio::test]
async fn a_normal_chat_that_worked_waited_or_messaged_an_agent_is_not_in_the_history() {
    let swarm = swarm().await;
    let managed = swarm.managed().await;
    swarm.post_at(minutes_ago(120), "Hold releases until Friday").await;
    sqlx::query("update conversations set status = 'input' where id = $1").bind(swarm.slop_chat).execute(&swarm.server.pool).await.unwrap();
    swarm.turn_at(swarm.slop_chat, minutes_ago(60), 10, 4_000).await;
    swarm.message_at(minutes_ago(90), swarm.infrastructure_chat, managed).await;

    let history = swarm.history().await;

    assert_eq!(agent_ids(&history), [managed], "{history}");
    assert_eq!((&history["turns"], &history["messages"]), (&json!([]), &json!([])), "{history}");
}

#[tokio::test]
async fn an_agent_with_a_duty_stays_in_the_history_from_when_it_was_given_even_after_the_person_took_over() {
    let swarm = swarm().await;
    let (holder, plain) = (swarm.managed().await, swarm.managed().await);
    swarm.give_duty(holder).await;
    let given: DateTime<Utc> = sqlx::query_scalar("select created_at from duties where conversation_id = $1").bind(holder).fetch_one(&swarm.server.pool).await.unwrap();
    swarm.patch(holder, json!({"take_over": true})).await;

    let history = swarm.history().await;

    let role_since = |id: Uuid| history["agents"].as_array().unwrap().iter().find(|agent| agent["id"] == json!(id)).unwrap_or_else(|| panic!("{id} is missing from {history}"))["role_since"].clone();
    assert_eq!((at(&role_since(holder)), role_since(plain)), (given, Value::Null), "{history}");
}

#[tokio::test]
async fn a_workflow_step_is_shown_beside_the_agent_that_started_it_and_not_as_an_agent() {
    let swarm = swarm().await;
    swarm.both_managed().await;
    swarm.post_at(minutes_ago(120), "Hold releases until Friday").await;
    let step = swarm.server.create_conversation(swarm.link.id, None).await.id;
    sqlx::query("insert into workflows (id, owner, conversation_id, title, status, plan, steps, created_at, ended_at) select $2, owner, $1, 'Survey atlas', 'done', '{}', jsonb_build_array(jsonb_build_object('conversation_id', $3::uuid)), $4, $5 from conversations where id = $1")
        .bind(swarm.slop_chat)
        .bind(Uuid::new_v4())
        .bind(step)
        .bind(minutes_ago(60))
        .bind(minutes_ago(30))
        .execute(&swarm.server.pool)
        .await
        .unwrap();
    swarm.turn_at(step, minutes_ago(35), 10, 100).await;

    let history = swarm.history().await;

    assert!(!agent_ids(&history).contains(&step), "{history}");
    let subagent = &history["subagents"][0];
    assert_eq!((&subagent["id"], &subagent["parent_id"], at(&subagent["started_at"]), at(&subagent["ended_at"])), (&json!(step), &json!(swarm.slop_chat), minutes_ago(60), minutes_ago(30)));
}

#[tokio::test]
async fn another_person_sees_none_of_the_history() {
    let swarm = swarm().await;
    swarm.managed().await;
    swarm.post_at(minutes_ago(120), "Hold releases until Friday").await;
    let other = swarm.server.second_user("alex@example.org").await;

    let (status, history) = other.json(other.get("/api/v1/swarm/history")).await;

    assert_eq!(status, 200, "{history}");
    assert_eq!((&history["from"], &history["posts"], &history["events"], &history["agents"]), (&Value::Null, &json!([]), &json!([]), &json!([])));
}

#[tokio::test]
async fn the_log_starts_with_what_was_already_known_when_it_was_added() {
    let url = common::create_database().await;
    let mut connection = PgConnection::connect(&url).await.unwrap();
    let migrations = sqlx::migrate!("./migrations");
    migrations.run_to(244, &mut connection).await.unwrap();
    sqlx::raw_sql(EARLIER_SWARM).execute(&mut connection).await.unwrap();

    migrations.run(&mut connection).await.unwrap();

    let known: Vec<(String, String, Option<String>, bool)> = sqlx::query_as(
        "select c.title, e.kind, manager.title, e.created_at = '2026-12-24T12:00:00Z' from swarm_events e join conversations c on c.id = e.conversation_id left join conversations manager on manager.id = e.manager_id order by c.title, e.id",
    )
    .fetch_all(&mut connection)
    .await
    .unwrap();
    let known: Vec<(&str, &str, Option<&str>, bool)> = known.iter().map(|(title, kind, manager, dated)| (title.as_str(), kind.as_str(), manager.as_deref(), *dated)).collect();
    assert_eq!(known, [("Archived since", "archive", None, true), ("Managed", "manage", Some("Manager"), false), ("Started", "start", Some("Manager"), true)]);
}
