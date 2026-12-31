use crate::api_access::insert_token;
use crate::common::Server;
use crate::device_flow::poll;
use crate::group_connections::working_conversation;
use serde_json::{Value, json};
use uuid::Uuid;

const PAGE: usize = 500;

pub(crate) async fn approved_token(server: &Server, kind: &str) -> (String, Uuid) {
    let anonymous = server.anonymous();
    let request = json!({"kind": kind, "label": "Memories", "hostname": "atlas", "os": "", "arch": ""});
    let (status, started) = anonymous.json(anonymous.post("/api/v1/device").json(&request)).await;
    assert_eq!(status, 200, "{started}");

    let user_code = started["user_code"].as_str().unwrap();
    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/device/{user_code}/approve"))).await;
    assert_eq!(status, 204);

    let (status, token) = poll(server, &started).await;
    assert_eq!(status, 200, "{token}");
    assert_eq!(token["kind"], kind);

    (token["token"].as_str().unwrap().to_string(), token["id"].as_str().unwrap().parse().unwrap())
}

pub(crate) async fn call(server: &Server, method: &str, path: &str, token: &str) -> (u16, Value) {
    let anonymous = server.anonymous();
    let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
    let request = anonymous.http.request(method, format!("{}{path}", server.base)).bearer_auth(token).json(&json!({}));

    anonymous.json(request).await
}

pub(crate) async fn owner_of(server: &Server) -> Uuid {
    let (_, me) = server.user.json(server.user.get("/api/v1/me")).await;

    me["id"].as_str().unwrap().parse().unwrap()
}

pub(crate) async fn add_group(server: &Server, owner: Uuid, name: &str) -> Uuid {
    sqlx::query_scalar("insert into groups (owner, name) values ($1, $2) returning id").bind(owner).bind(name).fetch_one(&server.pool).await.unwrap()
}

async fn add_memory(server: &Server, owner: Uuid, text: &str, scopes: &[String], bank: Option<Uuid>) -> Uuid {
    sqlx::query_scalar("insert into memories (text, scopes, created_by, agent, model, project_name, owner, bank_id) values ($1, $2, 'orion/Backups', 'claude', 'claude-opus-5-6', 'harbour', $3, $4) returning id")
        .bind(text)
        .bind(scopes)
        .bind(owner)
        .bind(bank)
        .fetch_one(&server.pool)
        .await
        .unwrap()
}

fn memory<'a>(body: &'a Value, text: &str) -> &'a Value {
    body["memories"].as_array().unwrap().iter().find(|memory| memory["text"] == text).unwrap_or_else(|| panic!("no memory {text:?} in {body}"))
}

#[tokio::test]
async fn approving_a_memories_request_gives_a_token_with_only_its_scope_for_24_hours() {
    let server = Server::start().await;
    let (token, id) = approved_token(&server, "memories").await;
    let (scopes, expires_at): (Vec<String>, chrono::DateTime<chrono::Utc>) = sqlx::query_as("select scopes, expires_at from client_tokens where id = $1").bind(id).fetch_one(&server.pool).await.unwrap();

    assert!(token.starts_with("myc_client_"));
    assert_eq!(scopes, ["memories:export"]);
    assert!((23..=24).contains(&(expires_at - chrono::Utc::now()).num_hours()), "{expires_at}");
}

#[tokio::test]
async fn the_memories_token_reads_memories_and_opens_nothing_else() {
    let server = Server::start().await;
    let (token, _) = approved_token(&server, "memories").await;
    let (status, body) = call(&server, "GET", "/api/v1/export/memories", &token).await;
    assert_eq!((status, body), (200, json!({"memories": [], "next": null})));

    for (method, path) in [
        ("GET", "/api/v1/export"),
        ("GET", "/api/v1/export/files/0000000000000000000000000000000000000000000000000000000000000000"),
        ("GET", "/api/v1/export/read-only"),
        ("PUT", "/api/v1/export/read-only"),
        ("GET", "/api/v1/me"),
        ("GET", "/api/v1/memories"),
        ("GET", "/api/v1/conversations"),
        ("POST", "/api/v1/mcp"),
    ] {
        let (status, body) = call(&server, method, path, &token).await;

        assert_eq!((status, body["error"].as_str()), (403, Some("scope_not_granted")), "{method} {path}: {body}");
    }
}

#[tokio::test]
async fn the_artefacts_token_and_a_full_token_cannot_read_the_memories_export() {
    let server = Server::start().await;
    let (_, artefacts) = insert_token(&server, Some(&["artefacts:export"]), None).await;
    let (_, full) = insert_token(&server, Some(&["full"]), None).await;

    for token in [artefacts, full] {
        let (status, body) = call(&server, "GET", "/api/v1/export/memories", &token).await;

        assert_eq!((status, body["error"].as_str()), (403, Some("scope_not_granted")), "{body}");
    }
}

#[tokio::test]
async fn an_expired_memories_token_is_refused() {
    let server = Server::start().await;
    let (token, id) = approved_token(&server, "memories").await;
    sqlx::query("update client_tokens set expires_at = now() - interval '1 minute' where id = $1").bind(id).execute(&server.pool).await.unwrap();

    let (status, body) = call(&server, "GET", "/api/v1/export/memories", &token).await;

    assert_eq!((status, body["error"].as_str()), (401, Some("unauthorised")), "{body}");
}

#[tokio::test]
async fn each_memory_says_where_it_is_kept_which_models_may_read_it_and_who_wrote_it() {
    let server = Server::start().await;
    let owner = owner_of(&server).await;
    let garden = add_group(&server, owner, "Garden").await;
    let bank: Uuid = sqlx::query_scalar("insert into memory_banks (owner, name, model_class, group_ids) values ($1, 'Household', 'private', $2) returning id").bind(owner).bind(vec![garden]).fetch_one(&server.pool).await.unwrap();
    let everywhere = add_memory(&server, owner, "Restores take ten minutes", &["global".into()], None).await;
    add_memory(&server, owner, "Willow waters on Mondays", &[format!("group:{garden}")], None).await;
    add_memory(&server, owner, "The gate code changed", &["global".into()], Some(bank)).await;
    add_memory(&server, owner, "Its group is gone", &[format!("group:{}", Uuid::new_v4())], None).await;
    let (token, _) = approved_token(&server, "memories").await;

    let (status, body) = call(&server, "GET", "/api/v1/export/memories", &token).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["next"], Value::Null);

    let global = memory(&body, "Restores take ten minutes");
    assert_eq!(global["id"], everywhere.to_string());
    assert_eq!((&global["global"], &global["groups"], &global["bank"], &global["models"]), (&json!(true), &json!([]), &Value::Null, &json!("cloud")));
    assert_eq!(global["author"], json!({"agent": "claude", "model": "claude-opus-5-6", "chat_id": null, "chat": null}));
    assert_eq!(global["project"], "harbour");
    assert!(global["created_at"].is_string() && global["updated_at"].is_string(), "{global}");

    let grouped = memory(&body, "Willow waters on Mondays");
    assert_eq!((&grouped["global"], &grouped["groups"]), (&json!(false), &json!([{"id": garden, "name": "Garden"}])));

    let banked = memory(&body, "The gate code changed");
    assert_eq!((&banked["global"], &banked["groups"]), (&json!(false), &json!([{"id": garden, "name": "Garden"}])));
    assert_eq!((&banked["bank"], &banked["models"]), (&json!("Household"), &json!("private")));

    let orphan = memory(&body, "Its group is gone");
    assert_eq!((&orphan["global"], &orphan["groups"]), (&json!(false), &json!([])));
}

#[tokio::test]
async fn another_persons_memories_and_forgotten_ones_are_left_out() {
    let server = Server::start().await;
    let owner = owner_of(&server).await;
    server.second_user("alex@example.com").await;
    let alex: Uuid = sqlx::query_scalar("select id from users where email = 'alex@example.com'").fetch_one(&server.pool).await.unwrap();
    add_memory(&server, owner, "Sam keeps this", &["global".into()], None).await;
    add_memory(&server, alex, "Alex keeps this", &["global".into()], None).await;
    let forgotten = add_memory(&server, owner, "Sam forgot this", &["global".into()], None).await;
    let (status, _) = server.user.json(server.user.delete(&format!("/api/v1/memories/{forgotten}"))).await;
    assert_eq!(status, 204);
    let (token, _) = approved_token(&server, "memories").await;

    let (_, body) = call(&server, "GET", "/api/v1/export/memories", &token).await;
    let texts: Vec<&str> = body["memories"].as_array().unwrap().iter().map(|memory| memory["text"].as_str().unwrap()).collect();

    assert_eq!(texts, ["Sam keeps this"]);
}

#[tokio::test]
async fn following_next_reads_every_memory_once_even_when_they_were_written_at_the_same_moment() {
    let server = Server::start().await;
    let owner = owner_of(&server).await;
    let total = PAGE + 1;
    sqlx::query("insert into memories (text, created_by, owner) select 'Note ' || n, 'orion/Backups', $1 from generate_series(1, $2) n").bind(owner).bind(total as i32).execute(&server.pool).await.unwrap();
    let (token, _) = approved_token(&server, "memories").await;

    let (_, first) = call(&server, "GET", "/api/v1/export/memories", &token).await;
    let next = first["next"].as_str().unwrap();
    let (status, second) = call(&server, "GET", &format!("/api/v1/export/memories?after={next}"), &token).await;
    assert_eq!(status, 200, "{second}");
    assert_eq!(second["next"], Value::Null);

    let pages = [first["memories"].as_array().unwrap(), second["memories"].as_array().unwrap()];
    let ids: std::collections::HashSet<&str> = pages.iter().flat_map(|page| page.iter()).map(|memory| memory["id"].as_str().unwrap()).collect();
    assert_eq!((pages[0].len(), pages[1].len(), ids.len()), (PAGE, 1, total));
}

#[tokio::test]
async fn an_unreadable_position_is_refused() {
    let server = Server::start().await;
    let (token, _) = approved_token(&server, "memories").await;

    let (status, body) = call(&server, "GET", "/api/v1/export/memories?after=yesterday", &token).await;

    assert_eq!((status, body["error"].as_str()), (400, Some("after_invalid")), "{body}");
}

#[tokio::test]
async fn a_memory_names_the_chat_it_was_written_in() {
    let server = Server::start().await;
    let owner = owner_of(&server).await;
    let mut link = server.online_node("atlas").await;
    let chat = working_conversation(&server, &mut link, "Plan the release", "/work/harbour").await;
    let written = add_memory(&server, owner, "Releases need one tag", &["global".into()], None).await;
    sqlx::query("update memories set conversation_id = $2 where id = $1").bind(written).bind(chat).execute(&server.pool).await.unwrap();
    let (token, _) = approved_token(&server, "memories").await;

    let (_, body) = call(&server, "GET", "/api/v1/export/memories", &token).await;
    let author = &memory(&body, "Releases need one tag")["author"];

    assert_eq!((&author["chat_id"], &author["chat"]), (&json!(chat), &json!("Plan the release")));
}
