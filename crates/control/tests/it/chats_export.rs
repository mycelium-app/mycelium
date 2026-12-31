use crate::api_access::insert_token;
use crate::attachments::{PNG, upload};
use crate::common::Server;
use crate::group_connections::working_conversation;
use crate::memories_export::{add_group, approved_token, call, owner_of};
use serde_json::{Value, json};
use uuid::Uuid;

struct Chats {
    server: Server,
    chat: Uuid,
    token: String,
    token_id: Uuid,
}

async fn chats() -> Chats {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let chat = working_conversation(&server, &mut link, "Plan the release", "/work/harbour").await;
    let (token, token_id) = approved_token(&server, "chats").await;

    Chats { server, chat, token, token_id }
}

#[tokio::test]
async fn approving_a_chats_request_gives_a_token_with_only_its_scope_for_24_hours() {
    let Chats { server, token, token_id, .. } = chats().await;
    let (scopes, expires_at): (Vec<String>, chrono::DateTime<chrono::Utc>) = sqlx::query_as("select scopes, expires_at from client_tokens where id = $1").bind(token_id).fetch_one(&server.pool).await.unwrap();

    assert!(token.starts_with("myc_client_"));
    assert_eq!(scopes, ["chats:export"]);
    assert!((23..=24).contains(&(expires_at - chrono::Utc::now()).num_hours()), "{expires_at}");
}

#[tokio::test]
async fn the_chats_token_reads_groups_chats_archived_chats_and_messages() {
    let Chats { server, chat, token, .. } = chats().await;
    let owner = owner_of(&server).await;
    let garden = add_group(&server, owner, "Garden").await;
    let archived: Uuid = sqlx::query_scalar("insert into conversations (owner, node_id, agent, cwd, title, status, archived_at) select owner, node_id, agent, cwd, 'Old plan', 'done', now() from conversations where id = $1 returning id").bind(chat).fetch_one(&server.pool).await.unwrap();

    let (status, groups) = call(&server, "GET", "/api/v1/groups", &token).await;
    assert_eq!(status, 200, "{groups}");
    assert!(groups.as_array().unwrap().iter().any(|group| group["id"] == json!(garden)), "{groups}");

    for (path, expected) in [("/api/v1/conversations", chat), ("/api/v1/conversations?archived=true", archived)] {
        let (status, listed) = call(&server, "GET", path, &token).await;
        let ids: Vec<&Value> = listed.as_array().unwrap().iter().map(|conversation| &conversation["id"]).collect();

        assert_eq!((status, ids), (200, vec![&json!(expected)]), "{path}");
    }

    let (status, read) = call(&server, "GET", &format!("/api/v1/conversations/{chat}"), &token).await;
    assert_eq!((status, &read["title"]), (200, &json!("Plan the release")));

    let (status, events) = call(&server, "GET", &format!("/api/v1/conversations/{chat}/events?after=0&limit=1000"), &token).await;
    assert_eq!(status, 200, "{events}");
    assert!(events.as_array().unwrap().iter().any(|event| event["kind"] == "user_message"), "{events}");
}

#[tokio::test]
async fn a_chat_says_how_many_messages_wait_but_not_what_they_say() {
    let Chats { server, chat, token, .. } = chats().await;
    let path = format!("/api/v1/conversations/{chat}");
    let (_, before) = call(&server, "GET", &path, &token).await;
    assert_eq!(before["queued_messages"], json!(0), "{before}");

    sqlx::query("insert into queued_prompts (conversation_id, position, text) values ($1, 1, 'Water the tomatoes'), ($1, 2, 'Then the beans')").bind(chat).execute(&server.pool).await.unwrap();
    sqlx::query("insert into queued_prompts (conversation_id, position, text, returned_event) select $1, 3, 'Plan the release', min(id) from events where conversation_id = $1 and kind = 'user_message'").bind(chat).execute(&server.pool).await.unwrap();

    let (status, read) = call(&server, "GET", &path, &token).await;

    assert_eq!((status, &read["queued_messages"]), (200, &json!(2)));
    assert!(!read.to_string().contains("tomatoes"), "{read}");
}

#[tokio::test]
async fn each_apps_token_ends_itself_and_no_other_sign_in() {
    let server = Server::start().await;

    for (scope, path) in [("artefacts:export", "/api/v1/export"), ("memories:export", "/api/v1/export/memories"), ("chats:export", "/api/v1/conversations")] {
        let (_, token) = insert_token(&server, Some(&[scope]), None).await;
        let (_, other) = insert_token(&server, Some(&[scope]), None).await;

        let ended = server.anonymous().http.post(format!("{}/auth/logout", server.base)).bearer_auth(&token).send().await.unwrap();
        assert_eq!(ended.status().as_u16(), 204, "{scope}");

        let (status, body) = call(&server, "GET", path, &token).await;
        assert_eq!((status, body["error"].as_str()), (401, Some("unauthorised")), "{scope}: {body}");

        let (status, body) = call(&server, "GET", path, &other).await;
        assert_eq!(status, 200, "{scope}: {body}");
    }

    let (status, body) = server.user.json(server.user.get("/api/v1/me")).await;
    assert_eq!(status, 200, "{body}");
}

#[tokio::test]
async fn the_chats_token_reads_pictures_but_no_other_file() {
    let Chats { server, chat, token, .. } = chats().await;
    let (_, picture) = upload(&server.user, chat, "shot.png", "image/png", PNG.to_vec()).await;
    let (_, video) = upload(&server.user, chat, "flicker.mp4", "video/mp4", b"0123456789".to_vec()).await;
    let path = |attachment: &Value| format!("/api/v1/attachments/{}", attachment["sha256"].as_str().unwrap());

    let anonymous = server.anonymous();
    let served = anonymous.http.get(format!("{}{}", server.base, path(&picture))).bearer_auth(&token).send().await.unwrap();
    assert_eq!((served.status().as_u16(), served.bytes().await.unwrap().to_vec()), (200, PNG.to_vec()));

    let (status, body) = call(&server, "GET", &path(&video), &token).await;
    assert_eq!((status, body["error"].as_str()), (403, Some("scope_not_granted")), "{body}");
}

#[tokio::test]
async fn the_chats_token_writes_nothing_and_opens_nothing_else() {
    let Chats { server, chat, token, .. } = chats().await;
    let conversation = format!("/api/v1/conversations/{chat}");
    let requests = [
        ("POST", "/api/v1/groups".to_string()),
        ("POST", "/api/v1/conversations".to_string()),
        ("PATCH", conversation.clone()),
        ("DELETE", conversation.clone()),
        ("POST", format!("{conversation}/prompt")),
        ("POST", format!("{conversation}/attachments")),
        ("GET", format!("{conversation}/files")),
        ("GET", format!("{conversation}/session")),
        ("GET", format!("{conversation}/stream")),
        ("GET", format!("{conversation}/queue")),
        ("GET", "/api/v1/me".to_string()),
        ("GET", "/api/v1/search".to_string()),
        ("GET", "/api/v1/memories".to_string()),
        ("GET", "/api/v1/export".to_string()),
        ("GET", "/api/v1/export/memories".to_string()),
        ("PUT", "/api/v1/export/read-only".to_string()),
        ("POST", "/api/v1/mcp".to_string()),
    ];

    for (method, path) in requests {
        let (status, body) = call(&server, method, &path, &token).await;

        assert_eq!((status, body["error"].as_str()), (403, Some("scope_not_granted")), "{method} {path}: {body}");
    }

    let (status, read) = server.user.json(server.user.get(&conversation)).await;
    assert_eq!((status, &read["title"]), (200, &json!("Plan the release")));
}

#[tokio::test]
async fn the_other_export_tokens_cannot_read_chats() {
    let Chats { server, chat, .. } = chats().await;

    for scope in ["artefacts:export", "memories:export"] {
        let (_, token) = insert_token(&server, Some(&[scope]), None).await;
        let (status, body) = call(&server, "GET", &format!("/api/v1/conversations/{chat}/events"), &token).await;

        assert_eq!((status, body["error"].as_str()), (403, Some("scope_not_granted")), "{scope}: {body}");
    }
}

#[tokio::test]
async fn an_expired_chats_token_is_refused() {
    let Chats { server, token, token_id, .. } = chats().await;
    sqlx::query("update client_tokens set expires_at = now() - interval '1 minute' where id = $1").bind(token_id).execute(&server.pool).await.unwrap();

    let (status, body) = call(&server, "GET", "/api/v1/conversations", &token).await;

    assert_eq!((status, body["error"].as_str()), (401, Some("unauthorised")), "{body}");
}

#[tokio::test]
async fn another_persons_groups_chats_and_pictures_are_not_readable() {
    let Chats { server, chat, token, .. } = chats().await;
    let (_, picture) = upload(&server.user, chat, "shot.png", "image/png", PNG.to_vec()).await;
    let sha256 = picture["sha256"].as_str().unwrap();
    server.second_user("alex@example.com").await;
    let alex: Uuid = sqlx::query_scalar("select id from users where email = 'alex@example.com'").fetch_one(&server.pool).await.unwrap();
    let shed = add_group(&server, alex, "Shed").await;
    sqlx::query("update conversations set owner = $2 where id = $1").bind(chat).bind(alex).execute(&server.pool).await.unwrap();
    sqlx::query("update attachments set owner = $2 where sha256 = $1").bind(sha256).bind(alex).execute(&server.pool).await.unwrap();

    let (_, groups) = call(&server, "GET", "/api/v1/groups", &token).await;
    assert!(groups.as_array().unwrap().iter().all(|group| group["id"] != json!(shed)), "{groups}");

    let (status, listed) = call(&server, "GET", "/api/v1/conversations", &token).await;
    assert_eq!((status, listed), (200, json!([])));

    for path in [format!("/api/v1/conversations/{chat}"), format!("/api/v1/conversations/{chat}/events")] {
        let (status, body) = call(&server, "GET", &path, &token).await;
        assert_eq!(status, 404, "{path}: {body}");
    }

    let (status, body) = call(&server, "GET", &format!("/api/v1/attachments/{sha256}"), &token).await;
    assert_eq!((status, body["error"].as_str()), (403, Some("scope_not_granted")), "{body}");
}
