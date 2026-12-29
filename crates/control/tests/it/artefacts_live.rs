#[path = "common/artefacts_server.rs"]
mod artefacts_server;

use crate::artifacts::created;
use crate::assistants::create;
use artefacts_server::Artefacts;
use crate::common::{NodeLink, Server, call_tool, eventually};
use crate::group_connections::{group, queue, text, working_conversation};
use crate::{swarm_duties, team};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use mycelium_proto::link::{ControlToNode, GitCommand, NodeToControl};
use mycelium_proto::stream::StreamMessage;
use reqwest::Method;
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

struct Rig {
    server: Server,
    link: NodeLink,
    chat: Uuid,
    artefacts: Artefacts,
}

async fn connected() -> Rig {
    let server = Server::start().await;
    let mut link = server.online_node("willow").await;
    group(&server, "Slop", "/work/slop").await;
    let chat = working_conversation(&server, &mut link, "Plan the release", "/work/slop/app").await;
    let artefacts = Artefacts::start(&server).await;
    artefacts.connect(&server).await;

    Rig { server, link, chat, artefacts }
}

impl Rig {
    async fn moved(self) -> Rig {
        self.artefacts.move_to(&self.server).await;

        self
    }

    async fn call(&self, tool: &str, arguments: Value) -> Value {
        call_tool(&self.server, &self.link.token, self.chat, tool, arguments).await
    }

    async fn answer(&self, tool: &str, arguments: Value) -> String {
        let reply = self.call(tool, arguments).await;
        assert_eq!(reply["isError"], false, "{reply}");

        text(&reply)
    }

    async fn made(&self, arguments: Value) -> String {
        let answer = self.answer("create_artifact", arguments).await;

        answer.split_once("(artefact ").unwrap().1.split_once(',').unwrap().0.to_string()
    }

    async fn with_file(&mut self, tool: &str, arguments: Value, file: &[u8]) -> (Value, Option<Vec<u8>>) {
        let token = self.link.token.clone();
        let call = call_tool(&self.server, &token, self.chat, tool, arguments);
        tokio::pin!(call);
        let mut written = None;

        loop {
            tokio::select! {
                reply = &mut call => return (reply, written),
                message = self.link.next() => {
                    let ControlToNode::Git { request_id, command, .. } = message else {
                        continue;
                    };
                    let output = match command {
                        GitCommand::ReadFile { .. } => json!({"data": STANDARD.encode(file), "size": file.len()}),
                        GitCommand::WriteFile { data_base64, .. } => {
                            let bytes = STANDARD.decode(data_base64).unwrap();
                            let size = bytes.len();
                            written = Some(bytes);

                            json!({"size": size})
                        }
                        _ => continue,
                    };

                    self.link.send(NodeToControl::GitResult { request_id, ok: true, output, error: None }).await;
                }
            }
        }
    }

    async fn status(&self) -> Value {
        self.server.user.json(self.server.user.get("/api/v1/artefacts-app")).await.1
    }
}

async fn collection_with_page(server: &Server, title: &str, body: &str) {
    let collection: Uuid = sqlx::query_scalar("insert into knowledge_collections (owner, name) select id, 'Runbooks' from users limit 1 returning id").fetch_one(&server.pool).await.unwrap();
    sqlx::query("insert into knowledge_pages (collection_id, title, body, edited_by) values ($1, $2, $3, 'sam')").bind(collection).bind(title).bind(body).execute(&server.pool).await.unwrap();
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn a_move_can_be_made_twice_and_going_back_answers_from_mycelium_again() {
    let before = connected().await;
    let page = created(&before.server.user, "page", "Atlas", "<p>Atlas</p>").await;
    let status = before.artefacts.move_to(&before.server).await;

    assert!(status["read_only_since"].is_string() && status["in_use_since"].is_string(), "{status}");
    assert_eq!((&status["rows"][0]["there"], &status["rows"][0]["state"]), (&json!(1), &json!("imported")), "{status}");

    let again = before.artefacts.move_to(&before.server).await;

    assert_eq!(again["in_use_since"], status["in_use_since"]);

    let (gone_back, body) = before.server.user.json(before.server.user.post("/api/v1/artefacts-app/go-back")).await;
    assert_eq!(gone_back, 204, "{body}");

    let listed = before.server.user.json(before.server.user.get("/api/v1/artifacts")).await.1;
    assert_eq!((&listed[0]["id"], &listed[0]["open_url"]), (&page["id"], &Value::Null), "{listed}");
    let reply = call_tool(&before.server, &before.link.token, before.chat, "find_artifacts", json!({})).await;
    assert_eq!(reply["isError"], false, "{reply}");
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn a_cancelled_move_leaves_mycelium_editable() {
    let before = connected().await;
    let server = &before.server;
    let (status, body) = server.user.json(server.user.post("/api/v1/artefacts-app/move")).await;
    assert_eq!(status, 202, "{body}");

    let (status, body) = server.user.json(server.user.delete("/api/v1/artefacts-app/move")).await;
    assert_eq!(status, 204, "{body}");

    let ended = eventually("the move to be cancelled", || async {
        let status = server.user.json(server.user.get("/api/v1/artefacts-app")).await.1;

        (status["move_state"] != "moving").then_some(status)
    })
    .await;
    assert_eq!((&ended["move_state"], &ended["read_only_since"], &ended["in_use_since"]), (&json!("cancelled"), &Value::Null, &Value::Null), "{ended}");
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn a_failed_import_leaves_mycelium_editable() {
    let before = connected().await;
    let server = &before.server;
    sqlx::query("alter table artifact_comments rename to artifact_comments_away").execute(&server.pool).await.unwrap();

    let (status, body) = server.user.json(server.user.post("/api/v1/artefacts-app/move")).await;
    assert_eq!(status, 202, "{body}");

    let ended = eventually("the move to fail", || async {
        let status = server.user.json(server.user.get("/api/v1/artefacts-app")).await.1;

        (status["move_state"] != "moving").then_some(status)
    })
    .await;
    assert_eq!((&ended["move_state"], &ended["read_only_since"], &ended["in_use_since"]), (&json!("failed"), &Value::Null, &Value::Null), "{ended}");
    assert!(ended["move_error"].is_string(), "{ended}");
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn the_artefact_tools_make_change_and_read_artefacts_in_artefacts() {
    let mut moved = connected().await.moved().await;

    let written = moved.made(json!({"kind": "markdown", "title": "Atlas notes", "content": "# Atlas"})).await;
    assert_eq!(moved.artefacts.content(&written).await.1, b"# Atlas");

    let (reply, _) = moved.with_file("create_artifact", json!({"kind": "page", "title": "Orion board", "path": "orion.html"}), b"<p>Orion</p>").await;
    assert_eq!(reply["isError"], false, "{reply}");

    let (reply, _) = moved.with_file("create_artifact", json!({"kind": "file", "title": "Orion plan", "path": "plan.pdf"}), b"%PDF-\xff").await;
    let pdf = text(&reply).split_once("(artefact ").unwrap().1.split_once(',').unwrap().0.to_string();
    let (media_type, bytes) = moved.artefacts.content(&pdf).await;
    assert_eq!((media_type.as_str(), bytes.as_slice()), ("application/pdf", &b"%PDF-\xff"[..]));

    let (reply, _) = moved.with_file("update_artifact", json!({"artifact": written, "path": "atlas.md"}), b"# Atlas two").await;
    assert_eq!(reply["isError"], false, "{reply}");
    assert!(moved.answer("read_artifact", json!({"artifact": written})).await.contains("# Atlas two"));

    let (reply, saved) = moved.with_file("read_artifact", json!({"artifact": written, "save_to": "copy.md"}), b"").await;
    assert_eq!(reply["isError"], false, "{reply}");
    assert_eq!(saved.unwrap(), b"# Atlas two");

    let design = moved.made(json!({"kind": "design", "title": "Screens"})).await;
    let (reply, _) = moved.with_file("design_set_artboard", json!({"artifact": design, "name": "Home", "path": "home.html"}), b"<main>Home</main>").await;
    assert_eq!(reply["isError"], false, "{reply}");
    let read = moved.answer("read_artifact", json!({"artifact": design, "artboard": "Home"})).await;
    assert!(read.contains("<main>Home</main>"), "{read}");

    assert!(moved.answer("find_artifacts", json!({})).await.contains("Atlas notes"));
    assert!(moved.answer("read_artifact_feedback", json!({"artifact": written})).await.contains("data store is empty"));

    let outline = moved.answer("read_artifact", json!({"artifact": design})).await;
    let item = outline.lines().find(|line| line.starts_with("- artboard")).unwrap().split_once('(').unwrap().1.split_once(')').unwrap().0.to_string();
    moved.answer("design_remove_item", json!({"artifact": design, "item": item})).await;
    assert!(!moved.answer("read_artifact", json!({"artifact": design})).await.contains("Home"));
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn a_chat_of_a_group_artefacts_has_not_matched_succeeds_after_one_repeat_and_can_ask_for_access() {
    let mut moved = connected().await.moved().await;
    let (status, own) = moved.artefacts.send(Method::POST, "/api/artefacts", json!({"kind": "markdown", "title": "Sam only", "content": "Private"})).await;
    assert_eq!(status, 201, "{own}");

    let pool = moved.server.pool.clone();
    sqlx::query("create table held_token as select network_token from artefacts_connections").execute(&pool).await.unwrap();
    sqlx::query("update artefacts_connections set network_token = null").execute(&pool).await.unwrap();
    group(&moved.server, "Orion", "/work/orion").await;
    sqlx::query("update artefacts_connections set network_token = (select network_token from held_token)").execute(&pool).await.unwrap();
    moved.chat = working_conversation(&moved.server, &mut moved.link, "Orion chat", "/work/orion/app").await;

    moved.answer("find_artifacts", json!({})).await;
    moved.answer("request_artifact_access", json!({"artifact": own["id"], "permission": "view", "reason": "To check the atlas"})).await;

    let requests = moved.artefacts.read("/api/access-requests").await;
    assert_eq!(requests[0]["reason"], "To check the atlas", "{requests}");
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn the_knowledge_tools_search_read_and_write_pages_in_artefacts() {
    let before = connected().await;
    collection_with_page(&before.server, "Atlas release", "Release the atlas from the main branch.").await;
    let moved = before.moved().await;

    let found = moved.answer("knowledge_search", json!({"query": "atlas release branch"})).await;
    assert!(found.contains("Atlas release"), "{found}");
    let page = found.split_once("id=\"").unwrap().1.split_once('"').unwrap().0.to_string();
    let read = moved.answer("knowledge_read", json!({"page": page})).await;
    assert!(read.contains("main branch"), "{read}");

    moved.answer("knowledge_write", json!({"collection": "Runbooks", "title": "Orion release", "body": "Orion ships on Friday."})).await;
    let edit = json!({"collection": "Runbooks", "page": page, "title": "Atlas release", "body": "Release the atlas from a tag."});
    moved.answer("knowledge_write", edit.clone()).await;
    assert!(moved.answer("knowledge_read", json!({"page": page})).await.contains("from a tag"));
    let posts: Vec<String> = sqlx::query_scalar("select text from swarm_posts order by created_at").fetch_all(&moved.server.pool).await.unwrap();
    assert_eq!(posts, ["Plan the release wrote Orion release in Runbooks", "Plan the release wrote Atlas release in Runbooks"]);

    let mut stale = edit.clone();
    stale["base_edited_at"] = json!("2020-01-01T00:00:00Z");
    let mut moving = edit;
    moving["parent"] = json!(page);

    for (arguments, reason) in [(stale, "changed after you opened it"), (moving, "Move a page in Artefacts")] {
        let refused = moved.call("knowledge_write", arguments).await;
        assert!(refused["isError"] == true && text(&refused).contains(reason), "{refused}");
    }

    let pages = moved.artefacts.read("/api/pages").await;
    let instructions = pages.as_array().unwrap().iter().find(|page| page["isInstructions"] == true).expect("an instructions page");
    let refused = moved.call("knowledge_write", json!({"collection": "Runbooks", "page": instructions["id"], "title": "Orion", "body": "New"})).await;
    assert!(refused["isError"] == true && text(&refused).contains("Nothing was written"), "{refused}");
}

fn id_of(listed: &Value, name: &str) -> String {
    listed.as_array().unwrap().iter().find(|each| each["name"] == name).unwrap_or_else(|| panic!("{listed}"))["id"].as_str().unwrap().to_string()
}

impl Rig {
    async fn let_group(&self, collection: &str, group: &str, level: &str) {
        let collection = id_of(&self.artefacts.read("/api/collections").await, collection);
        let group = id_of(&self.artefacts.read("/api/groups").await, group);
        let (status, body) = self.artefacts.send(Method::PUT, &format!("/api/access/collection/{collection}/group/{group}"), json!({"level": level})).await;

        assert_eq!(status, 200, "{body}");
    }

    async fn posts(&self) -> Vec<(String, bool)> {
        sqlx::query_as("select text, group_id is not null from swarm_posts order by created_at").fetch_all(&self.server.pool).await.unwrap()
    }
}

async fn with_two_groups_and_a_page() -> (Rig, String) {
    let before = connected().await;
    group(&before.server, "Orion", "/work/orion").await;
    collection_with_page(&before.server, "Atlas release", "Release the atlas from the main branch.").await;
    let moved = before.moved().await;
    moved.let_group("Runbooks", "Slop", "edit").await;
    moved.let_group("Runbooks", "Orion", "edit").await;
    let pages = moved.artefacts.read("/api/pages").await;
    let page = pages.as_array().unwrap().iter().find(|page| page["title"] == "Atlas release").unwrap_or_else(|| panic!("{pages}"))["id"].as_str().unwrap().to_string();

    (moved, page)
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn a_write_is_posted_with_the_group_only_when_every_group_can_open_the_collection() {
    let (moved, page) = with_two_groups_and_a_page().await;
    let edit = json!({"collection": "runbooks", "page": page, "title": "Atlas release", "body": "Release the atlas from a tag."});

    moved.answer("knowledge_write", edit).await;
    moved.answer("knowledge_write", json!({"collection": "Runbooks", "title": "Orion release", "body": "Orion ships on Friday."})).await;
    moved.let_group("Runbooks", "Orion", "none").await;
    moved.answer("knowledge_write", json!({"collection": "Runbooks", "title": "Tides release", "body": "Tides ships on Monday."})).await;

    let post = |title: &str, grouped: bool| (format!("Plan the release wrote {title} in Runbooks"), grouped);
    assert_eq!(moved.posts().await, [post("Atlas release", true), post("Orion release", true), post("Tides release", false)]);
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn an_edit_that_names_another_or_an_unknown_collection_is_refused() {
    let (moved, page) = with_two_groups_and_a_page().await;
    let (status, body) = moved.artefacts.send(Method::POST, "/api/collections", json!({"name": "Archive"})).await;
    assert_eq!(status, 201, "{body}");

    for (collection, reason) in [("Archive", "That page is not in Archive."), ("Missing", "No collection called Missing is open here.")] {
        let refused = moved.call("knowledge_write", json!({"collection": collection, "page": page, "title": "Atlas release", "body": "Changed."})).await;

        assert!(refused["isError"] == true && text(&refused).contains(reason), "{refused}");
    }

    assert!(moved.answer("knowledge_read", json!({"page": page})).await.contains("main branch"));
    assert_eq!(moved.posts().await, []);
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn a_write_that_waits_as_a_suggestion_posts_nothing() {
    let (moved, page) = with_two_groups_and_a_page().await;
    moved.let_group("Runbooks", "Slop", "suggest").await;

    let answer = moved.answer("knowledge_write", json!({"collection": "Runbooks", "page": page, "title": "Atlas release", "body": "Release the atlas from a tag."})).await;

    assert!(answer.contains("(suggestion "), "{answer}");
    assert_eq!(moved.posts().await, []);
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn an_imported_chat_still_opens_the_artefact_it_made_before_the_move() {
    let before = connected().await;
    let made = call_tool(&before.server, &before.link.token, before.chat, "create_artifact", json!({"kind": "markdown", "title": "Before the move", "content": "Kept"})).await;
    let id = text(&made).split_once("(artifact ").unwrap().1.split_once(',').unwrap().0.to_string();
    let moved = before.moved().await;

    let read = moved.answer("read_artifact", json!({"artifact": id})).await;

    assert!(read.contains("Kept"), "{read}");
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn pictures_cards_and_changes_come_from_artefacts() {
    let moved = connected().await.moved().await;
    let png = [b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".as_slice(), &4u32.to_be_bytes(), &3u32.to_be_bytes(), &[8, 6, 0, 0, 0]].concat();
    let image = moved.made(json!({"kind": "file", "title": "Orion picture", "content_base64": STANDARD.encode(&png), "media_type": "image/png"})).await;
    let design = moved.made(json!({"kind": "design", "title": "Screens"})).await;
    let server = &moved.server;
    let mut stream = server.user.stream().await;

    let shown = server.user.get(&format!("/api/v1/conversations/{}/remote-images", moved.chat)).query(&[("url", format!("artifact:{image}"))]).send().await.unwrap();
    assert_eq!(shown.status(), 200);
    assert_eq!(shown.bytes().await.unwrap().to_vec(), png);

    let unknown = server.user.get("/api/v1/artifact-images").query(&[("url", format!("artifact:{}", Uuid::new_v4()))]);
    let (status, body) = server.user.json(unknown).await;
    assert_eq!((status, body["error"].as_str()), (403, Some("image_artifact_not_viewable")), "{body}");

    let board = server.user.get("/api/v1/artifact-images").query(&[("url", format!("artifact:{design}#Home"))]);
    let (status, body) = server.user.json(board).await;
    assert!(status == 422 || status == 403, "{status}: {body}");

    let listed = server.user.json(server.user.get("/api/v1/artifacts")).await.1;
    let card = listed.as_array().unwrap().iter().find(|card| card["id"] == json!(image)).unwrap_or_else(|| panic!("{listed}")).clone();
    assert_eq!(card["conversation_id"], json!(moved.chat), "{card}");
    assert_eq!(card["open_url"], json!(format!("{}/content/artefacts/{image}", moved.artefacts.url)), "{card}");
    let (status, one) = server.user.json(server.user.get(&format!("/api/v1/artifacts/{image}"))).await;
    assert_eq!((status, &one["title"]), (200, &json!("Orion picture")), "{one}");
    let (status, body) = server.user.json(server.user.get(&format!("/api/v1/artifacts/{image}/thumbnail"))).await;
    assert_eq!(status, 404, "{body}");

    let (status, body) = moved.artefacts.send(Method::PATCH, &format!("/api/artefacts/{image}"), json!({"title": "Atlas picture"})).await;
    assert_eq!(status, 200, "{body}");
    let changed = tokio::time::timeout(Duration::from_secs(10), stream.until(|message| match message {
        StreamMessage::Artifact(artifact) if artifact.title == "Atlas picture" => Some(artifact),
        _ => None,
    }))
    .await
    .expect("the change to reach the stream");
    assert_eq!(changed.id.to_string(), image);
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn a_connection_removed_in_artefacts_asks_for_a_new_sign_in() {
    let moved = connected().await.moved().await;
    let connections = moved.artefacts.read("/api/connections").await;
    let (status, body) = moved.artefacts.send(Method::DELETE, &format!("/api/connections/{}", connections[0]["id"].as_str().unwrap()), Value::Null).await;
    assert_eq!(status, 204, "{body}");

    let refused = moved.call("find_artifacts", json!({})).await;

    assert!(refused["isError"] == true && text(&refused).contains("no longer accepts Mycelium"), "{refused}");
    eventually("the sign-in to be asked for", || async { (moved.status().await["sign_in_needed"] == true).then_some(()) }).await;
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn groups_and_assistants_reach_artefacts_when_they_are_made_renamed_and_deleted() {
    let moved = connected().await.moved().await;
    let server = &moved.server;
    let names = || async {
        let connections = moved.artefacts.read("/api/connections").await;
        let mut names: Vec<String> = connections.as_array().unwrap().iter().flat_map(|connection| connection["groups"].as_array().into_iter().flatten()).map(|group| group["externalName"].as_str().unwrap().to_string()).collect();
        names.sort();
        names.dedup();

        names
    };

    let orion = group(server, "Orion", "/work/orion").await;
    eventually("the new group", || async { names().await.contains(&"Orion".to_string()).then_some(()) }).await;

    let (status, body) = server.user.json(server.user.patch(&format!("/api/v1/groups/{orion}")).json(&json!({"name": "Atlas"}))).await;
    assert_eq!(status, 200, "{body}");
    eventually("the new name", || async { names().await.contains(&"Atlas".to_string()).then_some(()) }).await;

    let deleted = server.user.delete(&format!("/api/v1/groups/{orion}")).send().await.unwrap();
    assert!(deleted.status().is_success());
    eventually("the group to go", || async { (!names().await.contains(&"Atlas".to_string())).then_some(()) }).await;

    let (status, body) = server.user.json(server.user.post("/api/v1/assistants").json(&json!({"name": "Tides"}))).await;
    assert_eq!(status, 201, "{body}");
    eventually("the assistant's page", || async { moved.artefacts.read("/api/pages").await.to_string().contains("Tides").then_some(()) }).await;
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn a_round_gets_its_knowledge_extracts_from_artefacts() {
    let mut rig = swarm_duties::rig().await;
    collection_with_page(&rig.server, "Atlas upkeep", team::DUTY).await;
    let artefacts = Artefacts::start(&rig.server).await;
    artefacts.connect(&rig.server).await;
    artefacts.move_to(&rig.server).await;
    let pages = artefacts.read("/api/pages").await;
    let page = pages.as_array().unwrap().iter().find(|page| page["title"] == "Atlas upkeep").unwrap_or_else(|| panic!("{pages}"))["id"].as_str().unwrap().to_string();
    let (status, body) = artefacts.send(Method::PATCH, &format!("/api/pages/{page}"), json!({"title": "Atlas upkeep in Artefacts"})).await;
    assert_eq!(status, 200, "{body}");

    team::put_duty(&rig.server, &rig.scout, json!({"text": team::DUTY, "wake_every_seconds": 3600})).await;
    let round = rig.round().await;

    assert!(round.text.contains("Extracts of knowledge base pages") && round.text.contains("Atlas upkeep in Artefacts"), "{}", round.text);
}

impl Rig {
    async fn propose(&self, wanted: &str) {
        let read = self.answer("get_instructions", json!({"layer": "global"})).await;
        let revision = read.lines().find_map(|line| line.strip_prefix("Revision: ")).unwrap();
        let answer = self.answer("propose_instructions_edit", json!({"layer": "global", "text": wanted, "base_revision": revision, "reason": "Sam asked"})).await;
        assert!(answer.starts_with("Proposed for the Global instructions."), "{answer}");
    }

    async fn decide(&self, decision: &str) {
        let suggestion: String = sqlx::query_scalar("select suggestion_id from artefacts_suggestions where told_at is null").fetch_one(&self.server.pool).await.unwrap();
        let (status, body) = self.artefacts.send(Method::POST, &format!("/api/suggestions/{suggestion}/decision"), json!({"decision": decision})).await;
        assert_eq!(status, 204, "{body}");
        eventually("the decision to arrive", || async {
            let waiting: i64 = sqlx::query_scalar("select count(*) from artefacts_suggestions where told_at is null").fetch_one(&self.server.pool).await.unwrap();

            (waiting == 0).then_some(())
        })
        .await;
    }

    async fn told(&self, wanted: &[&str]) {
        eventually("the chat to be told", || async {
            let waiting = queue(&self.server, self.chat).await;
            let told: Vec<&str> = waiting.iter().filter_map(|prompt| prompt["text"].as_str()).collect();

            (told == wanted).then_some(())
        })
        .await;
    }
}

const DECLINED_GLOBAL: &str = "I declined the edit you proposed to the Global instructions. Do not edit the instruction files another way.";

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn a_declined_instructions_edit_is_told_to_the_chat_once_and_an_accepted_one_changes_its_text() {
    let moved = connected().await.moved().await;

    moved.propose("Be brief.").await;
    moved.decide("decline").await;
    moved.told(&[DECLINED_GLOBAL]).await;

    moved.propose("Be kind.").await;
    moved.decide("accept").await;
    eventually("the accepted text", || async { moved.answer("get_instructions", json!({"layer": "global"})).await.ends_with("Be kind.").then_some(()) }).await;
    moved.told(&[DECLINED_GLOBAL]).await;
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn a_change_to_a_role_waits_and_its_decline_is_told_to_the_chat() {
    let rig = connected().await;
    sqlx::query("insert into knowledge_collection_groups (collection_id, group_id) select c.id, g.id from knowledge_collections c join groups g on g.owner = c.owner where c.builtin_key = 'swarm' and g.name = 'Slop'").execute(&rig.server.pool).await.unwrap();
    let moved = rig.moved().await;
    let (status, roles) = moved.server.user.json(moved.server.user.get("/api/v1/team-roles")).await;
    assert_eq!(status, 200, "{roles}");
    let page = roles[0]["page_id"].as_str().unwrap();
    let title = roles[0]["name"].as_str().unwrap();

    let answer = moved.answer("knowledge_write", json!({"collection": "Swarm", "page": page, "title": title, "body": "Watches the tide.", "reason": "Sam asked"})).await;
    assert!(answer.contains("(suggestion "), "{answer}");
    moved.decide("decline").await;

    moved.told(&[&format!("I declined the edit you proposed to the {title} role instructions. Do not change the role another way.")]).await;
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn an_assistant_made_after_the_move_has_its_instructions_as_the_text_of_its_page() {
    let moved = connected().await.moved().await;
    let made = create(&moved.server.user, json!({"name": "Keeper", "instructions": "Keep the harbour tidy."})).await;
    let id = made["id"].as_str().unwrap();

    let page = eventually("the assistant's page", || async {
        let (_, shown) = moved.server.user.json(moved.server.user.get(&format!("/api/v1/assistants/{id}"))).await;

        shown["instructions_url"].as_str().map(|url| url.rsplit_once('/').unwrap().1.to_string())
    })
    .await;

    assert_eq!(moved.artefacts.read(&format!("/api/pages/{page}")).await["body"], "Keep the harbour tidy.");
}

#[tokio::test]
#[ignore = "needs MYCELIUM_TEST_ARTEFACTS"]
async fn a_chat_of_a_group_made_after_the_move_and_a_chat_in_no_group_can_propose_an_instructions_edit() {
    let mut moved = connected().await.moved().await;
    group(&moved.server, "Orion", "/work/orion").await;

    for (title, folder) in [("Orion chat", "/work/orion/app"), ("Loose chat", "/elsewhere/app")] {
        moved.chat = working_conversation(&moved.server, &mut moved.link, title, folder).await;
        moved.propose("Be brief.").await;
        moved.decide("decline").await;
        moved.told(&[DECLINED_GLOBAL]).await;
    }
}
