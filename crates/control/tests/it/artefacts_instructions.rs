use crate::artefacts_app::use_unreachable_artefacts;
use crate::assistants::create;
use crate::common::{self, NodeLink, Server, call_tool, eventually, next_matching};
use crate::group_connections::{group, queue, text, working_conversation};
use crate::team::{self, DUTY, SANDBOXING_NODE};
use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::routing::any;
use mycelium_proto::link::ControlToNode;
use serde_json::{Value, json};
use uuid::Uuid;

const EVERY_CHAT: u128 = 1;
const OF_THE_ASSISTANT: u128 = 2;

fn entry(page: u128, text: &str, version: i64) -> Value {
    json!({"id": Uuid::from_u128(page), "groups": null, "title": "All groups", "text": text, "version": version, "editedAt": "2027-01-04T11:40:00Z"})
}

fn assistant_entry(assistant: &str, text: &str) -> Value {
    json!({"id": Uuid::from_u128(OF_THE_ASSISTANT), "groups": [], "assistant": assistant, "title": "Keeper", "text": text, "version": 1, "editedAt": "2027-01-04T11:40:00Z"})
}

async fn keep_copy(server: &Server, instructions: Value, swarm: Value) {
    sqlx::query("insert into artefacts_copies (owner, instructions, swarm, received_at) values ((select id from users limit 1), $1, $2, now()) on conflict (owner) do update set instructions = excluded.instructions, swarm = excluded.swarm")
        .bind(sqlx::types::Json(instructions))
        .bind(sqlx::types::Json(swarm))
        .execute(&server.pool)
        .await
        .unwrap();
}

async fn use_copy(server: &Server, instructions: Value, swarm: Value) {
    use_unreachable_artefacts(server).await;
    sqlx::query("insert into moved_to_artefacts (owner, host) values ((select id from users limit 1), '127.0.0.1')").execute(&server.pool).await.unwrap();
    keep_copy(server, instructions, swarm).await;
}

async fn save(server: &Server, text: &str) -> (u16, Value) {
    server.user.json(server.user.put("/api/v1/instructions/global").json(&json!({"text": text}))).await
}

async fn go_back(server: &Server) {
    let (status, body) = server.user.json(server.user.post("/api/v1/artefacts-app/go-back")).await;
    assert_eq!(status, 204, "{body}");
}

async fn instructions(server: &Server) -> Value {
    let (status, body) = server.user.json(server.user.get("/api/v1/instructions")).await;
    assert_eq!(status, 200, "{body}");

    body
}

async fn assistant(server: &Server, id: &str) -> Value {
    let (status, body) = server.user.json(server.user.get(&format!("/api/v1/assistants/{id}"))).await;
    assert_eq!(status, 200, "{body}");

    body
}

async fn read(server: &Server, link: &NodeLink, chat: Uuid) -> String {
    text(&call_tool(server, &link.token, chat, "get_instructions", json!({})).await)
}

fn revision_in(read: &str) -> String {
    read.lines().find_map(|line| line.strip_prefix("Revision: ")).unwrap().to_string()
}

async fn sent_to_node(link: &mut NodeLink, wanted: &str) {
    next_matching(link, |message| match message {
        ControlToNode::Instructions { global, .. } => (global.as_deref() == Some(wanted)).then_some(()),
        _ => None,
    })
    .await;
}

#[tokio::test]
async fn a_chat_a_node_and_an_assistant_get_the_text_from_artefacts_and_mycelium_s_own_after_going_back() {
    let server = Server::start().await;
    let (status, body) = save(&server, "Mycelium rules.").await;
    assert_eq!(status, 200, "{body}");
    let mut link = server.online_node("willow").await;
    let chat = working_conversation(&server, &mut link, "Plan the release", "/work/slop/app").await;
    let made = create(&server.user, json!({"name": "Keeper", "instructions": "Own duties."})).await;
    let keeper = made["id"].as_str().unwrap();
    use_copy(&server, json!([entry(EVERY_CHAT, "Rules from Artefacts.", 1), assistant_entry(keeper, "Duties from Artefacts.")]), json!([])).await;

    let (status, body) = server.user.json(server.user.post(&format!("/api/v1/nodes/{}/instructions/take-over", link.id))).await;
    assert_eq!(status, 202, "{body}");
    sent_to_node(&mut link, "Rules from Artefacts.").await;
    let followed = read(&server, &link, chat).await;
    assert!(followed.ends_with("Rules from Artefacts.") && revision_in(&followed).starts_with("artefacts-"), "{followed}");
    let shown = assistant(&server, keeper).await;
    assert_eq!(shown["instructions"], "Duties from Artefacts.");
    assert_eq!(shown["instructions_url"], format!("http://127.0.0.1:1/pages/{}", Uuid::from_u128(OF_THE_ASSISTANT)));
    let listed = instructions(&server).await;
    assert_eq!((&listed["follows_artefacts"], &listed["layers"][0]["text"]), (&json!(true), &json!("Rules from Artefacts.")), "{listed}");
    assert_eq!(listed["layers"][0]["artefacts_url"], format!("http://127.0.0.1:1/pages/{}", Uuid::from_u128(EVERY_CHAT)));

    go_back(&server).await;

    sent_to_node(&mut link, "Mycelium rules.").await;
    let own = read(&server, &link, chat).await;
    assert!(own.ends_with("Mycelium rules."), "{own}");
    assert_eq!(assistant(&server, keeper).await["instructions"], "Own duties.");
    assert_eq!(instructions(&server).await["follows_artefacts"], false);
}

#[tokio::test]
async fn the_revision_changes_when_a_version_changes_and_not_otherwise() {
    let server = Server::start().await;
    use_copy(&server, json!([entry(EVERY_CHAT, "Be brief.", 1)]), json!([])).await;
    let first = instructions(&server).await["revision"].clone();

    keep_copy(&server, json!([entry(EVERY_CHAT, "Be brief.", 1)]), json!([])).await;
    assert_eq!(instructions(&server).await["revision"], first);

    keep_copy(&server, json!([entry(EVERY_CHAT, "Be briefer.", 2)]), json!([])).await;
    assert_ne!(instructions(&server).await["revision"], first);
}

#[tokio::test]
async fn saving_pulling_and_approving_are_refused_once_the_instructions_moved_and_declining_works() {
    let server = Server::start().await;
    let mut link = server.online_node("willow").await;
    let chat = working_conversation(&server, &mut link, "Plan the release", "/work/slop/app").await;
    let revision = revision_in(&read(&server, &link, chat).await);
    let proposed = call_tool(&server, &link.token, chat, "propose_instructions_edit", json!({"text": "Be brief.", "base_revision": revision, "reason": "Sam asked"})).await;
    assert_eq!(proposed["isError"], false, "{proposed}");
    let made = create(&server.user, json!({"name": "Keeper", "instructions": "Own duties."})).await;
    let keeper = made["id"].as_str().unwrap();
    let (_, listed) = server.user.json(server.user.get("/api/v1/instruction-proposals")).await;
    let proposal = listed[0]["id"].as_str().unwrap().to_string();
    use_copy(&server, json!([]), json!([])).await;

    let refused = [
        save(&server, "Changed.").await,
        server.user.json(server.user.post("/api/v1/instructions/pull")).await,
        server.user.json(server.user.post(&format!("/api/v1/instruction-proposals/{proposal}/approve"))).await,
        server.user.json(server.user.patch(&format!("/api/v1/assistants/{keeper}")).json(&json!({"instructions": "Changed."}))).await,
    ];

    for (status, body) in refused {
        assert_eq!((status, body["error"].as_str()), (409, Some("moved_to_artefacts")), "{body}");
    }

    let (status, body) = server.user.json(server.user.post(&format!("/api/v1/instruction-proposals/{proposal}/decline"))).await;
    assert_eq!(status, 200, "{body}");
}

#[tokio::test]
async fn a_proposal_says_when_artefacts_has_no_page_or_cannot_be_reached() {
    let server = Server::start().await;
    let mut link = server.online_node("willow").await;
    let chat = working_conversation(&server, &mut link, "Plan the release", "/work/slop/app").await;
    group(&server, "Work", "/work/elsewhere").await;
    use_copy(&server, json!([entry(EVERY_CHAT, "Be brief.", 1)]), json!([])).await;
    let revision = revision_in(&read(&server, &link, chat).await);
    let propose = |layer: &str, base: &str| call_tool(&server, &link.token, chat, "propose_instructions_edit", json!({"layer": layer, "text": "Be kind.", "base_revision": base, "reason": "Sam asked"}));

    let without_page = propose("Work", "none").await;
    let unreachable = propose("global", &revision).await;

    assert_eq!(text(&without_page), "Nothing was proposed. The Work instructions have no page in Artefacts yet. Try again in a minute.");
    assert_eq!(text(&unreachable), "Artefacts at 127.0.0.1 cannot be reached. Try again in a minute.");
}

#[tokio::test]
async fn a_role_is_read_from_the_copy_and_a_duty_keeps_it_after_the_page_is_gone() {
    let server = team::fast_server().await;
    let mut link = server.online_node_as("willow", SANDBOXING_NODE).await;
    let agent = team::team_agent(&server, &mut link).await;
    let team_page = sqlx::query_scalar::<_, Uuid>("select id from knowledge_pages where builtin_key = 'team'").fetch_one(&server.pool).await.unwrap();
    let role = |page: u128, title: &str, position: i64| json!({"id": Uuid::from_u128(page), "parentId": team_page, "title": title, "text": "Watches the tide.", "position": position, "version": 1, "editedAt": "2027-01-04T11:40:00Z"});
    use_copy(&server, json!([]), json!([role(4, "Harbour keeper", 1), role(3, "Tide watcher", 0)])).await;

    let (status, roles) = server.user.json(server.user.get("/api/v1/team-roles")).await;
    assert_eq!(status, 200, "{roles}");
    let named: Vec<&str> = roles.as_array().unwrap().iter().filter_map(|role| role["name"].as_str()).collect();
    assert_eq!(named, vec!["Tide watcher", "Harbour keeper"]);
    assert_eq!(roles[0]["path"], "Swarm/Team/Tide watcher");
    let duty = team::put_duty(&server, &agent, json!({"text": DUTY, "role_page_id": Uuid::from_u128(3), "wake_every_seconds": 3600})).await;
    assert_eq!(duty["role"], "Tide watcher");

    keep_copy(&server, json!([]), json!([])).await;

    let duty = team::duty_of(&server, &agent).await;
    assert_eq!((&duty["role"], &duty["role_page_id"]), (&json!("Tide watcher"), &json!(Uuid::from_u128(3))), "{duty}");
}

#[tokio::test]
async fn an_assistant_without_a_page_keeps_its_own_instructions_and_an_empty_page_gives_none() {
    let server = Server::start().await;
    let made = create(&server.user, json!({"name": "Keeper", "instructions": "Own duties."})).await;
    let keeper = made["id"].as_str().unwrap();
    use_copy(&server, json!([]), json!([])).await;

    assert_eq!(assistant(&server, keeper).await["instructions"], "Own duties.");

    keep_copy(&server, json!([assistant_entry(keeper, "")]), json!([])).await;

    assert_eq!(assistant(&server, keeper).await["instructions"], "");
}

async fn say(mut socket: WebSocket, messages: Vec<Value>) {
    for message in messages {
        socket.send(Message::Text(message.to_string().into())).await.ok();
    }

    while socket.recv().await.is_some() {}
}

async fn instructions_socket(messages: Vec<Value>) -> String {
    let route = any(move |upgrade: WebSocketUpgrade| {
        let messages = messages.clone();

        async move { upgrade.on_upgrade(|socket| say(socket, messages)) }
    });

    common::serve(Router::new().route("/api/live/instructions", route)).await
}

#[tokio::test]
async fn a_declined_suggestion_is_told_to_its_chat_once_and_nothing_else_is() {
    let server = Server::start().await;
    let mut link = server.online_node("willow").await;
    let chat = working_conversation(&server, &mut link, "Plan the release", "/work/slop/app").await;
    let decision = |suggestion: &str, outcome: &str| json!({"suggestionId": suggestion, "chat": chat, "outcome": outcome, "reason": null, "decidedAt": "2027-01-04T11:55:00Z"});
    let first = json!({"instructions": [entry(EVERY_CHAT, "Be brief.", 1)], "decisions": [decision("turned-down", "declined"), decision("taken", "accepted"), decision("unknown", "declined")]});
    let last = json!({"instructions": [entry(EVERY_CHAT, "Be briefer.", 2)]});
    let origin = instructions_socket(vec![first.clone(), first, last]).await;
    use_copy(&server, json!([]), json!([])).await;
    sqlx::query("update artefacts_connections set origin = $1").bind(&origin).execute(&server.pool).await.unwrap();
    sqlx::query("insert into artefacts_suggestions (suggestion_id, owner, conversation_id, layer_name) select suggestion, (select id from users limit 1), $1, 'Global' from unnest(array['turned-down', 'taken']) as suggestion")
        .bind(chat)
        .execute(&server.pool)
        .await
        .unwrap();

    let restarted = Server::start_on(server.database_url.clone(), |_| {}).await;
    eventually("the last message", || async { (instructions(&restarted).await["layers"][0]["text"] == "Be briefer.").then_some(()) }).await;

    let waiting = queue(&restarted, chat).await;
    let told: Vec<&str> = waiting.iter().filter_map(|prompt| prompt["text"].as_str()).collect();
    assert_eq!(told, vec!["I declined the edit you proposed to the Global instructions. Do not edit the instruction files another way."]);
}
