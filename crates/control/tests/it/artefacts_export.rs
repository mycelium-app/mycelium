use crate::api_access::insert_token;
use crate::artifacts::{TOKEN, created, hosted};
use crate::common::{self, Server, call_tool};
use crate::device_flow::poll;
use crate::group_connections::{group, working_conversation};
use crate::instructions::{Shared, github_source, save};
use crate::projects::{GITHUB_TOKEN, connect_forge, create_project, fake_forge};
use base64::Engine;
use mycelium_proto::link::{ControlToNode, GitCommand, NodeToControl};
use serde_json::{Value, json};
use sqlx::Connection;
use uuid::Uuid;

const FULL: &[&str] = &["full"];
const MOVED: &str = "This has moved to Artefacts. Change it there.";
const EXPORT_HOST: &str = "artefacts.example.com";
const ISSUER: &str = "https://id.example.com";

pub(crate) async fn export_token(server: &Server) -> (String, Uuid) {
    let anonymous = server.anonymous();
    let (status, started) = anonymous
        .json(anonymous.post("/api/v1/device").json(&json!({"kind": "export", "label": "Artefacts", "hostname": EXPORT_HOST, "os": "", "arch": ""})))
        .await;
    assert_eq!(status, 200, "{started}");
    let user_code = started["user_code"].as_str().unwrap().to_string();

    let (status, _) = server
        .user
        .json(
            server
                .user
                .post(&format!("/api/v1/device/{user_code}/approve")),
        )
        .await;
    assert_eq!(status, 204);

    let (status, token) = poll(server, &started).await;
    assert_eq!(status, 200, "{token}");
    assert_eq!(token["kind"], "export");

    (
        token["token"].as_str().unwrap().to_string(),
        token["id"].as_str().unwrap().parse().unwrap(),
    )
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

async fn get_export(server: &Server, token: &str) -> (u16, Value) {
    let anonymous = server.anonymous();

    anonymous
        .json(
            anonymous
                .get("/api/v1/export")
                .header("authorization", bearer(token)),
        )
        .await
}

pub(crate) async fn set_read_only(server: &Server, token: &str, read_only: bool) -> (u16, Value) {
    let anonymous = server.anonymous();

    anonymous
        .json(
            anonymous
                .put("/api/v1/export/read-only")
                .header("authorization", bearer(token))
                .json(&json!({"read_only": read_only})),
        )
        .await
}

fn assert_moved(status: u16, body: &Value) {
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"], "moved_to_artefacts", "{body}");
    assert_eq!(body["message"], MOVED, "{body}");
}

async fn owner_of(server: &Server) -> Uuid {
    let (_, me) = server.user.json(server.user.get("/api/v1/me")).await;

    me["id"].as_str().unwrap().parse().unwrap()
}

async fn link_artefact(server: &Server, artifact: &Value, body: Value) -> (u16, Value) {
    let id = artifact["id"].as_str().unwrap();

    server
        .user
        .json(
            server
                .user
                .post(&format!("/api/v1/artifacts/{id}/links"))
                .json(&body),
        )
        .await
}

async fn sha_of(server: &Server, artifact_id: Uuid) -> String {
    sqlx::query_scalar::<_, String>(
        "select sha256 from artifact_versions where artifact_id = $1 and version = 1",
    )
    .bind(artifact_id)
    .fetch_one(&server.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn approving_an_export_request_gives_a_token_with_only_the_export_scope_that_expires_in_24_hours()
 {
    let server = Server::start().await;
    let (token, id) = export_token(&server).await;
    assert!(token.starts_with("myc_client_"));

    let (scopes, expires_at, hostname): (Vec<String>, chrono::DateTime<chrono::Utc>, String) =
        sqlx::query_as("select scopes, expires_at, hostname from client_tokens where id = $1")
            .bind(id)
            .fetch_one(&server.pool)
            .await
            .unwrap();

    assert_eq!(scopes, vec!["artefacts:export".to_string()]);
    assert_eq!(hostname, EXPORT_HOST);
    assert!(
        (23..=24).contains(&(expires_at - chrono::Utc::now()).num_hours()),
        "{expires_at}"
    );
}

#[tokio::test]
async fn the_export_token_reaches_the_export_addresses_and_nothing_else() {
    let server = Server::start().await;
    let (token, _) = export_token(&server).await;
    let anonymous = server.anonymous();
    let auth = bearer(&token);

    let (status, _) = get_export(&server, &token).await;
    assert_eq!(status, 200);

    let (status, body) = anonymous.json(anonymous.get("/api/v1/export/files/0000000000000000000000000000000000000000000000000000000000000000").header("authorization", auth.clone())).await;
    assert_eq!((status, body["error"].as_str()), (404, Some("not_found")));

    let (status, _) = set_read_only(&server, &token, false).await;
    assert_eq!(status, 204);

    for (method, path) in [
        ("GET", "/api/v1/me"),
        ("GET", "/api/v1/artifacts"),
        ("GET", "/api/v1/conversations"),
        ("POST", "/api/v1/mcp"),
    ] {
        let response = anonymous
            .http
            .request(
                reqwest::Method::from_bytes(method.as_bytes()).unwrap(),
                format!("{}{path}", server.base),
            )
            .header("authorization", &auth)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let body: Value = response.json().await.unwrap();

        assert_eq!(status, 403, "{path}: {body}");
        assert_eq!(body["error"], "scope_not_granted", "{path}: {body}");
        assert_eq!(
            body["message"], "This token can only export to Artefacts.",
            "{path}: {body}"
        );
    }
}

#[tokio::test]
async fn a_full_scoped_token_cannot_export_or_switch_read_only_and_an_expired_export_token_gets_401()
 {
    let server = Server::start().await;
    let (_, full) = insert_token(&server, Some(FULL), None).await;
    let anonymous = server.anonymous();
    let auth = bearer(&full);

    let (status, body) = anonymous
        .json(
            anonymous
                .get("/api/v1/export")
                .header("authorization", auth.clone()),
        )
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (403, Some("scope_not_granted")),
        "{body}"
    );
    assert_eq!(
        body["message"], "This token does not include the export to Artefacts.",
        "{body}"
    );

    for value in [true, false] {
        let (status, body) = anonymous
            .json(
                anonymous
                    .put("/api/v1/export/read-only")
                    .header("authorization", auth.clone())
                    .json(&json!({"read_only": value})),
            )
            .await;
        assert_eq!(
            (status, body["error"].as_str()),
            (403, Some("scope_not_granted")),
            "{value}: {body}"
        );
        assert_eq!(
            body["message"], "This token does not include the export to Artefacts.",
            "{value}: {body}"
        );
    }

    let (token, id) = export_token(&server).await;
    sqlx::query("update client_tokens set expires_at = now() - interval '1 minute' where id = $1")
        .bind(id)
        .execute(&server.pool)
        .await
        .unwrap();

    let (status, _) = anonymous
        .json(
            anonymous
                .get("/api/v1/export")
                .header("authorization", bearer(&token)),
        )
        .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn the_export_holds_groups_chats_artefacts_with_versions_comments_data_addresses_authors_and_access()
 {
    let server = Server::start().await;
    let user = &server.user;
    let owner = owner_of(&server).await;
    let mut link = server.online_node("atlas").await;
    let work = group(&server, "Work", "/work/acme").await;
    let home = group(&server, "Home", "/home/sam").await;

    let grouped_chat =
        working_conversation(&server, &mut link, "Plan the trip", "/work/acme/app").await;
    let loose_chat = working_conversation(&server, &mut link, "Loose chat", "/loose").await;
    let home_chat = working_conversation(&server, &mut link, "Home chat", "/home/sam/x").await;

    let project_in_group = sqlx::query_scalar::<_, Uuid>("insert into projects (owner, node_id, name, path, group_id) values ($1, $2, 'Acme', '/work/acme', $3) returning id").bind(owner).bind(link.id).bind(work).fetch_one(&server.pool).await.unwrap();
    let project_alone = sqlx::query_scalar::<_, Uuid>("insert into projects (owner, node_id, name, path) values ($1, $2, 'Notes', '/notes') returning id").bind(owner).bind(link.id).fetch_one(&server.pool).await.unwrap();
    let project_chat_grouped = sqlx::query_scalar::<_, Uuid>("insert into conversations (owner, node_id, agent, cwd, title, status, project_id) values ($1, $2, 'claude', '/work/acme/other', 'Project chat in group', 'done', $3) returning id").bind(owner).bind(link.id).bind(project_alone).fetch_one(&server.pool).await.unwrap();
    let project_chat_loose = sqlx::query_scalar::<_, Uuid>("insert into conversations (owner, node_id, agent, cwd, title, status, project_id) values ($1, $2, 'claude', '/loose/proj', 'Project chat loose', 'done', $3) returning id").bind(owner).bind(link.id).bind(project_alone).fetch_one(&server.pool).await.unwrap();

    let roadmap = created(user, "page", "Roadmap", "<h1>Roadmap</h1>").await;
    let roadmap_id = Uuid::parse_str(roadmap["id"].as_str().unwrap()).unwrap();
    sqlx::query("update artifacts set conversation_id = $2 where id = $1")
        .bind(roadmap_id)
        .bind(grouped_chat)
        .execute(&server.pool)
        .await
        .unwrap();
    sqlx::query(
        "update artifact_versions set author = 'agent' where artifact_id = $1 and version = 1",
    )
    .bind(roadmap_id)
    .execute(&server.pool)
    .await
    .unwrap();
    let (status, _) = user
        .json(
            user.post(&format!("/api/v1/artifacts/{roadmap_id}/versions"))
                .json(&json!({"content": "<h1>Roadmap v2</h1>", "note": "Second pass"})),
        )
        .await;
    assert_eq!(status, 201);
    let (status, comment) = user
        .json(
            user.post(&format!("/api/v1/artifacts/{roadmap_id}/comments"))
                .json(&json!({"body": "Larger, please.", "anchor": {"artboard": "a1"}})),
        )
        .await;
    assert_eq!(status, 201, "{comment}");
    let (status, _) = user
        .json(
            user.put(&format!("/api/v1/artifacts/{roadmap_id}/data/votes"))
                .json(&json!({"a": 2})),
        )
        .await;
    assert_eq!(status, 200);

    let notes = created(user, "markdown", "Notes", "# Notes").await;
    let board = created(user, "page", "Board", "<p>Board</p>").await;
    let report = created(user, "page", "Report", "<p>Report</p>").await;
    let shared = created(user, "page", "Shared", "<p>Shared</p>").await;
    let origin_chat = working_conversation(&server, &mut link, "Origin chat", "/loose2").await;
    let origin_only = created(user, "page", "Origin only", "<p>o</p>").await;
    let origin_only_id: Uuid = origin_only["id"].as_str().unwrap().parse().unwrap();
    sqlx::query("update artifacts set conversation_id = $2 where id = $1")
        .bind(origin_only_id)
        .bind(origin_chat)
        .execute(&server.pool)
        .await
        .unwrap();
    sqlx::query(
        "update artifact_versions set author = 'agent' where artifact_id = $1 and version = 1",
    )
    .bind(origin_only_id)
    .execute(&server.pool)
    .await
    .unwrap();

    assert_eq!(
        link_artefact(
            &server,
            &roadmap,
            json!({"conversation_id": grouped_chat, "permission": "edit"})
        )
        .await
        .0,
        200
    );
    assert_eq!(
        link_artefact(
            &server,
            &notes,
            json!({"conversation_id": loose_chat, "permission": "view"})
        )
        .await
        .0,
        200
    );
    assert_eq!(
        link_artefact(
            &server,
            &board,
            json!({"project_id": project_in_group, "permission": "edit"})
        )
        .await
        .0,
        200
    );
    assert_eq!(
        link_artefact(
            &server,
            &report,
            json!({"project_id": project_alone, "permission": "view"})
        )
        .await
        .0,
        200
    );
    assert_eq!(
        link_artefact(
            &server,
            &shared,
            json!({"conversation_id": home_chat, "permission": "view"})
        )
        .await
        .0,
        200
    );
    assert_eq!(
        link_artefact(
            &server,
            &shared,
            json!({"group_id": home, "permission": "edit"})
        )
        .await
        .0,
        200
    );

    let (token, _) = export_token(&server).await;
    let (status, export) = get_export(&server, &token).await;
    assert_eq!(status, 200, "{export}");

    let group_names: Vec<&str> = export["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["name"].as_str().unwrap())
        .collect();
    assert!(
        group_names.contains(&"Work")
            && group_names.contains(&"Home")
            && group_names.contains(&"Swarm"),
        "{group_names:?}"
    );

    let chat_ids: Vec<&str> = export["chats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|chat| chat["id"].as_str().unwrap())
        .collect();
    assert!(
        chat_ids.contains(&loose_chat.to_string().as_str()),
        "{chat_ids:?}"
    );
    assert!(
        chat_ids.contains(&project_chat_loose.to_string().as_str()),
        "{chat_ids:?}"
    );
    assert!(
        !chat_ids.contains(&grouped_chat.to_string().as_str()),
        "{chat_ids:?}"
    );
    assert!(
        !chat_ids.contains(&origin_chat.to_string().as_str()),
        "the origin conversation has no link, so it is not a chat: {chat_ids:?}"
    );
    assert_eq!(
        export["chats"]
            .as_array()
            .unwrap()
            .iter()
            .find(|chat| chat["id"] == json!(loose_chat))
            .unwrap()["title"],
        "Loose chat"
    );

    let artefacts = export["artefacts"].as_array().unwrap();
    let roadmap_out = artefacts
        .iter()
        .find(|artefact| artefact["id"] == json!(roadmap_id))
        .unwrap();
    assert_eq!(roadmap_out["address"], roadmap["slug"]);
    assert_eq!(roadmap_out["chat_id"], json!(grouped_chat));
    assert_eq!(roadmap_out["versions"].as_array().unwrap().len(), 2);
    assert_eq!(roadmap_out["versions"][0]["version"], 1);
    assert_eq!(
        roadmap_out["versions"][0]["author"],
        json!({"kind": "agent", "name": "Plan the trip"})
    );
    assert_eq!(
        roadmap_out["versions"][1]["author"]["kind"], "person",
        "{roadmap_out}"
    );
    assert_eq!(roadmap_out["versions"][1]["note"], "Second pass");
    assert_eq!(roadmap_out["comments"][0]["body"], "Larger, please.");
    assert_eq!(
        roadmap_out["comments"][0]["anchor"],
        json!({"artboard": "a1"})
    );
    assert_eq!(roadmap_out["comments"][0]["author"]["kind"], "person");
    assert_eq!(
        roadmap_out["data"],
        json!([{"key": "votes", "value": {"a": 2}, "updated_at": roadmap_out["data"][0]["updated_at"]}])
    );
    assert_eq!(
        roadmap_out["access"],
        json!([{"group_id": work, "level": "edit"}])
    );

    let access_of = |id: Uuid| {
        artefacts
            .iter()
            .find(|artefact| artefact["id"] == json!(id))
            .unwrap()["access"]
            .clone()
    };
    assert_eq!(
        access_of(notes["id"].as_str().unwrap().parse().unwrap()),
        json!([{"chat_id": loose_chat, "level": "view"}])
    );
    assert_eq!(
        access_of(board["id"].as_str().unwrap().parse().unwrap()),
        json!([{"group_id": work, "level": "edit"}])
    );
    let report_access = access_of(report["id"].as_str().unwrap().parse().unwrap());
    let report_entries = report_access.as_array().unwrap();
    assert_eq!(report_entries.len(), 2, "{report_access}");
    assert!(
        report_entries.contains(&json!({"group_id": work, "level": "view"})),
        "{report_access}"
    );
    assert!(
        report_entries.contains(&json!({"chat_id": project_chat_loose, "level": "view"})),
        "{report_access}"
    );
    assert_eq!(
        access_of(shared["id"].as_str().unwrap().parse().unwrap()),
        json!([{"group_id": home, "level": "edit"}]),
        "view plus edit for one reader is listed once as edit"
    );
    assert!(project_chat_grouped != project_chat_loose);

    let origin_out = artefacts
        .iter()
        .find(|artefact| artefact["id"] == json!(origin_only_id))
        .unwrap();
    assert_eq!(origin_out["chat_id"], json!(origin_chat));
    assert_eq!(
        origin_out["versions"][0]["author"],
        json!({"kind": "agent", "name": "Origin chat"}),
        "{origin_out}"
    );
}

#[tokio::test]
async fn the_export_holds_collections_and_pages_with_role_page_access_and_no_null_reader_keys() {
    let server = Server::start().await;
    let user = &server.user;
    let work = group(&server, "Work", "/work/acme").await;
    let swarm_group: Uuid = sqlx::query_scalar("select id from groups where builtin_key = 'swarm'")
        .fetch_one(&server.pool)
        .await
        .unwrap();

    let (status, open) = user
        .json(
            user.post("/api/v1/knowledge/collections")
                .json(&json!({"name": "harbour"})),
        )
        .await;
    assert_eq!(status, 201, "{open}");
    let open_id: Uuid = open["id"].as_str().unwrap().parse().unwrap();
    let (status, _) = user
        .json(user.post("/api/v1/knowledge/pages").json(
            &json!({"collection_id": open_id, "title": "Releasing", "body": "Push one tag."}),
        ))
        .await;
    assert_eq!(status, 201);

    let (status, restricted) = user
        .json(
            user.post("/api/v1/knowledge/collections")
                .json(&json!({"name": "secrets"})),
        )
        .await;
    assert_eq!(status, 201, "{restricted}");
    let restricted_id: Uuid = restricted["id"].as_str().unwrap().parse().unwrap();
    let (status, _) = user
        .json(
            user.patch(&format!("/api/v1/knowledge/collections/{restricted_id}"))
                .json(&json!({"restricted": true, "group_ids": [work.to_string()]})),
        )
        .await;
    assert_eq!(status, 200);

    let team_page: Uuid =
        sqlx::query_scalar("select id from knowledge_pages where builtin_key = 'team'")
            .fetch_one(&server.pool)
            .await
            .unwrap();
    let role_page: Uuid = sqlx::query_scalar(
        "select id from knowledge_pages where parent_id = $1 order by position, id limit 1",
    )
    .bind(team_page)
    .fetch_one(&server.pool)
    .await
    .unwrap();
    sqlx::query("insert into knowledge_pages (collection_id, parent_id, title, body, edited_by, position) select collection_id, $1, 'Inside the role', 'Body', 'Sam', 99 from knowledge_pages where id = $1").bind(role_page).execute(&server.pool).await.unwrap();

    let (token, _) = export_token(&server).await;
    let (status, export) = get_export(&server, &token).await;
    assert_eq!(status, 200, "{export}");

    let collections = export["collections"].as_array().unwrap();
    let harbour = collections
        .iter()
        .find(|collection| collection["name"] == "harbour")
        .unwrap();
    let group_ids: Vec<&str> = harbour["access"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["group_id"].as_str().unwrap())
        .collect();
    assert!(
        group_ids.contains(&work.to_string().as_str())
            && group_ids.contains(&swarm_group.to_string().as_str()),
        "{group_ids:?}"
    );
    assert!(
        harbour["access"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["level"] == "edit")
    );
    assert_eq!(harbour["builtin"], Value::Null);

    let secrets = collections
        .iter()
        .find(|collection| collection["name"] == "secrets")
        .unwrap();
    assert_eq!(
        secrets["access"],
        json!([{"group_id": work, "level": "edit"}])
    );

    let swarm = collections
        .iter()
        .find(|collection| collection["builtin"] == "swarm")
        .unwrap();
    assert_eq!(
        swarm["access"],
        json!([{"group_id": swarm_group, "level": "edit"}])
    );

    let pages = export["pages"].as_array().unwrap();
    let releasing = pages
        .iter()
        .find(|page| page["title"] == "Releasing")
        .unwrap();
    assert_eq!(releasing["access"], Value::Null);
    assert_eq!(releasing["collection_id"], json!(open_id));
    assert_eq!(releasing["layer"], Value::Null);
    assert_eq!(releasing["versions"], json!([]));

    let role = pages
        .iter()
        .find(|page| page["id"] == json!(role_page))
        .unwrap();
    assert_eq!(
        role["access"],
        json!([{"group_id": swarm_group, "level": "suggest"}]),
        "{role}"
    );

    let inside = pages
        .iter()
        .find(|page| page["title"] == "Inside the role")
        .unwrap();
    assert_eq!(inside["parent_id"], json!(role_page));
    assert_eq!(
        inside["access"],
        json!([{"group_id": swarm_group, "level": "edit"}]),
        "{inside}"
    );

    let all_access = collections
        .iter()
        .flat_map(|collection| collection["access"].as_array().unwrap().iter())
        .chain(
            pages
                .iter()
                .filter_map(|page| page["access"].as_array())
                .flat_map(|entries| entries.iter()),
        )
        .chain(
            export["artefacts"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|artefact| artefact["access"].as_array().unwrap().iter()),
        );

    for entry in all_access {
        assert_ne!(
            (entry["group_id"].is_null(), entry["chat_id"].is_null()),
            (true, true),
            "{entry}"
        );
        assert_ne!(
            (entry["group_id"].is_null(), entry["chat_id"].is_null()),
            (false, false),
            "{entry}"
        );
    }
}

#[tokio::test]
async fn the_export_holds_the_instructions_collection_with_all_three_layer_kinds_and_earlier_texts()
{
    let server =
        Server::start_with(|config| config.operators = vec!["dev@example.com".to_string()]).await;
    let work = group(&server, "Work", "/work/acme").await;

    assert_eq!(save(&server, "global", "First global").await.0, 200);
    assert_eq!(save(&server, "global", "Second global").await.0, 200);
    assert_eq!(save(&server, &work.to_string(), "Team rules").await.0, 200);

    let (status, assistant) = server
        .user
        .json(
            server
                .user
                .post("/api/v1/assistants")
                .json(&json!({"name": "Willow"})),
        )
        .await;
    assert_eq!(status, 201, "{assistant}");
    let assistant_id: Uuid = assistant["id"].as_str().unwrap().parse().unwrap();
    let layer = format!("assistant:{assistant_id}");
    let (status, body) = server
        .user
        .json(
            server
                .user
                .put(&format!("/api/v1/assistants/{assistant_id}/files/AGENTS.md"))
                .body("Be kind."),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = server
        .user
        .json(
            server
                .user
                .put(&format!("/api/v1/assistants/{assistant_id}/files/AGENTS.md"))
                .body("Be kind, always."),
        )
        .await;
    assert_eq!(status, 200, "{body}");

    let (token, _) = export_token(&server).await;
    let (status, export) = get_export(&server, &token).await;
    assert_eq!(status, 200, "{export}");

    let collections = export["collections"].as_array().unwrap();
    let instructions = collections.last().unwrap();
    assert_eq!(instructions["id"], "instructions");
    assert_eq!(instructions["name"], "Instructions");
    assert_eq!(instructions["builtin"], "instructions");
    assert_eq!(instructions["position"], json!(collections.len() - 1));
    let swarm_group: Uuid = sqlx::query_scalar("select id from groups where builtin_key = 'swarm'")
        .fetch_one(&server.pool)
        .await
        .unwrap();
    let instruction_access = instructions["access"].as_array().unwrap();
    assert_eq!(instruction_access.len(), 2, "{instructions}");
    assert!(
        instruction_access.contains(&json!({"group_id": work, "level": "suggest"})),
        "{instructions}"
    );
    assert!(
        instruction_access.contains(&json!({"group_id": swarm_group, "level": "suggest"})),
        "{instructions}"
    );

    let pages = export["pages"].as_array().unwrap();
    let instruction_pages: Vec<&Value> = pages
        .iter()
        .filter(|page| page["collection_id"] == "instructions")
        .collect();
    assert_eq!(
        instruction_pages.len(),
        4,
        "global, both groups and the assistant: {pages:?}"
    );

    let global = instruction_pages
        .iter()
        .find(|page| page["id"] == "instructions:all_groups")
        .unwrap();
    assert_eq!(global["layer"], "all_groups");
    assert_eq!(global["access"], Value::Null);
    assert_eq!(global["title"], "Global");
    assert_eq!(global["body"], "Second global");
    assert_eq!(global["versions"].as_array().unwrap().len(), 1);
    assert_eq!(global["versions"][0]["body"], "First global");
    assert_eq!(global["versions"][0]["title"], "Global");
    assert_eq!(global["versions"][0]["author"]["kind"], "person");

    let group_page = instruction_pages
        .iter()
        .find(|page| page["id"] == json!(format!("instructions:group:{work}")))
        .unwrap();
    assert_eq!(group_page["layer"], json!(format!("group:{work}")));
    assert_eq!(group_page["access"], Value::Null);
    assert_eq!(group_page["body"], "Team rules");

    let assistant_page = instruction_pages
        .iter()
        .find(|page| page["id"] == json!(format!("instructions:{layer}")))
        .unwrap();
    assert_eq!(assistant_page["layer"], json!(layer));
    assert_eq!(
        assistant_page["access"],
        json!([]),
        "no group gets access to an assistant's instructions page: {assistant_page}"
    );
    assert_eq!(assistant_page["body"], "Be kind, always.");
    let assistant_versions = assistant_page["versions"].as_array().unwrap();
    assert_eq!(
        assistant_versions
            .iter()
            .map(|version| version["body"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["", "Be kind."],
        "earlier texts oldest first without the current one: {assistant_page}"
    );
}

#[tokio::test]
async fn the_export_serves_version_and_artboard_files_by_hash_and_nothing_of_another_person() {
    let server = Server::start().await;
    let user = &server.user;
    let pdf: [u8; 8] = [37, 80, 68, 70, 45, 49, 46, 55];
    let encoded = base64::engine::general_purpose::STANDARD.encode(pdf);

    let (status, file) = user.json(user.post("/api/v1/artifacts").json(&json!({"kind": "file", "title": "Report", "content_base64": encoded, "media_type": "application/pdf"}))).await;
    assert_eq!(status, 201, "{file}");
    let file_id: Uuid = file["id"].as_str().unwrap().parse().unwrap();
    let file_sha = sha_of(&server, file_id).await;

    let (status, other_file) = user
        .json(
            user.post("/api/v1/artifacts")
                .json(&json!({"kind": "file", "title": "Blob", "content_base64": encoded})),
        )
        .await;
    assert_eq!(status, 201, "{other_file}");
    let blob_sha = sha_of(
        &server,
        Uuid::parse_str(other_file["id"].as_str().unwrap()).unwrap(),
    )
    .await;

    let design = created(
        user,
        "design",
        "Sketch",
        r#"{"pages":[{"id":"p1","name":"Page 1","items":[]}]}"#,
    )
    .await;
    let design_id: Uuid = design["id"].as_str().unwrap().parse().unwrap();
    sqlx::query("insert into artifact_artboards (artifact_id, sha256) values ($1, $2)")
        .bind(design_id)
        .bind(&blob_sha)
        .execute(&server.pool)
        .await
        .unwrap();

    let (token, _) = export_token(&server).await;
    let anonymous = server.anonymous();

    let response = anonymous
        .get(&format!("/api/v1/export/files/{file_sha}"))
        .header("authorization", bearer(&token))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "application/octet-stream"
    );
    assert_eq!(response.bytes().await.unwrap().to_vec(), pdf.to_vec());

    let (status, body) = anonymous
        .json(
            anonymous
                .get(&format!("/api/v1/export/files/{blob_sha}"))
                .header("authorization", bearer(&token)),
        )
        .await;
    assert_eq!(status, 200, "{body}");

    let other = server.second_user("other@example.com").await;
    let theirs = created(&other, "page", "Theirs", "<p>theirs</p>").await;
    let theirs_sha = sha_of(
        &server,
        Uuid::parse_str(theirs["id"].as_str().unwrap()).unwrap(),
    )
    .await;

    for hash in [
        &theirs_sha,
        &"0000000000000000000000000000000000000000000000000000000000000000".to_string(),
    ] {
        let (status, body) = anonymous
            .json(
                anonymous
                    .get(&format!("/api/v1/export/files/{hash}"))
                    .header("authorization", bearer(&token)),
            )
            .await;
        assert_eq!(
            (status, body["error"].as_str()),
            (404, Some("not_found")),
            "{hash}: {body}"
        );
    }

    let (status, export) = get_export(&server, &token).await;
    assert_eq!(status, 200);
    let ids: Vec<&str> = export["artefacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|artefact| artefact["id"].as_str().unwrap())
        .collect();
    assert!(!ids.contains(&theirs["id"].as_str().unwrap()), "{ids:?}");
}

#[tokio::test]
async fn while_read_only_every_change_to_the_moved_content_is_refused_with_409_and_reading_works() {
    let server =
        Server::start_with(|config| config.operators = vec!["dev@example.com".to_string()]).await;
    let user = &server.user;
    let work = group(&server, "Work", "/work/acme").await;

    let artifact = created(user, "page", "Board", "<p>Board</p>").await;
    let artifact_id: Uuid = artifact["id"].as_str().unwrap().parse().unwrap();
    let (status, comment) = user
        .json(
            user.post(&format!("/api/v1/artifacts/{artifact_id}/comments"))
                .json(&json!({"body": "Hi"})),
        )
        .await;
    assert_eq!(status, 201, "{comment}");
    let comment_id: Uuid = comment["id"].as_str().unwrap().parse().unwrap();

    let mut link = server.online_node("atlas").await;
    let chat = working_conversation(&server, &mut link, "Chat", "/loose").await;

    let (status, collection) = user
        .json(
            user.post("/api/v1/knowledge/collections")
                .json(&json!({"name": "harbour"})),
        )
        .await;
    assert_eq!(status, 201, "{collection}");
    let collection_id: Uuid = collection["id"].as_str().unwrap().parse().unwrap();
    let (status, page) = user
        .json(user.post("/api/v1/knowledge/pages").json(
            &json!({"collection_id": collection_id, "title": "Releasing", "body": "Push one tag."}),
        ))
        .await;
    assert_eq!(status, 201, "{page}");
    let page_id: Uuid = page["id"].as_str().unwrap().parse().unwrap();
    let (status, other_page) = user
        .json(user.post("/api/v1/knowledge/pages").json(
            &json!({"collection_id": collection_id, "title": "Elsewhere", "body": "Elsewhere"}),
        ))
        .await;
    assert_eq!(status, 201, "{other_page}");
    let other_page_id: Uuid = other_page["id"].as_str().unwrap().parse().unwrap();

    let (status, assistant) = user
        .json(
            user.post("/api/v1/assistants")
                .json(&json!({"name": "Willow"})),
        )
        .await;
    assert_eq!(status, 201, "{assistant}");
    let assistant_layer = format!("assistant:{}", assistant["id"].as_str().unwrap());

    let (token, _) = export_token(&server).await;
    let (status, _) = set_read_only(&server, &token, true).await;
    assert_eq!(status, 204);

    let cases: Vec<(reqwest::Method, String, Value)> = vec![
        (
            reqwest::Method::POST,
            "/api/v1/artifacts".into(),
            json!({"kind": "page", "title": "New", "content": "<p>new</p>"}),
        ),
        (
            reqwest::Method::PATCH,
            format!("/api/v1/artifacts/{artifact_id}"),
            json!({"title": "Renamed"}),
        ),
        (
            reqwest::Method::POST,
            format!("/api/v1/artifacts/{artifact_id}/versions"),
            json!({"content": "<p>v2</p>"}),
        ),
        (
            reqwest::Method::DELETE,
            format!("/api/v1/artifacts/{artifact_id}"),
            json!({}),
        ),
        (
            reqwest::Method::POST,
            format!("/api/v1/artifacts/{artifact_id}/comments"),
            json!({"body": "Another"}),
        ),
        (
            reqwest::Method::PATCH,
            format!("/api/v1/artifacts/{artifact_id}/comments/{comment_id}"),
            json!({"resolved": true}),
        ),
        (
            reqwest::Method::PUT,
            format!("/api/v1/artifacts/{artifact_id}/data/k"),
            json!({"v": 1}),
        ),
        (
            reqwest::Method::POST,
            format!("/api/v1/artifacts/{artifact_id}/links"),
            json!({"conversation_id": chat, "permission": "view"}),
        ),
        (
            reqwest::Method::POST,
            "/api/v1/knowledge/collections".into(),
            json!({"name": "other"}),
        ),
        (
            reqwest::Method::PATCH,
            format!("/api/v1/knowledge/collections/{collection_id}"),
            json!({"name": "renamed"}),
        ),
        (
            reqwest::Method::DELETE,
            format!("/api/v1/knowledge/collections/{collection_id}"),
            json!({}),
        ),
        (
            reqwest::Method::POST,
            "/api/v1/knowledge/pages".into(),
            json!({"collection_id": collection_id, "title": "P", "body": "B"}),
        ),
        (
            reqwest::Method::PATCH,
            format!("/api/v1/knowledge/pages/{page_id}"),
            json!({"title": "Q"}),
        ),
        (
            reqwest::Method::PATCH,
            format!("/api/v1/knowledge/pages/{page_id}"),
            json!({"parent_id": other_page_id.to_string()}),
        ),
        (
            reqwest::Method::DELETE,
            format!("/api/v1/knowledge/pages/{page_id}"),
            json!({}),
        ),
        (
            reqwest::Method::PUT,
            "/api/v1/instructions/global".into(),
            json!({"text": "New global"}),
        ),
        (
            reqwest::Method::PUT,
            format!("/api/v1/instructions/{work}"),
            json!({"text": "New team"}),
        ),
        (
            reqwest::Method::PUT,
            format!("/api/v1/instructions/{assistant_layer}"),
            json!({"text": "New assistant"}),
        ),
    ];

    for (method, path, body) in cases {
        let request = match method {
            reqwest::Method::POST => user.post(&path),
            reqwest::Method::PUT => user.put(&path),
            reqwest::Method::PATCH => user.patch(&path),
            reqwest::Method::DELETE => user.delete(&path),
            other => panic!("unexpected method {other}"),
        };
        let (status, answer) = user.json(request.json(&body)).await;
        assert_moved(status, &answer);
    }

    for path in [
        "/api/v1/artifacts",
        "/api/v1/knowledge/collections",
        "/api/v1/instructions",
        &format!("/api/v1/artifacts/{artifact_id}"),
    ] {
        let (status, _) = user.json(user.get(path)).await;
        assert_eq!(status, 200, "{path}");
    }

    let (status, export) = get_export(&server, &token).await;
    assert_eq!(status, 200, "{export}");
}

#[tokio::test]
async fn while_read_only_an_agents_mcp_writes_return_the_message_and_change_nothing() {
    let server =
        Server::start_with(|config| config.operators = vec!["dev@example.com".to_string()]).await;
    let user = &server.user;

    let artifact = created(user, "page", "Board", "<p>Board</p>").await;
    let artifact_id = artifact["id"].as_str().unwrap().to_string();
    let (status, collection) = user
        .json(
            user.post("/api/v1/knowledge/collections")
                .json(&json!({"name": "harbour"})),
        )
        .await;
    assert_eq!(status, 201, "{collection}");
    assert_eq!(save(&server, "global", "First global").await.0, 200);
    let revision: String =
        sqlx::query_scalar("select id from instruction_versions order by seq desc limit 1")
            .fetch_one(&server.pool)
            .await
            .unwrap();

    let mut link = server.online_node("atlas").await;
    let conversation = working_conversation(&server, &mut link, "Chat", "/loose").await;
    let token = link.token.clone();
    assert_eq!(
        link_artefact(
            &server,
            &artifact,
            json!({"conversation_id": conversation, "permission": "edit"})
        )
        .await
        .0,
        200
    );

    let (export, _) = export_token(&server).await;
    let (status, _) = set_read_only(&server, &export, true).await;
    assert_eq!(status, 204);

    let artefacts_before: i64 = sqlx::query_scalar("select count(*) from artifacts")
        .fetch_one(&server.pool)
        .await
        .unwrap();
    let pages_before: i64 = sqlx::query_scalar("select count(*) from knowledge_pages")
        .fetch_one(&server.pool)
        .await
        .unwrap();
    let proposals_before: i64 = sqlx::query_scalar("select count(*) from instruction_proposals")
        .fetch_one(&server.pool)
        .await
        .unwrap();

    let calls = [
        (
            "create_artifact",
            json!({"kind": "page", "title": "Agent page", "content": "<p>x</p>"}),
        ),
        (
            "update_artifact",
            json!({"artifact": artifact_id, "content": "<p>new</p>"}),
        ),
        (
            "knowledge_write",
            json!({"collection": "harbour", "title": "T", "body": "B"}),
        ),
        (
            "propose_instructions_edit",
            json!({"text": "New text", "base_revision": revision, "reason": "\"Please\""}),
        ),
    ];

    for (tool, arguments) in calls {
        let result = call_tool(&server, &token, conversation, tool, arguments).await;
        assert_eq!(result["isError"], json!(true), "{tool}: {result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(text.contains(MOVED), "{tool}: {text}");
    }

    let artefacts_after: i64 = sqlx::query_scalar("select count(*) from artifacts")
        .fetch_one(&server.pool)
        .await
        .unwrap();
    let pages_after: i64 = sqlx::query_scalar("select count(*) from knowledge_pages")
        .fetch_one(&server.pool)
        .await
        .unwrap();
    let proposals_after: i64 = sqlx::query_scalar("select count(*) from instruction_proposals")
        .fetch_one(&server.pool)
        .await
        .unwrap();
    let versions_after: i64 = sqlx::query_scalar("select count(*) from instruction_versions")
        .fetch_one(&server.pool)
        .await
        .unwrap();

    assert_eq!(
        (
            artefacts_after,
            pages_after,
            proposals_after,
            versions_after
        ),
        (artefacts_before, pages_before, proposals_before, 1)
    );
}

#[tokio::test]
async fn while_read_only_a_public_pages_data_write_through_the_artefact_host_is_409_and_the_link_still_opens()
 {
    let server = hosted().await;
    let artifact = created(&server.user, "page", "Board", "<p>hi</p>").await;
    let artifact_id: Uuid = artifact["id"].as_str().unwrap().parse().unwrap();
    let (status, _) = server
        .user
        .json(
            server
                .user
                .patch(&format!("/api/v1/artifacts/{artifact_id}"))
                .json(&json!({"public": true})),
        )
        .await;
    assert_eq!(status, 200);
    let slug = artifact["slug"].as_str().unwrap().to_string();

    let owner = owner_of(&server).await;
    sqlx::query("update users set subject = 'oidc:owner-sub' where id = $1")
        .bind(owner)
        .execute(&server.pool)
        .await
        .unwrap();

    let (token, _) = export_token(&server).await;
    let (status, _) = set_read_only(&server, &token, true).await;
    assert_eq!(status, 204);

    let anonymous = server.anonymous();
    let write = anonymous
        .put(&format!(
            "/internal/artifacts/by-slug/{slug}/data/k?issuer={ISSUER}&subject=owner-sub"
        ))
        .header("authorization", format!("Bearer {TOKEN}"))
        .json(&json!(1));
    let (status, body) = anonymous.json(write).await;
    assert_moved(status, &body);

    let (status, hosted_artifact) = anonymous
        .json(
            anonymous
                .get(&format!("/internal/artifacts/by-slug/{slug}"))
                .header("authorization", format!("Bearer {TOKEN}")),
        )
        .await;
    assert_eq!(
        (status, hosted_artifact["title"].as_str()),
        (200, Some("Board")),
        "{hosted_artifact}"
    );
}

#[tokio::test]
async fn while_read_only_saving_instructions_with_a_connected_repository_is_409_and_makes_no_commit()
 {
    let server =
        Server::start_with(|config| config.operators = vec!["dev@example.com".to_string()]).await;
    let shared: Shared = Default::default();
    github_source(&server, shared.clone()).await;

    assert_eq!(save(&server, "global", "First global").await.0, 200);
    assert_eq!(shared.lock().unwrap().commits, 1);

    let (token, _) = export_token(&server).await;
    let (status, _) = set_read_only(&server, &token, true).await;
    assert_eq!(status, 204);

    let (status, body) = save(&server, "global", "Second global").await;
    assert_moved(status, &body);
    assert_eq!(
        shared.lock().unwrap().commits,
        1,
        "the repository got no commit"
    );
}

#[tokio::test]
async fn while_read_only_groups_projects_conversations_and_assistants_and_project_merges_still_work_and_another_person_still_edits()
 {
    let server = Server::start().await;
    let user = &server.user;
    let owner = owner_of(&server).await;
    let work = group(&server, "Work", "/work/acme").await;

    let mut link = server.online_node("atlas").await;
    let chat = working_conversation(&server, &mut link, "Chat", "/loose").await;
    let artifact = created(user, "page", "Board", "<p>Board</p>").await;
    let artifact_id: Uuid = artifact["id"].as_str().unwrap().parse().unwrap();
    sqlx::query("update artifacts set conversation_id = $2 where id = $1")
        .bind(artifact_id)
        .bind(chat)
        .execute(&server.pool)
        .await
        .unwrap();
    assert_eq!(
        link_artefact(
            &server,
            &artifact,
            json!({"conversation_id": chat, "permission": "edit"})
        )
        .await
        .0,
        200
    );

    let (status, locked) = user
        .json(
            user.post("/api/v1/knowledge/collections")
                .json(&json!({"name": "locked"})),
        )
        .await;
    assert_eq!(status, 201, "{locked}");
    let locked_id: Uuid = locked["id"].as_str().unwrap().parse().unwrap();
    let (status, _) = user
        .json(
            user.patch(&format!("/api/v1/knowledge/collections/{locked_id}"))
                .json(&json!({"restricted": true, "group_ids": [work.to_string()]})),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(
        link_artefact(
            &server,
            &artifact,
            json!({"group_id": work, "permission": "view"})
        )
        .await
        .0,
        200
    );
    let disposable = sqlx::query_scalar::<_, Uuid>("insert into projects (owner, node_id, name, path) values ($1, $2, 'Gone', '/gone') returning id").bind(owner).bind(link.id).fetch_one(&server.pool).await.unwrap();
    assert_eq!(
        link_artefact(
            &server,
            &artifact,
            json!({"project_id": disposable, "permission": "view"})
        )
        .await
        .0,
        200
    );

    let github = fake_forge("github").await;
    let forge_id = connect_forge(&server, "github", &github, GITHUB_TOKEN).await;
    let ((_, survivor), _) = create_project(
        &server,
        &mut link,
        json!({"forge_id": forge_id, "repository": "acme-org/backups"}),
        Ok(json!({"path": "/home/sam/projects/acme-org/backups"})),
    )
    .await;
    let survivor_id: Uuid = survivor["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(save(&server, &work.to_string(), "Work rules").await.0, 200);
    let (orion_id, orion_token) = server.join("node", "orion").await;
    let duplicate = sqlx::query_scalar::<_, Uuid>("insert into projects (owner, node_id, name, path) values ($1, $2, 'backups', '/srv/backups') returning id").bind(owner).bind(orion_id).fetch_one(&server.pool).await.unwrap();
    sqlx::query("update project_checkouts set remotes_read_at = null where project_id = $1")
        .bind(duplicate)
        .execute(&server.pool)
        .await
        .unwrap();
    assert_eq!(
        link_artefact(
            &server,
            &artifact,
            json!({"project_id": duplicate, "permission": "view"})
        )
        .await
        .0,
        200
    );

    let (token, _) = export_token(&server).await;
    let (status, _) = set_read_only(&server, &token, true).await;
    assert_eq!(status, 204);

    let (status, _) = user
        .json(user.delete(&format!("/api/v1/groups/{work}")))
        .await;
    assert_eq!(status, 204, "deleting a group still works");

    sqlx::query("update projects set archived_at = now() where id = $1")
        .bind(disposable)
        .execute(&server.pool)
        .await
        .unwrap();
    let (status, body) = user
        .json(user.delete(&format!("/api/v1/projects/{disposable}")))
        .await;
    assert_eq!(status, 204, "deleting a project still works: {body}");

    sqlx::query("update conversations set archived_at = now() where id = $1")
        .bind(chat)
        .execute(&server.pool)
        .await
        .unwrap();
    let (status, body) = user
        .json(user.delete(&format!("/api/v1/conversations/{chat}")))
        .await;
    assert_eq!(status, 204, "deleting a conversation still works: {body}");

    let (status, assistant) = user
        .json(
            user.post("/api/v1/assistants")
                .json(&json!({"name": "Fresh"})),
        )
        .await;
    assert_eq!(
        status, 201,
        "creating an assistant still works: {assistant}"
    );

    let refused = sqlx::query("delete from artifact_links where artifact_id = $1")
        .bind(artifact_id)
        .execute(&server.pool)
        .await;
    let error = refused.unwrap_err();
    assert_eq!(
        error
            .as_database_error()
            .and_then(|error| error.code())
            .as_deref(),
        Some("MYC01")
    );

    let mut orion = server.connect_node(orion_id, &orion_token).await;
    orion.hello_as(env!("CARGO_PKG_VERSION"), vec![]).await;
    let (cwd, command) = loop {
        match orion.next().await {
            ControlToNode::Git { request_id, cwd, command } => {
                orion
                    .send(NodeToControl::GitResult {
                        request_id,
                        ok: true,
                        output: json!({"path": "/srv/backups", "repository": true, "remotes": [format!("{github}/acme-org/backups.git")]}),
                        error: None,
                    })
                    .await;

                break (cwd, command);
            }
            _ => continue,
        }
    };
    assert_eq!(
        (cwd.as_str(), command),
        ("/srv/backups", GitCommand::Register)
    );

    common::eventually(
        "the folder project merged into the repository project",
        || async {
            let left = sqlx::query_scalar::<_, i64>("select count(*) from projects where id = $1")
                .bind(duplicate)
                .fetch_one(&server.pool)
                .await
                .unwrap();

            (left == 0).then_some(())
        },
    )
    .await;

    let merged: Vec<Uuid> = sqlx::query_scalar(
        "select project_id from artifact_links where artifact_id = $1 and project_id is not null",
    )
    .bind(artifact_id)
    .fetch_all(&server.pool)
    .await
    .unwrap();
    assert_eq!(
        merged,
        vec![survivor_id],
        "merging duplicate projects still works"
    );

    let still_there: i64 = sqlx::query_scalar("select count(*) from artifacts where id = $1")
        .bind(artifact_id)
        .fetch_one(&server.pool)
        .await
        .unwrap();
    assert_eq!(
        still_there, 1,
        "the artefact still exists after the cascades"
    );

    let other = server.second_user("other@example.com").await;
    let (status, _) = other
        .json(
            other
                .post("/api/v1/artifacts")
                .json(&json!({"kind": "page", "title": "Theirs", "content": "<p>x</p>"})),
        )
        .await;
    assert_eq!(status, 201, "another person can still edit");
}

#[tokio::test]
async fn the_switch_holds_after_a_restart_keeps_its_first_time_and_the_person_lifts_it_in_settings()
{
    let server = Server::start().await;
    let user = &server.user;
    let artifact = created(user, "page", "Board", "<p>Board</p>").await;
    let artifact_id = artifact["id"].as_str().unwrap();

    let (token, _) = export_token(&server).await;

    let (status, body) = user
        .json(
            user.put("/api/v1/export/read-only")
                .json(&json!({"read_only": true})),
        )
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (403, Some("scope_not_granted")),
        "{body}"
    );
    assert_eq!(
        body["message"], "Only Artefacts can make this content read-only. Start the import there.",
        "{body}"
    );

    let (status, _) = set_read_only(&server, &token, true).await;
    assert_eq!(status, 204);

    let (status, status_body) = user.json(user.get("/api/v1/export/read-only")).await;
    assert_eq!(status, 200, "{status_body}");
    assert_eq!(status_body["read_only"], true);
    assert_eq!(status_body["host"], EXPORT_HOST);
    assert!(status_body["since"].is_string(), "{status_body}");

    let first_moved_at: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("select moved_at from moved_to_artefacts")
            .fetch_one(&server.pool)
            .await
            .unwrap();
    let (status, _) = set_read_only(&server, &token, true).await;
    assert_eq!(status, 204);
    let second_moved_at: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("select moved_at from moved_to_artefacts")
            .fetch_one(&server.pool)
            .await
            .unwrap();
    assert_eq!(
        first_moved_at, second_moved_at,
        "switched on twice keeps its first time"
    );

    let restarted = Server::start_on(server.database_url.clone(), |_| {}).await;
    let (status, status_body) = restarted
        .user
        .json(restarted.user.get("/api/v1/export/read-only"))
        .await;
    assert_eq!(
        (status, status_body["read_only"].clone()),
        (200, json!(true)),
        "{status_body}"
    );

    let (status, export) = get_export(&server, &token).await;
    assert_eq!(status, 200, "{export}");

    let (status, _) = restarted
        .user
        .json(
            restarted
                .user
                .put("/api/v1/export/read-only")
                .json(&json!({"read_only": false})),
        )
        .await;
    assert_eq!(status, 204);

    let (_, status_body) = restarted
        .user
        .json(restarted.user.get("/api/v1/export/read-only"))
        .await;
    assert_eq!(status_body["read_only"], json!(false), "{status_body}");

    let (status, body) = restarted
        .user
        .json(
            restarted
                .user
                .patch(&format!("/api/v1/artifacts/{artifact_id}"))
                .json(&json!({"title": "Edited again"})),
        )
        .await;
    assert_eq!(status, 200, "{body}");
}

#[tokio::test]
async fn a_change_in_flight_when_the_switch_is_set_either_finishes_before_the_204_or_is_refused() {
    let server = Server::start().await;
    let user = &server.user;
    let artifact = created(user, "page", "Board", "<p>Board</p>").await;
    let artifact_id: Uuid = artifact["id"].as_str().unwrap().parse().unwrap();

    let (token, _) = export_token(&server).await;

    let mut connection = sqlx::PgConnection::connect(&server.database_url)
        .await
        .unwrap();
    let mut tx = connection.begin().await.unwrap();
    sqlx::query("update artifacts set title = 'In flight' where id = $1")
        .bind(artifact_id)
        .execute(&mut *tx)
        .await
        .unwrap();

    let anonymous = server.anonymous();
    let mut pending = tokio::spawn({
        let request = anonymous
            .put("/api/v1/export/read-only")
            .header("authorization", bearer(&token))
            .json(&json!({"read_only": true}));

        async move { request.send().await.unwrap() }
    });

    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(500), &mut pending)
            .await
            .is_err(),
        "the switch answered while a change was still in flight"
    );

    tx.commit().await.unwrap();
    let response = tokio::time::timeout(common::WAIT, pending)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(response.status().as_u16(), 204);

    let (status, export) = get_export(&server, &token).await;
    assert_eq!(status, 200, "{export}");
    assert_eq!(
        export["artefacts"][0]["title"], "In flight",
        "the change accepted before the switch is in the next export"
    );

    let (status, body) = user
        .json(
            user.patch(&format!("/api/v1/artifacts/{artifact_id}"))
                .json(&json!({"title": "Nope"})),
        )
        .await;
    assert_moved(status, &body);
}
