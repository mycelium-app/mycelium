use crate::chats::{add_openai, fake_openai};
use crate::common::{Server, serve};
use serde_json::{Value, json};
use uuid::Uuid;

async fn post(server: &Server, path: &str, body: Value) -> (u16, Value) {
    server.user.json(server.user.post(path).json(&body)).await
}

async fn user_messages(server: &Server, id: Uuid) -> usize {
    server.events(id).await.iter().filter(|event| event["kind"] == "user_message").count()
}

#[tokio::test]
async fn the_same_prompt_posted_twice_with_one_client_id_is_sent_once() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;
    link.barrier(conversation.id, 1).await;
    let path = format!("/api/v1/conversations/{}/prompt", conversation.id);
    let body = json!({"text": "hello", "client_id": Uuid::new_v4()});

    let (first, _) = post(&server, &path, body.clone()).await;
    let (second, _) = post(&server, &path, body).await;

    assert_eq!((first, second), (204, 204));
    assert_eq!(link.expect_prompt().await.1, "hello");
    assert_eq!(user_messages(&server, conversation.id).await, 1);
}

#[tokio::test]
async fn the_same_prompt_queued_twice_with_one_client_id_is_queued_once() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("first")).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;
    link.expect_prompt().await;
    let path = format!("/api/v1/conversations/{}/prompt", conversation.id);
    let body = json!({"text": "second", "client_id": Uuid::new_v4()});

    post(&server, &path, body.clone()).await;
    post(&server, &path, body).await;

    let (_, queue) = server.user.json(server.user.get(&format!("/api/v1/conversations/{}/queue", conversation.id))).await;
    assert_eq!(queue.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_prompt_kept_by_the_server_before_its_delivery_failed_is_not_kept_again_on_a_retry() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;
    link.barrier(conversation.id, 1).await;
    let (status, attachment) = server.user.json(server.user.post(&format!("/api/v1/conversations/{}/attachments", conversation.id)).query(&[("name", "notes.txt")]).header("content-type", "text/plain").body("notes")).await;
    assert_eq!(status, 201, "{attachment}");
    std::fs::remove_file(server.data_dir.join("attachments").join(attachment["sha256"].as_str().unwrap())).unwrap();
    let path = format!("/api/v1/conversations/{}/prompt", conversation.id);
    let body = json!({"text": "read my notes", "attachments": [attachment], "client_id": Uuid::new_v4()});

    let (first, answer) = post(&server, &path, body.clone()).await;
    post(&server, &path, body).await;

    let (_, queue) = server.user.json(server.user.get(&format!("/api/v1/conversations/{}/queue", conversation.id))).await;
    assert!(first < 300, "{answer}");
    assert_eq!(queue.as_array().unwrap().len() + user_messages(&server, conversation.id).await, 1, "{queue}");
}

#[tokio::test]
async fn prompts_with_different_client_ids_are_both_sent() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("first")).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;
    link.expect_prompt().await;
    let path = format!("/api/v1/conversations/{}/prompt", conversation.id);

    post(&server, &path, json!({"text": "same words", "client_id": Uuid::new_v4()})).await;
    post(&server, &path, json!({"text": "same words", "client_id": Uuid::new_v4()})).await;

    let (_, queue) = server.user.json(server.user.get(&format!("/api/v1/conversations/{}/queue", conversation.id))).await;
    assert_eq!(queue.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn prompts_without_a_client_id_are_never_deduplicated() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("first")).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;
    link.expect_prompt().await;
    let path = format!("/api/v1/conversations/{}/prompt", conversation.id);

    post(&server, &path, json!({"text": "again"})).await;
    post(&server, &path, json!({"text": "again"})).await;

    let (_, queue) = server.user.json(server.user.get(&format!("/api/v1/conversations/{}/queue", conversation.id))).await;
    assert_eq!(queue.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn the_same_conversation_created_twice_with_one_client_id_is_one_conversation() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let body = json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "client_id": Uuid::new_v4()});

    let (_, first) = post(&server, "/api/v1/conversations", body.clone()).await;
    let (_, second) = post(&server, "/api/v1/conversations", body).await;

    assert_eq!(first["id"], second["id"]);
    let count = sqlx::query_scalar::<_, i64>("select count(*) from conversations where owner = (select owner from conversations where id = $1)").bind(first["id"].as_str().unwrap().parse::<Uuid>().unwrap()).fetch_one(&server.pool).await.unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn conversations_created_with_different_client_ids_are_two_conversations() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;

    let (_, first) = post(&server, "/api/v1/conversations", json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "client_id": Uuid::new_v4()})).await;
    let (_, second) = post(&server, "/api/v1/conversations", json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "client_id": Uuid::new_v4()})).await;

    assert_ne!(first["id"], second["id"]);
}

#[tokio::test]
async fn the_same_chat_created_twice_with_one_client_id_is_one_chat_with_one_message() {
    let server = Server::start().await;
    let (router, _) = fake_openai(None);
    let base = serve(router).await;
    let provider = add_openai(&server, &base, None).await;
    let body = json!({"provider_id": provider["id"], "prompt": "hi", "client_id": Uuid::new_v4()});

    let (_, first) = post(&server, "/api/v1/chats", body.clone()).await;
    let (_, second) = post(&server, "/api/v1/chats", body).await;

    assert_eq!(first["id"], second["id"]);
    assert_eq!(user_messages(&server, first["id"].as_str().unwrap().parse().unwrap()).await, 1);
}

#[tokio::test]
async fn a_conversation_whose_creation_failed_is_created_on_a_retry_with_the_same_client_id() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let client_id = Uuid::new_v4();

    let (refused, _) = post(&server, "/api/v1/conversations", json!({"node_id": Uuid::new_v4(), "agent": "claude", "cwd": "/work/app", "client_id": client_id})).await;
    let (status, answer) = post(&server, "/api/v1/conversations", json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "client_id": client_id})).await;

    assert!(refused >= 400, "{refused}");
    assert_eq!(status, 201, "{answer}");
}

#[tokio::test]
async fn a_prompt_with_a_client_id_keeps_no_transaction_open_while_it_waits_for_the_conversation() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;
    link.barrier(conversation.id, 1).await;
    let mut holder = server.pool.begin().await.unwrap();
    let holder_pid = sqlx::query_scalar::<_, i32>("select pg_backend_pid()").fetch_one(&mut *holder).await.unwrap();
    sqlx::query("select id from conversations where id = $1 for update").bind(conversation.id).execute(&mut *holder).await.unwrap();
    let path = format!("/api/v1/conversations/{}/prompt", conversation.id);
    let sending = server.user.post(&path).json(&json!({"text": "hello", "client_id": Uuid::new_v4()})).send();
    let sending = tokio::spawn(sending);

    let waiting = "select count(*) from pg_stat_activity where datname = current_database() and wait_event_type = 'Lock'";
    while sqlx::query_scalar::<_, i64>(waiting).fetch_one(&server.pool).await.unwrap() == 0 {
        tokio::task::yield_now().await;
    }

    let idle = sqlx::query_scalar::<_, i64>("select count(*) from pg_stat_activity where datname = current_database() and state = 'idle in transaction' and pid <> $1").bind(holder_pid).fetch_one(&server.pool).await.unwrap();
    holder.commit().await.unwrap();

    assert_eq!(idle, 0);
    assert_eq!(sending.await.unwrap().unwrap().status().as_u16(), 204);
    assert_eq!(link.expect_prompt().await.1, "hello");
}

#[tokio::test]
async fn a_repeat_while_the_first_create_is_in_flight_is_told_to_resend() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let owner = sqlx::query_scalar::<_, Uuid>("select id from users where email = 'dev@example.com'").fetch_one(&server.pool).await.unwrap();
    let client_id = Uuid::new_v4();
    sqlx::query("insert into client_requests (scope, client_id, settled) values ($1, $2, false)").bind(owner).bind(client_id).execute(&server.pool).await.unwrap();

    let (status, answer) = post(&server, "/api/v1/conversations", json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "client_id": client_id})).await;

    assert_eq!((status, answer["error"].as_str()), (409, Some("request_in_flight")), "{answer}");
}

#[tokio::test]
async fn a_claim_left_unsettled_past_the_limit_is_taken_over_by_a_resend() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let owner = sqlx::query_scalar::<_, Uuid>("select id from users where email = 'dev@example.com'").fetch_one(&server.pool).await.unwrap();
    let client_id = Uuid::new_v4();
    sqlx::query("insert into client_requests (scope, client_id, settled, created_at) values ($1, $2, false, now() - make_interval(secs => $3))").bind(owner).bind(client_id).bind(mycelium_control::ABANDONED_CLAIM.as_secs_f64() + 1.0).execute(&server.pool).await.unwrap();

    let (status, answer) = post(&server, "/api/v1/conversations", json!({"node_id": link.id, "agent": "claude", "cwd": "/work/app", "client_id": client_id})).await;

    assert_eq!(status, 201, "{answer}");
}
