use crate::common::{self, NodeLink, Server};
use serde_json::{Value, json};
use uuid::Uuid;

const CONVERSION: &str = include_str!("../../migrations/0217_virtual_chats_to_issues.sql");

struct Rig {
    server: Server,
    link: NodeLink,
    owner: Uuid,
    host: Uuid,
    assistant: Uuid,
}

async fn rig() -> Rig {
    let server = Server::start().await;
    let link = server.online_node("atlas").await;
    let host = server.create_conversation(link.id, None).await.id;
    let (status, assistant) = server.user.json(server.user.post("/api/v1/assistants").json(&json!({"name": "Release captain", "instructions": "Be brief."}))).await;
    assert_eq!(status, 201, "{assistant}");
    let assistant: Uuid = assistant["id"].as_str().unwrap().parse().unwrap();
    sqlx::query("update assistants set conversation_id = $1 where id = $2").bind(host).bind(assistant).execute(&server.pool).await.unwrap();
    let owner = sqlx::query_scalar::<_, Uuid>("select id from users where email = 'dev@example.com'").fetch_one(&server.pool).await.unwrap();

    Rig { server, link, owner, host, assistant }
}

impl Rig {
    async fn group(&self, name: &str) -> String {
        let (status, group) = self.server.user.json(self.server.user.post("/api/v1/groups").json(&json!({"name": name}))).await;
        assert_eq!(status, 201, "{group}");

        group["id"].as_str().unwrap().to_string()
    }

    async fn restore_virtual_chats(&self) {
        sqlx::raw_sql(include_str!("../../migrations/0207_virtual_chats.sql")).execute(&self.server.pool).await.unwrap();
        sqlx::raw_sql(include_str!("../../migrations/0209_virtual_chat_working.sql")).execute(&self.server.pool).await.unwrap();
    }

    async fn chat(&self, title: &str, description: Option<&str>, created_at: &str, closed_at: Option<&str>) -> Uuid {
        sqlx::query_scalar::<_, Uuid>("insert into virtual_chats (owner, assistant_id, title, description, created_at, updated_at, closed_at) values ($1, $2, $3, $4, $5::timestamptz, $5::timestamptz, $6::timestamptz) returning id")
            .bind(self.owner)
            .bind(self.assistant)
            .bind(title)
            .bind(description)
            .bind(created_at)
            .bind(closed_at)
            .fetch_one(&self.server.pool)
            .await
            .unwrap()
    }

    async fn message(&self, chat: Uuid, from_person: bool, text: &str, attachments: Value, created_at: &str) {
        sqlx::query("insert into virtual_messages (chat_id, from_person, text, attachments, created_at) values ($1, $2, $3, $4, $5::timestamptz)")
            .bind(chat)
            .bind(from_person)
            .bind(text)
            .bind(attachments)
            .bind(created_at)
            .execute(&self.server.pool)
            .await
            .unwrap();
    }

    async fn convert(&self) {
        sqlx::raw_sql(CONVERSION).execute(&self.server.pool).await.unwrap();
    }

    async fn issues(&self, group: &str) -> Vec<Value> {
        let (status, issues) = self.server.user.json(self.server.user.get(&format!("/api/v1/group-issues?group_id={group}"))).await;
        assert_eq!(status, 200, "{issues}");

        issues.as_array().unwrap().clone()
    }

    async fn entries(&self, issue: &Value) -> Vec<Value> {
        let (status, detail) = self.server.user.json(self.server.user.get(&format!("/api/v1/group-issues/{}", issue["id"].as_str().unwrap()))).await;
        assert_eq!(status, 200, "{detail}");

        detail["entries"].as_array().unwrap().clone()
    }
}

fn titled<'a>(issues: &'a [Value], title: &str) -> &'a Value {
    issues.iter().find(|issue| issue["title"] == json!(title)).unwrap_or_else(|| panic!("no issue titled {title} in {issues:?}"))
}

#[tokio::test]
async fn each_virtual_chat_becomes_an_issue_in_its_assistants_group_with_its_messages_as_comments_in_order() {
    let rig = rig().await;
    let home = rig.group("home").await;
    sqlx::query("update assistants set group_id = $1::uuid where id = $2").bind(&home).bind(rig.assistant).execute(&rig.server.pool).await.unwrap();
    let (status, earlier) = rig.server.user.json(rig.server.user.post("/api/v1/group-issues").json(&json!({"group_id": home, "title": "Fix the boiler", "body": ""}))).await;
    assert_eq!(status, 201, "{earlier}");
    rig.restore_virtual_chats().await;

    let routing = rig.chat("Discord routing rules", Some("Where each channel's mentions go."), "2026-03-01T09:00:00Z", None).await;
    rig.message(routing, true, "Which layout?", json!([]), "2026-03-01T10:00:00Z").await;
    rig.message(routing, false, "Row B, with the mentions channel first.", json!([]), "2026-03-01T10:05:00Z").await;
    rig.message(routing, true, "Like this?", json!([{"sha256": "a".repeat(64), "name": "layout.png", "media_type": "image/png", "size": 10}]), "2026-03-01T10:10:00Z").await;
    let calendar = rig.chat("Calendar hand-over", None, "2026-03-02T09:00:00Z", Some("2026-03-03T12:00:00Z")).await;
    rig.message(calendar, false, "Calendar row B is handed over.", json!([]), "2026-03-02T09:30:00Z").await;

    rig.convert().await;

    let issues = rig.issues(&home).await;
    assert_eq!(issues.len(), 3);

    let routing_issue = titled(&issues, "Discord routing rules");
    assert_eq!((routing_issue["number"].clone(), routing_issue["open"].clone(), routing_issue["body"].clone()), (json!(2), json!(true), json!("Where each channel's mentions go.")));
    assert_eq!(routing_issue["owner_conversation_id"], json!(rig.host));
    assert_eq!(routing_issue["project_id"], Value::Null);

    let entries = rig.entries(routing_issue).await;
    let comments: Vec<(Value, Value, Value, Value)> = entries.iter().map(|entry| (entry["kind"].clone(), entry["author"].clone(), entry["author_is_assistant"].clone(), entry["body"].clone())).collect();
    assert_eq!(
        comments,
        [
            (json!("comment"), Value::Null, json!(false), json!("Which layout?")),
            (json!("comment"), json!("Release captain"), json!(true), json!("Row B, with the mentions channel first.")),
            (json!("comment"), Value::Null, json!(false), json!(format!("Like this?\n\n![layout.png](/api/v1/attachments/{})", "a".repeat(64)))),
        ]
    );
    assert_eq!(entries[1]["author_conversation_id"], json!(rig.host));
    assert_eq!(entries[0]["created_at"].as_str().unwrap().parse::<chrono::DateTime<chrono::Utc>>().unwrap(), "2026-03-01T10:00:00Z".parse::<chrono::DateTime<chrono::Utc>>().unwrap());

    let calendar_issue = titled(&issues, "Calendar hand-over");
    assert_eq!((calendar_issue["number"].clone(), calendar_issue["open"].clone()), (json!(3), json!(false)));
    assert_eq!(calendar_issue["closed_at"].as_str().unwrap().parse::<chrono::DateTime<chrono::Utc>>().unwrap(), "2026-03-03T12:00:00Z".parse::<chrono::DateTime<chrono::Utc>>().unwrap());
    assert_eq!(rig.entries(calendar_issue).await.len(), 1);
}

#[tokio::test]
async fn the_conversion_drops_the_virtual_chat_tables_and_running_it_again_changes_nothing() {
    let rig = rig().await;
    let home = rig.group("home").await;
    rig.restore_virtual_chats().await;
    let chat = rig.chat("Discord routing rules", None, "2026-03-01T09:00:00Z", None).await;
    rig.message(chat, true, "Which layout?", json!([]), "2026-03-01T10:00:00Z").await;

    rig.convert().await;
    rig.convert().await;

    let left = sqlx::query_scalar::<_, Option<String>>("select to_regclass('virtual_chats')::text").fetch_one(&rig.server.pool).await.unwrap();
    assert_eq!(left, None);
    assert_eq!(rig.issues(&home).await.len(), 1);
}

#[tokio::test]
async fn a_chat_whose_assistant_has_no_group_goes_to_the_persons_first_group() {
    let rig = rig().await;
    let first = rig.group("home").await;
    let second = rig.group("work").await;
    rig.restore_virtual_chats().await;
    rig.chat("Discord routing rules", None, "2026-03-01T09:00:00Z", None).await;

    rig.convert().await;

    assert_eq!(rig.issues(&first).await.len(), 1);
    assert!(rig.issues(&second).await.is_empty());
}

#[tokio::test]
async fn a_person_with_no_group_gets_an_assistants_group_for_their_converted_chats() {
    let rig = rig().await;
    rig.restore_virtual_chats().await;
    rig.chat("Discord routing rules", None, "2026-03-01T09:00:00Z", None).await;

    rig.convert().await;

    let (_, groups) = rig.server.user.json(rig.server.user.get("/api/v1/groups")).await;
    let assistants = groups.as_array().unwrap().iter().find(|group| group["name"] == json!("Assistants")).expect("an Assistants group");
    let issues = rig.issues(assistants["id"].as_str().unwrap()).await;
    assert_eq!(issues.iter().map(|issue| issue["title"].clone()).collect::<Vec<_>>(), [json!("Discord routing rules")]);
}

#[tokio::test]
async fn the_virtual_chat_routes_are_gone() {
    let rig = rig().await;
    let user = &rig.server.user;
    let chat = Uuid::new_v4();

    let (listed, _) = user.json(user.get(&format!("/api/v1/assistants/{}/virtual-chats", rig.assistant))).await;
    let (created, _) = user.json(user.post(&format!("/api/v1/assistants/{}/virtual-chats", rig.assistant)).json(&json!({"title": "Discord routing rules"}))).await;
    let (patched, _) = user.json(user.patch(&format!("/api/v1/virtual-chats/{chat}")).json(&json!({"closed": true}))).await;
    let (written, _) = user.json(user.post(&format!("/api/v1/virtual-chats/{chat}/messages")).json(&json!({"text": "Which layout?"}))).await;

    assert_eq!((listed, created, patched, written), (404, 404, 404, 404));
}

#[tokio::test]
async fn the_virtual_chat_tools_are_not_listed_and_a_virtual_message_stays_in_the_conversation() {
    let rig = rig().await;

    let tools = rig.server.agent_mcp(&rig.link.token, rig.host, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await;
    let names: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    let posted = common::call_tool(&rig.server, &rig.link.token, rig.host, "post_virtual_message", json!({"text": "Calendar row B is handed over."})).await;

    for removed in ["list_virtual_chats", "read_virtual_chat", "create_virtual_chat", "rename_virtual_chat", "close_virtual_chat"] {
        assert!(!names.contains(&removed), "{removed} is still listed");
    }

    let post_schema = tools["result"]["tools"].as_array().unwrap().iter().find(|tool| tool["name"] == json!("post_virtual_message")).unwrap();
    let todos_schema = tools["result"]["tools"].as_array().unwrap().iter().find(|tool| tool["name"] == json!("set_todos")).unwrap();
    assert_eq!((post_schema["inputSchema"]["properties"].get("chat"), todos_schema["inputSchema"]["properties"].get("chat")), (None, None));
    assert_eq!(posted["content"][0]["text"], json!("Shown to the person in this conversation."));
}
