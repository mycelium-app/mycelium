use crate::api_access::insert_token;
use crate::assistants::{self, chat_provider, finished_turns, llama, prompt_on};
use crate::common::{NodeLink, Server, StreamClient, call_tool, next_matching};
use crate::group_connections::{group, text, working_conversation};
use mycelium_proto::link::{ControlToNode, FolderFile, NodeToControl};
use mycelium_proto::stream::StreamMessage;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use uuid::Uuid;

const FULL: &[&str] = &["full"];

async fn get(server: &Server, path: &str) -> Value {
    let (status, body) = server.user.json(server.user.get(&format!("/api/v1/knowledge/{path}"))).await;
    assert_eq!(status, 200, "{body}");

    body
}

async fn post(server: &Server, path: &str, body: Value) -> (u16, Value) {
    server.user.json(server.user.post(&format!("/api/v1/knowledge/{path}")).json(&body)).await
}

async fn patch(server: &Server, path: &str, body: Value) -> (u16, Value) {
    server.user.json(server.user.patch(&format!("/api/v1/knowledge/{path}")).json(&body)).await
}

async fn delete(server: &Server, path: &str) -> u16 {
    server.user.send(server.user.delete(&format!("/api/v1/knowledge/{path}"))).await.status().as_u16()
}

async fn search(server: &Server, query: &[(&str, &str)]) -> Value {
    let (status, body) = server.user.json(server.user.get("/api/v1/knowledge/search").query(query)).await;
    assert_eq!(status, 200, "{body}");

    body
}

async fn collection(server: &Server, name: &str) -> String {
    let (status, created) = post(server, "collections", json!({"name": name})).await;
    assert_eq!(status, 201, "{created}");

    id_of(&created)
}

async fn page(server: &Server, collection: &str, parent: Option<&str>, title: &str, body: &str) -> Value {
    let (status, created) = post(server, "pages", json!({"collection_id": collection, "parent_id": parent, "title": title, "body": body})).await;
    assert_eq!(status, 201, "{created}");

    created
}

fn id_of(value: &Value) -> String {
    value["id"].as_str().unwrap().to_string()
}

fn titles(list: &Value) -> Vec<&str> {
    list.as_array().unwrap().iter().map(|item| item["title"].as_str().unwrap()).collect()
}

fn named<'a>(collections: &'a Value, name: &str) -> &'a Value {
    collections.as_array().unwrap().iter().find(|collection| collection["name"] == name).unwrap()
}

async fn next_change(stream: &mut StreamClient) -> (String, Option<String>) {
    stream
        .until(|message| match message {
            StreamMessage::KnowledgeChanged { collection_id, page_id } => Some((collection_id, page_id)),
            _ => None,
        })
        .await
}

async fn swarm_agent(server: &Server, link: &mut NodeLink, title: &str, folder: &str) -> Uuid {
    let manager = working_conversation(server, link, "Overseer", "/work").await;
    let agent = working_conversation(server, link, title, folder).await;
    sqlx::query("update conversations set managed_by = $2 where id = $1").bind(agent).bind(manager).execute(&server.pool).await.unwrap();

    agent
}

pub(crate) async fn token_of(server: &Server, conversation: Uuid) -> String {
    let (id, token) = insert_token(server, Some(FULL), None).await;
    sqlx::query("update client_tokens set conversation_id = $2 where id = $1").bind(id).bind(conversation).execute(&server.pool).await.unwrap();

    token
}

pub(crate) async fn as_agent(server: &Server, token: &str, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let anonymous = server.anonymous();
    let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
    let mut request = anonymous.http.request(method, format!("{}/api/v1/{path}", server.base)).header("authorization", format!("Bearer {token}"));

    if let Some(body) = body {
        request = request.json(&body);
    }

    anonymous.json(request).await
}

async fn propose(server: &Server, link: &NodeLink, conversation: Uuid, text_now: &str, wanted: &str, reason: &str) -> Value {
    let read = text(&call_tool(server, &link.token, conversation, "get_instructions", json!({})).await);
    assert!(read.contains(text_now.trim()), "{read}");
    let revision = read.lines().find_map(|line| line.strip_prefix("Revision: ")).unwrap().to_string();
    let proposed = call_tool(server, &link.token, conversation, "propose_instructions_edit", json!({"text": wanted, "base_revision": revision, "reason": reason})).await;
    assert_eq!(proposed["isError"], false, "{proposed}");
    let (_, listed) = server.user.json(server.user.get("/api/v1/instruction-proposals")).await;

    listed[0].clone()
}

async fn save_group_instructions(server: &Server, group: Uuid, text: &str) {
    let (status, saved) = server.user.json(server.user.put(&format!("/api/v1/instructions/{group}")).json(&json!({"text": text}))).await;
    assert_eq!(status, 200, "{saved}");
}

#[tokio::test]
async fn collections_and_nested_pages_are_created_read_changed_and_deleted() {
    let server = Server::start().await;
    let mycelium = collection(&server, "Mycelium").await;
    collection(&server, "Playbooks").await;
    let android = page(&server, &mycelium, None, "Android", "Four workers.").await;
    let gradle = page(&server, &mycelium, Some(&id_of(&android)), "Gradle", "# Daemon").await;

    let read = get(&server, &format!("pages/{}", id_of(&gradle))).await;
    assert_eq!((read["title"].as_str(), read["body"].as_str(), read["collection_id"].as_str(), read["parent_id"].clone()), (Some("Gradle"), Some("# Daemon"), Some(mycelium.as_str()), android["id"].clone()));
    assert_eq!(read["edited_by"], "You");
    assert!(read["edited_at"].is_string(), "{read}");

    let listed = get(&server, "collections").await;
    let names: Vec<(&str, &str)> = listed.as_array().unwrap().iter().map(|collection| (collection["name"].as_str().unwrap(), collection["kind"].as_str().unwrap())).collect();
    assert_eq!(names, [("Mycelium", "pages"), ("Playbooks", "pages"), ("Swarm", "pages"), ("Instructions", "instructions")]);
    let tree = named(&listed, "Mycelium");
    assert_eq!((titles(&tree["pages"]), tree["restricted"].clone(), tree["group_ids"].clone()), (vec!["Android", "Gradle"], json!(false), json!([])));
    assert!(tree["pages"][0].get("body").is_none(), "{tree}");

    let (status, renamed) = patch(&server, &format!("collections/{mycelium}"), json!({"name": "Mycelium app", "position": 1})).await;
    assert_eq!((status, renamed["name"].as_str()), (200, Some("Mycelium app")), "{renamed}");
    let reordered = get(&server, "collections").await;
    assert_eq!((reordered[0]["name"].as_str(), reordered[1]["name"].as_str()), (Some("Playbooks"), Some("Mycelium app")));

    assert_eq!(delete(&server, &format!("pages/{}", id_of(&android))).await, 204);
    assert_eq!(server.user.json(server.user.get(&format!("/api/v1/knowledge/pages/{}", id_of(&gradle)))).await.0, 404);
    assert_eq!(delete(&server, &format!("collections/{mycelium}")).await, 204);
    assert_eq!(get(&server, "collections").await.as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn a_collection_or_page_that_is_wrong_is_refused_with_what_to_do() {
    let server = Server::start().await;
    let mycelium = collection(&server, "Mycelium").await;
    let playbooks = collection(&server, "Playbooks").await;
    let elsewhere = id_of(&page(&server, &playbooks, None, "Elsewhere", "").await);

    let refusals = [
        post(&server, "collections", json!({"name": "  "})).await,
        post(&server, "pages", json!({"collection_id": mycelium, "title": " "})).await,
        post(&server, "pages", json!({"collection_id": mycelium, "title": "Long", "body": "a".repeat(1_000_001)})).await,
        post(&server, "pages", json!({"collection_id": mycelium, "title": "Child", "parent_id": elsewhere})).await,
        post(&server, "pages", json!({"collection_id": Uuid::new_v4(), "title": "Lost"})).await,
        patch(&server, &format!("collections/{mycelium}"), json!({"group_ids": [Uuid::new_v4()]})).await,
    ];

    let codes: Vec<(u16, &str)> = refusals.iter().map(|(status, body)| (*status, body["error"].as_str().unwrap())).collect();
    assert_eq!(codes, [(400, "name_required"), (400, "title_required"), (413, "page_too_long"), (400, "parent_invalid"), (404, "not_found"), (404, "not_found")]);
}

#[tokio::test]
async fn an_edit_made_on_an_older_page_is_refused_and_changes_nothing() {
    let server = Server::start().await;
    let mycelium = collection(&server, "Mycelium").await;
    let opened = page(&server, &mycelium, None, "Releasing", "Tag main.").await;
    let path = format!("pages/{}", id_of(&opened));

    let (first, saved) = patch(&server, &path, json!({"body": "Tag main, then push.", "base_edited_at": opened["edited_at"]})).await;
    let (second, refused) = patch(&server, &path, json!({"body": "Never tag.", "base_edited_at": opened["edited_at"]})).await;
    let (third, _) = patch(&server, &path, json!({"title": "Releases", "base_edited_at": saved["edited_at"]})).await;

    assert_eq!((first, second, third, refused["error"].as_str()), (200, 409, 200, Some("edited_elsewhere")), "{refused}");
    let read = get(&server, &path).await;
    assert_eq!((read["title"].as_str(), read["body"].as_str()), (Some("Releases"), Some("Tag main, then push.")));
}

#[tokio::test]
async fn a_page_moves_among_its_siblings_and_under_a_parent_but_never_under_itself() {
    let server = Server::start().await;
    let mycelium = collection(&server, "Mycelium").await;
    let first = page(&server, &mycelium, None, "First", "").await;
    let second = id_of(&page(&server, &mycelium, None, "Second", "").await);
    let third = id_of(&page(&server, &mycelium, None, "Third", "").await);

    let (status, moved) = patch(&server, &format!("pages/{third}"), json!({"position": 0})).await;
    assert_eq!(status, 200, "{moved}");
    assert_eq!(titles(&get(&server, "collections").await[0]["pages"]), ["Third", "First", "Second"]);

    let (status, nested) = patch(&server, &format!("pages/{}", id_of(&first)), json!({"parent_id": second})).await;
    assert_eq!((status, nested["parent_id"].as_str(), nested["edited_at"].clone()), (200, Some(second.as_str()), first["edited_at"].clone()));
    let (looped, refused) = patch(&server, &format!("pages/{second}"), json!({"parent_id": first["id"]})).await;
    assert_eq!((looped, refused["error"].as_str()), (400, Some("parent_invalid")));

    let (status, lifted) = patch(&server, &format!("pages/{}", id_of(&first)), json!({"parent_id": null})).await;
    assert_eq!((status, lifted["parent_id"].clone()), (200, Value::Null));
}

#[tokio::test]
async fn an_agent_reads_searches_and_writes_only_the_collections_its_group_may_see() {
    let server = Server::start().await;
    let mut link = server.online_node("willow").await;
    let slop = group(&server, "Slop", "/work/slop").await;
    let infrastructure = group(&server, "Infrastructure", "/work/infrastructure").await;
    let slop_agent = swarm_agent(&server, &mut link, "Plan the release", "/work/slop/app").await;
    let infrastructure_agent = swarm_agent(&server, &mut link, "Fix backups", "/work/infrastructure/app").await;
    let (slop_token, infrastructure_token) = (token_of(&server, slop_agent).await, token_of(&server, infrastructure_agent).await);
    let runbooks = collection(&server, "Runbooks").await;
    let open = collection(&server, "Playbooks").await;
    let backups = id_of(&page(&server, &runbooks, None, "Backups", "The orion backup runs at two.").await);
    page(&server, &open, None, "Naming", "Call the backup host orion.").await;
    let (status, closed) = patch(&server, &format!("collections/{runbooks}"), json!({"restricted": true, "group_ids": [infrastructure]})).await;
    assert_eq!((status, closed["group_ids"].clone()), (200, json!([infrastructure])), "{closed}");

    let (_, slop_found) = as_agent(&server, &slop_token, "GET", "knowledge/search?q=orion", None).await;
    let (_, infrastructure_found) = as_agent(&server, &infrastructure_token, "GET", "knowledge/search?q=orion", None).await;
    let (_, slop_tree) = as_agent(&server, &slop_token, "GET", "knowledge/collections", None).await;
    let (read, _) = as_agent(&server, &slop_token, "GET", &format!("knowledge/pages/{backups}"), None).await;
    let (changed, _) = as_agent(&server, &slop_token, "PATCH", &format!("knowledge/pages/{backups}"), Some(json!({"body": "Gone."}))).await;
    let (added, _) = as_agent(&server, &slop_token, "POST", "knowledge/pages", Some(json!({"collection_id": runbooks, "title": "Mine"}))).await;
    let (removed, _) = as_agent(&server, &slop_token, "DELETE", &format!("knowledge/pages/{backups}"), None).await;
    let (opened, _) = as_agent(&server, &slop_token, "PATCH", &format!("knowledge/collections/{runbooks}"), Some(json!({"restricted": false}))).await;

    assert_eq!((titles(&slop_found["results"]), slop_found["total"].clone()), (vec!["Naming"], json!(1)));
    assert_eq!(infrastructure_found["total"], 2);
    assert!(slop_tree.as_array().unwrap().iter().all(|collection| collection["name"] != "Runbooks"), "{slop_tree}");
    assert_eq!((read, changed, added, removed, opened), (404, 404, 404, 404, 403));
    assert_eq!(search(&server, &[("q", "orion")]).await["total"], 2);

    let (status, written) = as_agent(&server, &infrastructure_token, "PATCH", &format!("knowledge/pages/{backups}"), Some(json!({"body": "The orion backup runs at three."}))).await;
    assert_eq!((status, written["edited_by"].as_str()), (200, Some("Fix backups")), "{written}");
    assert_eq!(as_agent(&server, &slop_token, "GET", &format!("knowledge/search?q=orion&collection={runbooks}"), None).await.1["total"], 0);
    assert_ne!(slop, infrastructure);
}

#[tokio::test]
async fn deleting_a_group_leaves_its_collection_closed_to_every_agent() {
    let server = Server::start().await;
    let mut link = server.online_node("willow").await;
    group(&server, "Slop", "/work/slop").await;
    let infrastructure = group(&server, "Infrastructure", "/work/infrastructure").await;
    let agent = swarm_agent(&server, &mut link, "Plan the release", "/work/slop/app").await;
    let token = token_of(&server, agent).await;
    let runbooks = collection(&server, "Runbooks").await;
    let backups = id_of(&page(&server, &runbooks, None, "Backups", "The orion backup runs at two.").await);
    patch(&server, &format!("collections/{runbooks}"), json!({"restricted": true, "group_ids": [infrastructure]})).await;
    let mut stream = server.user.stream().await;

    assert_eq!(server.user.send(server.user.delete(&format!("/api/v1/groups/{infrastructure}"))).await.status().as_u16(), 204);

    assert_eq!(next_change(&mut stream).await, (runbooks.clone(), None));
    let listed = get(&server, "collections").await;
    let kept = named(&listed, "Runbooks");
    assert_eq!((kept["restricted"].clone(), kept["group_ids"].clone()), (json!(true), json!([])));
    assert_eq!(as_agent(&server, &token, "GET", &format!("knowledge/pages/{backups}"), None).await.0, 404);
    assert_eq!(as_agent(&server, &token, "GET", "knowledge/search?q=orion", None).await.1["total"], 0);
}

#[tokio::test]
async fn another_person_reaches_none_of_the_knowledge() {
    let server = Server::start().await;
    let mycelium = collection(&server, "Mycelium").await;
    let private = id_of(&page(&server, &mycelium, None, "Private", "The atlas plan.").await);
    let other = server.second_user("other@example.com").await;

    let (read, _) = other.json(other.get(&format!("/api/v1/knowledge/pages/{private}"))).await;
    let (written, _) = other.json(other.patch(&format!("/api/v1/knowledge/pages/{private}")).json(&json!({"body": "x"}))).await;
    let (renamed, _) = other.json(other.patch(&format!("/api/v1/knowledge/collections/{mycelium}")).json(&json!({"name": "x"}))).await;
    let (_, found) = other.json(other.get("/api/v1/knowledge/search?q=atlas")).await;
    let (_, listed) = other.json(other.get("/api/v1/knowledge/collections")).await;

    assert_eq!((read, written, renamed, found["total"].clone(), listed.as_array().unwrap().len()), (404, 404, 404, json!(0), 2));
}

#[tokio::test]
async fn search_finds_pages_artefacts_and_memories_and_marks_only_the_words_found() {
    let server = Server::start().await;
    let mycelium = collection(&server, "Mycelium").await;
    let android = id_of(&page(&server, &mycelium, None, "Android", "Four workers.").await);
    page(&server, &mycelium, Some(&android), "Builds", "Stop the <b>gradle</b> daemon & go <script>alert(1)</script>.").await;
    let slop = group(&server, "Slop", "/work/slop").await;
    sqlx::query("insert into memories (text, scopes, created_by, owner) values ('The gradle daemon dies at the cap', array['group:' || $1::text], 'willow', (select id from users limit 1))").bind(slop).execute(&server.pool).await.unwrap();
    let (status, artefact) = server.user.json(server.user.post("/api/v1/artifacts").json(&json!({"kind": "page", "title": "Build notes", "content": "<html><style>.cedar{}</style><body><p>Gradle holds memory</p></body></html>"}))).await;
    assert_eq!(status, 201, "{artefact}");

    let everything = search(&server, &[("q", "gradle")]).await;
    let of_kind = |kind: &str| everything["results"].as_array().unwrap().iter().find(|result| result["kind"] == kind).unwrap().clone();
    let (page_hit, artefact_hit, memory_hit) = (of_kind("page"), of_kind("artefact"), of_kind("memory"));

    assert_eq!(everything["total"], 3, "{everything}");
    assert_eq!((page_hit["path"].clone(), page_hit["collection_name"].as_str()), (json!(["Mycelium", "Android"]), Some("Mycelium")));
    let snippet = page_hit["snippet_html"].as_str().unwrap();
    assert!(snippet.contains("<mark>gradle</mark>") && snippet.contains("&amp; go"), "{snippet}");
    assert!(!snippet.replace("<mark>", "").replace("</mark>", "").contains('<'), "{snippet}");
    assert_eq!((artefact_hit["id"].clone(), artefact_hit["title"].as_str(), artefact_hit["snippet_html"].as_str()), (artefact["id"].clone(), Some("Build notes"), Some("<mark>Gradle</mark> holds memory")));
    assert_eq!((memory_hit["path"].clone(), memory_hit["title"].as_str()), (json!(["Memories", "Slop"]), Some("Memory")));

    for (kind, found) in [("pages", "page"), ("artefacts", "artefact"), ("memories", "memory")] {
        let only = search(&server, &[("q", "gradle"), ("kind", kind)]).await;
        assert_eq!((only["total"].clone(), only["results"][0]["kind"].as_str()), (json!(1), Some(found)));
    }

    let second = search(&server, &[("q", "gradle"), ("limit", "1"), ("offset", "1")]).await;
    let beyond = search(&server, &[("q", "gradle"), ("offset", "50")]).await;
    assert_eq!((second["results"].as_array().unwrap().len(), second["total"].clone()), (1, json!(3)));
    assert_eq!((beyond["results"].clone(), beyond["total"].clone()), (json!([]), json!(3)));
    assert_eq!(search(&server, &[("q", "gradle"), ("collection", &mycelium)]).await["total"], 1);
    assert_eq!(search(&server, &[("q", "cedar")]).await["total"], 0);
    assert_eq!(server.user.json(server.user.get("/api/v1/knowledge/search?q=%20")).await.0, 400);
}

#[tokio::test]
async fn an_artefact_is_found_by_its_newest_version() {
    let server = Server::start().await;
    let (_, artefact) = server.user.json(server.user.post("/api/v1/artifacts").json(&json!({"kind": "markdown", "title": "Plan", "content": "Use willow."}))).await;
    assert_eq!(search(&server, &[("q", "willow")]).await["total"], 1);

    let (status, version) = server.user.json(server.user.post(&format!("/api/v1/artifacts/{}/versions", id_of(&artefact))).json(&json!({"content": "Use atlas."}))).await;
    assert_eq!(status, 201, "{version}");

    assert_eq!((search(&server, &[("q", "willow")]).await["total"].clone(), search(&server, &[("q", "atlas")]).await["total"].clone()), (json!(0), json!(1)));
}

#[tokio::test]
async fn a_very_long_page_is_saved_and_found() {
    let server = Server::start().await;
    let mycelium = collection(&server, "Mycelium").await;
    let words: String = (0..140_000).map(|number| format!("w{number:x} ")).collect();

    page(&server, &mycelium, None, "Orion log", &words).await;

    assert_eq!(search(&server, &[("q", "orion w1f")]).await["total"], 1);
}

#[tokio::test]
async fn a_search_over_five_thousand_pages_answers_within_200_ms() {
    let server = Server::start().await;
    let mycelium = collection(&server, "Mycelium").await;
    sqlx::query(
        "insert into knowledge_pages (collection_id, title, body, edited_by)
         select $1, 'Page ' || n, repeat('The release runs its build through heavy and waits for the node. ', 30) || case when n % 10 = 0 then 'The gradle daemon stops.' else '' end, 'willow' from generate_series(1, 5000) n",
    )
    .bind(mycelium.parse::<Uuid>().unwrap())
    .execute(&server.pool)
    .await
    .unwrap();
    sqlx::query("analyze knowledge_pages").execute(&server.pool).await.unwrap();
    search(&server, &[("q", "daemon")]).await;

    let started = Instant::now();
    let found = search(&server, &[("q", "gradle daemon")]).await;
    let took = started.elapsed();

    assert_eq!((found["total"].clone(), found["results"].as_array().unwrap().len()), (json!(500), 20));
    assert!(took < Duration::from_millis(200), "the search took {took:?}");
}

#[tokio::test]
async fn every_write_is_streamed_with_its_collection_and_page() {
    let server = Server::start().await;
    let slop = group(&server, "Slop", "/work/slop").await;
    let mut stream = server.user.stream().await;

    let mycelium = collection(&server, "Mycelium").await;
    assert_eq!(next_change(&mut stream).await, (mycelium.clone(), None));
    let releasing = id_of(&page(&server, &mycelium, None, "Releasing", "").await);
    let of_page = (mycelium.clone(), Some(releasing.clone()));
    assert_eq!(next_change(&mut stream).await, of_page);
    patch(&server, &format!("pages/{releasing}"), json!({"body": "Tag main."})).await;
    assert_eq!(next_change(&mut stream).await, of_page);
    delete(&server, &format!("pages/{releasing}")).await;
    assert_eq!(next_change(&mut stream).await, of_page);
    patch(&server, &format!("collections/{mycelium}"), json!({"name": "App"})).await;
    assert_eq!(next_change(&mut stream).await, (mycelium.clone(), None));
    delete(&server, &format!("collections/{mycelium}")).await;
    assert_eq!(next_change(&mut stream).await, (mycelium, None));
    patch(&server, &format!("pages/instructions:{slop}"), json!({"body": "Be brief.", "base": ""})).await;
    assert_eq!(next_change(&mut stream).await, ("instructions".to_string(), Some(slop.to_string())));
}

#[tokio::test]
async fn existing_instructions_come_through_unchanged_as_pages_and_save_back_to_the_same_layer() {
    let server = Server::start().await;
    let slop = group(&server, "Slop", "/work/slop").await;
    let written = "# Rules\r\n\n- Keep `<b>` & \"quotes\".\n\n\ttabbed  \n";
    save_group_instructions(&server, slop, written).await;
    let assistant = id_of(&assistants::create(&server.user, json!({"name": "War room", "instructions": "Run the war room.\n"})).await);
    sqlx::query("delete from instruction_versions where layer = $1").bind(format!("assistant:{assistant}")).execute(&server.pool).await.unwrap();

    let listed = get(&server, "collections").await;
    let tree = named(&listed, "Instructions");
    let entries: Vec<(&str, &str)> = tree["pages"].as_array().unwrap().iter().filter(|page| page["title"] != "Swarm").map(|page| (page["id"].as_str().unwrap(), page["title"].as_str().unwrap())).collect();
    let (slop_key, assistant_key) = (slop.to_string(), format!("assistant:{assistant}"));
    assert_eq!((tree["id"].as_str(), entries), (Some("instructions"), vec![("global", "Global"), (slop_key.as_str(), "Slop"), (assistant_key.as_str(), "War room")]));

    let slop_page = get(&server, &format!("pages/instructions:{slop}")).await;
    assert_eq!((slop_page["body"].as_str(), slop_page["title"].as_str(), slop_page["proposals"].clone()), (Some(written), Some("Slop"), json!([])));
    assert_eq!(slop_page["edited_by"], "You");
    assert_eq!(get(&server, &format!("pages/instructions:{assistant_key}")).await["body"], "Run the war room.\n");
    let global = get(&server, "pages/instructions:global").await;
    assert_eq!((global["body"].as_str(), global["edited_at"].clone()), (Some(""), Value::Null));

    let (status, saved) = patch(&server, &format!("pages/instructions:{assistant_key}"), json!({"body": "Run it calmly.\n", "base": "Run the war room.\n"})).await;
    assert_eq!((status, saved["body"].as_str()), (200, Some("Run it calmly.\n")), "{saved}");
    let (_, stored) = server.user.json(server.user.get(&format!("/api/v1/assistants/{assistant}"))).await;
    assert_eq!(stored["instructions"], "Run it calmly.\n");
    let (overlapping, refused) = patch(&server, &format!("pages/instructions:{slop}"), json!({"body": "Mine", "base": "Something older"})).await;
    assert_eq!((overlapping, refused["error"].as_str()), (409, Some("instructions_overlap")));
    assert_eq!(patch(&server, &format!("pages/instructions:{slop}"), json!({"body": "No base"})).await.0, 400);
}

#[tokio::test]
async fn accepting_a_proposal_on_its_page_changes_the_instructions_the_next_turn_gets() {
    let server = Server::start().await;
    let mut link = server.online_node("willow").await;
    let slop = group(&server, "Slop", "/work/slop").await;
    save_group_instructions(&server, slop, "# Releasing\nApps update themselves.\n").await;
    let agent = working_conversation(&server, &mut link, "Mycelium owner", "/work/slop/app").await;
    let proposal = propose(&server, &link, agent, "Apps update themselves.\n", "# Releasing\nNix installs the apps.\n", "The person said: \"cant have self-updater bc nix\"").await;
    let path = format!("pages/instructions:{slop}");

    let shown = get(&server, &path).await;
    let inline = &shown["proposals"][0];
    assert_eq!((inline["id"].clone(), inline["author_name"].as_str(), inline["quote"].as_str(), inline["out_of_date"].clone()), (proposal["id"].clone(), Some("Mycelium owner"), Some("cant have self-updater bc nix"), json!(false)));
    assert_eq!((inline["old_text"].as_str(), inline["new_text"].as_str()), (Some("# Releasing\nApps update themselves.\n"), Some("# Releasing\nNix installs the apps.\n")));

    let (misplaced, _) = post(&server, &format!("pages/instructions:global/proposals/{}/accept", id_of(&proposal)), json!({})).await;
    let (status, accepted) = post(&server, &format!("{path}/proposals/{}/accept", id_of(&proposal)), json!({})).await;
    assert_eq!((misplaced, status, accepted["state"].as_str()), (404, 200, Some("approved")), "{accepted}");
    let after = get(&server, &path).await;
    assert_eq!((after["body"].as_str(), after["proposals"].clone()), (Some("# Releasing\nNix installs the apps.\n"), json!([])));

    link.send(NodeToControl::TurnEnd { conversation_id: agent, seq: 2, stop_reason: "end_turn".into(), usage: None }).await;
    link.barrier(agent, 3).await;
    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{agent}/prompt")).json(&json!({"text": "Release it"}))).await;
    assert_eq!(status, 204);
    let given = next_matching(&mut link, |message| match message {
        ControlToNode::StartSession { conversation_id, instructions, .. } if *conversation_id == agent => Some(instructions.clone()),
        _ => None,
    })
    .await
    .unwrap();
    assert!(given.contains("Nix installs the apps.") && !given.contains("Apps update themselves."), "{given}");
}

#[tokio::test]
async fn declining_a_proposal_on_its_page_leaves_the_instructions_alone() {
    let server = Server::start().await;
    let mut link = server.online_node("willow").await;
    let slop = group(&server, "Slop", "/work/slop").await;
    save_group_instructions(&server, slop, "Be brief.").await;
    let agent = working_conversation(&server, &mut link, "Mycelium owner", "/work/slop/app").await;
    let proposal = propose(&server, &link, agent, "Be brief.", "Be long.", "It reads better").await;
    let path = format!("pages/instructions:{slop}");

    assert_eq!(get(&server, &path).await["proposals"][0]["quote"], Value::Null);
    let (status, declined) = post(&server, &format!("{path}/proposals/{}/decline", id_of(&proposal)), json!({"note": "No"})).await;

    assert_eq!((status, declined["state"].as_str(), declined["note"].as_str()), (200, Some("declined"), Some("No")), "{declined}");
    let after = get(&server, &path).await;
    assert_eq!((after["body"].as_str(), after["proposals"].clone()), (Some("Be brief."), json!([])));
}

#[tokio::test]
async fn an_assistant_pointed_at_another_page_loads_that_page_in_its_next_turn() {
    let server = Server::start().await;
    let (provider, fake) = chat_provider(&server).await;
    let slop = group(&server, "Slop", "/work/slop").await;
    save_group_instructions(&server, slop, "Slop page rule.").await;
    let assistant = id_of(&assistants::create(&server.user, json!({"name": "Stand-up", "instructions": "Own rule."})).await);
    let point = async |layer: Value| server.user.json(server.user.patch(&format!("/api/v1/assistants/{assistant}")).json(&json!({"instructions_layer": layer}))).await;
    let system = |turn: usize| fake.requests.lock().unwrap()[turn]["messages"][0]["content"].as_str().unwrap().to_string();

    let (status, pointed) = point(json!(slop)).await;
    assert_eq!((status, pointed["instructions_layer"].clone()), (200, json!(slop)), "{pointed}");
    let conversation = id_of(&prompt_on(&server.user, &assistant, "Hello", llama(&provider)).await);
    finished_turns(&server, &conversation, 1).await;
    assert!(system(0).contains("Slop page rule.") && !system(0).contains("Own rule."), "{}", system(0));

    let (_, renamed) = server.user.json(server.user.patch(&format!("/api/v1/assistants/{assistant}")).json(&json!({"name": "Standing"}))).await;
    assert_eq!(renamed["instructions_layer"], json!(slop));
    let (unknown, _) = point(json!(Uuid::new_v4())).await;
    let (cleared, own) = point(Value::Null).await;
    assert_eq!((unknown, cleared, own["instructions_layer"].clone()), (404, 200, Value::Null));
    prompt_on(&server.user, &assistant, "Again", llama(&provider)).await;
    finished_turns(&server, &conversation, 2).await;
    let last = fake.requests.lock().unwrap().len() - 1;
    assert!(system(last).contains("Own rule.") && !system(last).contains("Slop page rule."), "{}", system(last));
}

#[tokio::test]
async fn an_assistant_whose_page_is_deleted_goes_back_to_its_own() {
    let server = Server::start().await;
    let slop = group(&server, "Slop", "/work/slop").await;
    let assistant = id_of(&assistants::create(&server.user, json!({"name": "Stand-up", "instructions": "Own rule."})).await);
    server.user.json(server.user.patch(&format!("/api/v1/assistants/{assistant}")).json(&json!({"instructions_layer": slop}))).await;

    server.user.send(server.user.delete(&format!("/api/v1/groups/{slop}"))).await;

    let (_, fetched) = server.user.json(server.user.get(&format!("/api/v1/assistants/{assistant}"))).await;
    assert_eq!(fetched["instructions_layer"], Value::Null);
}

#[tokio::test]
async fn a_workspace_assistant_pointed_elsewhere_keeps_its_own_file_but_does_not_see_it_in_its_folder() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    crate::continue_elsewhere::allow_any_model_on(&server, &mut link).await;
    let slop = group(&server, "Slop", "/work/slop").await;
    save_group_instructions(&server, slop, "Slop page rule.").await;
    let assistant = id_of(&assistants::create(&server.user, json!({"name": "War room", "instructions": "Own rule."})).await);
    server.user.json(server.user.patch(&format!("/api/v1/assistants/{assistant}")).json(&json!({"instructions_layer": slop}))).await;

    let (status, started) = server.user.json(server.user.post(&format!("/api/v1/assistants/{assistant}/prompt")).json(&json!({"text": "Open", "model": {"agent": "claude"}, "node_id": link.id}))).await;
    assert_eq!(status, 200, "{started}");
    let conversation: Uuid = id_of(&started).parse().unwrap();
    let files = next_matching(&mut link, |message| match message {
        ControlToNode::WriteFolder { files, .. } => Some(files.clone()),
        _ => None,
    })
    .await;
    let given = next_matching(&mut link, |message| match message {
        ControlToNode::StartSession { instructions, .. } => Some(instructions.clone()),
        _ => None,
    })
    .await
    .unwrap();
    assert!(files.is_empty(), "{files:?}");
    assert!(given.contains("Slop page rule.") && !given.contains("Own rule."), "{given}");

    link.start_session(conversation, "acp-1").await;
    link.expect_prompt().await;
    link.send(NodeToControl::TurnEnd { conversation_id: conversation, seq: 3, stop_reason: "end_turn".into(), usage: None }).await;
    let request_id = next_matching(&mut link, |message| match message {
        ControlToNode::ReadFolder { request_id, .. } => Some(*request_id),
        _ => None,
    })
    .await;
    link.send(NodeToControl::FolderFiles { request_id, files: vec![FolderFile { path: "notes.md".into(), data_base64: "aGk=".into() }], truncated: false, error: None }).await;
    let stored = crate::common::eventually("the folder to be copied back", || async {
        let (_, listed) = server.user.json(server.user.get(&format!("/api/v1/assistants/{assistant}/files"))).await;
        let paths: Vec<String> = listed.as_array().unwrap().iter().map(|file| file["path"].as_str().unwrap().to_string()).collect();

        paths.contains(&"notes.md".to_string()).then_some(paths)
    })
    .await;
    assert_eq!(stored, ["AGENTS.md", "notes.md"]);
}
