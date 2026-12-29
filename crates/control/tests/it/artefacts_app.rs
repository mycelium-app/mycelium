use crate::api_access::insert_token;
use crate::artefacts_export::{export_token, set_read_only};
use crate::artifacts::created;
use crate::common::{self, Client, Server};
use serde_json::{Value, json};

async fn status_of(client: &Client) -> Value {
    let (status, body) = client.json(client.get("/api/v1/artefacts-app")).await;
    assert_eq!(status, 200, "{body}");

    body
}

async fn connect(server: &Server, origin: &str) -> (u16, Value) {
    server.user.json(server.user.post("/api/v1/artefacts-app/connect").json(&json!({"origin": origin}))).await
}

async fn rename(server: &Server, artefact: &Value, title: &str) -> (u16, Value) {
    let id = artefact["id"].as_str().unwrap();

    server.user.json(server.user.patch(&format!("/api/v1/artifacts/{id}")).json(&json!({"title": title}))).await
}

async fn make_read_only(server: &Server) -> String {
    let (token, _) = export_token(server).await;
    let (status, body) = set_read_only(server, &token, true).await;
    assert_eq!(status, 204, "{body}");

    token
}

async fn ended_move(server: &Server) -> Value {
    common::eventually("the interrupted move to end", || async {
        let status = status_of(&server.user).await;

        (status["move_state"] != "moving").then_some(status)
    })
    .await
}

async fn record_connection(server: &Server, move_state: &str, in_use: bool) {
    sqlx::query(
        "insert into artefacts_connections (owner, signing_key, public_key, move_state, in_use_since)
         values ((select id from users limit 1), 'unused', '{}', $1, case when $2 then now() end)",
    )
    .bind(move_state)
    .bind(in_use)
    .execute(&server.pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn an_address_that_is_more_than_a_web_origin_is_refused_with_how_to_write_it() {
    let server = Server::start().await;

    for address in ["", "artefacts.example.com", "ftp://artefacts.example.com", "https://artefacts.example.com/app", "https://artefacts.example.com?x=1", "https://sam@artefacts.example.com"] {
        let (status, body) = connect(&server, address).await;

        assert_eq!((status, body["error"].as_str()), (400, Some("url_invalid")), "{address}: {body}");
        assert_eq!(body["message"], "Enter the address of Artefacts, for example https://artefacts.example.com.", "{address}");
    }
}

#[tokio::test]
async fn an_address_nobody_listens_on_is_said_to_be_unreachable() {
    let server = Server::start().await;

    let (status, body) = connect(&server, "http://127.0.0.1:1").await;

    assert_eq!((status, body["error"].as_str()), (502, Some("artefacts_unreachable")), "{body}");
    assert_eq!(body["message"], "Artefacts at 127.0.0.1 cannot be reached. Try again in a minute.");
}

#[tokio::test]
async fn a_web_server_that_is_not_artefacts_is_refused_before_the_browser_opens() {
    let server = Server::start().await;
    let other = common::serve(axum::Router::new()).await;

    let (status, body) = connect(&server, &other).await;

    assert_eq!((status, body["error"].as_str()), (422, Some("not_artefacts")), "{body}");
    assert_eq!(body["message"], "127.0.0.1 is not an Artefacts server, or it is older than v0.1.3.");
    assert_eq!(status_of(&server.user).await["connected"], json!(false));
}

#[tokio::test]
async fn a_token_without_full_access_reaches_none_of_the_addresses() {
    let server = Server::start().await;
    let (_, token) = insert_token(&server, Some(&["full"]), None).await;
    let anonymous = server.anonymous();
    let auth = format!("Bearer {token}");
    let requests = [
        anonymous.get("/api/v1/artefacts-app"),
        anonymous.delete("/api/v1/artefacts-app"),
        anonymous.post("/api/v1/artefacts-app/connect").json(&json!({"origin": "https://artefacts.example.com"})),
        anonymous.post("/api/v1/artefacts-app/move"),
        anonymous.delete("/api/v1/artefacts-app/move"),
        anonymous.post("/api/v1/artefacts-app/go-back"),
    ];

    for request in requests {
        let (status, body) = anonymous.json(request.header("authorization", auth.clone())).await;

        assert_eq!((status, body["error"].as_str()), (403, Some("full_access_required")), "{body}");
    }
}

#[tokio::test]
async fn going_back_lifts_read_only_so_an_artefact_can_be_changed_again() {
    let server = Server::start().await;
    let artefact = created(&server.user, "page", "Atlas", "<p>Atlas</p>").await;
    make_read_only(&server).await;
    let (status, body) = rename(&server, &artefact, "Orion").await;
    assert_eq!((status, body["error"].as_str()), (409, Some("moved_to_artefacts")), "{body}");

    let (status, body) = server.user.json(server.user.post("/api/v1/artefacts-app/go-back")).await;

    assert_eq!(status, 204, "{body}");
    assert_eq!(status_of(&server.user).await["read_only_since"], Value::Null);
    let (status, body) = rename(&server, &artefact, "Orion").await;
    assert_eq!(status, 200, "{body}");
}

#[tokio::test]
async fn while_artefacts_is_in_use_a_person_cannot_lift_read_only() {
    let server = Server::start().await;
    make_read_only(&server).await;
    record_connection(&server, "done", true).await;

    let (status, body) = server.user.json(server.user.put("/api/v1/export/read-only").json(&json!({"read_only": false}))).await;

    assert_eq!((status, body["error"].as_str()), (409, Some("artefacts_in_use")), "{body}");
    assert_eq!(body["message"], "Artefacts is in use. Go back to Mycelium's copies in Settings, Mycelium Next Migration.");
    assert!(status_of(&server.user).await["read_only_since"].is_string());
}

#[tokio::test]
async fn while_artefacts_is_in_use_an_import_that_lifts_read_only_is_answered_and_changes_nothing() {
    let server = Server::start().await;
    let token = make_read_only(&server).await;
    record_connection(&server, "done", true).await;

    let (status, body) = set_read_only(&server, &token, false).await;

    assert_eq!(status, 204, "{body}");
    assert!(status_of(&server.user).await["read_only_since"].is_string());
}

#[tokio::test]
async fn a_move_left_running_when_mycelium_stopped_is_failed_and_read_only_is_lifted() {
    let server = Server::start().await;
    make_read_only(&server).await;
    record_connection(&server, "moving", false).await;

    let restarted = Server::start_on(server.database_url.clone(), |_| {}).await;

    let status = ended_move(&restarted).await;
    assert_eq!(status["move_state"], "failed", "{status}");
    assert_eq!(status["move_error"], "Mycelium restarted during the import. Nothing changed. Try again.");
    assert_eq!(status["read_only_since"], Value::Null, "{status}");
}

#[tokio::test]
async fn a_move_left_running_while_artefacts_is_in_use_keeps_read_only() {
    let server = Server::start().await;
    make_read_only(&server).await;
    record_connection(&server, "moving", true).await;

    let restarted = Server::start_on(server.database_url.clone(), |_| {}).await;

    let status = ended_move(&restarted).await;
    assert_eq!(status["move_state"], "failed", "{status}");
    assert!(status["read_only_since"].is_string(), "{status}");
}

#[tokio::test]
async fn artefacts_cannot_be_disconnected_while_it_is_in_use() {
    let server = Server::start().await;
    record_connection(&server, "done", true).await;

    let (status, body) = server.user.json(server.user.delete("/api/v1/artefacts-app")).await;

    assert_eq!((status, body["error"].as_str()), (409, Some("artefacts_in_use")), "{body}");
    assert_eq!(body["message"], "Go back to Mycelium's copies before you disconnect Artefacts.");
}
