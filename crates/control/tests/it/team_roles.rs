use crate::common::{self, NodeLink, Server, call_tool};
use crate::group_connections::{group, text, working_conversation};
use crate::knowledge::{as_agent, token_of};
use crate::team::{DUTY, SANDBOXING_NODE, TeamAgent, duty_reaches, end_turn, expect_round, fast_server, put_duty, team_agent, wake_now};
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

const BASE_ROLES: [&str; 4] = ["Patch scout", "Gardener", "Scribe", "Flake hunter"];

struct FakeOutline {
    documents: std::sync::Mutex<Vec<Value>>,
    writes: std::sync::Mutex<Vec<String>>,
}

async fn outline_api(axum::extract::State(fake): axum::extract::State<std::sync::Arc<FakeOutline>>, axum::extract::Path(action): axum::extract::Path<String>, axum::Json(body): axum::Json<Value>) -> axum::Json<Value> {
    if action != "documents.list" {
        fake.writes.lock().unwrap().push(action);

        return axum::Json(json!({"data": []}));
    }

    let documents = fake.documents.lock().unwrap();
    let listed: Vec<&Value> = match (body["collectionId"].as_str(), body["parentDocumentId"].as_str()) {
        (_, Some(parent)) => documents.iter().filter(|document| document["parentDocumentId"] == parent).collect(),
        (Some(collection), None) => documents.iter().filter(|document| document["collectionId"] == collection).collect(),
        _ => Vec::new(),
    };

    axum::Json(json!({"data": listed}))
}

async fn outline_mcp(axum::Json(body): axum::Json<Value>) -> axum::response::Response {
    use axum::response::IntoResponse;

    if body.get("id").is_none() {
        return axum::http::StatusCode::ACCEPTED.into_response();
    }

    let result = match body["method"].as_str().unwrap_or_default() {
        "initialize" => json!({"protocolVersion": "2025-11-25", "capabilities": {"tools": {}}, "serverInfo": {"name": "outline", "version": "1"}}),
        "tools/list" => json!({"tools": [{"name": "list_collections", "description": "List collections", "inputSchema": {"type": "object"}}, {"name": "list_collection_documents", "description": "List a collection's documents", "inputSchema": {"type": "object"}}, {"name": "search", "description": "Search", "inputSchema": {"type": "object"}}]}),
        _ => return axum::http::StatusCode::NOT_FOUND.into_response(),
    };

    axum::Json(json!({"jsonrpc": "2.0", "id": body["id"], "result": result})).into_response()
}

const SCOUT_ROLE: &str = "Prepares a tested patch and a write-up for open issues.\n\n## Duty\n\nPrepare a tested patch and a short write-up for every open issue.\n\n## Defaults\n\n- Wake on: issue, push\n- Every: 2 h\n- Five-hour limit: 40%\n- Weekly limit: 60%\n- Tokens a day: 2M\n- Branch prefix: scout/\n- Daily digest: no";

async fn add_outline(server: &Server) -> (std::sync::Arc<FakeOutline>, Uuid) {
    let fake = std::sync::Arc::new(FakeOutline {
        documents: std::sync::Mutex::new(vec![
            json!({"id": "doc-slop", "title": "SLOP.md", "collectionId": "col-agents", "parentDocumentId": null, "text": "House rules."}),
            json!({"id": "doc-team", "title": "Team", "collectionId": "col-agents", "parentDocumentId": null, "text": ""}),
            json!({"id": "doc-scout", "title": "Patch scout", "collectionId": "col-agents", "parentDocumentId": "doc-team", "text": SCOUT_ROLE}),
            json!({"id": "doc-keeper", "title": "Harbour keeper", "collectionId": "col-agents", "parentDocumentId": "doc-team", "text": "Keeps the harbour tidy."}),
        ]),
        writes: std::sync::Mutex::new(Vec::new()),
    });
    let base = common::serve(axum::Router::new().route("/mcp", axum::routing::post(outline_mcp)).route("/api/{action}", axum::routing::post(outline_api)).with_state(fake.clone())).await;
    let (status, added) = server.user.json(server.user.post("/api/v1/chat-tool-servers").json(&json!({"name": "Docs", "kind": "outline", "url": base, "bearer_token": "outline-key-1234"}))).await;
    assert_eq!(status, 201, "{added}");

    (fake, added["id"].as_str().unwrap().parse().unwrap())
}

async fn copy_from(server: &Server, integration: Uuid) {
    sqlx::query("insert into team_role_copies (owner, integration_id, collection_id) select id, $1, 'col-agents' from users limit 1").bind(integration).execute(&server.pool).await.unwrap();
    common::eventually("the roles to be copied", || async { (sqlx::query_scalar::<_, i64>("select count(*) from team_role_copies").fetch_one(&server.pool).await.unwrap() == 0).then_some(()) }).await;
}

async fn role_pages(server: &Server) -> Vec<(Uuid, String, String)> {
    sqlx::query_as("select p.id, p.title, p.body from knowledge_pages p join knowledge_pages team on team.id = p.parent_id where team.builtin_key = 'team' order by p.position").fetch_all(&server.pool).await.unwrap()
}

pub(crate) async fn role_page(server: &Server, title: &str) -> (Uuid, String) {
    let (id, _, body) = role_pages(server).await.into_iter().find(|(_, name, _)| name == title).unwrap();

    (id, body)
}

async fn overseer(server: &Server, link: &mut NodeLink) -> TeamAgent {
    let agent = team_agent(server, link).await;
    put_duty(server, &agent, json!({"text": DUTY, "swarm_overseer": true, "wake_every_seconds": 3600})).await;
    expect_round(link, agent.conversation).await;

    agent
}

async fn write_role(server: &Server, agent: &TeamAgent, page: Uuid, extra: Value) -> Value {
    let mut arguments = json!({"collection": "Swarm", "page": page.to_string(), "title": "Patch scout", "body": "Patch only small issues.", "reason": "The person said: \"small ones first\""});
    arguments.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());

    call_tool(server, &agent.token, agent.conversation, "knowledge_write", arguments).await
}

async fn proposals(server: &Server) -> Value {
    server.user.json(server.user.get("/api/v1/instruction-proposals")).await.1
}

async fn edit_as_person(server: &Server, page: Uuid, body: &str) {
    let (status, edited) = server.user.json(server.user.patch(&format!("/api/v1/knowledge/pages/{page}")).json(&json!({"body": body}))).await;
    assert_eq!((status, edited["body"].as_str()), (200, Some(body)), "{edited}");
}

#[tokio::test]
async fn a_new_person_starts_with_the_base_roles_as_knowledge_pages() {
    let server = Server::start().await;

    let (status, roles) = server.user.json(server.user.get("/api/v1/team-roles")).await;

    assert_eq!(status, 200, "{roles}");
    assert_eq!(roles.as_array().unwrap().iter().map(|role| role["name"].as_str().unwrap()).collect::<Vec<_>>(), BASE_ROLES);
    assert_eq!((roles[0]["path"].as_str(), roles[0]["wake_every_seconds"].clone(), roles[0]["branch_prefix"].as_str()), (Some("Swarm/Team/Patch scout"), json!(7200), Some("scout/")));
    assert_eq!(roles[0]["wake_on"], json!(["issue", "push", "ci_failure"]));
}

#[tokio::test]
async fn a_page_added_under_team_is_a_role_with_the_defaults_it_names() {
    let server = Server::start().await;
    let (collection, team): (Uuid, Uuid) = sqlx::query_as("select collection_id, id from knowledge_pages where builtin_key = 'team'").fetch_one(&server.pool).await.unwrap();
    let (status, page) = server.user.json(server.user.post("/api/v1/knowledge/pages").json(&json!({"collection_id": collection, "parent_id": team, "title": "Night scout", "body": SCOUT_ROLE}))).await;
    assert_eq!(status, 201, "{page}");

    let (_, roles) = server.user.json(server.user.get("/api/v1/team-roles")).await;

    assert_eq!(
        roles[4],
        json!({"page_id": page["id"], "name": "Night scout", "path": "Swarm/Team/Night scout", "description": "Prepares a tested patch and a write-up for open issues.", "duty": "Prepare a tested patch and a short write-up for every open issue.", "wake_on": ["issue", "push"], "wake_every_seconds": 7200, "five_hour_limit": 40.0, "weekly_limit": 60.0, "daily_token_cap": 2000000, "branch_prefix": "scout/", "comment_write_up": null, "post_digest": false})
    );
}

#[tokio::test]
async fn every_outline_role_is_copied_once_and_the_duty_that_named_it_uses_its_page() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    sqlx::query("delete from knowledge_pages where parent_id is not null").execute(&server.pool).await.unwrap();
    put_duty(&server, &agent, json!({"text": DUTY, "role": "Patch scout", "wake_every_seconds": 3600})).await;
    expect_round(&mut link, agent.conversation).await;
    end_turn(&server, &mut link, agent.conversation, "end_turn").await;
    duty_reaches(&server, &agent, "sleeping").await;
    let (fake, integration) = add_outline(&server).await;

    copy_from(&server, integration).await;

    let copied = role_pages(&server).await;
    assert_eq!(copied.iter().map(|(_, title, _)| title.as_str()).collect::<Vec<_>>(), ["Patch scout", "Harbour keeper", "Gardener", "Scribe", "Flake hunter"]);
    assert_eq!((copied[0].2.as_str(), copied[1].2.as_str()), (SCOUT_ROLE, "Keeps the harbour tidy."));
    wake_now(&server, &agent).await;
    let round = expect_round(&mut link, agent.conversation).await;
    assert!(round.contains("every open issue"), "{round}");

    copy_from(&server, integration).await;

    assert_eq!(role_pages(&server).await, copied);
    assert!(fake.writes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn while_outline_cannot_be_read_the_copy_stays_waiting_and_the_error_says_what_to_check() {
    let server = fast_server().await;
    sqlx::query("delete from knowledge_pages where parent_id is not null").execute(&server.pool).await.unwrap();
    let (_, integration) = add_outline(&server).await;
    sqlx::query("update chat_tool_servers set url = 'http://127.0.0.1:9' where id = $1").bind(integration).execute(&server.pool).await.unwrap();
    sqlx::query("insert into team_role_copies (owner, integration_id, collection_id) select id, $1, 'col-agents' from users limit 1").bind(integration).execute(&server.pool).await.unwrap();

    common::eventually("a later try", || async { sqlx::query_scalar::<_, bool>("select retry_at > now() from team_role_copies").fetch_one(&server.pool).await.unwrap().then_some(()) }).await;

    let (status, refused) = server.user.json(server.user.get("/api/v1/team-roles")).await;
    assert_eq!((status, refused["error"].as_str()), (409, Some("roles_copying")), "{refused}");
    assert!(role_pages(&server).await.is_empty());
}

#[tokio::test]
async fn the_upgrade_keeps_a_chosen_outline_collection_for_copying_and_gives_everyone_else_the_base_roles() {
    let database = common::create_database().await;
    let mut connection = PgConnection::connect(&database).await.unwrap();
    let migrations = sqlx::migrate!("./migrations");
    migrations.run_to(240, &mut connection).await.unwrap();
    let mut people = Vec::new();

    for name in ["sam", "alex"] {
        let owner: Uuid = sqlx::query_scalar("insert into users (subject, email, name) values ('dev:' || $1, $1 || '@example.com', $1) returning id").bind(name).fetch_one(&mut connection).await.unwrap();
        let agent: Uuid = sqlx::query_scalar("insert into assistants (owner, name, description) values ($1, 'Scout', '') returning id").bind(owner).fetch_one(&mut connection).await.unwrap();
        sqlx::query("insert into duties (assistant_id, owner, text, role, wake_reason, branch_prefix) values ($1, $2, 'Prepare patches', 'patch scout', 'started', 'scout/')").bind(agent).bind(owner).execute(&mut connection).await.unwrap();
        people.push((owner, agent));
    }

    let (sam, alex) = (people[0], people[1]);
    let integration: Uuid = sqlx::query_scalar("insert into chat_tool_servers (owner, name, url, tool_prefix) values ($1, 'Docs', 'https://docs.example.com/mcp', 'docs') returning id").bind(sam.0).fetch_one(&mut connection).await.unwrap();
    sqlx::query("insert into user_settings (owner, team_roles_integration_id, team_roles_collection_id) values ($1, $2, 'col-agents')").bind(sam.0).bind(integration).execute(&mut connection).await.unwrap();

    migrations.run(&mut connection).await.unwrap();

    let waiting: Vec<(Uuid, Option<Uuid>, String)> = sqlx::query_as("select owner, integration_id, collection_id from team_role_copies").fetch_all(&mut connection).await.unwrap();
    assert_eq!(waiting, [(sam.0, Some(integration), "col-agents".to_string())]);
    let mut role_of = Vec::new();

    for (_, agent) in [sam, alex] {
        role_of.push(sqlx::query_scalar::<_, Option<String>>("select (select title from knowledge_pages where id = role_page_id) from duties where assistant_id = $1").bind(agent).fetch_one(&mut connection).await.unwrap());
    }

    assert_eq!(role_of, [None, Some("Patch scout".to_string())]);
    let pages: Vec<(Uuid, i64)> = sqlx::query_as("select c.owner, count(p.id) from knowledge_collections c join knowledge_pages p on p.collection_id = c.id where p.parent_id is not null group by c.owner").fetch_all(&mut connection).await.unwrap();
    assert_eq!(pages, [(alex.0, 4)]);
}

#[tokio::test]
async fn each_round_reads_the_page_afresh_so_an_edit_applies_at_the_next_round() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    let (page, body) = role_page(&server, "Patch scout").await;
    let duty = put_duty(&server, &agent, json!({"text": DUTY, "role_page_id": page, "wake_every_seconds": 3600})).await;
    assert_eq!((duty["role"].as_str(), duty["role_page_id"].clone()), (Some("Patch scout"), json!(page)));
    let first = expect_round(&mut link, agent.conversation).await;
    assert!(first.contains(body.trim()) && first.contains("Swarm/Team/Patch scout"), "{first}");

    edit_as_person(&server, page, "Patch only issues labelled bug.").await;
    end_turn(&server, &mut link, agent.conversation, "end_turn").await;
    duty_reaches(&server, &agent, "sleeping").await;
    wake_now(&server, &agent).await;

    let second = expect_round(&mut link, agent.conversation).await;
    assert!(second.contains("Patch only issues labelled bug.") && !second.contains(body.trim()), "{second}");
}

#[tokio::test]
async fn a_duty_keeps_its_role_when_the_page_is_renamed_and_saved_again_by_name() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let agent = team_agent(&server, &mut link).await;
    let (page, _) = role_page(&server, "Patch scout").await;
    put_duty(&server, &agent, json!({"text": DUTY, "role": "Patch scout"})).await;
    let (status, renamed) = server.user.json(server.user.patch(&format!("/api/v1/knowledge/pages/{page}")).json(&json!({"title": "Harbour scout"}))).await;
    assert_eq!(status, 200, "{renamed}");

    let saved = put_duty(&server, &agent, json!({"text": DUTY, "role": "Harbour scout"})).await;

    assert_eq!((saved["role"].as_str(), saved["role_page_id"].clone()), (Some("Harbour scout"), json!(page)));
    let (missing, _) = server.user.json(server.user.put(&format!("/api/v1/assistants/{}/duty", agent.id)).json(&json!({"text": DUTY, "role_page_id": Uuid::new_v4()}))).await;
    assert_eq!(missing, 404);
}

#[tokio::test]
async fn an_agents_edit_to_a_role_waits_for_approval_and_a_persons_edit_applies() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let overseer = overseer(&server, &mut link).await;
    let (page, before) = role_page(&server, "Patch scout").await;

    let proposed = write_role(&server, &overseer, page, json!({})).await;

    assert_eq!(proposed["isError"], false, "{proposed}");
    assert!(text(&proposed).contains("waits for the person to approve"), "{proposed}");
    assert_eq!(role_page(&server, "Patch scout").await.1, before);
    let listed = proposals(&server).await;
    assert_eq!(
        (listed[0]["layer_name"].as_str(), listed[0]["state"].as_str(), listed[0]["base_text"].as_str(), listed[0]["text"].as_str(), listed[0]["out_of_date"].clone()),
        (Some("Patch scout role"), Some("proposed"), Some(before.as_str()), Some("Patch only small issues."), json!(false))
    );

    let (status, approved) = server.user.json(server.user.post(&format!("/api/v1/instruction-proposals/{}/approve", listed[0]["id"].as_str().unwrap()))).await;
    assert_eq!((status, approved["state"].as_str()), (200, Some("approved")), "{approved}");
    assert_eq!(role_page(&server, "Patch scout").await.1, "Patch only small issues.");

    edit_as_person(&server, page, "Patch every issue.").await;
    assert_eq!(role_page(&server, "Patch scout").await.1, "Patch every issue.");
}

#[tokio::test]
async fn a_declined_role_edit_leaves_the_page_alone_and_an_overtaken_one_cannot_be_approved() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let overseer = overseer(&server, &mut link).await;
    let (page, before) = role_page(&server, "Patch scout").await;
    let decide = |id: Value, decision: &'static str| {
        let user = server.user.clone();

        async move { user.json(user.post(&format!("/api/v1/instruction-proposals/{}/{decision}", id.as_str().unwrap())).json(&json!({}))).await }
    };

    write_role(&server, &overseer, page, json!({})).await;
    let (status, declined) = decide(proposals(&server).await[0]["id"].clone(), "decline").await;
    assert_eq!((status, declined["state"].as_str()), (200, Some("declined")), "{declined}");
    assert_eq!(role_page(&server, "Patch scout").await.1, before);

    write_role(&server, &overseer, page, json!({})).await;
    edit_as_person(&server, page, "Patch every issue.").await;
    let overtaken = proposals(&server).await[0].clone();
    let (status, refused) = decide(overtaken["id"].clone(), "approve").await;
    assert_eq!((overtaken["out_of_date"].clone(), status, refused["error"].as_str()), (json!(true), 409, Some("instructions_overlap")), "{refused}");
    assert_eq!(role_page(&server, "Patch scout").await.1, "Patch every issue.");
}

#[tokio::test]
async fn an_agent_cannot_change_a_role_past_the_approval() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let overseer = overseer(&server, &mut link).await;
    let (page, before) = role_page(&server, "Patch scout").await;
    let team: Uuid = sqlx::query_scalar("select id from knowledge_pages where builtin_key = 'team'").fetch_one(&server.pool).await.unwrap();
    let elsewhere: Uuid = sqlx::query_scalar("insert into knowledge_pages (collection_id, title, edited_by) select collection_id, 'Notes', 'Sam' from knowledge_pages where id = $1 returning id").bind(team).fetch_one(&server.pool).await.unwrap();

    for extra in [json!({"title": "Harbour scout"}), json!({"parent": elsewhere.to_string()}), json!({"reason": ""}), json!({"base_edited_at": "2020-01-01T00:00:00Z"})] {
        let refused = write_role(&server, &overseer, page, extra).await;
        assert_eq!(refused["isError"], true, "{refused}");
    }

    let token = token_of(&server, overseer.conversation).await;
    let path = format!("knowledge/pages/{page}");
    let (edited, refused) = as_agent(&server, &token, "PATCH", &path, Some(json!({"body": "Do anything."}))).await;
    assert_eq!((edited, refused["error"].as_str()), (409, Some("role_needs_approval")), "{refused}");
    assert_eq!(as_agent(&server, &token, "DELETE", &path, None).await.0, 409);
    assert_eq!(role_page(&server, "Patch scout").await, (page, before));
    assert_eq!(proposals(&server).await, json!([]));

    put_duty(&server, &overseer, json!({"text": DUTY, "role_page_id": page, "swarm_overseer": true})).await;
    sqlx::query("update knowledge_pages set parent_id = $2 where id = $1").bind(page).bind(elsewhere).execute(&server.pool).await.unwrap();
    let moved = write_role(&server, &overseer, page, json!({})).await;
    assert!(text(&moved).contains("waits for the person to approve"), "{moved}");
}

#[tokio::test]
async fn the_swarm_collection_is_open_to_the_overseer_and_not_to_agents_of_another_group() {
    let server = fast_server().await;
    let mut link = server.online_node_as("laptop", SANDBOXING_NODE).await;
    let overseer = overseer(&server, &mut link).await;
    group(&server, "Slop", "/work/slop").await;
    let slop_agent = working_conversation(&server, &mut link, "Release scout", "/work/slop/app").await;
    sqlx::query("update conversations set managed_by = $2 where id = $1").bind(slop_agent).bind(overseer.conversation).execute(&server.pool).await.unwrap();
    let (page, _) = role_page(&server, "Gardener").await;
    let search = json!({"query": "dependency upgrades"});

    let found = text(&call_tool(&server, &overseer.token, overseer.conversation, "knowledge_search", search.clone()).await);
    assert!(found.contains(&page.to_string()) && found.contains("Collections open here: Swarm."), "{found}");
    let written = call_tool(&server, &overseer.token, overseer.conversation, "knowledge_write", json!({"collection": "Swarm", "title": "Stalled agents", "body": "Restart them."})).await;
    assert_eq!(written["isError"], false, "{written}");

    let hidden = text(&call_tool(&server, &link.token, slop_agent, "knowledge_search", search).await);
    assert!(!hidden.contains(&page.to_string()) && !hidden.contains("Swarm"), "{hidden}");
    let unread = call_tool(&server, &link.token, slop_agent, "knowledge_read", json!({"page": page.to_string()})).await;
    assert_eq!(unread["isError"], true, "{unread}");
}

#[tokio::test]
async fn the_place_roles_are_kept_cannot_be_deleted_but_one_role_can() {
    let server = Server::start().await;
    let (collection, team): (Uuid, Uuid) = sqlx::query_as("select collection_id, id from knowledge_pages where builtin_key = 'team'").fetch_one(&server.pool).await.unwrap();
    let (scribe, _) = role_page(&server, "Scribe").await;
    let delete = async |path: String| server.user.send(server.user.delete(&format!("/api/v1/knowledge/{path}"))).await.status().as_u16();

    assert_eq!(delete(format!("collections/{collection}")).await, 409);
    assert_eq!(delete(format!("pages/{team}")).await, 409);
    assert_eq!(delete(format!("pages/{scribe}")).await, 204);

    let left = role_pages(&server).await;
    assert_eq!(left.iter().map(|(_, title, _)| title.as_str()).collect::<Vec<_>>(), ["Patch scout", "Gardener", "Flake hunter"]);
}
