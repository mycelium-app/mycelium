use crate::api_access::insert_token;
use crate::attachments::PNG;
use crate::common::Server;
use crate::group_connections::working_conversation;
use crate::memories_export::{add_group, approved_token, call, owner_of};
use crate::team_roles::role_page;
use mycelium_control::secrets::Sealed;
use serde_json::{Value, json};
use uuid::Uuid;

const SECRETS: [&str; 9] = ["ghp-fixture-0001", "bearer-fixture-0002", "refresh-fixture-0003", "session-fixture-0004", "budget-fixture-0005", "client-fixture-0006", "address-fixture-0007", "query-fixture-0008", "forge-fixture-0009"];

struct Setup {
    server: Server,
    owner: Uuid,
    node: Uuid,
    chat: Uuid,
    garden: Uuid,
    assistant: Uuid,
    token: String,
    token_id: Uuid,
}

async fn setup() -> Setup {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let chat = working_conversation(&server, &mut link, "Harbour scout", "/work/harbour").await;
    let owner = owner_of(&server).await;
    let garden = add_group(&server, owner, "Garden").await;
    let created = server.user.json(server.user.post("/api/v1/assistants").json(&json!({"name": "Planner", "description": "Plans the week", "instructions": "Be brief.", "group_id": garden}))).await.1;
    let assistant: Uuid = created["id"].as_str().unwrap().parse().unwrap();
    let (token, token_id) = approved_token(&server, "setup").await;

    Setup { server, owner, node: link.id, chat, garden, assistant, token, token_id }
}

impl Setup {
    async fn read(&self) -> Value {
        let (status, body) = call(&self.server, "GET", "/api/v1/export/setup", &self.token).await;
        assert_eq!(status, 200, "{body}");

        body
    }

    async fn add_integration(&self) -> Uuid {
        sqlx::query_scalar(
            "insert into chat_tool_servers (owner, name, tool_prefix, kind, url, account, bearer_token, oauth_refresh_token, session_key, settings, oauth, last_error, tools, policy)
             values ($1, 'Harbour docs', 'harbour_docs', 'mcp', $2, 'sam@example.com', $3, $4, $5, $6, $7, $8, $9, $10) returning id",
        )
        .bind(self.owner)
        .bind(format!("https://sam:{}@mcp.example.com/mcp?key={}", SECRETS[6], SECRETS[7]))
        .bind(Sealed::from(SECRETS[1]))
        .bind(Sealed::from(SECRETS[2]))
        .bind(Sealed::from(SECRETS[3]))
        .bind(json!({"encryption_password": SECRETS[4], "api_key": SECRETS[4]}))
        .bind(json!({"client_id": "mycelium", "client_secret": SECRETS[5]}))
        .bind(format!("Refused {}", SECRETS[1]))
        .bind(json!([{"name": "read_page", "description": "Reads", "input_schema": {}, "read_only": true}, {"name": "send_page", "description": "Sends", "input_schema": {"type": "object", "properties": {"channel": {"type": "string", "default": SECRETS[1]}, "text": {"type": "string"}}}}]))
        .bind(json!({"preset": "ask_writes", "ask": {"tools": {"send_page": false}}, "edit": {"read": true}}))
        .fetch_one(&self.server.pool)
        .await
        .unwrap()
    }
}

fn only<'a>(body: &'a Value, list: &str) -> &'a Value {
    let entries = body[list].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{list}: {body}");

    &entries[0]
}

#[tokio::test]
async fn approving_a_setup_request_gives_a_token_with_only_its_scope_for_24_hours() {
    let Setup { server, token_id, .. } = setup().await;
    let (scopes, expires_at): (Vec<String>, chrono::DateTime<chrono::Utc>) = sqlx::query_as("select scopes, expires_at from client_tokens where id = $1").bind(token_id).fetch_one(&server.pool).await.unwrap();

    assert_eq!(scopes, ["setup:export"]);
    assert!((23..=24).contains(&(expires_at - chrono::Utc::now()).num_hours()), "{expires_at}");
}

#[tokio::test]
async fn an_assistant_comes_with_its_instructions_files_actions_and_the_names_of_its_secrets() {
    let setup = setup().await;
    let Setup { server, assistant, garden, .. } = &setup;
    let path = format!("/api/v1/assistants/{assistant}");
    server.user.put(&format!("{path}/files/notes/standup.md")).body("Beans on Monday").send().await.unwrap();
    server.user.put(&format!("{path}/secrets/GITHUB_TOKEN")).json(&json!({"value": SECRETS[0]})).send().await.unwrap();
    let (status, action) = server.user.json(server.user.post(&format!("{path}/actions")).json(&json!({"name": "Weekly report", "prompt": "Report on {topic}", "inputs": [{"name": "topic", "kind": "text", "required": true}]}))).await;
    assert!(status < 300, "{action}");
    sqlx::query("update assistant_actions set model = $2 where assistant_id = $1 and name = 'Weekly report'").bind(assistant).bind(json!({"agent": "claude", "model": "opus", "account": "sam@example.com"})).execute(&server.pool).await.unwrap();

    let body = setup.read().await;
    let planner = body["assistants"].as_array().unwrap().iter().find(|entry| entry["id"] == json!(assistant)).unwrap();

    assert_eq!((&planner["name"], &planner["description"], &planner["group_id"], &planner["archived_at"]), (&json!("Planner"), &json!("Plans the week"), &json!(garden), &Value::Null));
    assert_eq!((&planner["instructions"], &planner["secrets"]), (&json!("Be brief."), &json!(["GITHUB_TOKEN"])));

    let file = only(planner, "files");
    assert_eq!((&file["path"], &file["size"]), (&json!("notes/standup.md"), &json!(15)));

    let action = planner["actions"].as_array().unwrap().iter().find(|action| action["name"] == "Weekly report").unwrap();
    assert_eq!(action["inputs"], json!([{"name": "topic", "kind": "text", "options": [], "required": true, "default": null}]));
    assert_eq!(action["model"], json!({"agent": "claude", "model": "opus", "provider": null, "any_model": false}));

    let anonymous = server.anonymous();
    let read = anonymous.http.get(format!("{}/api/v1/export/setup/assistants/{assistant}/files/notes/standup.md", server.base)).bearer_auth(&setup.token).send().await.unwrap();
    assert_eq!((read.status().as_u16(), read.text().await.unwrap()), (200, "Beans on Monday".to_string()));
}

#[tokio::test]
async fn an_assistants_picture_can_be_read() {
    let setup = setup().await;
    let Setup { server, assistant, .. } = &setup;
    let (status, uploaded) = server.user.json(server.user.post(&format!("/api/v1/assistants/{assistant}/avatar")).header("content-type", "image/png").body(PNG.to_vec())).await;
    assert_eq!(status, 200, "{uploaded}");

    let body = setup.read().await;
    let planner = body["assistants"].as_array().unwrap().iter().find(|entry| entry["id"] == json!(assistant)).unwrap();
    let picture = planner["picture"].as_str().unwrap();
    let served = server.anonymous().http.get(format!("{}/api/v1/attachments/{picture}", server.base)).bearer_auth(&setup.token).send().await.unwrap();

    assert_eq!((served.status().as_u16(), served.bytes().await.unwrap().to_vec()), (200, PNG.to_vec()));
}

#[tokio::test]
async fn schedules_come_without_the_ones_nobody_confirmed() {
    let setup = setup().await;

    for (prompt, proposed) in [("Check the harbour", false), ("Never confirmed", true)] {
        sqlx::query("insert into schedules (owner, node_id, agent, cwd, prompt, cron, each_run, next_run_at, time_zone, assistant_id, account, action_inputs, proposed) values ($1, $2, 'claude', '/work/harbour', $3, '0 9 * * 1-5', 'new', now() + interval '1 day', 'Europe/London', $4, 'sam@example.com', '{\"topic\": \"beans\"}', $5)")
            .bind(setup.owner)
            .bind(setup.node)
            .bind(prompt)
            .bind(setup.assistant)
            .bind(proposed)
            .execute(&setup.server.pool)
            .await
            .unwrap();
    }

    let body = setup.read().await;
    let schedule = only(&body, "schedules");

    assert_eq!((&schedule["prompt"], &schedule["cron"], &schedule["time_zone"], &schedule["each_run"]), (&json!("Check the harbour"), &json!("0 9 * * 1-5"), &json!("Europe/London"), &json!("new")));
    assert_eq!((&schedule["assistant_id"], &schedule["machine_id"], &schedule["folder"], &schedule["action_inputs"]), (&json!(setup.assistant), &json!(setup.node), &json!("/work/harbour"), &json!({"topic": "beans"})));
    assert_eq!((&schedule["paused"], &schedule["agent_id"], &schedule["last_run_at"]), (&json!(false), &Value::Null, &Value::Null));
}

#[tokio::test]
async fn duties_come_with_the_roles_text_for_assistants_and_for_agents_that_are_not() {
    let setup = setup().await;
    let (page, body) = role_page(&setup.server, "Patch scout").await;
    sqlx::query("insert into duties (owner, assistant_id, text, role_page_id, paused, wake_on, project_ids, branch_prefix) values ($1, $2, 'Keep dependencies current', $3, true, '{push}', '{}', 'patch/')").bind(setup.owner).bind(setup.assistant).bind(page).execute(&setup.server.pool).await.unwrap();
    sqlx::query("insert into duties (owner, conversation_id, text, role, paused, wake_on, project_ids, branch_prefix) values ($1, $2, 'Watch the harbour', 'Lookout', true, '{}', '{}', 'watch/')").bind(setup.owner).bind(setup.chat).execute(&setup.server.pool).await.unwrap();

    let exported = setup.read().await;
    let duties = exported["duties"].as_array().unwrap();
    assert_eq!(duties.len(), 2, "{exported}");

    let of = |kind: &str| duties.iter().find(|duty| duty["holder"]["kind"] == kind).unwrap();
    let planner = of("assistant");
    assert_eq!((&planner["holder"]["id"], &planner["holder"]["name"], &planner["text"]), (&json!(setup.assistant), &json!("Planner"), &json!("Keep dependencies current")));
    assert_eq!(planner["role"], json!({"id": page, "name": "Patch scout", "text": body}));
    assert_eq!((&planner["paused"], &planner["wake_on"], &planner["branch_prefix"]), (&json!(true), &json!(["push"]), &json!("patch/")));

    let scout = of("agent");
    assert_eq!((&scout["holder"]["id"], &scout["holder"]["name"], &scout["text"]), (&json!(setup.chat), &json!("Harbour scout"), &json!("Watch the harbour")));
    assert_eq!((&scout["holder"]["machine_id"], &scout["holder"]["folder"], &scout["holder"]["agent"]), (&json!(setup.node), &json!("/work/harbour"), &json!("claude")));
    assert_eq!(scout["role"], json!({"id": null, "name": "Lookout", "text": ""}));
}

#[tokio::test]
async fn a_project_comes_with_its_checkouts_and_the_names_of_their_machines() {
    let setup = setup().await;
    let forge: Uuid = sqlx::query_scalar("insert into forges (owner, kind, base_url, account, token) values ($1, 'gitlab', $2, 'sam', $3) returning id")
        .bind(setup.owner)
        .bind(format!("https://sam:{}@git.example.com", SECRETS[8]))
        .bind(Sealed::from(SECRETS[8]))
        .fetch_one(&setup.server.pool)
        .await
        .unwrap();
    let project: Uuid = sqlx::query_scalar("insert into projects (owner, node_id, name, path, forge_id, repository, group_id, test_command) values ($1, $2, 'Harbour', '/work/harbour-copy', $3, 'garden/harbour', $4, 'make test') returning id")
        .bind(setup.owner)
        .bind(setup.node)
        .bind(forge)
        .bind(setup.garden)
        .fetch_one(&setup.server.pool)
        .await
        .unwrap();
    sqlx::query("insert into project_checkouts (project_id, node_id, path) values ($1, $2, '/work/harbour-copy') on conflict do nothing").bind(project).bind(setup.node).execute(&setup.server.pool).await.unwrap();

    let body = setup.read().await;
    let exported = body["projects"].as_array().unwrap().iter().find(|entry| entry["id"] == json!(project)).unwrap();

    assert_eq!((&exported["name"], &exported["repository"], &exported["group_id"], &exported["test_command"]), (&json!("Harbour"), &json!("garden/harbour"), &json!(setup.garden), &json!("make test")));
    assert_eq!(exported["checkouts"], json!([{"machine_id": setup.node, "path": "/work/harbour-copy"}]));
    assert!(exported["forge"].as_str().unwrap().starts_with("https://git.example.com"), "{exported}");
    assert!(!body.to_string().contains(SECRETS[8]), "{body}");

    let machine = body["machines"].as_array().unwrap().iter().find(|machine| machine["id"] == json!(setup.node)).unwrap();
    assert_eq!((&machine["name"], &machine["removed"]), (&json!("atlas"), &json!(false)));
}

#[tokio::test]
async fn an_integration_comes_with_its_rules_blocks_and_limits() {
    let setup = setup().await;
    let server_id = setup.add_integration().await;
    let shed = add_group(&setup.server, setup.owner, "Shed").await;
    sqlx::query("insert into integration_blocks (server_id, scope, group_id) values ($1, 'local', null), ($1, 'group', $2)").bind(server_id).bind(shed).execute(&setup.server.pool).await.unwrap();
    sqlx::query("insert into integration_field_limits (server_id, group_id, field, allowed, when_missing) values ($1, $2, 'channel', '[\"harbour\"]', 'fill')").bind(server_id).bind(setup.garden).execute(&setup.server.pool).await.unwrap();
    sqlx::query("insert into integration_tool_blocks (server_id, group_id, tool) values ($1, $2, 'send_page')").bind(server_id).bind(setup.garden).execute(&setup.server.pool).await.unwrap();

    let body = setup.read().await;
    let docs = only(&body, "integrations");

    assert_eq!((&docs["name"], &docs["kind"], &docs["address"], &docs["address_shortened"], &docs["sign_in"]), (&json!("Harbour docs"), &json!("mcp"), &json!("https://mcp.example.com/mcp"), &json!(true), &json!("oauth")));
    assert_eq!((&docs["preset"], &docs["ask"], &docs["edit"]), (&json!("ask_writes"), &json!({"read": null, "write": null, "tools": {"send_page": false}}), &json!({"read": true, "write": null, "tools": {}})));
    assert_eq!(docs["tools"], json!([{"name": "read_page", "kind": "read", "asks": false, "edits": true, "fields": []}, {"name": "send_page", "kind": "write", "asks": false, "edits": false, "fields": ["channel", "text"]}]));
    assert_eq!(
        docs["blocks"],
        json!({"cloud": false, "zero_retention": false, "eu": false, "local": true, "blocked_groups": [shed], "only_groups": null, "limits": [{"group_id": setup.garden, "blocked_tools": ["send_page"], "fields": [{"field": "channel", "allowed": ["harbour"], "when_missing": "fill"}]}]})
    );
}

#[tokio::test]
async fn no_saved_secret_is_in_the_export() {
    let setup = setup().await;
    setup.add_integration().await;
    let path = format!("/api/v1/assistants/{}/secrets/GITHUB_TOKEN", setup.assistant);
    let (status, saved) = setup.server.user.json(setup.server.user.put(&path).json(&json!({"value": SECRETS[0]}))).await;
    assert_eq!(status, 200, "{saved}");

    let body = setup.read().await.to_string();

    for secret in SECRETS {
        assert!(!body.contains(secret), "{secret}");
        assert!(!body.contains(&secret[secret.len() - 4..]), "the end of {secret}");
    }

    assert!(!body.contains("sam@example.com") && !body.contains("sam:"), "{body}");
}

#[tokio::test]
async fn the_setup_token_reads_chats_too_but_writes_nothing_and_opens_nothing_else() {
    let Setup { server, chat, assistant, token, .. } = setup().await;

    for path in ["/api/v1/groups".to_string(), "/api/v1/conversations".to_string(), format!("/api/v1/conversations/{chat}"), format!("/api/v1/conversations/{chat}/events?after=0&limit=10")] {
        let (status, body) = call(&server, "GET", &path, &token).await;
        assert_eq!(status, 200, "{path}: {body}");
    }

    for (method, path) in [
        ("POST", "/api/v1/export/setup".to_string()),
        ("PUT", format!("/api/v1/export/setup/assistants/{assistant}/files/notes.md")),
        ("GET", "/api/v1/assistants".to_string()),
        ("GET", format!("/api/v1/assistants/{assistant}/secrets")),
        ("PATCH", format!("/api/v1/assistants/{assistant}")),
        ("GET", "/api/v1/chat-tool-servers".to_string()),
        ("GET", "/api/v1/schedules".to_string()),
        ("GET", "/api/v1/projects".to_string()),
        ("GET", "/api/v1/export".to_string()),
        ("GET", "/api/v1/export/memories".to_string()),
        ("DELETE", format!("/api/v1/conversations/{chat}")),
        ("POST", "/api/v1/mcp".to_string()),
    ] {
        let (status, body) = call(&server, method, &path, &token).await;
        assert_eq!((status, body["error"].as_str()), (403, Some("scope_not_granted")), "{method} {path}: {body}");
    }

    let ended = server.anonymous().http.post(format!("{}/auth/logout", server.base)).bearer_auth(&token).send().await.unwrap();
    assert_eq!(ended.status().as_u16(), 204);
    assert_eq!(call(&server, "GET", "/api/v1/export/setup", &token).await.0, 401);
}

#[tokio::test]
async fn other_tokens_cannot_read_the_setup_export() {
    let Setup { server, assistant, .. } = setup().await;

    for scope in ["chats:export", "memories:export", "artefacts:export", "settings:read", "assistants", "full"] {
        let (_, token) = insert_token(&server, Some(&[scope]), None).await;

        for path in ["/api/v1/export/setup".to_string(), format!("/api/v1/export/setup/assistants/{assistant}/files/AGENTS.md")] {
            let (status, body) = call(&server, "GET", &path, &token).await;
            assert_eq!((status, body["error"].as_str()), (403, Some("scope_not_granted")), "{scope} {path}: {body}");
        }
    }
}

#[tokio::test]
async fn another_persons_setup_is_not_in_the_export() {
    let setup = setup().await;
    let server_id = setup.add_integration().await;
    setup.server.second_user("alex@example.com").await;
    let alex: Uuid = sqlx::query_scalar("select id from users where email = 'alex@example.com'").fetch_one(&setup.server.pool).await.unwrap();
    sqlx::query("insert into duties (owner, assistant_id, text, paused, wake_on, project_ids, branch_prefix) values ($1, $2, 'Water the beans', true, '{}', '{}', 'water/')").bind(setup.owner).bind(setup.assistant).execute(&setup.server.pool).await.unwrap();
    sqlx::query("update assistants set owner = $2, group_id = null where id = $1").bind(setup.assistant).bind(alex).execute(&setup.server.pool).await.unwrap();
    sqlx::query("update chat_tool_servers set owner = $2 where id = $1").bind(server_id).bind(alex).execute(&setup.server.pool).await.unwrap();
    sqlx::query("update groups set owner = $2 where id = $1").bind(setup.garden).bind(alex).execute(&setup.server.pool).await.unwrap();

    let body = setup.read().await;
    let text = body.to_string();
    assert!(!text.contains("Planner") && !text.contains("Garden") && !text.contains("Water the beans") && !text.contains("Harbour docs"), "{text}");

    let (status, refused) = call(&setup.server, "GET", &format!("/api/v1/export/setup/assistants/{}/files/AGENTS.md", setup.assistant), &setup.token).await;
    assert_eq!(status, 404, "{refused}");
}
