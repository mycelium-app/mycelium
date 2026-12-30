use crate::api_access::insert_token;
use crate::common::memories::{EVERY_GROUP, Session, call, connected_with, create_bank, group_with_claim, heard, machine, memory, opened, private_chat_provider, says, status_where, text_of, update};
use crate::common::{NodeLink, Server, eventually, next_matching};
use crate::group_connections::working_conversation;
use chrono::{DateTime, Utc};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use serde_json::{Value, json};
use uuid::Uuid;

const FIRST: &str = "The harbour gate refuses connections until the jump host allows it";
const HIDDEN: &str = "The harbour gate of orion refuses connections at night";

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
    first: Uuid,
}

async fn fixture() -> Fixture {
    let server = Server::start().await;
    let (mut laptop, _) = machine(&server, "laptop").await;
    let mut agent = server.online_node("agent-node").await;
    let atlas = group_with_claim(&server, "atlas", "/atlas").await;
    let orion = group_with_claim(&server, "orion", "/orion").await;
    let chat = working_conversation(&server, &mut agent, "Deploy", "/atlas/app").await;
    let (atlas_place, orion_place, first) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let session = connected_with(&server, &mut laptop, first, FIRST).await;
    let rules = json!({
        "groups": [{"id": atlas_place, "name": "atlas"}, {"id": orion_place, "name": "orion"}],
        "agents": [
            {"group": atlas_place, "read": [EVERY_GROUP, {"group": atlas_place}]},
            {"group": orion_place, "read": [EVERY_GROUP, {"group": orion_place}]},
            {"group": null, "read": [EVERY_GROUP]},
        ],
    });
    says(&mut laptop, &session, json!({"rules": rules})).await;
    changed(&mut laptop, &session, json!({first.to_string(): memory(first, FIRST, json!({"group": atlas_place}))})).await;
    sqlx::query("update memories_connections set in_use_since = now(), group_places = $1")
        .bind(json!({atlas.to_string(): atlas_place, orion.to_string(): orion_place}))
        .execute(&server.pool)
        .await
        .unwrap();

    Fixture { server, laptop, session, agent, chat, atlas, orion, atlas_place, orion_place, first }
}

async fn recall(fixture: &Fixture, chat: Option<Uuid>, arguments: Value) -> Value {
    call(&fixture.server, &fixture.agent.token, chat, "recall", arguments).await["result"].clone()
}

async fn found(fixture: &Fixture, chat: Option<Uuid>) -> String {
    text_of(&call(&fixture.server, &fixture.agent.token, chat, "recall", json!({"query": "harbour", "limit": 20})).await)
}

async fn chat_in(fixture: &mut Fixture, folder: &str) -> Uuid {
    working_conversation(&fixture.server, &mut fixture.agent, "Deploy", folder).await
}

async fn stayed(server: &Server, text: &str, group: Option<Uuid>) -> Uuid {
    let scope = group.map_or_else(|| "global".to_string(), |group| format!("group:{group}"));
    let id = sqlx::query_scalar::<_, Uuid>("insert into memories (text, scopes, created_by, owner) values ($1, $2, 'Sam', (select id from users order by created_at limit 1)) returning id")
        .bind(text)
        .bind(vec![scope])
        .fetch_one(&server.pool)
        .await
        .unwrap();
    sqlx::query("insert into memories_stayed (memory_id) values ($1)").bind(id).execute(&server.pool).await.unwrap();

    id
}

async fn asked(link: &mut NodeLink, session: &Session) -> Value {
    loop {
        let line = heard(link, session.id).await;

        if !line["ask"]["request"]["remember"].is_null() {
            return line["ask"].clone();
        }
    }
}

async fn changed(link: &mut NodeLink, session: &Session, memories: Value) {
    says(link, session, json!({"update": {"memories": memories}})).await;

    while heard(link, session.id).await != json!("applied") {}
}

async fn answered(link: &mut NodeLink, session: &Session, ask: &Value, answer: Value) {
    says(link, session, json!({"answer": {"id": ask["id"], "answer": answer}})).await;
}

async fn remembered(fixture: &mut Fixture, arguments: Value, answer: impl Fn(Uuid) -> Value) -> (Value, Value) {
    let calling = call(&fixture.server, &fixture.agent.token, Some(fixture.chat), "remember", arguments);
    let answering = async {
        let ask = asked(&mut fixture.laptop, &fixture.session).await;
        let sent = ask["request"]["remember"].clone();
        let id = sent["id"].as_str().unwrap().parse().unwrap();
        answered(&mut fixture.laptop, &fixture.session, &ask, answer(id)).await;

        sent
    };
    let (body, sent) = tokio::join!(calling, answering);

    (body["result"].clone(), sent)
}

fn said(result: &Value) -> (&str, bool) {
    (result["content"][0]["text"].as_str().unwrap(), result["isError"].as_bool().unwrap())
}

async fn learned(server: &Server) -> Vec<(String, String, Option<Uuid>, Option<String>)> {
    sqlx::query_as::<_, (String, String, Option<Uuid>, Option<String>)>("select text, state, saved_as, reason from memories_learned order by learned_at, id").fetch_all(&server.pool).await.unwrap()
}

async fn learned_at(server: &Server, text: &str) -> (Uuid, i64) {
    let (id, at) = sqlx::query_as::<_, (Uuid, DateTime<Utc>)>("select id, learned_at from memories_learned where text = $1").bind(text).fetch_one(&server.pool).await.unwrap();

    (id, at.timestamp_millis())
}

async fn offline(mut fixture: Fixture) -> Fixture {
    let (id, token) = (fixture.laptop.id, fixture.laptop.token.clone());
    drop(fixture.laptop);
    status_where(&fixture.server, "off since", |status| !status["off_since"].is_null()).await;
    fixture.laptop = fixture.server.connect_node(id, &token).await;

    fixture
}

#[tokio::test]
async fn recall_finds_the_copy_a_waiting_one_one_that_stayed_and_a_banked_one_and_says_what_it_used() {
    let mut fixture = fixture().await;
    let bank = create_bank(&fixture.server, "Health", "private", vec![]).await;
    sqlx::query("insert into memories (text, scopes, created_by, owner, bank_id) values ('The harbour clinic is banked', '{global}', 'Sam', (select id from users order by created_at limit 1), $1::uuid)").bind(bank["id"].as_str().unwrap()).execute(&fixture.server.pool).await.unwrap();
    stayed(&fixture.server, "The harbour ferry stayed in Mycelium", Some(fixture.atlas)).await;
    sqlx::query("insert into memories (text, scopes, created_by, owner) values ('The harbour crane was never moved or kept', '{global}', 'Sam', (select id from users order by created_at limit 1))").execute(&fixture.server.pool).await.unwrap();
    remembered(&mut fixture, json!({"text": "The harbour lamp is waiting"}), |_| json!({"unavailable": {}})).await;

    let cloud = found(&fixture, Some(fixture.chat)).await;
    let used = loop {
        let line = heard(&mut fixture.laptop, fixture.session.id).await;

        if !line["ask"]["request"]["used"].is_null() {
            break line["ask"]["request"].clone();
        }
    };
    private_chat_provider(&fixture.server, fixture.chat, "private").await;
    let private = found(&fixture, Some(fixture.chat)).await;
    let fixture = offline(fixture).await;
    let unreached = found(&fixture, Some(fixture.chat)).await;

    for text in [FIRST, "The harbour ferry stayed in Mycelium", "The harbour lamp is waiting"] {
        assert!(cloud.contains(text), "{text}: {cloud}");
    }

    assert!(cloud.contains("scope=\"group:atlas\""), "{cloud}");
    assert!(!cloud.contains("crane") && !cloud.contains("clinic"), "{cloud}");
    assert!(private.contains("clinic"), "{private}");
    assert_eq!(unreached, private);
    assert_eq!(used, json!({"used": {"chat": fixture.chat, "group": fixture.atlas_place, "memories": [fixture.first]}}));
}

async fn searched(fixture: &Fixture, token: &str) -> Value {
    let anonymous = fixture.server.anonymous();
    let (status, body) = anonymous.json(anonymous.get("/api/v1/knowledge/search?q=harbour").header("authorization", format!("Bearer {token}"))).await;
    assert_eq!(status, 200, "{body}");

    body
}

async fn notice(fixture: &mut Fixture, chat: Uuid) -> String {
    let updates = [
        json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "execute", "rawInput": {"command": "ssh atlas.example.com uptime"}}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed", "rawOutput": {"stderr": "harbour gate refused the connections"}}),
    ];

    for (seq, update) in (3..).zip(updates) {
        fixture.agent.send(NodeToControl::AcpUpdate { conversation_id: chat, seq, update: json!({"sessionId": format!("acp-{chat}"), "update": update}) }).await;
    }

    let (request_id, text) = next_matching(&mut fixture.agent, |message| match message {
        ControlToNode::Steer { request_id, text, .. } => Some((*request_id, text.clone())),
        _ => None,
    })
    .await;
    fixture.agent.send(NodeToControl::Steered { request_id, outcome: "injected".into(), error: None }).await;

    text
}

#[tokio::test]
async fn a_memory_of_a_group_the_chat_may_not_read_changes_no_answer() {
    let mut fixture = fixture().await;
    let (token_id, token) = insert_token(&fixture.server, None, None).await;
    sqlx::query("update client_tokens set conversation_id = $2 where id = $1").bind(token_id).bind(fixture.chat).execute(&fixture.server.pool).await.unwrap();
    let (earlier, later) = (chat_in(&mut fixture, "/atlas/app").await, chat_in(&mut fixture, "/atlas/app").await);
    let asks = [json!({"query": "harbour"}), json!({"query": "harbour", "groups": "all"}), json!({"query": "harbour", "groups": []}), json!({"query": "night", "groups": ["atlas"]})];
    let mut before = Vec::new();

    for ask in &asks {
        before.push(recall(&fixture, Some(fixture.chat), ask.clone()).await);
    }

    let search_before = searched(&fixture, &token).await;
    let notice_before = notice(&mut fixture, earlier).await;

    let hidden = Uuid::new_v4();
    changed(&mut fixture.laptop, &fixture.session, json!({hidden.to_string(): memory(hidden, HIDDEN, json!({"group": fixture.orion_place}))})).await;
    stayed(&fixture.server, "The harbour gate of orion refuses connections and stayed", Some(fixture.orion)).await;
    sqlx::query("insert into memories_learned (id, owner, created_by, text, runtime_group, every_group, state, learned_at) values ($1, (select id from users order by created_at limit 1), 'Alex', 'The harbour gate of orion refuses connections and waits', $2, false, 'waiting', now())")
        .bind(Uuid::new_v4())
        .bind(fixture.orion_place)
        .execute(&fixture.server.pool)
        .await
        .unwrap();

    for (ask, before) in asks.iter().zip(before) {
        assert_eq!(recall(&fixture, Some(fixture.chat), ask.clone()).await, before, "{ask}");
    }

    assert_eq!(searched(&fixture, &token).await, search_before);
    assert_eq!(notice(&mut fixture, later).await, notice_before);
    assert!(notice_before.contains(FIRST), "{notice_before}");
}

#[tokio::test]
async fn a_group_that_may_not_be_read_answers_as_one_that_does_not_exist() {
    let fixture = fixture().await;

    let hidden = recall(&fixture, Some(fixture.chat), json!({"query": "harbour", "groups": ["orion"]})).await;
    let missing = recall(&fixture, Some(fixture.chat), json!({"query": "harbour", "groups": ["nowhere"]})).await;

    assert_eq!(said(&hidden), ("No group is called orion. Use a group name, or groups: \"all\".", true));
    assert_eq!(said(&missing), ("No group is called nowhere. Use a group name, or groups: \"all\".", true));
}

#[tokio::test]
async fn a_memory_moved_and_then_forgotten_is_not_found_although_mycelium_still_has_it() {
    let mut fixture = fixture().await;
    let original = sqlx::query_scalar::<_, Uuid>("insert into memories (text, scopes, created_by, owner) values ('The harbour flag was moved', '{global}', 'Sam', (select id from users order by created_at limit 1)) returning id").fetch_one(&fixture.server.pool).await.unwrap();
    let id = Uuid::new_v4();
    let mut moved = memory(id, "The harbour flag was moved", json!(EVERY_GROUP));
    moved["original"] = json!(original);
    changed(&mut fixture.laptop, &fixture.session, json!({id.to_string(): moved})).await;
    assert!(found(&fixture, Some(fixture.chat)).await.contains("flag"));

    changed(&mut fixture.laptop, &fixture.session, json!({id.to_string(): null})).await;

    assert!(!found(&fixture, Some(fixture.chat)).await.contains("flag"));
}

#[tokio::test]
async fn a_memory_in_a_bank_any_model_may_read_is_found_only_if_it_stayed() {
    let mut fixture = fixture().await;
    let bank = create_bank(&fixture.server, "Shared", "cloud", vec![]).await;
    let insert = "insert into memories (text, scopes, created_by, owner, bank_id) values ($1, '{global}', 'Sam', (select id from users order by created_at limit 1), $2::uuid) returning id";
    let original = sqlx::query_scalar::<_, Uuid>(insert).bind("The harbour flag was moved").bind(bank["id"].as_str().unwrap()).fetch_one(&fixture.server.pool).await.unwrap();
    let kept = sqlx::query_scalar::<_, Uuid>(insert).bind("The harbour anchor stayed").bind(bank["id"].as_str().unwrap()).fetch_one(&fixture.server.pool).await.unwrap();
    sqlx::query("insert into memories_stayed (memory_id) values ($1)").bind(kept).execute(&fixture.server.pool).await.unwrap();
    let id = Uuid::new_v4();
    let mut moved = memory(id, "The harbour flag was moved", json!(EVERY_GROUP));
    moved["original"] = json!(original);
    changed(&mut fixture.laptop, &fixture.session, json!({id.to_string(): moved})).await;
    changed(&mut fixture.laptop, &fixture.session, json!({id.to_string(): null})).await;

    let found = found(&fixture, Some(fixture.chat)).await;

    assert!(found.contains("anchor") && !found.contains("flag"), "{found}");
}

#[tokio::test]
async fn a_group_without_a_match_a_chat_without_a_group_and_missing_rules_read_only_what_is_theirs() {
    let mut fixture = fixture().await;
    let shared = Uuid::new_v4();
    changed(&mut fixture.laptop, &fixture.session, json!({shared.to_string(): memory(shared, "The harbour map is for every group", json!(EVERY_GROUP))})).await;
    let kept = group_with_claim(&fixture.server, "sam", "/sam").await;
    stayed(&fixture.server, "The harbour diary stayed with sam", Some(kept)).await;
    let (unmatched, loose) = (chat_in(&mut fixture, "/sam/app").await, chat_in(&mut fixture, "/elsewhere").await);

    let unmatched = found(&fixture, Some(unmatched)).await;
    let loose = found(&fixture, Some(loose)).await;
    let unnamed = found(&fixture, None).await;
    sqlx::query("update memories_connections set rules = null").execute(&fixture.server.pool).await.unwrap();
    let unruled = found(&fixture, Some(fixture.chat)).await;

    assert!(unmatched.contains("map") && unmatched.contains("diary") && !unmatched.contains(FIRST), "{unmatched}");

    for text in [&loose, &unnamed] {
        assert!(text.contains("map") && !text.contains("diary") && !text.contains(FIRST), "{text}");
    }

    assert_eq!(unruled, "No memories match that query.");
}

#[tokio::test]
async fn remember_saves_in_memories_and_the_next_recall_finds_it() {
    let mut fixture = fixture().await;
    let text = "The harbour bell rings at noon";
    let place = fixture.atlas_place;

    let (result, sent) = remembered(&mut fixture, json!({"text": text}), |id| json!({"saved": {"memory": memory(id, text, json!({"group": place})), "is_asked": false}})).await;
    let (id, at) = learned_at(&fixture.server, text).await;

    assert_eq!(sent, json!({"id": id, "at": at, "chat": fixture.chat, "group": place, "project": null, "text": text, "for": "group", "approved": false}));
    assert_eq!(said(&result), (format!("Remembered as {id}, shared with the atlas group.").as_str(), false));
    assert_eq!(learned(&fixture.server).await, [(text.to_string(), "saved".to_string(), None, None)]);
    assert!(found(&fixture, Some(fixture.chat)).await.contains(&id.to_string()));
}

#[tokio::test]
async fn remember_for_every_group_says_when_the_person_is_asked_in_memories() {
    let mut fixture = fixture().await;
    let text = "The harbour pilot is Alex";
    let (place, other) = (fixture.atlas_place, Uuid::new_v4());

    let (result, sent) = remembered(&mut fixture, json!({"text": text, "scope": "global"}), |_| json!({"saved": {"memory": memory(other, text, json!({"group": place})), "is_asked": true}})).await;

    assert_eq!(sent["for"], "every_group");
    assert_eq!(said(&result), (format!("Remembered as {other}, shared with the atlas group. The person is asked in Memories whether every group may know it.").as_str(), false));
    assert_eq!(learned(&fixture.server).await, [(text.to_string(), "saved".to_string(), Some(other), None)]);
    assert!(found(&fixture, Some(fixture.chat)).await.contains(&other.to_string()));
}

#[tokio::test]
async fn a_refused_memory_is_dropped_and_an_unanswered_one_is_kept_for_the_same_group() {
    let mut fixture = fixture().await;

    let (refused, _) = remembered(&mut fixture, json!({"text": "The harbour code is secret"}), |_| json!({"refused": {"message": "That looks like a password."}})).await;
    let (kept, _) = remembered(&mut fixture, json!({"text": "The harbour tide turns twice"}), |_| json!({"unavailable": {}})).await;
    let (id, _) = learned_at(&fixture.server, "The harbour tide turns twice").await;
    let elsewhere = chat_in(&mut fixture, "/orion/app").await;

    assert_eq!(said(&refused), ("Nothing was stored. That looks like a password.", true));
    assert_eq!(said(&kept), (format!("Kept as {id}. It is saved in Memories when laptop is back, and recalled for the same group until then.").as_str(), false));
    assert_eq!(learned(&fixture.server).await, [("The harbour tide turns twice".to_string(), "waiting".to_string(), None, None)]);
    assert!(found(&fixture, Some(fixture.chat)).await.contains("tide turns"));
    assert!(!found(&fixture, Some(elsewhere)).await.contains("tide turns"));
}

#[tokio::test]
async fn remember_stores_nothing_when_it_may_not() {
    let mut fixture = fixture().await;
    create_bank(&fixture.server, "Shared", "cloud", vec![]).await;
    group_with_claim(&fixture.server, "sam", "/sam").await;
    let stays = chat_in(&mut fixture, "/sam/app").await;
    let cases = [
        (Some(fixture.chat), json!({"text": "Banked", "bank": "Shared"}), "Nothing was stored. Every model may use the Shared bank, so keep this without a bank: leave bank out."),
        (None, json!({"text": "Nameless"}), "Nothing was stored. Mycelium does not know which conversation this is."),
        (Some(fixture.chat), json!({"text": "a".repeat(4001)}), "Nothing was stored. Keep a memory under 4,000 characters."),
        (Some(stays), json!({"text": "Private", "scope": "global"}), "Nothing was stored. The sam group stays in Mycelium. Choose where it goes in Settings, Mycelium Next Migration."),
    ];

    for (chat, arguments, refusal) in cases {
        let body = call(&fixture.server, &fixture.agent.token, chat, "remember", arguments).await;

        assert_eq!(said(&body["result"]), (refusal, true));
    }

    assert!(learned(&fixture.server).await.is_empty());
}

#[tokio::test]
async fn waiting_memories_are_sent_in_order_once_the_machine_is_back_and_a_refused_one_keeps_its_text() {
    let mut fixture = offline(fixture().await).await;
    let texts = ["The harbour office opens early", "The harbour office closes late"];

    for text in texts {
        let kept = call(&fixture.server, &fixture.agent.token, Some(fixture.chat), "remember", json!({"text": text})).await;
        assert!(text_of(&kept).starts_with("Kept as "), "{kept}");
    }

    fixture.laptop.hello(vec![]).await;
    fixture.laptop.send(NodeToControl::MemoriesFound { found: true }).await;
    fixture.session = opened(&mut fixture.laptop).await;
    says(&mut fixture.laptop, &fixture.session, json!("connected")).await;
    says(&mut fixture.laptop, &fixture.session, json!("complete")).await;
    let first = asked(&mut fixture.laptop, &fixture.session).await;
    let (first_id, first_at) = learned_at(&fixture.server, texts[0]).await;
    answered(&mut fixture.laptop, &fixture.session, &first, json!({"saved": {"memory": memory(first_id, texts[0], json!({"group": fixture.atlas_place})), "is_asked": false}})).await;
    let second = asked(&mut fixture.laptop, &fixture.session).await;
    let (second_id, second_at) = learned_at(&fixture.server, texts[1]).await;
    answered(&mut fixture.laptop, &fixture.session, &second, json!({"refused": {"message": "Too vague."}})).await;
    eventually("the refusal", || async { (learned(&fixture.server).await[1].1 == "refused").then_some(()) }).await;

    let sent = |ask: &Value| (ask["request"]["remember"]["id"].clone(), ask["request"]["remember"]["at"].clone());
    assert_eq!((sent(&first), sent(&second)), ((json!(first_id), json!(first_at)), (json!(second_id), json!(second_at))));
    assert_eq!(learned(&fixture.server).await, [(texts[0].to_string(), "saved".to_string(), None, None), (texts[1].to_string(), "refused".to_string(), None, Some("Too vague.".to_string()))]);
}

async fn told(server: &Server, chat: Uuid, wanted: &str) {
    eventually(wanted, || async {
        let (_, queue) = server.user.json(server.user.get(&format!("/api/v1/conversations/{chat}/queue"))).await;

        queue.as_array().unwrap().iter().any(|item| item["text"] == wanted).then_some(())
    })
    .await;
}

#[tokio::test]
async fn the_person_allows_or_declines_what_every_conversation_would_know_and_an_agent_cannot() {
    let mut fixture = fixture().await;
    let text = "The harbour gate opens at noon";

    let (asking, _) = remembered(&mut fixture, json!({"text": text, "scope": "global"}), |_| json!("ask_first")).await;
    let (_, cards) = fixture.server.user.json(fixture.server.user.get("/api/v1/memory-approvals")).await;
    let card = cards[0].clone();
    let id = card["id"].as_str().unwrap().to_string();
    let (_, agents) = insert_token(&fixture.server, Some(&["full"]), None).await;
    let anonymous = fixture.server.anonymous();
    let (forbidden, body) = anonymous.json(anonymous.post(&format!("/api/v1/memory-approvals/{id}/approve")).header("authorization", format!("Bearer {agents}"))).await;

    assert_eq!(said(&asking), ("Nothing is stored yet. The person is asked whether every conversation may know this, and you will be told.", false));
    assert_eq!((&card["state"], &card["text"], &card["conversation_id"]), (&json!("requested"), &json!(text), &json!(fixture.chat)), "{card}");
    assert_eq!((forbidden, body["error"].as_str()), (403, Some("full_access_required")), "{body}");

    let approving = fixture.server.user.json(fixture.server.user.post(&format!("/api/v1/memory-approvals/{id}/approve")));
    let answering = async {
        let ask = asked(&mut fixture.laptop, &fixture.session).await;
        let saved = json!({"saved": {"memory": memory(id.parse().unwrap(), text, json!(EVERY_GROUP)), "is_asked": false}});
        answered(&mut fixture.laptop, &fixture.session, &ask, saved).await;

        ask["request"]["remember"]["approved"].clone()
    };
    let ((status, approved), is_approved) = tokio::join!(approving, answering);

    assert_eq!((status, &approved["state"], is_approved), (200, &json!("approved"), json!(true)), "{approved}");
    told(&fixture.server, fixture.chat, &format!("I allowed it: every conversation may now recall \"{text}\".")).await;

    remembered(&mut fixture, json!({"text": "The harbour is closed", "scope": "global"}), |_| json!("ask_first")).await;
    let (second, _) = learned_at(&fixture.server, "The harbour is closed").await;
    let (status, declined) = fixture.server.user.json(fixture.server.user.post(&format!("/api/v1/memory-approvals/{second}/decline"))).await;

    assert_eq!((status, &declined["state"]), (200, &json!("declined")), "{declined}");
    told(&fixture.server, fixture.chat, "I did not allow every conversation to know \"The harbour is closed\". Nothing was stored.").await;
    assert!(!found(&fixture, Some(fixture.chat)).await.contains("is closed"));
}

#[tokio::test]
async fn memories_cannot_be_changed_over_http_while_memories_is_in_use() {
    let fixture = fixture().await;
    let id = stayed(&fixture.server, "The harbour ledger stayed", None).await;
    let user = &fixture.server.user;
    let requests = [
        user.patch(&format!("/api/v1/memories/{id}")).json(&json!({"text": "Changed"})),
        user.delete(&format!("/api/v1/memories/{id}")),
        user.put(&format!("/api/v1/memories/{id}/bank")).json(&json!({"bank_id": null})),
    ];

    for request in requests {
        let (status, body) = user.json(request).await;

        assert_eq!((status, body["error"].as_str(), body["message"].as_str()), (409, Some("moved_to_memories"), Some("Memories is in use. Change memories in the Memories window.")), "{body}");
    }
}

#[tokio::test]
async fn while_memories_is_not_in_use_remember_and_recall_send_it_nothing() {
    let server = Server::start().await;
    let (mut laptop, _) = machine(&server, "laptop").await;
    let mut agent = server.online_node("agent-node").await;
    let session = connected_with(&server, &mut laptop, Uuid::new_v4(), FIRST).await;
    let chat = working_conversation(&server, &mut agent, "Deploy", "/atlas/app").await;

    call(&server, &agent.token, Some(chat), "remember", json!({"text": "The harbour stays local"})).await;
    let found = text_of(&call(&server, &agent.token, Some(chat), "recall", json!({"query": "harbour"})).await);

    assert!(found.contains("stays local") && !found.contains(FIRST), "{found}");
    update(&mut laptop, &session, json!({})).await;
}
