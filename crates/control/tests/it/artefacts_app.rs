use crate::api_access::insert_token;
use crate::artefacts_export::{export_token, set_read_only};
use crate::artifacts::{TOKEN, created};
use crate::common::{self, Client, Server, call_tool};
use crate::group_connections::{text, working_conversation};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::Ed25519KeyPair;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use mycelium_control::test_support::secrets::Sealed;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const PERSON_TOKEN: &str = "atlas-person-token";
const NETWORK_TOKEN: &str = "atlas-network-token";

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

pub(crate) async fn use_unreachable_artefacts(server: &Server) {
    use_artefacts(server, "http://127.0.0.1:1").await;
}

pub(crate) async fn use_artefacts(server: &Server, origin: &str) {
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();

    sqlx::query(
        "insert into artefacts_connections (owner, origin, signing_key, public_key, person_token, network_token, connected_at, in_use_since, move_state)
         values ((select id from users limit 1), $1, $2, '{}', $3, $4, now(), now(), 'done')",
    )
    .bind(origin)
    .bind(Sealed::from(base64::engine::general_purpose::STANDARD.encode(pkcs8.as_ref())))
    .bind(Sealed::from(PERSON_TOKEN))
    .bind(Sealed::from(NETWORK_TOKEN))
    .execute(&server.pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn an_artefact_tool_a_knowledge_tool_a_picture_and_the_list_say_that_artefacts_cannot_be_reached_until_going_back() {
    let server = Server::start().await;
    let mut link = server.online_node("willow").await;
    let chat = working_conversation(&server, &mut link, "Plan the release", "/work/slop/app").await;
    let made = call_tool(&server, &link.token, chat, "create_artifact", json!({"kind": "page", "title": "Orion", "content": "<p>Orion</p>"})).await;
    let own = text(&made).split_once("(artifact ").unwrap().1.split_once(',').unwrap().0.to_string();
    let picture = || server.user.get("/api/v1/artifact-images").query(&[("url", format!("artifact:{own}"))]);
    use_unreachable_artefacts(&server).await;

    let unreachable = "Artefacts at 127.0.0.1 cannot be reached. Try again in a minute.";

    for (tool, arguments) in [("read_artifact", json!({"artifact": own})), ("knowledge_search", json!({"query": "orion"}))] {
        let reply = call_tool(&server, &link.token, chat, tool, arguments).await;

        assert_eq!((&reply["isError"], text(&reply)), (&json!(true), unreachable.to_string()), "{reply}");
    }

    let (status, body) = server.user.json(picture()).await;
    assert_eq!((status, body["message"].as_str()), (422, Some(unreachable)), "{body}");
    let (status, listed) = server.user.json(server.user.get("/api/v1/artifacts")).await;
    assert_eq!((status, listed["message"].as_str()), (502, Some(unreachable)), "{listed}");

    for answer in [body.to_string(), listed.to_string()] {
        assert!(!answer.contains(PERSON_TOKEN) && !answer.contains(NETWORK_TOKEN), "{answer}");
    }

    let (status, body) = server.user.json(server.user.post("/api/v1/artefacts-app/go-back")).await;
    assert_eq!(status, 204, "{body}");

    let reply = call_tool(&server, &link.token, chat, "read_artifact", json!({"artifact": own})).await;
    assert_eq!((&reply["isError"], text(&reply)), (&json!(false), "<p>Orion</p>".to_string()), "{reply}");
    let (status, listed) = server.user.json(server.user.get("/api/v1/artifacts")).await;
    assert_eq!((status, listed.as_array().map(Vec::len)), (200, Some(1)), "{listed}");
}

#[tokio::test]
async fn mycelium_does_not_show_its_old_copies_while_artefacts_is_in_use() {
    let server = Server::start().await;
    let artefact = created(&server.user, "page", "Atlas", "<p>Atlas</p>").await;
    let id = artefact["id"].as_str().unwrap();
    let paths = ["versions/1/content", "comments", "data", "links", "typst", "pdf", "panels/1/data"].map(|rest| format!("/api/v1/artifacts/{id}/{rest}"));
    use_unreachable_artefacts(&server).await;

    for path in &paths {
        let (status, body) = server.user.json(server.user.get(path)).await;

        assert_eq!((status, body["error"].as_str()), (409, Some("moved_to_artefacts")), "{path}: {body}");
    }

    let (status, body) = server.user.json(server.user.post("/api/v1/artefacts-app/go-back")).await;
    assert_eq!(status, 204, "{body}");

    for path in &paths {
        let answered = server.user.get(path).send().await.unwrap();

        assert_ne!(answered.status(), 409, "{path}");
    }

    let (status, body) = server.user.json(server.user.get(&paths[1])).await;
    assert_eq!(status, 200, "{body}");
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

#[derive(Default)]
struct RunningImport {
    export_token: tokio::sync::OnceCell<String>,
    polls: AtomicUsize,
}

impl RunningImport {
    async fn after_two_polls(&self) {
        let seen = self.polls.load(Ordering::SeqCst);

        common::eventually("Mycelium to ask twice how the import goes", || async { (self.polls.load(Ordering::SeqCst) >= seen + 2).then_some(()) }).await;
    }

    async fn pass(&self, time: Duration) {
        tokio::time::pause();
        tokio::time::advance(time).await;
        tokio::time::resume();
        self.after_two_polls().await;
    }

    async fn read_a_version(&self, server: &Server, sha256: &str) {
        sqlx::query("update client_tokens set last_used_at = now() - interval '4 minutes' where label = 'Artefacts move'").execute(&server.pool).await.unwrap();
        let anonymous = server.anonymous();
        let request = anonymous.get(&format!("/api/v1/export/files/{sha256}")).header("authorization", format!("Bearer {}", self.export_token.get().unwrap()));

        assert_eq!(request.send().await.unwrap().status().as_u16(), 200);
        self.after_two_polls().await;
    }
}

async fn artefacts_that_finish_nothing() -> (String, Arc<RunningImport>) {
    let import = Arc::new(RunningImport::default());
    let router = Router::new()
        .route(
            "/api/import/mycelium",
            post(|State(import): State<Arc<RunningImport>>, Json(body): Json<Value>| async move {
                import.export_token.set(body["token"].as_str().unwrap().to_string()).unwrap();

                StatusCode::ACCEPTED
            }),
        )
        .route(
            "/api/import",
            get(|State(import): State<Arc<RunningImport>>| async move {
                import.polls.fetch_add(1, Ordering::SeqCst);

                Json(json!({"state": "importing", "error": null, "kinds": {"artefacts": {"total": 1, "done": 0, "problems": []}}}))
            })
            .delete(|| async { StatusCode::NO_CONTENT }),
        )
        .with_state(import.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });

    (origin, import)
}

#[tokio::test]
async fn a_move_goes_on_while_an_artefact_with_many_versions_is_read_and_stops_five_minutes_after_the_last_one() {
    let server = Server::start().await;
    let artefact = created(&server.user, "page", "Orion board", "<p>Orion</p>").await;
    let sha256 = sqlx::query_scalar::<_, String>("select sha256 from artifact_versions where artifact_id = $1").bind(artefact["id"].as_str().unwrap().parse::<uuid::Uuid>().unwrap()).fetch_one(&server.pool).await.unwrap();
    let (origin, import) = artefacts_that_finish_nothing().await;
    use_unreachable_artefacts(&server).await;
    sqlx::query("update artefacts_connections set origin = $1, in_use_since = null, move_state = 'idle'").bind(&origin).execute(&server.pool).await.unwrap();

    let (status, body) = server.user.json(server.user.post("/api/v1/artefacts-app/move")).await;
    assert_eq!(status, 202, "{body}");
    import.after_two_polls().await;
    set_read_only(&server, import.export_token.get().unwrap(), true).await;

    for _ in 0..3 {
        import.pass(Duration::from_secs(240)).await;
        assert_eq!(status_of(&server.user).await["move_state"], "moving");
        import.read_a_version(&server, &sha256).await;
    }

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(301)).await;
    tokio::time::resume();

    let ended = ended_move(&server).await;
    assert_eq!(ended["move_state"], "failed", "{ended}");
    assert_eq!(ended["move_error"], "The import made no progress for 5 minutes. Nothing changed in Mycelium. Try again.");
    assert_eq!(ended["read_only_since"], Value::Null, "{ended}");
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

#[tokio::test]
async fn the_artefact_host_is_told_to_forward_only_while_artefacts_is_in_use() {
    let server = Server::start_with(|config| config.artifact_host_token = Some(TOKEN.into())).await;
    let artefact = created(&server.user, "page", "Orion", "<p>Orion</p>").await;
    let slug = artefact["slug"].as_str().unwrap();
    let anonymous = server.anonymous();
    let asked = |slug: &str| anonymous.get(&format!("/internal/artifacts/forward/{slug}")).header("authorization", format!("Bearer {TOKEN}"));
    let before = asked(slug).send().await.unwrap().status().as_u16();

    use_unreachable_artefacts(&server).await;

    let connection = json!({"origin": "http://127.0.0.1:1", "token": NETWORK_TOKEN});
    let known = anonymous.json(asked(slug)).await;
    let unknown = anonymous.json(asked("made-after-the-move")).await;
    let without_the_host_token = anonymous.get(&format!("/internal/artifacts/forward/{slug}")).send().await.unwrap().status().as_u16();
    created(&server.second_user("alex@example.com").await, "page", "Willow", "<p>Willow</p>").await;
    let sign_in_with_another_owner = asked("_apex").send().await.unwrap().status().as_u16();
    let still_known = asked(slug).send().await.unwrap().status().as_u16();
    let (went_back, body) = server.user.json(server.user.post("/api/v1/artefacts-app/go-back")).await;
    assert_eq!(went_back, 204, "{body}");
    let after = asked(slug).send().await.unwrap().status().as_u16();

    assert_eq!(known, (200, connection.clone()));
    assert_eq!(unknown, (200, connection));
    assert_eq!((sign_in_with_another_owner, still_known), (204, 200));
    assert_eq!((before, without_the_host_token, after), (204, 401, 204));
}
