use super::{Client, NodeLink, Server, eventually, next_matching};
use mycelium_proto::link::{ControlToNode, NodeToControl};
use serde_json::{Value, json};
use uuid::Uuid;

pub const EVERY_GROUP: &str = "every_group";

pub struct Session {
    pub id: Uuid,
    pub connect: Value,
}

pub async fn status_of(client: &Client) -> Value {
    let (status, body) = client.json(client.get("/api/v1/memories-app")).await;
    assert_eq!(status, 200, "{body}");

    body
}

pub async fn status_where(server: &Server, what: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    eventually(what, || async {
        let status = status_of(&server.user).await;

        wanted(&status).then_some(status)
    })
    .await
}

pub async fn say_found(server: &Server, link: &mut NodeLink) {
    link.send(NodeToControl::MemoriesFound { found: true }).await;
    let id = json!(link.id);
    status_where(server, "the machine to be offered", |status| status["machines"].as_array().unwrap().iter().any(|machine| machine["id"] == id)).await;
}

pub async fn machine(server: &Server, name: &str) -> (NodeLink, String) {
    let (mut link, token) = server.online_node_with_token(name, env!("CARGO_PKG_VERSION")).await;
    say_found(server, &mut link).await;

    (link, token)
}

pub async fn connect(client: &Client, node_id: Uuid) -> (u16, Value) {
    client.json(client.post("/api/v1/memories-app/connect").json(&json!({"node_id": node_id}))).await
}

pub async fn heard(link: &mut NodeLink, session: Uuid) -> Value {
    let line = next_matching(link, |message| match message {
        ControlToNode::MemoriesLine { session_id, line } if *session_id == session => Some(line.clone()),
        _ => None,
    })
    .await;

    serde_json::from_str(&line).unwrap()
}

pub async fn opened(link: &mut NodeLink) -> Session {
    let id = next_matching(link, |message| match message {
        ControlToNode::MemoriesOpen { session_id } => Some(*session_id),
        _ => None,
    })
    .await;
    let connect = heard(link, id).await["connect"].clone();

    Session { id, connect }
}

pub async fn says(link: &mut NodeLink, session: &Session, message: Value) {
    link.send(NodeToControl::MemoriesLine { session_id: session.id, line: message.to_string() }).await;
}

pub async fn update(link: &mut NodeLink, session: &Session, memories: Value) {
    says(link, session, json!({"update": {"memories": memories}})).await;
    assert_eq!(heard(link, session.id).await, json!("applied"));
}

pub fn memory(id: Uuid, text: &str, place: Value) -> Value {
    json!({
        "id": id,
        "original": null,
        "text": text,
        "filed": {"place": place, "subject": "atlas", "heading": "Testing"},
        "learned": {"at": 1_798_000_000_000_u64, "by": "person", "said_by_person": true},
        "checked_at": null,
    })
}

pub async fn copied(server: &Server) -> Vec<String> {
    sqlx::query_scalar::<_, String>("select text from memories_copy order by text").fetch_all(&server.pool).await.unwrap()
}

pub async fn copy_where(server: &Server, wanted: &[&str]) {
    eventually("the copy", || async { (copied(server).await == wanted).then_some(()) }).await;
}

pub async fn connected_with(server: &Server, link: &mut NodeLink, id: Uuid, text: &str) -> Session {
    let (status, body) = connect(&server.user, link.id).await;
    assert_eq!(status, 202, "{body}");
    let session = opened(link).await;
    says(link, &session, json!("connected")).await;
    update(link, &session, json!({id.to_string(): memory(id, text, json!(EVERY_GROUP))})).await;
    says(link, &session, json!("complete")).await;
    copy_where(server, &[text]).await;

    session
}

pub async fn mcp(server: &Server, token: &str, conversation: Option<Uuid>, body: Value) -> (u16, Value) {
    let anonymous = server.anonymous();
    let mut request = anonymous.post("/api/v1/mcp").header("authorization", format!("Bearer {token}")).json(&body);

    if let Some(conversation) = conversation {
        request = request.header("x-mycelium-conversation", conversation.to_string());
    }

    anonymous.json(request).await
}

pub async fn call(server: &Server, token: &str, conversation: Option<Uuid>, tool: &str, arguments: Value) -> Value {
    let (status, body) = mcp(server, token, conversation, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": arguments}})).await;
    assert_eq!(status, 200, "{body}");

    body
}

pub fn text_of(body: &Value) -> String {
    body["result"]["content"][0]["text"].as_str().unwrap().to_string()
}

pub async fn create_bank(server: &Server, name: &str, model_class: &str, group_ids: Vec<Uuid>) -> Value {
    let (status, bank) = server.user.json(server.user.post("/api/v1/memory-banks").json(&json!({"name": name, "model_class": model_class, "group_ids": group_ids}))).await;
    assert_eq!(status, 201, "{bank}");

    bank
}

pub async fn group_with_claim(server: &Server, name: &str, prefix: &str) -> Uuid {
    let owner = sqlx::query_scalar::<_, Uuid>("select id from users order by created_at limit 1").fetch_one(&server.pool).await.unwrap();
    let group = sqlx::query_scalar::<_, Uuid>("insert into groups (owner, name) values ($1, $2) returning id").bind(owner).bind(name).fetch_one(&server.pool).await.unwrap();
    sqlx::query("insert into group_folders (group_id, prefix) values ($1, $2)").bind(group).bind(prefix).execute(&server.pool).await.unwrap();

    group
}

pub async fn private_chat_provider(server: &Server, conversation: Uuid, model_class: &str) {
    let owner = sqlx::query_scalar::<_, Uuid>("select id from users order by created_at limit 1").fetch_one(&server.pool).await.unwrap();
    let provider = sqlx::query_scalar::<_, Uuid>("insert into model_providers (owner, kind, name, base_url, models, model_class) values ($1, 'openai_compatible', 'Ollama', 'http://127.0.0.1:9/v1', '{llama}', $2) returning id")
        .bind(owner)
        .bind(model_class)
        .fetch_one(&server.pool)
        .await
        .unwrap();
    sqlx::query("update conversations set provider_id = $2 where id = $1").bind(conversation).bind(provider).execute(&server.pool).await.unwrap();
}

pub async fn changed(link: &mut NodeLink, session: &Session, memories: Value) {
    says(link, session, json!({"update": {"memories": memories}})).await;

    while heard(link, session.id).await != json!("applied") {}
}

pub async fn asked(link: &mut NodeLink, session: &Session, kind: &str) -> Value {
    loop {
        let line = heard(link, session.id).await;

        if !line["ask"]["request"][kind].is_null() {
            return line["ask"].clone();
        }
    }
}

pub async fn answered(link: &mut NodeLink, session: &Session, ask: &Value, answer: Value) {
    says(link, session, json!({"answer": {"id": ask["id"], "answer": answer}})).await;
}
