use crate::artefacts_app::use_unreachable_artefacts;
use crate::common::{NodeLink, Server, call_tool, eventually};
use crate::group_connections::{connect, group, queue, text, working_conversation};
use crate::team::{self, DUTY, TeamAgent};
use mycelium_proto::link::ControlToNode;
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

const DOCKER_NODE: &str = "0.34.202";

pub(crate) struct Rig {
    pub(crate) server: Server,
    link: NodeLink,
    slop: Uuid,
    infrastructure: Uuid,
    starter: Uuid,
    pub(crate) scout: TeamAgent,
}

pub(crate) struct Round {
    pub(crate) text: String,
    started: Option<(bool, bool)>,
}

async fn rig_on(version: &str) -> Rig {
    let server = team::fast_server().await;
    let mut link = server.online_node_as("willow", version).await;
    let slop = group(&server, "Slop", "/work/slop").await;
    let infrastructure = group(&server, "Infrastructure", "/work/infrastructure").await;
    let (status, settings) = server.user.json(server.user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 5_000_000, "enabled_groups": [slop, infrastructure]}))).await;
    assert_eq!(status, 200, "{settings}");
    let starter = working_conversation(&server, &mut link, "Plan the release", "/work/slop/app").await;
    let conversation = working_conversation(&server, &mut link, "Atlas scout", "/work/slop/app").await;
    sqlx::query("update conversations set managed_by = $2 where id = $1").bind(conversation).bind(starter).execute(&server.pool).await.unwrap();
    team::end_turn(&server, &mut link, conversation, "end_turn").await;
    let scout = TeamAgent { id: conversation.to_string(), conversation, token: link.token.clone() };

    Rig { server, link, slop, infrastructure, starter, scout }
}

pub(crate) async fn rig() -> Rig {
    rig_on(DOCKER_NODE).await
}

impl Rig {
    async fn on_duty(&mut self) {
        team::put_duty(&self.server, &self.scout, json!({"text": DUTY, "wake_every_seconds": 3600})).await;
        self.round().await;
        self.end_round().await;
    }

    pub(crate) async fn round(&mut self) -> Round {
        let mut started = None;

        loop {
            match self.link.next().await {
                ControlToNode::StartSession { conversation_id, sandboxed, docker, .. } if conversation_id == self.scout.conversation => {
                    started = Some((sandboxed, docker));
                    self.link.start_session(conversation_id, &format!("acp-{}", Uuid::new_v4())).await;
                }
                ControlToNode::Prompt { conversation_id, text, .. } if conversation_id == self.scout.conversation => return Round { text, started },
                _ => {}
            }
        }
    }

    async fn end_round(&mut self) {
        team::end_turn(&self.server, &mut self.link, self.scout.conversation, "end_turn").await;
        team::duty_reaches(&self.server, &self.scout, "sleeping").await;
    }

    async fn overseer(&mut self) -> Uuid {
        let (assistant, conversation) = self.assistant("Overseer", "/work/slop/overseer").await;
        let (status, duty) = self.server.user.json(self.server.user.put(&format!("/api/v1/assistants/{assistant}/duty")).json(&json!({"text": "Keep the swarm running", "swarm_overseer": true}))).await;
        assert_eq!(status, 200, "{duty}");

        conversation
    }

    async fn assistant(&mut self, name: &str, folder: &str) -> (Uuid, Uuid) {
        let conversation = working_conversation(&self.server, &mut self.link, name, folder).await;
        let assistant: Uuid = sqlx::query_scalar("insert into assistants (owner, name, description, group_id, conversation_id) select owner, $2, '', $3, id from conversations where id = $1 returning id")
            .bind(conversation)
            .bind(name)
            .bind(self.slop)
            .fetch_one(&self.server.pool)
            .await
            .unwrap();
        sqlx::query("update conversations set assistant_id = $2 where id = $1").bind(conversation).bind(assistant).execute(&self.server.pool).await.unwrap();

        (assistant, conversation)
    }

    async fn call(&self, conversation: Uuid, tool: &str, arguments: Value) -> Value {
        call_tool(&self.server, &self.link.token, conversation, tool, arguments).await
    }

    async fn scout_on_graph(&self) -> Value {
        let (status, graph) = self.server.user.json(self.server.user.get("/api/v1/swarm")).await;
        assert_eq!(status, 200, "{graph}");

        graph["agents"].as_array().unwrap().iter().find(|agent| agent["id"] == json!(self.scout.conversation)).unwrap_or_else(|| panic!("the scout is missing from {graph}")).clone()
    }

    async fn changes(&self) -> Vec<Value> {
        let (status, changes) = self.server.user.json(self.server.user.get("/api/v1/assistant-changes")).await;
        assert_eq!(status, 200, "{changes}");

        changes.as_array().unwrap().clone()
    }

    async fn decide(&self, change: &Value, decision: &str) -> Value {
        let (status, decided) = self.server.user.json(self.server.user.post(&format!("/api/v1/assistant-changes/{}/{decision}", change["id"].as_str().unwrap()))).await;
        assert_eq!(status, 200, "{decided}");

        decided
    }

    async fn schedules(&self) -> Vec<Value> {
        self.server.user.json(self.server.user.get("/api/v1/schedules")).await.1.as_array().unwrap().clone()
    }

    async fn appoint(&self, messenger: Uuid) -> (u16, Value) {
        let (_, connection) = connect(&self.server, self.slop, self.infrastructure).await;

        self.server.user.json(self.server.user.put(&format!("/api/v1/group-connections/{}/messenger", connection["id"].as_str().unwrap())).json(&json!({"agent_id": messenger}))).await
    }

    async fn send_across(&self, target: Uuid) -> Value {
        self.call(self.starter, "send_to_conversation", json!({"conversation": target.to_string(), "message": "The atlas export is ready", "reason": "You asked for it"})).await
    }

    async fn message_cards(&self) -> Vec<Value> {
        self.server.user.json(self.server.user.get("/api/v1/message-proposals")).await.1.as_array().unwrap().clone()
    }

    async fn ask_for_docker(&self, option: &str) -> Value {
        let (reply, ()) = tokio::join!(self.call(self.scout.conversation, "request_duty_docker", json!({"reason": "The tests start a database"})), async {
            let request = self.server.open_request(self.scout.conversation).await;
            assert!(request.to_string().contains("can read and change everything on willow"), "{request}");

            self.server.answer(self.scout.conversation, &request, option).await;
        });

        reply
    }
}

#[tokio::test]
async fn a_round_still_starts_without_extracts_when_artefacts_cannot_be_reached() {
    let mut rig = rig().await;
    let runbooks: Uuid = sqlx::query_scalar("insert into knowledge_collections (owner, name) select id, 'Runbooks' from users limit 1 returning id").fetch_one(&rig.server.pool).await.unwrap();
    sqlx::query("insert into knowledge_pages (collection_id, title, body, edited_by) values ($1, 'Atlas upkeep', $2, 'sam')").bind(runbooks).bind(DUTY).execute(&rig.server.pool).await.unwrap();
    use_unreachable_artefacts(&rig.server).await;

    team::put_duty(&rig.server, &rig.scout, json!({"text": DUTY, "wake_every_seconds": 3600})).await;
    let round = rig.round().await;

    assert!(round.text.contains(DUTY) && !round.text.contains("Atlas upkeep"), "{}", round.text);
}

#[tokio::test]
async fn a_swarm_agent_on_duty_works_in_sandboxed_rounds_in_its_own_conversation() {
    let mut rig = rig().await;

    let duty = team::put_duty(&rig.server, &rig.scout, json!({"text": DUTY, "wake_every_seconds": 3600, "wake_on": ["issue"]})).await;
    let first = rig.round().await;

    assert_eq!((&duty["text"], &duty["docker"]), (&json!(DUTY), &json!(false)), "{duty}");
    assert!(first.text.contains(DUTY) && first.text.contains("The next round starts on its own"), "{}", first.text);
    assert_eq!(first.started, Some((true, false)));

    rig.end_round().await;
    team::wake_now(&rig.server, &rig.scout).await;
    let second = rig.round().await;

    assert!(second.text.contains(DUTY) && second.text.contains("timer"), "{}", second.text);
}

#[tokio::test]
async fn a_failed_round_is_shown_on_the_graph_and_the_agent_works_on_in_the_next_one() {
    let mut rig = rig().await;
    assert_eq!(rig.scout_on_graph().await["on_duty"], false);
    team::put_duty(&rig.server, &rig.scout, json!({"text": DUTY, "wake_every_seconds": 3600})).await;
    rig.round().await;

    team::fail_session(&rig.server, &mut rig.link, rig.scout.conversation, "API Error: 400 invalid request").await;

    let failed = team::duty_reaches(&rig.server, &rig.scout, "sleeping").await;
    assert_eq!(failed["last_failure"], "API Error: 400 invalid request", "{failed}");
    let shown = rig.scout_on_graph().await;
    assert_eq!((&shown["on_duty"], &shown["last_run_failed"]), (&json!(true), &json!(true)), "{shown}");

    team::wake_now(&rig.server, &rig.scout).await;
    rig.round().await;
    rig.end_round().await;

    let shown = rig.scout_on_graph().await;
    assert_eq!((&shown["on_duty"], &shown["last_run_failed"]), (&json!(true), &json!(false)), "{shown}");
}

#[tokio::test]
async fn removing_a_swarm_agents_duty_leaves_the_agent_and_takes_it_off_the_graphs_duties() {
    let mut rig = rig().await;
    rig.on_duty().await;

    let (status, _) = rig.server.user.json(rig.server.user.delete(&format!("/api/v1/assistants/{}/duty", rig.scout.id))).await;

    assert_eq!(status, 204);
    assert_eq!(team::duty_of(&rig.server, &rig.scout).await, Value::Null);
    assert_eq!(rig.scout_on_graph().await["on_duty"], false);
}

#[tokio::test]
async fn a_conversation_the_person_works_in_cannot_hold_a_duty() {
    let rig = rig().await;

    let (status, refused) = rig.server.user.json(rig.server.user.put(&format!("/api/v1/assistants/{}/duty", rig.starter)).json(&json!({"text": DUTY}))).await;

    assert_eq!((status, refused["error"].as_str()), (409, Some("not_a_swarm_agent")), "{refused}");
}

#[tokio::test]
async fn a_swarm_agent_cannot_be_made_the_overseer_and_a_round_is_never_shorter_than_a_minute() {
    let rig = rig().await;
    let path = format!("/api/v1/assistants/{}/duty", rig.scout.id);
    let put = |body: Value| rig.server.user.json(rig.server.user.put(&path).json(&body));

    let (status, overseer) = put(json!({"text": DUTY, "swarm_overseer": true})).await;
    assert_eq!((status, overseer["error"].as_str()), (409, Some("overseer_needs_an_assistant")), "{overseer}");

    let (status, interval) = put(json!({"text": DUTY, "wake_every_seconds": 5})).await;
    assert_eq!((status, interval["error"].as_str()), (400, Some("wake_interval_invalid")), "{interval}");
}

#[tokio::test]
async fn someone_elses_swarm_agent_cannot_be_given_a_duty() {
    let rig = rig().await;
    let stranger = rig.server.second_user("alex@example.com").await;

    let (status, _) = stranger.json(stranger.put(&format!("/api/v1/assistants/{}/duty", rig.scout.id)).json(&json!({"text": DUTY}))).await;

    assert_eq!(status, 404);
}

#[tokio::test]
async fn an_idle_swarm_agent_is_kept_while_it_holds_a_duty_and_an_archived_one_starts_no_rounds() {
    let mut rig = rig().await;
    rig.on_duty().await;
    let idle = |id: Uuid| sqlx::query("update conversations set updated_at = now() - interval '4 days', last_activity_at = now() - interval '4 days', created_at = now() - interval '4 days', status = 'done' where id = $1").bind(id);
    let other = working_conversation(&rig.server, &mut rig.link, "Orion scout", "/work/slop/app").await;
    team::end_turn(&rig.server, &mut rig.link, other, "end_turn").await;
    sqlx::query("update conversations set managed_by = $2 where id = $1").bind(other).bind(rig.starter).execute(&rig.server.pool).await.unwrap();
    sqlx::query("update events set created_at = now() - interval '4 days'").execute(&rig.server.pool).await.unwrap();
    idle(rig.scout.conversation).execute(&rig.server.pool).await.unwrap();
    idle(other).execute(&rig.server.pool).await.unwrap();

    eventually("the agent without a duty to be archived", || async { rig.server.conversation(other).await["archived_at"].is_string().then_some(()) }).await;
    assert!(rig.server.conversation(rig.scout.conversation).await["archived_at"].is_null());

    sqlx::query("update conversations set archived_at = now() where id = $1").bind(rig.scout.conversation).execute(&rig.server.pool).await.unwrap();
    team::wake_now(&rig.server, &rig.scout).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(team::duty_of(&rig.server, &rig.scout).await["state"], "sleeping");
}

#[tokio::test]
async fn the_overseer_gives_an_agent_a_duty_only_once_the_person_approves_it() {
    let mut rig = rig().await;
    let overseer = rig.overseer().await;

    let proposed = rig.call(overseer, "swarm_set_duty", json!({"conversation": rig.scout.id, "duty": DUTY, "wake_every_seconds": 7200, "wake_on": ["issue"]})).await;

    assert_eq!(proposed["isError"], false, "{proposed}");
    assert_eq!(team::duty_of(&rig.server, &rig.scout).await, Value::Null);
    let changes = rig.changes().await;
    let change = &changes[0];
    assert_eq!((&change["kind"], &change["state"], &change["name"], &change["instructions"], &change["agent_id"]), (&json!("duty"), &json!("proposed"), &json!("Atlas scout"), &json!(DUTY), &json!(rig.scout.conversation)), "{change}");
    assert_eq!(change["description"], "Wakes every 2 h, on a new issue or a comment on an issue");

    let approved = rig.decide(change, "approve").await;

    assert_eq!(approved["state"], "approved", "{approved}");
    let duty = team::duty_of(&rig.server, &rig.scout).await;
    assert_eq!((&duty["text"], &duty["wake_every_seconds"], &duty["wake_on"]), (&json!(DUTY), &json!(7200), &json!(["issue"])), "{duty}");
}

#[tokio::test]
async fn a_declined_duty_changes_nothing_and_a_newer_proposal_replaces_the_one_waiting() {
    let mut rig = rig().await;
    let overseer = rig.overseer().await;
    rig.call(overseer, "swarm_set_duty", json!({"conversation": rig.scout.id, "duty": "Watch the willow certificates"})).await;
    rig.call(overseer, "swarm_set_duty", json!({"conversation": rig.scout.id, "duty": DUTY})).await;
    let changes = rig.changes().await;
    let waiting: Vec<&Value> = changes.iter().filter(|change| change["state"] == "proposed").collect();
    assert_eq!((waiting.len(), &waiting[0]["instructions"]), (1, &json!(DUTY)), "{changes:?}");

    rig.decide(waiting[0], "decline").await;

    assert_eq!(team::duty_of(&rig.server, &rig.scout).await, Value::Null);
}

#[tokio::test]
async fn a_chat_that_is_no_assistant_proposes_no_duty_and_the_overseer_only_one_for_an_agent_of_the_swarm() {
    let mut rig = rig().await;

    let refused = rig.call(rig.starter, "swarm_set_duty", json!({"conversation": rig.scout.id, "duty": DUTY})).await;
    assert_eq!((&refused["isError"], text(&refused).as_str()), (&json!(true), "Nothing was proposed. Only the overseer, or an assistant's own chat, can give another agent a duty."), "{refused}");

    let overseer = rig.overseer().await;
    let outside = rig.call(overseer, "swarm_set_duty", json!({"conversation": rig.starter.to_string(), "duty": DUTY})).await;
    assert_eq!(outside["isError"], true, "{outside}");
    assert!(text(&outside).contains("is not an agent of the Swarm"), "{outside}");
    assert_eq!(rig.changes().await, Vec::<Value>::new());
}

#[tokio::test]
async fn an_assistant_gives_an_agent_it_manages_a_duty_only_once_the_person_approves_it() {
    let mut rig = rig().await;
    let (_, triage) = rig.assistant("Work triage", "/work/slop/triage").await;
    sqlx::query("update conversations set managed_by = $2 where id = $1").bind(rig.scout.conversation).bind(triage).execute(&rig.server.pool).await.unwrap();

    let proposed = rig.call(triage, "swarm_set_duty", json!({"conversation": rig.scout.id, "duty": DUTY})).await;

    assert_eq!(proposed["isError"], false, "{proposed}");
    assert_eq!(team::duty_of(&rig.server, &rig.scout).await, Value::Null);
    let changes = rig.changes().await;
    assert_eq!((&changes[0]["state"], &changes[0]["agent_id"]), (&json!("proposed"), &json!(rig.scout.conversation)), "{changes:?}");

    rig.decide(&changes[0], "approve").await;

    assert_eq!(team::duty_of(&rig.server, &rig.scout).await["text"], DUTY);
}

#[tokio::test]
async fn an_assistant_cannot_give_a_duty_to_an_agent_it_does_not_manage_or_a_schedule_to_one_it_does() {
    let mut rig = rig().await;
    let (_, triage) = rig.assistant("Work triage", "/work/slop/triage").await;

    let refused = rig.call(triage, "swarm_set_duty", json!({"conversation": rig.scout.id, "duty": DUTY})).await;

    assert_eq!(refused["isError"], true, "{refused}");
    assert!(text(&refused).contains("only to an agent it manages"), "{refused}");
    assert_eq!(rig.changes().await, Vec::<Value>::new());

    sqlx::query("update conversations set managed_by = $2 where id = $1").bind(rig.scout.conversation).bind(triage).execute(&rig.server.pool).await.unwrap();
    let schedule = rig.call(triage, "propose_schedule", json!({"agent": rig.scout.id, "prompt": "Write the weekly digest", "cron": "0 9 * * 1"})).await;

    assert_eq!(schedule["isError"], true, "{schedule}");
    assert_eq!(rig.schedules().await, Vec::<Value>::new());
}

#[tokio::test]
async fn a_schedule_the_overseer_gives_an_agent_runs_in_that_agent_even_after_a_failed_run() {
    let mut rig = rig().await;
    let overseer = rig.overseer().await;

    let elsewhere = rig.call(overseer, "propose_schedule", json!({"agent": rig.scout.id, "prompt": "Write the weekly digest", "cron": "0 9 * * 1", "each_run": "new"})).await;
    assert_eq!(elsewhere["isError"], true, "{elsewhere}");
    let refused = rig.call(rig.starter, "propose_schedule", json!({"agent": rig.scout.id, "prompt": "Write the weekly digest", "cron": "0 9 * * 1"})).await;
    assert_eq!(refused["isError"], true, "{refused}");

    let proposed = rig.call(overseer, "propose_schedule", json!({"agent": rig.scout.id, "prompt": "Write the weekly digest", "cron": "0 9 * * 1"})).await;
    assert_eq!(proposed["isError"], false, "{proposed}");
    let schedule = rig.schedules().await[0].clone();
    assert_eq!((&schedule["proposed"], &schedule["agent_conversation_id"], &schedule["conversation_id"]), (&json!(true), &json!(rig.scout.conversation), &json!(overseer)), "{schedule}");
    let id: Uuid = schedule["id"].as_str().unwrap().parse().unwrap();
    let (status, confirmed) = rig.server.user.json(rig.server.user.post(&format!("/api/v1/schedules/{id}/confirm"))).await;
    assert_eq!(status, 200, "{confirmed}");
    assert_eq!(rig.scout_on_graph().await["on_duty"], true);

    let make_due = sqlx::query("update schedules set next_run_at = now() - interval '1 minute' where id = $1").bind(id);
    make_due.execute(&rig.server.pool).await.unwrap();
    assert!(rig.round().await.text.contains("Write the weekly digest"));
    team::fail_session(&rig.server, &mut rig.link, rig.scout.conversation, "API Error: 400 invalid request").await;
    eventually("the run to fail", || async { (rig.scout_on_graph().await["last_run_failed"] == true).then_some(()) }).await;

    sqlx::query("update schedules set next_run_at = now() - interval '1 minute' where id = $1").bind(id).execute(&rig.server.pool).await.unwrap();
    assert!(rig.round().await.text.contains("Write the weekly digest"));
}

#[tokio::test]
async fn docker_reaches_a_duty_only_after_the_person_allows_it_and_ends_when_an_agent_changes_the_duty_which_keeps_its_role() {
    let mut rig = rig().await;
    team::put_duty(&rig.server, &rig.scout, json!({"text": DUTY, "role": "Harbour scout", "wake_every_seconds": 3600})).await;
    rig.round().await;

    let allowed = rig.ask_for_docker("approve").await;

    assert_eq!(allowed["isError"], false, "{allowed}");
    assert_eq!(team::duty_of(&rig.server, &rig.scout).await["docker"], true);
    rig.end_round().await;
    team::wake_now(&rig.server, &rig.scout).await;
    assert_eq!(rig.round().await.started, Some((true, true)));
    rig.end_round().await;

    let overseer = rig.overseer().await;
    rig.call(overseer, "swarm_set_duty", json!({"conversation": rig.scout.id, "duty": "Watch the willow certificates"})).await;
    let changes = rig.changes().await;
    rig.decide(&changes[0], "approve").await;

    assert_eq!(team::duty_of(&rig.server, &rig.scout).await["docker"], false);
    assert_eq!(team::duty_of(&rig.server, &rig.scout).await["role"], "Harbour scout");
    team::wake_now(&rig.server, &rig.scout).await;
    assert_eq!(rig.round().await.started, Some((true, false)));
}

#[tokio::test]
async fn withdrawing_docker_keeps_the_duty_and_its_next_session_starts_without_docker() {
    let mut rig = rig().await;
    rig.on_duty().await;
    team::wake_now(&rig.server, &rig.scout).await;
    rig.round().await;
    rig.ask_for_docker("approve").await;
    rig.end_round().await;
    team::wake_now(&rig.server, &rig.scout).await;
    assert_eq!(rig.round().await.started, Some((true, true)));
    rig.end_round().await;

    let (status, duty) = rig.server.user.json(rig.server.user.delete(&format!("/api/v1/assistants/{}/duty/docker", rig.scout.id))).await;

    assert_eq!((status, &duty["docker"], &duty["text"]), (200, &json!(false), &json!(DUTY)), "{duty}");
    team::wake_now(&rig.server, &rig.scout).await;
    assert_eq!(rig.round().await.started, Some((true, false)));
}

#[tokio::test]
async fn a_duty_the_person_refuses_docker_stays_without_it() {
    let mut rig = rig().await;
    rig.on_duty().await;

    let refused = rig.ask_for_docker("deny").await;

    assert_eq!(refused["isError"], true, "{refused}");
    assert_eq!(team::duty_of(&rig.server, &rig.scout).await["docker"], false);
}

#[tokio::test]
async fn docker_is_refused_without_a_card_to_an_agent_with_no_duty_or_on_a_node_too_old_to_allow_it() {
    let current = rig().await;
    let idle = current.call(current.scout.conversation, "request_duty_docker", json!({"reason": "The tests start a database"})).await;
    assert_eq!((&idle["isError"], text(&idle).as_str()), (&json!(true), "Only an agent on duty asks for Docker. This conversation holds no duty."), "{idle}");

    let mut old = rig_on(team::SANDBOXING_NODE).await;
    old.on_duty().await;
    let outdated = old.call(old.scout.conversation, "request_duty_docker", json!({"reason": "The tests start a database"})).await;
    assert_eq!((&outdated["isError"], text(&outdated).as_str()), (&json!(true), "willow needs Mycelium v0.34.202 or newer to give a duty Docker."), "{outdated}");
}

#[tokio::test]
async fn a_swarm_agent_the_person_appoints_vets_the_messages_between_two_groups() {
    let mut rig = rig().await;
    let target = working_conversation(&rig.server, &mut rig.link, "Fix billing export", "/work/infrastructure/app").await;
    let (status, set) = rig.appoint(rig.scout.conversation).await;
    assert_eq!((status, &set["messenger_id"]), (200, &json!(rig.scout.conversation)), "{set}");
    assert_eq!(rig.scout_on_graph().await["kind"], "messenger");

    let sent = rig.send_across(target).await;

    assert!(text(&sent).contains("Atlas scout"), "{sent}");
    assert!(rig.round().await.text.contains("The atlas export is ready"));
    assert_eq!(rig.message_cards().await, Vec::<Value>::new());
    assert!(queue(&rig.server, target).await.is_empty());
    let id: Uuid = sqlx::query_scalar("select id from message_proposals").fetch_one(&rig.server.pool).await.unwrap();
    let passed = rig.call(rig.scout.conversation, "messenger_pass", json!({"message_id": id.to_string()})).await;
    assert_eq!(passed["isError"], false, "{passed}");
    assert!(queue(&rig.server, target).await[0].to_string().contains("The atlas export is ready"));
}

#[tokio::test]
async fn only_an_agent_of_the_swarm_in_one_of_the_two_groups_can_be_the_messenger() {
    let mut rig = rig().await;
    let elsewhere = working_conversation(&rig.server, &mut rig.link, "Orion scout", "/work/notes").await;
    sqlx::query("update conversations set managed_by = $2 where id = $1").bind(elsewhere).bind(rig.starter).execute(&rig.server.pool).await.unwrap();

    for refused in [elsewhere, rig.starter] {
        let (status, body) = rig.appoint(refused).await;
        assert_eq!((status, body["error"].as_str()), (409, Some("messenger_not_in_groups")), "{body}");
    }
}

#[tokio::test]
async fn an_agent_cannot_appoint_a_messenger() {
    let rig = rig().await;
    let (_, connection) = connect(&rig.server, rig.slop, rig.infrastructure).await;
    let anonymous = rig.server.anonymous();
    let request = anonymous.put(&format!("/api/v1/group-connections/{}/messenger", connection["id"].as_str().unwrap())).header("authorization", format!("Bearer {}", rig.link.token)).json(&json!({"agent_id": rig.scout.conversation}));

    let (status, _) = anonymous.json(request).await;

    assert_eq!(status, 401);
}

#[tokio::test]
async fn messages_wait_for_the_person_while_the_messenger_is_archived_failed_or_stopped() {
    for unavailable in ["archived_at = now()", "status = 'failed'"] {
        let mut rig = rig().await;
        let target = working_conversation(&rig.server, &mut rig.link, "Fix billing export", "/work/infrastructure/app").await;
        rig.appoint(rig.scout.conversation).await;
        sqlx::query(sqlx::AssertSqlSafe(format!("update conversations set {unavailable} where id = $1"))).bind(rig.scout.conversation).execute(&rig.server.pool).await.unwrap();

        rig.send_across(target).await;

        assert_eq!(rig.message_cards().await[0]["message"], "The atlas export is ready", "{unavailable}");
        assert!(queue(&rig.server, target).await.is_empty(), "{unavailable}");
    }
}

#[tokio::test]
async fn a_message_already_with_the_messenger_goes_to_the_person_when_the_messenger_is_stopped() {
    let mut rig = rig().await;
    let target = working_conversation(&rig.server, &mut rig.link, "Fix billing export", "/work/infrastructure/app").await;
    rig.appoint(rig.scout.conversation).await;
    rig.send_across(target).await;
    rig.round().await;
    assert_eq!(rig.message_cards().await, Vec::<Value>::new());

    team::end_turn(&rig.server, &mut rig.link, rig.scout.conversation, "cancelled").await;

    let card = eventually("the message to wait for the person", || async { rig.message_cards().await.first().cloned() }).await;
    assert_eq!(card["message"], "The atlas export is ready", "{card}");
    assert!(queue(&rig.server, target).await.is_empty());
}
