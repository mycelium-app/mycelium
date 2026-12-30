use crate::common::memories::{EVERY_GROUP, Session, answered, asked, call, changed, connect, create_bank, group_with_claim, heard, machine, memory, opened, private_chat_provider, says, status_of, status_where, text_of};
use crate::common::{NodeLink, Server};
use crate::group_connections::working_conversation;
use mycelium_proto::link::NodeToControl;
use serde_json::{Value, json};
use uuid::Uuid;

struct Fixture {
    server: Server,
    laptop: NodeLink,
    session: Session,
    agent: NodeLink,
    chat: Uuid,
    atlas: Uuid,
    orion: Uuid,
    atlas_place: Uuid,
    orion_place: Uuid,
}

fn rules(known: &[(Uuid, &str, bool)]) -> Value {
    let groups: Vec<Value> = known.iter().map(|(id, name, is_here)| json!({"id": id, "name": name, "is_here": is_here})).collect();
    let mut agents: Vec<Value> = known.iter().map(|(id, _, _)| json!({"group": id, "read": [EVERY_GROUP, {"group": id}]})).collect();
    agents.push(json!({"group": null, "read": [EVERY_GROUP]}));

    json!({"rules": {"groups": groups, "agents": agents}})
}

async fn join(server: &Server, link: &mut NodeLink, known: &[(Uuid, &str, bool)]) -> Session {
    let (status, body) = connect(&server.user, link.id).await;
    assert_eq!(status, 202, "{body}");
    let session = opened(link).await;
    says(link, &session, json!("connected")).await;
    says(link, &session, rules(known)).await;
    says(link, &session, json!("complete")).await;
    changed(link, &session, json!({})).await;

    session
}

async fn fixture() -> Fixture {
    let server = Server::start().await;
    let (mut laptop, _) = machine(&server, "laptop").await;
    let mut agent = server.online_node("agent-node").await;
    let atlas = group_with_claim(&server, "atlas", "/atlas").await;
    let orion = group_with_claim(&server, "orion", "/orion").await;
    let chat = working_conversation(&server, &mut agent, "Deploy", "/atlas/app").await;
    let (atlas_place, orion_place) = (Uuid::new_v4(), Uuid::new_v4());
    let session = join(&server, &mut laptop, &[(atlas_place, "atlas", true), (orion_place, "orion", true)]).await;

    Fixture { server, laptop, session, agent, chat, atlas, orion, atlas_place, orion_place }
}

async fn kept(server: &Server, text: &str, groups: &[Uuid], bank: Option<&Value>) -> Uuid {
    let scopes: Vec<String> = match groups {
        [] => vec!["global".to_string()],
        groups => groups.iter().map(|group| format!("group:{group}")).collect(),
    };

    sqlx::query_scalar::<_, Uuid>("insert into memories (text, scopes, created_by, owner, bank_id) values ($1, $2, 'Sam', (select id from users order by created_at limit 1), $3::uuid) returning id")
        .bind(text)
        .bind(scopes)
        .bind(bank.map(|bank| bank["id"].as_str().unwrap()))
        .fetch_one(&server.pool)
        .await
        .unwrap()
}

async fn rows(server: &Server) -> Vec<Value> {
    status_of(&server.user).await["rows"].as_array().unwrap().clone()
}

async fn places(server: &Server) -> Vec<(String, Value)> {
    rows(server).await.iter().map(|row| (row["name"].as_str().unwrap().to_string(), row["to"].clone())).collect()
}

async fn choose(server: &Server, key: &str, to: Value) -> (u16, Value) {
    server.user.json(server.user.put(&format!("/api/v1/memories-app/places/{key}")).json(&json!({"to": to}))).await
}

async fn start_move(server: &Server) -> (u16, Value) {
    server.user.json(server.user.post("/api/v1/memories-app/move")).await
}

async fn go_back(server: &Server) -> (u16, Value) {
    server.user.json(server.user.post("/api/v1/memories-app/go-back")).await
}

async fn ended(server: &Server, move_state: &str) -> Value {
    status_where(server, move_state, |status| status["move_state"] == move_state).await
}

async fn take(link: &mut NodeLink, session: &Session, ask: &Value) -> Vec<Value> {
    let sent = ask["request"]["import"]["memories"].as_array().unwrap().clone();
    let copies: serde_json::Map<String, Value> = sent
        .iter()
        .map(|from| {
            let id = Uuid::new_v4();
            let mut copy = memory(id, from["text"].as_str().unwrap(), from["place"].clone());
            copy["original"] = from["original"].clone();

            (id.to_string(), copy)
        })
        .collect();
    changed(link, session, Value::Object(copies)).await;
    answered(link, session, ask, json!({"imported": vec!["added"; sent.len()]})).await;

    sent
}

async fn moved(fixture: &mut Fixture, parts: usize) -> Vec<Vec<Value>> {
    let (status, body) = start_move(&fixture.server).await;
    assert_eq!(status, 202, "{body}");
    let mut sent = Vec::new();

    for _ in 0..parts {
        let ask = asked(&mut fixture.laptop, &fixture.session, "import").await;
        sent.push(take(&mut fixture.laptop, &fixture.session, &ask).await);
    }

    ended(&fixture.server, "done").await;

    sent
}

async fn recall(fixture: &Fixture, chat: Uuid) -> String {
    text_of(&call(&fixture.server, &fixture.agent.token, Some(chat), "recall", json!({"query": "harbour", "limit": 20})).await)
}

async fn remember(fixture: &mut Fixture, text: &str, answer: Option<Value>) -> String {
    let calling = call(&fixture.server, &fixture.agent.token, Some(fixture.chat), "remember", json!({"text": text}));
    let answering = async {
        if let Some(mut answer) = answer {
            let ask = asked(&mut fixture.laptop, &fixture.session, "remember").await;
            let id = ask["request"]["remember"]["id"].clone();

            if !answer["saved"].is_null() {
                answer["saved"]["memory"]["id"] = id;
            }

            answered(&mut fixture.laptop, &fixture.session, &ask, answer).await;
        }
    };
    let (body, ()) = tokio::join!(calling, answering);

    text_of(&body)
}

async fn table(server: &Server) -> Vec<(Uuid, String, Vec<String>)> {
    sqlx::query_as::<_, (Uuid, String, Vec<String>)>("select id, text, scopes from memories order by text, id").fetch_all(&server.pool).await.unwrap()
}

#[tokio::test]
async fn each_memory_is_in_one_row_and_the_person_chooses_where_a_group_goes() {
    let mut fixture = fixture().await;
    let (server, atlas, orion) = (&fixture.server, fixture.atlas, fixture.orion);
    let bank = create_bank(server, "Health", "private", vec![]).await;
    kept(server, "For all", &[], None).await;
    kept(server, "For atlas", &[atlas], None).await;
    kept(server, "For orion", &[orion], None).await;
    kept(server, "For both", &[orion, atlas], None).await;
    kept(server, "For a clinic", &[], Some(&bank)).await;
    kept(server, &"a".repeat(4001), &[], None).await;
    kept(server, "For a group that is gone", &[Uuid::new_v4()], None).await;
    let (atlas_place, orion_place) = (json!({"group": fixture.atlas_place}), json!({"group": fixture.orion_place}));

    let listed: Vec<(Value, Value, Value, Value, Value)> = rows(server).await.iter().map(|row| (row["name"].clone(), row["here"].clone(), row["to"].clone(), row["can_choose"].clone(), row["state"].clone())).collect();
    let row = |name: &str, to: &Value, can_choose: bool| (json!(name), json!(1), to.clone(), json!(can_choose), json!("none"));
    assert_eq!(listed, [
        row("Every group", &json!("every_group"), false),
        row("atlas", &atlas_place, true),
        row("orion", &orion_place, true),
        row("atlas and orion", &Value::Null, true),
        row("Only for private models", &Value::Null, false),
        row("Too long", &Value::Null, false),
        row("Group deleted", &Value::Null, false),
    ]);

    let both = rows(server).await[3]["key"].as_str().unwrap().to_string();
    assert_eq!(choose(server, &orion.to_string(), Value::Null).await.0, 204);
    assert_eq!(choose(server, &both, json!(fixture.atlas_place)).await.0, 204);
    assert_eq!(places(server).await[2..4], [("orion".to_string(), Value::Null), ("atlas and orion".to_string(), atlas_place.clone())]);
    let (fixed, fixed_body) = choose(server, "every_group", Value::Null).await;
    let (unknown, _) = choose(server, "nowhere", Value::Null).await;
    let (absent, absent_body) = choose(server, &both, json!(Uuid::new_v4())).await;
    assert_eq!((fixed, &fixed_body["error"], unknown), (409, &json!("place_fixed"), 404), "{fixed_body}");
    assert_eq!((absent, &absent_body["message"]), (422, &json!("That group is not on this machine. Choose another.")), "{absent_body}");

    let known = [(Uuid::new_v4(), "atlas", false), (Uuid::new_v4(), "orion", true), (Uuid::new_v4(), "Orion", true)];
    says(&mut fixture.laptop, &fixture.session, rules(&known)).await;
    changed(&mut fixture.laptop, &fixture.session, json!({})).await;

    assert_eq!(choose(&fixture.server, &orion.to_string(), json!(known[0].0)).await.0, 422);
    sqlx::query("update memories_connections set choices = '{}'").execute(&fixture.server.pool).await.unwrap();
    assert_eq!(places(&fixture.server).await[1..3], [("atlas".to_string(), Value::Null), ("orion".to_string(), Value::Null)]);
    let names: Vec<Value> = status_of(&fixture.server.user).await["groups"].as_array().unwrap().iter().map(|group| group["name"].clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
}

#[tokio::test]
async fn a_move_sends_the_rows_in_parts_and_recall_then_reads_memories() {
    let mut fixture = fixture().await;
    let (atlas, orion) = (fixture.atlas, fixture.orion);
    let first = kept(&fixture.server, "The harbour is open to all", &[], None).await;

    for number in 0..101 {
        kept(&fixture.server, &format!("Atlas note {number:03}"), &[atlas], None).await;
    }

    let flag = kept(&fixture.server, "The harbour flag of atlas", &[atlas], None).await;
    kept(&fixture.server, "The harbour buoy stays with orion", &[orion], None).await;
    assert_eq!(choose(&fixture.server, &orion.to_string(), Value::Null).await.0, 204);
    let (created_at, updated_at) = sqlx::query_as::<_, (chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)>("select created_at, updated_at from memories where id = $1").bind(first).fetch_one(&fixture.server.pool).await.unwrap();

    let parts = moved(&mut fixture, 3).await;

    assert_eq!(parts.iter().map(Vec::len).collect::<Vec<usize>>(), [1, 100, 2]);
    assert_eq!(parts[0][0], json!({"original": first, "text": "The harbour is open to all", "place": "every_group", "project": null, "chat": null, "created_at": created_at.timestamp_millis(), "updated_at": updated_at.timestamp_millis()}));
    assert_eq!(parts[1][0]["place"], json!({"group": fixture.atlas_place}));
    let status = status_of(&fixture.server.user).await;
    let counts: Vec<(Value, Value, Value)> = status["rows"].as_array().unwrap().iter().map(|row| (row["here"].clone(), row["there"].clone(), row["state"].clone())).collect();
    assert_eq!(counts, [(json!(1), json!(1), json!("imported")), (json!(102), json!(102), json!("imported")), (json!(1), json!(0), json!("stays"))], "{status}");
    assert!(status["in_use_since"].is_string(), "{status}");

    let id = sqlx::query_scalar::<_, Uuid>("select id from memories_copy where original = $1").bind(flag).fetch_one(&fixture.server.pool).await.unwrap();
    changed(&mut fixture.laptop, &fixture.session, json!({id.to_string(): null})).await;
    let by_atlas = recall(&fixture, fixture.chat).await;
    let orion_chat = working_conversation(&fixture.server, &mut fixture.agent, "Deploy", "/orion/app").await;
    let by_orion = recall(&fixture, orion_chat).await;

    assert!(by_atlas.contains("open to all") && !by_atlas.contains("flag") && !by_atlas.contains("buoy"), "{by_atlas}");
    assert!(by_orion.contains("buoy"), "{by_orion}");
}

#[tokio::test]
async fn a_part_holds_no_more_than_200_kib() {
    let mut fixture = fixture().await;

    for number in 0..60 {
        kept(&fixture.server, &format!("{number:02}{}", "a".repeat(3990)), &[], None).await;
    }

    let parts = moved(&mut fixture, 2).await;

    assert_eq!(parts.iter().map(Vec::len).sum::<usize>(), 60);
    assert!(parts.iter().all(|part| json!(part).to_string().len() <= 200 * 1024), "{}", parts.len());
}

#[tokio::test]
async fn what_memories_refuses_stays_is_listed_and_private_ones_are_read_by_the_right_model() {
    let mut fixture = fixture().await;
    let bank = create_bank(&fixture.server, "Health", "private", vec![]).await;
    kept(&fixture.server, "The harbour clinic", &[], Some(&bank)).await;
    kept(&fixture.server, "The harbour rumour", &[], None).await;

    assert_eq!(start_move(&fixture.server).await.0, 202);
    let ask = asked(&mut fixture.laptop, &fixture.session, "import").await;
    answered(&mut fixture.laptop, &fixture.session, &ask, json!({"imported": [{"refused": {"message": "Too vague."}}]})).await;
    let done = ended(&fixture.server, "done").await;

    assert_eq!(done["problems"], json!([{"row": "every_group", "text": "The harbour rumour", "reason": "Too vague."}]), "{done}");
    let cloud = recall(&fixture, fixture.chat).await;
    private_chat_provider(&fixture.server, fixture.chat, "private").await;
    let private = recall(&fixture, fixture.chat).await;
    assert!(cloud.contains("rumour") && !cloud.contains("clinic"), "{cloud}");
    assert!(private.contains("rumour") && private.contains("clinic"), "{private}");

    remember(&mut fixture, "The harbour whisper", Some(json!({"unavailable": {}}))).await;
    says(&mut fixture.laptop, &fixture.session, json!("complete")).await;
    let resent = asked(&mut fixture.laptop, &fixture.session, "remember").await;
    answered(&mut fixture.laptop, &fixture.session, &resent, json!({"refused": {"message": "Too vague."}})).await;
    let status = status_where(&fixture.server, "the refusal to be listed", |status| status["refused"] != json!([])).await;
    let refused = &status["refused"];
    let path = format!("/api/v1/memories-app/refused/{}", refused[0]["id"].as_str().unwrap());
    let (deleted, _) = fixture.server.user.json(fixture.server.user.delete(&path)).await;
    let (again, _) = fixture.server.user.json(fixture.server.user.delete(&path)).await;

    assert_eq!((&refused[0]["text"], &refused[0]["reason"], deleted, again), (&json!("The harbour whisper"), &json!("Too vague."), 204, 404), "{refused}");
}

#[tokio::test]
async fn a_memory_remembered_during_the_move_is_neither_lost_nor_doubled() {
    let mut fixture = fixture().await;
    kept(&fixture.server, "The harbour is open to all", &[], None).await;
    let atlas = fixture.atlas;
    kept(&fixture.server, "The harbour of atlas", &[atlas], None).await;

    assert_eq!(start_move(&fixture.server).await.0, 202);
    let first = asked(&mut fixture.laptop, &fixture.session, "import").await;
    let during = remember(&mut fixture, "The harbour crane arrived", None).await;
    take(&mut fixture.laptop, &fixture.session, &first).await;

    for _ in 0..2 {
        let ask = asked(&mut fixture.laptop, &fixture.session, "import").await;
        take(&mut fixture.laptop, &fixture.session, &ask).await;
    }

    ended(&fixture.server, "done").await;

    assert!(during.starts_with("Remembered as "), "{during}");
    let found = recall(&fixture, fixture.chat).await;
    assert_eq!(found.matches("crane arrived").count(), 1, "{found}");
}

#[tokio::test]
async fn a_cancelled_or_refused_move_or_one_to_a_machine_that_is_off_changes_nothing_for_recall() {
    let mut fixture = fixture().await;
    kept(&fixture.server, "The harbour is open to all", &[], None).await;
    let before = recall(&fixture, fixture.chat).await;

    assert_eq!(start_move(&fixture.server).await.0, 202);
    asked(&mut fixture.laptop, &fixture.session, "import").await;
    let (again, again_body) = start_move(&fixture.server).await;
    let (status, _) = fixture.server.user.json(fixture.server.user.delete("/api/v1/memories-app/move")).await;
    ended(&fixture.server, "cancelled").await;

    assert_eq!((again, &again_body["error"], status), (409, &json!("move_running"), 204), "{again_body}");
    assert_eq!(recall(&fixture, fixture.chat).await, before);

    assert_eq!(start_move(&fixture.server).await.0, 202);
    let ask = asked(&mut fixture.laptop, &fixture.session, "import").await;
    answered(&mut fixture.laptop, &fixture.session, &ask, json!({"refused": {"message": "Not now."}})).await;
    let failed = ended(&fixture.server, "failed").await;

    assert_eq!((&failed["move_error"], &failed["in_use_since"], &failed["rows"][0]["state"]), (&json!("Not now."), &Value::Null, &json!("failed")), "{failed}");
    assert_eq!(recall(&fixture, fixture.chat).await, before);

    drop(fixture.laptop);
    status_where(&fixture.server, "off since", |status| !status["off_since"].is_null()).await;
    let (off, off_body) = start_move(&fixture.server).await;

    assert_eq!((off, &off_body["message"]), (409, &json!("laptop is off. Turn it on, then try again.")), "{off_body}");
}

#[tokio::test]
async fn a_move_left_running_when_mycelium_stopped_is_failed() {
    let server = Server::start().await;
    sqlx::query("insert into memories_connections (owner, move_state) values ((select id from users limit 1), 'moving')").execute(&server.pool).await.unwrap();

    let restarted = Server::start_on(server.database_url.clone(), |_| {}).await;
    let failed = ended(&restarted, "failed").await;

    assert_eq!((&failed["move_error"], &failed["in_use_since"]), (&json!("Mycelium restarted during the move. Nothing changed. Try again."), &Value::Null), "{failed}");
}

#[tokio::test]
async fn going_back_brings_what_was_learned_with_the_same_ids_and_a_second_move_sends_the_same_originals() {
    let mut fixture = fixture().await;
    let original = kept(&fixture.server, "The harbour is open to all", &[], None).await;
    moved(&mut fixture, 1).await;
    let saved = json!({"saved": {"memory": memory(Uuid::nil(), "The harbour bell", json!({"group": fixture.atlas_place})), "is_asked": false}});
    remember(&mut fixture, "The harbour bell", Some(saved)).await;
    remember(&mut fixture, "The harbour tide", Some(json!({"unavailable": {}}))).await;
    let learned = sqlx::query_as::<_, (Uuid, String)>("select id, text from memories_learned order by text").fetch_all(&fixture.server.pool).await.unwrap();

    let (id, token) = (fixture.laptop.id, fixture.laptop.token.clone());
    drop(fixture.laptop);
    status_where(&fixture.server, "off since", |status| !status["off_since"].is_null()).await;
    let (status, body) = go_back(&fixture.server).await;

    assert_eq!(status, 204, "{body}");
    let scope = vec![format!("group:{}", fixture.atlas)];
    assert_eq!(table(&fixture.server).await, [
        (learned[0].0, "The harbour bell".to_string(), scope.clone()),
        (original, "The harbour is open to all".to_string(), vec!["global".to_string()]),
        (learned[1].0, "The harbour tide".to_string(), scope),
    ]);
    let status = status_of(&fixture.server.user).await;
    assert_eq!((&status["state"], &status["in_use_since"], &status["move_state"]), (&json!("not_connected"), &Value::Null, &json!("idle")), "{status}");
    let (edited, edit_body) = fixture.server.user.json(fixture.server.user.patch(&format!("/api/v1/memories/{original}")).json(&json!({"text": "The harbour is open to all"}))).await;
    assert_eq!(edited, 200, "{edit_body}");

    fixture.laptop = fixture.server.connect_node(id, &token).await;
    fixture.laptop.hello(vec![]).await;
    fixture.laptop.send(NodeToControl::MemoriesFound { found: true }).await;
    status_where(&fixture.server, "the machine to be offered", |status| !status["machines"].as_array().unwrap().is_empty()).await;
    fixture.session = join(&fixture.server, &mut fixture.laptop, &[(fixture.atlas_place, "atlas", true)]).await;
    let parts = moved(&mut fixture, 2).await;

    let originals: Vec<Value> = parts.iter().flatten().map(|sent| sent["original"].clone()).collect();
    assert!(originals.contains(&json!(original)) && originals.contains(&json!(learned[0].0)) && originals.len() == 3, "{originals:?}");
}

#[tokio::test]
async fn going_back_with_the_machine_on_tells_memories_and_leaves_out_what_mycelium_already_has() {
    let mut fixture = fixture().await;
    let atlas = fixture.atlas;
    kept(&fixture.server, "The harbour bell", &[atlas], None).await;
    moved(&mut fixture, 1).await;
    remember(&mut fixture, "The harbour bell", Some(json!({"unavailable": {}}))).await;
    let before = table(&fixture.server).await;

    let going = go_back(&fixture.server);
    let answering = async {
        let ask = loop {
            let line = heard(&mut fixture.laptop, fixture.session.id).await;

            if line["ask"]["request"] == "disconnect" {
                break line["ask"].clone();
            }
        };
        answered(&mut fixture.laptop, &fixture.session, &ask, json!("done")).await;
    };
    let ((status, body), ()) = tokio::join!(going, answering);

    assert_eq!(status, 204, "{body}");
    assert_eq!(table(&fixture.server).await, before);
}

#[tokio::test]
async fn being_disconnected_in_memories_while_in_use_goes_back() {
    let mut fixture = fixture().await;
    moved(&mut fixture, 0).await;
    remember(&mut fixture, "The harbour bell", Some(json!({"unavailable": {}}))).await;

    says(&mut fixture.laptop, &fixture.session, json!("not_connected")).await;
    let status = status_where(&fixture.server, "gone back", |status| status["in_use_since"].is_null()).await;

    assert_eq!(status["error"], "Mycelium was disconnected in the Memories window. Agents use Mycelium's own memories again.");
    assert_eq!(table(&fixture.server).await.len(), 1);
}

#[tokio::test]
async fn one_persons_move_touches_nothing_of_anothers() {
    let mut fixture = fixture().await;
    kept(&fixture.server, "The harbour is open to all", &[], None).await;
    moved(&mut fixture, 1).await;
    let alex = fixture.server.second_user("alex@example.com").await;

    let status = status_of(&alex).await;
    let (starting, starting_body) = alex.json(alex.post("/api/v1/memories-app/move")).await;
    let (leaving, _) = alex.json(alex.post("/api/v1/memories-app/go-back")).await;
    let (choosing, _) = alex.json(alex.put("/api/v1/memories-app/places/every_group").json(&json!({"to": null}))).await;

    assert_eq!((&status["rows"], &status["refused"]), (&json!([]), &json!([])), "{status}");
    assert_eq!((starting, &starting_body["error"], leaving, choosing), (409, &json!("not_connected"), 204, 404), "{starting_body}");
    assert!(status_of(&fixture.server.user).await["in_use_since"].is_string());
}
