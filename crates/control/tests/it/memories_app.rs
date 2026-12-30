use crate::api_access::insert_token;
use crate::common::{Client, NodeLink, Server, eventually, next_matching};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use serde_json::{Value, json};
use uuid::Uuid;

const EVERY_GROUP: &str = "every_group";

struct Session {
    id: Uuid,
    connect: Value,
}

async fn status_of(client: &Client) -> Value {
    let (status, body) = client.json(client.get("/api/v1/memories-app")).await;
    assert_eq!(status, 200, "{body}");

    body
}

async fn status_where(server: &Server, what: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    eventually(what, || async {
        let status = status_of(&server.user).await;

        wanted(&status).then_some(status)
    })
    .await
}

async fn say_found(server: &Server, link: &mut NodeLink) {
    link.send(NodeToControl::MemoriesFound { found: true }).await;
    let id = json!(link.id);
    status_where(server, "the machine to be offered", |status| status["machines"].as_array().unwrap().iter().any(|machine| machine["id"] == id)).await;
}

async fn machine(server: &Server, name: &str) -> (NodeLink, String) {
    let (mut link, token) = server.online_node_with_token(name, env!("CARGO_PKG_VERSION")).await;
    say_found(server, &mut link).await;

    (link, token)
}

async fn connect(client: &Client, node_id: Uuid) -> (u16, Value) {
    client.json(client.post("/api/v1/memories-app/connect").json(&json!({"node_id": node_id}))).await
}

async fn disconnect(client: &Client) -> (u16, Value) {
    client.json(client.delete("/api/v1/memories-app")).await
}

async fn heard(link: &mut NodeLink, session: Uuid) -> Value {
    let line = next_matching(link, |message| match message {
        ControlToNode::MemoriesLine { session_id, line } if *session_id == session => Some(line.clone()),
        _ => None,
    })
    .await;

    serde_json::from_str(&line).unwrap()
}

async fn opened(link: &mut NodeLink) -> Session {
    let id = next_matching(link, |message| match message {
        ControlToNode::MemoriesOpen { session_id } => Some(*session_id),
        _ => None,
    })
    .await;
    let connect = heard(link, id).await["connect"].clone();

    Session { id, connect }
}

async fn says(link: &mut NodeLink, session: &Session, message: Value) {
    link.send(NodeToControl::MemoriesLine { session_id: session.id, line: message.to_string() }).await;
}

async fn update(link: &mut NodeLink, session: &Session, memories: Value) {
    says(link, session, json!({"update": {"memories": memories}})).await;
    assert_eq!(heard(link, session.id).await, json!("applied"));
}

fn memory(id: Uuid, text: &str, place: Value) -> Value {
    json!({
        "id": id,
        "original": null,
        "text": text,
        "filed": {"place": place, "subject": "atlas", "heading": "Testing"},
        "learned": {"at": 1_798_000_000_000_u64, "by": "person", "said_by_person": true},
        "checked_at": null,
    })
}

async fn copied(server: &Server) -> Vec<String> {
    sqlx::query_scalar::<_, String>("select text from memories_copy order by text").fetch_all(&server.pool).await.unwrap()
}

async fn copy_where(server: &Server, wanted: &[&str]) {
    eventually("the copy", || async { (copied(server).await == wanted).then_some(()) }).await;
}

async fn token_kept(server: &Server) -> bool {
    sqlx::query_scalar::<_, bool>("select token is not null from memories_connections").fetch_one(&server.pool).await.unwrap()
}

async fn connected_with(server: &Server, link: &mut NodeLink, id: Uuid, text: &str) -> Session {
    let (status, body) = connect(&server.user, link.id).await;
    assert_eq!(status, 202, "{body}");
    let session = opened(link).await;
    says(link, &session, json!("connected")).await;
    update(link, &session, json!({id.to_string(): memory(id, text, json!(EVERY_GROUP))})).await;
    says(link, &session, json!("complete")).await;
    copy_where(server, &[text]).await;

    session
}

#[tokio::test]
async fn a_node_that_never_said_it_found_memories_is_not_offered() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;

    let status = status_of(&server.user).await;
    let (code, body) = connect(&server.user, link.id).await;

    assert_eq!((&status["machines"], &status["state"], &status["machine"]), (&json!([]), &json!("not_connected"), &Value::Null), "{status}");
    assert_eq!((code, body["error"].as_str()), (409, Some("memories_not_found")), "{body}");
    assert_eq!(body["message"], "That machine has no Memories. Open Memories there, then try again.");
}

#[tokio::test]
async fn connecting_sends_the_token_only_to_the_chosen_node_and_asks() {
    let server = Server::start().await;
    let (mut laptop, _) = machine(&server, "laptop").await;
    let (mut orion, _) = machine(&server, "orion").await;

    let (status, body) = connect(&server.user, laptop.id).await;
    assert_eq!(status, 202, "{body}");
    let first = opened(&mut laptop).await;

    assert_eq!((&first.connect["contract"], &first.connect["app"], &first.connect["address"], &first.connect["ask"]), (&json!(1), &json!("Mycelium"), &json!(server.base), &json!(true)));
    let token = first.connect["token"].as_str().unwrap().to_string();
    assert!(token.len() >= 43);
    assert!(!status_of(&server.user).await.to_string().contains(&token));

    let (status, body) = connect(&server.user, orion.id).await;
    assert_eq!(status, 202, "{body}");
    let second = opened(&mut orion).await;

    assert_ne!(second.connect["token"].as_str(), Some(token.as_str()));
}

#[tokio::test]
async fn waiting_and_then_allowed_shows_connected() {
    let server = Server::start().await;
    let (mut link, _) = machine(&server, "laptop").await;
    connect(&server.user, link.id).await;
    let session = opened(&mut link).await;

    says(&mut link, &session, json!("waiting")).await;
    let waiting = status_of(&server.user).await;
    says(&mut link, &session, json!("connected")).await;
    let connected = status_where(&server, "connected", |status| status["state"] == "connected").await;

    assert_eq!((&waiting["state"], &waiting["machine"]["name"]), (&json!("waiting"), &json!("laptop")), "{waiting}");
    assert_eq!((&connected["machine"]["id"], &connected["error"], &connected["off_since"]), (&json!(link.id), &Value::Null, &Value::Null), "{connected}");
}

#[tokio::test]
async fn an_answer_that_refuses_shows_why_and_the_next_connect_sends_another_token() {
    let server = Server::start().await;
    let (mut link, _) = machine(&server, "laptop").await;
    let answers = [
        (json!("denied"), "Mycelium was not allowed in the Memories window. Press Connect to ask again."),
        (json!("expired"), "Nobody answered in the Memories window. Press Connect to ask again."),
        (json!("no_network"), "Memories needs a network. Set one up in Runtime's settings on laptop."),
        (json!({"other_contract": {"contract": 2}}), "Memories on laptop is of another version. Update Mycelium Runtime and Mycelium, then press Connect."),
    ];
    let mut tokens = Vec::new();

    for (answer, error) in answers {
        connect(&server.user, link.id).await;
        let session = opened(&mut link).await;
        tokens.push(session.connect["token"].as_str().unwrap().to_string());

        says(&mut link, &session, answer).await;
        status_where(&server, error, |status| status["state"] == "not_connected" && status["error"] == error).await;

        assert!(!token_kept(&server).await, "{error}");
    }

    tokens.sort();
    tokens.dedup();
    assert_eq!(tokens.len(), 4);
}

#[tokio::test]
async fn the_copy_appears_at_complete_and_a_connection_that_breaks_before_keeps_the_old_one() {
    let server = Server::start().await;
    let (mut link, _) = machine(&server, "laptop").await;
    let (old, new) = (Uuid::new_v4(), Uuid::new_v4());
    connect(&server.user, link.id).await;
    let first = opened(&mut link).await;
    says(&mut link, &first, json!("connected")).await;
    update(&mut link, &first, json!({old.to_string(): memory(old, "Sam tests on atlas", json!(EVERY_GROUP))})).await;
    assert!(copied(&server).await.is_empty());
    says(&mut link, &first, json!("complete")).await;
    copy_where(&server, &["Sam tests on atlas"]).await;

    link.send(NodeToControl::MemoriesClosed { session_id: first.id, code: Some(75) }).await;
    let second = opened(&mut link).await;
    says(&mut link, &second, json!("connected")).await;
    update(&mut link, &second, json!({new.to_string(): memory(new, "Alex tests on orion", json!(EVERY_GROUP))})).await;
    link.send(NodeToControl::MemoriesClosed { session_id: second.id, code: Some(75) }).await;
    let third = opened(&mut link).await;

    assert_eq!((&second.connect["ask"], &third.connect["ask"]), (&json!(false), &json!(false)));
    assert_eq!(copied(&server).await, ["Sam tests on atlas"]);
}

#[tokio::test]
async fn an_update_changes_adds_and_deletes_and_is_confirmed_once_saved() {
    let server = Server::start().await;
    let (mut link, _) = machine(&server, "laptop").await;
    let (first, second, group, chat) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let session = connected_with(&server, &mut link, first, "Sam tests on atlas").await;
    let mut by_agent = memory(second, "Alex tests on orion", json!({"group": group}));
    by_agent["learned"]["by"] = json!({"agent": chat});

    update(&mut link, &session, json!({first.to_string(): memory(first, "Sam tests on the laptop", json!(EVERY_GROUP)), second.to_string(): by_agent})).await;
    assert_eq!(copied(&server).await, ["Alex tests on orion", "Sam tests on the laptop"]);
    let kept = sqlx::query_as::<_, (Option<Uuid>, Option<Uuid>)>("select group_id, chat from memories_copy where id = $1").bind(second).fetch_one(&server.pool).await.unwrap();
    assert_eq!(kept, (Some(group), Some(chat)));

    update(&mut link, &session, json!({first.to_string(): null})).await;
    assert_eq!(copied(&server).await, ["Alex tests on orion"]);
}

#[tokio::test]
async fn a_node_that_goes_offline_keeps_the_copy_and_is_not_asked_again_on_its_return() {
    let server = Server::start().await;
    let (mut link, token) = machine(&server, "laptop").await;
    let id = link.id;
    connected_with(&server, &mut link, Uuid::new_v4(), "Sam tests on atlas").await;

    drop(link);
    let off = status_where(&server, "off since", |status| !status["off_since"].is_null()).await;

    assert_eq!((&off["state"], &off["machine"]["name"], &off["machines"]), (&json!("connected"), &json!("laptop"), &json!([])), "{off}");
    assert_eq!(copied(&server).await, ["Sam tests on atlas"]);

    let mut link = server.connect_node(id, &token).await;
    link.hello(vec![]).await;
    link.send(NodeToControl::MemoriesFound { found: true }).await;
    let session = opened(&mut link).await;
    assert_eq!(session.connect["ask"], json!(false));
    says(&mut link, &session, json!("connected")).await;
    status_where(&server, "in reach again", |status| status["off_since"].is_null()).await;
}

#[tokio::test]
async fn being_disconnected_in_the_memories_window_deletes_the_copy_and_the_token() {
    let server = Server::start().await;
    let (mut link, _) = machine(&server, "laptop").await;
    let session = connected_with(&server, &mut link, Uuid::new_v4(), "Sam tests on atlas").await;
    sqlx::query("update memories_connections set in_use_since = now()").execute(&server.pool).await.unwrap();

    says(&mut link, &session, json!("not_connected")).await;
    let status = status_where(&server, "not connected", |status| status["state"] == "not_connected").await;

    assert_eq!(status["error"], "Mycelium was disconnected in the Memories window. Agents use Mycelium's own memories again.");
    assert_eq!(status["in_use_since"], Value::Null);
    assert!(copied(&server).await.is_empty());
    assert!(!token_kept(&server).await);
}

#[tokio::test]
async fn disconnecting_tells_memories_and_then_forgets_the_copy_and_the_token() {
    let server = Server::start().await;
    let (mut link, _) = machine(&server, "laptop").await;
    let session = connected_with(&server, &mut link, Uuid::new_v4(), "Sam tests on atlas").await;

    let answering = async {
        let ask = heard(&mut link, session.id).await;
        assert_eq!(ask["ask"]["request"], json!("disconnect"));
        says(&mut link, &session, json!({"answer": {"id": ask["ask"]["id"], "answer": "done"}})).await;
    };
    let ((status, body), ()) = tokio::join!(disconnect(&server.user), answering);

    assert_eq!(status, 204, "{body}");
    assert_eq!(status_of(&server.user).await["state"], json!("not_connected"));
    assert!(copied(&server).await.is_empty());
    assert!(!token_kept(&server).await);
}

#[tokio::test]
async fn neither_connecting_nor_disconnecting_is_allowed_while_memories_is_in_use() {
    let server = Server::start().await;
    let (mut link, _) = machine(&server, "laptop").await;
    connected_with(&server, &mut link, Uuid::new_v4(), "Sam tests on atlas").await;
    sqlx::query("update memories_connections set in_use_since = now()").execute(&server.pool).await.unwrap();

    let (connecting, connect_body) = connect(&server.user, link.id).await;
    let (disconnecting, disconnect_body) = disconnect(&server.user).await;

    assert_eq!((connecting, connect_body["message"].as_str()), (409, Some("Go back to Mycelium's copies before you connect Memories on another machine.")), "{connect_body}");
    assert_eq!((disconnecting, disconnect_body["message"].as_str()), (409, Some("Go back to Mycelium's copies before you disconnect Memories.")), "{disconnect_body}");
    assert_eq!(copied(&server).await, ["Sam tests on atlas"]);
}

#[tokio::test]
async fn one_person_never_sees_or_touches_the_machine_or_copy_of_another() {
    let server = Server::start().await;
    let (mut link, _) = machine(&server, "laptop").await;
    connected_with(&server, &mut link, Uuid::new_v4(), "Sam tests on atlas").await;
    let alex = server.second_user("alex@example.com").await;

    let status = status_of(&alex).await;
    let (connecting, body) = connect(&alex, link.id).await;
    let (disconnecting, _) = disconnect(&alex).await;

    assert_eq!((&status["machines"], &status["machine"], &status["state"]), (&json!([]), &Value::Null, &json!("not_connected")), "{status}");
    assert_eq!((connecting, body["error"].as_str()), (409, Some("memories_not_found")), "{body}");
    assert_eq!(disconnecting, 204);
    assert_eq!(status_of(&server.user).await["state"], json!("connected"));
    assert_eq!(copied(&server).await, ["Sam tests on atlas"]);
}

#[tokio::test]
async fn a_token_without_full_access_reaches_none_of_the_memories_addresses() {
    let server = Server::start().await;
    let (_, token) = insert_token(&server, Some(&["full"]), None).await;
    let anonymous = server.anonymous();
    let auth = format!("Bearer {token}");
    let requests = [anonymous.get("/api/v1/memories-app"), anonymous.delete("/api/v1/memories-app"), anonymous.post("/api/v1/memories-app/connect").json(&json!({"node_id": Uuid::new_v4()}))];

    for request in requests {
        let (status, body) = anonymous.json(request.header("authorization", auth.clone())).await;

        assert_eq!((status, body["error"].as_str()), (403, Some("full_access_required")), "{body}");
    }
}
