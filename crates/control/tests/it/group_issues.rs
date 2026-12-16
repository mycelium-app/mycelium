use crate::assistants;
use crate::common::{self, Client, NodeLink, Server, call_tool};
use mycelium_proto::link::NodeToControl;
use serde_json::{Value, json};
use uuid::Uuid;

async fn group(client: &Client, name: &str) -> String {
    let (status, group) = client.json(client.post("/api/v1/groups").json(&json!({"name": name}))).await;
    assert_eq!(status, 201, "{group}");

    group["id"].as_str().unwrap().to_string()
}

async fn open_issue(client: &Client, group: &str, title: &str, body: &str) -> Value {
    let (status, issue) = client.json(client.post("/api/v1/group-issues").json(&json!({"group_id": group, "title": title, "body": body, "labels": ["UX"]}))).await;
    assert_eq!(status, 201, "{issue}");

    issue
}

async fn detail(client: &Client, id: &str) -> Value {
    let (status, detail) = client.json(client.get(&format!("/api/v1/group-issues/{id}"))).await;
    assert_eq!(status, 200, "{detail}");

    detail
}

async fn claim_work(server: &Server, group: &str) {
    let (status, claimed) = server.user.json(server.user.post(&format!("/api/v1/groups/{group}/folders")).json(&json!({"prefix": "/work"}))).await;
    assert_eq!(status, 201, "{claimed}");
}

async fn agent_in(server: &Server, group: &str) -> (NodeLink, Uuid) {
    let link = server.online_node("atlas").await;
    let conversation = server.create_conversation(link.id, None).await.id;
    claim_work(server, group).await;

    (link, conversation)
}

fn text(result: &Value) -> String {
    result["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

#[tokio::test]
async fn each_group_numbers_its_own_issues() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let home = group(&server.user, "home").await;

    let first = open_issue(&server.user, &slop, "Notes page shows 500", "").await;
    let second = open_issue(&server.user, &slop, "Composer has no edge", "").await;
    let elsewhere = open_issue(&server.user, &home, "Fix the boiler", "").await;

    assert_eq!((first["number"].clone(), second["number"].clone(), elsewhere["number"].clone()), (json!(1), json!(2), json!(1)));

    let (_, listed) = server.user.json(server.user.get(&format!("/api/v1/group-issues?group_id={slop}"))).await;
    let titles: Vec<&str> = listed.as_array().unwrap().iter().map(|issue| issue["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Composer has no edge", "Notes page shows 500"]);
}

#[tokio::test]
async fn another_person_cannot_see_or_open_issues_in_a_group_they_do_not_own() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let issue = open_issue(&server.user, &slop, "Private", "").await;
    let other = server.second_user("alex@example.org").await;

    let (shown, _) = other.json(other.get(&format!("/api/v1/group-issues/{}", issue["id"].as_str().unwrap()))).await;
    let (opened, _) = other.json(other.post("/api/v1/group-issues").json(&json!({"group_id": slop, "title": "Mine now"}))).await;

    assert_eq!((shown, opened), (404, 404));
}

#[tokio::test]
async fn closing_reopening_and_relabelling_show_in_the_timeline() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let issue = open_issue(&server.user, &slop, "Composer has no edge", "It has no edge.").await;
    let id = issue["id"].as_str().unwrap();

    server.user.json(server.user.patch(&format!("/api/v1/group-issues/{id}")).json(&json!({"labels": ["Jackdaw"], "open": false}))).await;
    let (_, reopened) = server.user.json(server.user.patch(&format!("/api/v1/group-issues/{id}")).json(&json!({"open": true}))).await;

    let entries = detail(&server.user, id).await["entries"].clone();
    let kinds: Vec<&str> = entries.as_array().unwrap().iter().map(|entry| entry["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["labels", "closed", "reopened"]);
    assert_eq!((entries[0]["added"].clone(), entries[0]["removed"].clone()), (json!(["Jackdaw"]), json!(["UX"])));
    assert_eq!((reopened["open"].clone(), reopened["closed_at"].clone()), (json!(true), Value::Null));
}

#[tokio::test]
async fn the_person_edits_and_deletes_only_their_own_comments() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let issue = open_issue(&server.user, &slop, "Composer has no edge", "").await;
    let id = issue["id"].as_str().unwrap();

    let (status, mine) = server.user.json(server.user.post(&format!("/api/v1/group-issues/{id}/comments")).json(&json!({"body": "Looks right on the 1280."}))).await;
    assert_eq!(status, 201, "{mine}");
    call_tool(&server, &link.token, conversation, "comment_on_issue", json!({"number": 1, "body": "Rendered at 360 and 1280 px."})).await;
    let theirs = detail(&server.user, id).await["entries"][1].clone();

    let (edited, changed) = server.user.json(server.user.patch(&format!("/api/v1/group-issues/{id}/comments/{}", mine["id"].as_str().unwrap())).json(&json!({"body": "Check the 360 too."}))).await;
    let (refused_edit, _) = server.user.json(server.user.patch(&format!("/api/v1/group-issues/{id}/comments/{}", theirs["id"].as_str().unwrap())).json(&json!({"body": "Rewritten"}))).await;
    let (refused_delete, _) = server.user.json(server.user.delete(&format!("/api/v1/group-issues/{id}/comments/{}", theirs["id"].as_str().unwrap()))).await;

    assert_eq!((edited, changed["body"].clone(), refused_edit, refused_delete), (200, json!("Check the 360 too."), 403, 403));
}

#[tokio::test]
async fn the_person_deletes_an_issue() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let issue = open_issue(&server.user, &slop, "Duplicate", "").await;
    let id = issue["id"].as_str().unwrap();

    let (deleted, _) = server.user.json(server.user.delete(&format!("/api/v1/group-issues/{id}"))).await;
    let (shown, _) = server.user.json(server.user.get(&format!("/api/v1/group-issues/{id}"))).await;

    assert_eq!((deleted, shown), (204, 404));
}

#[tokio::test]
async fn an_agent_reads_comments_and_moves_an_issue_in_its_own_group() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let issue = open_issue(&server.user, &slop, "Composer has no edge", "The sheet has **no edge** in dark mode.").await;
    let id = issue["id"].as_str().unwrap();

    let listed = text(&call_tool(&server, &link.token, conversation, "list_issues", json!({})).await);
    let read = text(&call_tool(&server, &link.token, conversation, "read_issue", json!({"number": 1})).await);
    let commented = call_tool(&server, &link.token, conversation, "comment_on_issue", json!({"number": 1, "body": "It now has its own surface."})).await;
    let moved = call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 1, "status": "building", "add_labels": ["Jackdaw"], "branch": "jackdaw-ux-reports", "owner": "this", "release_estimate": "14:30 UTC"})).await;

    assert!(listed.contains("#1 in slop") && listed.contains("Composer has no edge"), "{listed}");
    assert!(read.contains("The sheet has **no edge** in dark mode."), "{read}");
    assert_eq!((commented["isError"].clone(), moved["isError"].clone()), (json!(false), json!(false)), "{moved}");

    let shown = detail(&server.user, id).await;
    let kinds: Vec<&str> = shown["entries"].as_array().unwrap().iter().map(|entry| entry["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["comment", "status", "labels", "estimate", "branch", "owner"]);
    assert_eq!((shown["issue"]["status"].clone(), shown["issue"]["labels"].clone(), shown["issue"]["owner_conversation_id"].clone(), shown["issue"]["unread"].clone()), (json!("building"), json!(["UX", "Jackdaw"]), json!(conversation), json!(true)));
    assert_eq!((shown["entries"][0]["author"].clone(), shown["entries"][0]["author_conversation_id"].clone()), (json!("Claude Code"), json!(conversation)));
}

#[tokio::test]
async fn agents_have_no_tools_to_retitle_or_delete_issues() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let listed = server.agent_mcp(&link.token, conversation, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await;
    let names: Vec<String> = listed["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap().to_string()).filter(|name| name.contains("issue")).collect();

    assert_eq!(names, ["list_issues", "read_issue", "read_issue_image", "comment_on_issue", "create_issue", "update_issue"]);

    let schema = listed["result"]["tools"].as_array().unwrap().iter().find(|tool| tool["name"] == "update_issue").unwrap()["inputSchema"]["properties"].clone();
    assert!(schema.get("title").is_none() && schema.get("description").is_none() && schema.get("delete").is_none(), "{schema}");
}

#[tokio::test]
async fn an_agent_adds_labels_without_removing_the_persons() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    open_issue(&server.user, &slop, "Composer has no edge", "").await;

    call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 1, "add_labels": ["Jackdaw", "ux"]})).await;

    let (_, listed) = server.user.json(server.user.get("/api/v1/group-issues")).await;
    assert_eq!(listed[0]["labels"], json!(["UX", "Jackdaw"]));
}

#[tokio::test]
async fn an_agent_removes_one_label_and_keeps_the_others() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let issue = open_issue(&server.user, &slop, "Composer has no edge", "").await;
    let id = issue["id"].as_str().unwrap();
    call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 1, "add_labels": ["needs you", "Jackdaw"]})).await;

    let removed = call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 1, "remove_labels": ["Needs You", "never there"]})).await;
    let absent = call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 1, "remove_labels": ["never there"]})).await;

    let shown = detail(&server.user, id).await;
    let entries = shown["entries"].as_array().unwrap();
    assert_eq!((removed["isError"].clone(), absent["isError"].clone(), shown["issue"]["labels"].clone()), (json!(false), json!(false), json!(["UX", "Jackdaw"])), "{removed}");
    assert_eq!((entries.len(), entries[1]["kind"].clone(), entries[1]["added"].clone(), entries[1]["removed"].clone()), (2, json!("labels"), json!([]), json!(["needs you"])));
    assert_eq!(entries[1]["author_conversation_id"], json!(conversation));
}

#[tokio::test]
async fn a_label_both_added_and_removed_is_refused_and_nothing_changes() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let issue = open_issue(&server.user, &slop, "Composer has no edge", "").await;

    let refused = call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 1, "status": "building", "add_labels": ["Jackdaw"], "remove_labels": ["jackdaw", "UX"]})).await;

    let shown = detail(&server.user, issue["id"].as_str().unwrap()).await;
    assert_eq!((refused["isError"].clone(), text(&refused)), (json!(true), "Nothing was changed. Jackdaw is in both add_labels and remove_labels. Put it in one of them.".to_string()));
    assert_eq!((shown["issue"]["status"].clone(), shown["issue"]["labels"].clone(), shown["entries"].clone()), (json!("reported"), json!(["UX"]), json!([])));
}

#[tokio::test]
async fn an_agent_closes_and_reopens_an_issue() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let issue = open_issue(&server.user, &slop, "Composer has no edge", "").await;
    let id = issue["id"].as_str().unwrap();

    let closed = call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 1, "open": false})).await;
    let while_closed = detail(&server.user, id).await["issue"]["open"].clone();
    let reopened = call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 1, "open": true})).await;

    let shown = detail(&server.user, id).await;
    let timeline: Vec<(Value, Value)> = shown["entries"].as_array().unwrap().iter().map(|entry| (entry["kind"].clone(), entry["author_conversation_id"].clone())).collect();
    assert_eq!((text(&closed), while_closed), ("Changed closed on #1.".to_string(), json!(false)));
    assert_eq!((text(&reopened), shown["issue"]["open"].clone()), ("Changed open on #1.".to_string(), json!(true)));
    assert_eq!(timeline, [(json!("closed"), json!(conversation)), (json!("reopened"), json!(conversation))]);
}

#[tokio::test]
async fn false_sent_as_text_closes_an_issue() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let issue = open_issue(&server.user, &slop, "Composer has no edge", "").await;

    let closed = call_tool(&server, &link.token, conversation, "update_issue", json!({"number": "1", "open": "false", "add_labels": "[\"Jackdaw\"]"})).await;

    let shown = detail(&server.user, issue["id"].as_str().unwrap()).await;
    assert_eq!((closed["isError"].clone(), shown["issue"]["open"].clone(), shown["issue"]["labels"].clone()), (json!(false), json!(false), json!(["UX", "Jackdaw"])), "{closed}");
}

#[tokio::test]
async fn a_value_that_cannot_be_used_is_refused_by_name_and_nothing_changes() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let issue = open_issue(&server.user, &slop, "Composer has no edge", "").await;

    let refused = call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 1, "status": "building", "open": "no"})).await;

    let shown = detail(&server.user, issue["id"].as_str().unwrap()).await;
    assert_eq!((refused["isError"].clone(), text(&refused)), (json!(true), "update_issue did nothing. open must be a boolean, true or false.".to_string()));
    assert_eq!((shown["issue"]["status"].clone(), shown["issue"]["open"].clone(), shown["entries"].clone()), (json!("reported"), json!(true), json!([])));
}

#[tokio::test]
async fn issues_are_listed_by_state_and_an_unknown_state_is_refused() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    open_issue(&server.user, &slop, "Composer has no edge", "").await;
    open_issue(&server.user, &slop, "Chips clip", "").await;
    call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 2, "open": false})).await;

    let mut shown = Vec::new();

    for state in [json!({}), json!({"state": "open"}), json!({"state": " "}), json!({"state": "closed"}), json!({"state": "all"})] {
        let listed = text(&call_tool(&server, &link.token, conversation, "list_issues", state).await);
        shown.push((listed.contains("Composer has no edge"), listed.contains("Chips clip")));
    }

    let refused = call_tool(&server, &link.token, conversation, "list_issues", json!({"state": "finished"})).await;

    assert_eq!(shown, [(true, false), (true, false), (true, false), (false, true), (true, true)]);
    assert_eq!((refused["isError"].clone(), text(&refused)), (json!(true), "list_issues did nothing. state must be one of open, closed, all.".to_string()));
}

#[tokio::test]
async fn a_text_field_that_says_false_stays_text() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;

    let opened = call_tool(&server, &link.token, conversation, "create_issue", json!({"title": "false", "description": "[1, 2]"})).await;

    let (_, listed) = server.user.json(server.user.get(&format!("/api/v1/group-issues?group_id={slop}"))).await;
    let shown = detail(&server.user, listed[0]["id"].as_str().unwrap()).await;
    assert_eq!((shown["issue"]["title"].clone(), shown["issue"]["body"].clone()), (json!("false"), json!("[1, 2]")), "{opened}");
}

async fn list_tools(server: &Server, token: &str, conversation: Uuid) {
    let anonymous = server.anonymous();
    let request = anonymous.post("/api/v1/mcp").header("authorization", format!("Bearer {token}")).header("x-mycelium-conversation", conversation.to_string()).json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    let (status, body) = anonymous.json(request).await;
    assert_eq!(status, 200, "{body}");
}

async fn update_mycelium_after_listing(server: &Server, conversation: Uuid) {
    let mut older = mycelium_control::test_support::mcp::tool_definitions();
    let tool = older.as_array_mut().unwrap().iter_mut().find(|tool| tool["name"] == "update_issue").unwrap();
    tool["description"] = json!("Move an issue along.");
    tool["inputSchema"]["properties"].as_object_mut().unwrap().remove("open");

    sqlx::query("insert into tool_lists (hash, definitions) values ('older', $1) on conflict do nothing").bind(older).execute(&server.pool).await.unwrap();
    let held = sqlx::query("update conversation_tool_lists set tool_list = 'older' where conversation_id = $1").bind(conversation).execute(&server.pool).await.unwrap();
    assert_eq!(held.rows_affected(), 1);
}

fn change_note(result: &Value) -> Option<String> {
    result["content"].as_array().unwrap().iter().filter_map(|part| part["text"].as_str()).find(|text| text.starts_with("Mycelium was updated")).map(str::to_string)
}

#[tokio::test]
async fn a_chat_open_across_an_update_is_told_once_what_changed_and_can_use_it() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let issue = open_issue(&server.user, &slop, "Composer has no edge", "").await;
    list_tools(&server, &link.token, conversation).await;
    let before = call_tool(&server, &link.token, conversation, "list_issues", json!({})).await;

    update_mycelium_after_listing(&server, conversation).await;
    list_tools(&server, &link.token, conversation).await;
    let told = call_tool(&server, &link.token, conversation, "list_issues", json!({})).await;
    let closed = call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 1, "open": "false"})).await;

    let note = change_note(&told).expect("a note");
    let changes = note.split_once("\n\n").unwrap().1;
    assert_eq!((change_note(&before), change_note(&closed)), (None, None));
    assert!(changes.starts_with("update_issue\nDescription: Move an issue of this conversation's group along"), "{note}");
    assert!(changes.ends_with("New parameters: {\"open\":{\"description\":\"false closes the issue, true reopens it.\",\"type\":\"boolean\"}}"), "{note}");
    assert_eq!(detail(&server.user, issue["id"].as_str().unwrap()).await["issue"]["open"], json!(false));
}

#[tokio::test]
async fn a_chat_that_never_listed_its_tools_is_not_told_of_changes() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;

    let answer = call_tool(&server, &link.token, conversation, "list_issues", json!({})).await;

    assert_eq!(change_note(&answer), None);
}

#[tokio::test]
async fn a_fork_is_told_what_changed_and_a_fresh_session_is_not() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (mut link, parent) = agent_in(&server, &slop).await;
    link.expect_start_session().await;
    link.start_session(parent, "acp-1").await;
    common::eventually("the session to be recorded", || async { (!server.conversation(parent).await["acp_session_id"].is_null()).then_some(()) }).await;
    list_tools(&server, &link.token, parent).await;
    update_mycelium_after_listing(&server, parent).await;

    let (status, fork) = server.user.json(server.user.post(&format!("/api/v1/conversations/{parent}/side")).json(&json!({"kind": "fork"}))).await;
    assert_eq!(status, 201, "{fork}");
    link.expect_start_session().await;
    let forked = call_tool(&server, &link.token, fork["id"].as_str().unwrap().parse().unwrap(), "list_issues", json!({})).await;

    link.send(NodeToControl::SessionFailed { conversation_id: parent, seq: 1, message: "could not resume the session".into() }).await;
    common::eventually("the session to be given up", || async { server.conversation(parent).await["acp_session_id"].is_null().then_some(()) }).await;
    server.user.json(server.user.post(&format!("/api/v1/conversations/{parent}/prompt")).json(&json!({"text": "Carry on"}))).await;
    link.expect_start_session().await;
    list_tools(&server, &link.token, parent).await;
    let fresh = call_tool(&server, &link.token, parent, "list_issues", json!({})).await;

    assert!(change_note(&forked).is_some(), "{forked}");
    assert_eq!(change_note(&fresh), None);
}

#[tokio::test]
async fn an_agent_cannot_change_an_issue_in_a_group_it_cannot_reach() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let home = group(&server.user, "home").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let issue = open_issue(&server.user, &home, "Fix the boiler", "").await;

    let refused = call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 1, "remove_labels": ["UX"], "open": false})).await;

    let shown = detail(&server.user, issue["id"].as_str().unwrap()).await;
    assert_eq!((refused["isError"].clone(), text(&refused)), (json!(true), "This group has no issue #1. List them with list_issues.".to_string()));
    assert_eq!((shown["issue"]["labels"].clone(), shown["issue"]["open"].clone(), shown["entries"].clone()), (json!(["UX"]), json!(true), json!([])));
}

#[tokio::test]
async fn an_agent_sees_only_its_own_groups_issues() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let home = group(&server.user, "home").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    open_issue(&server.user, &home, "Fix the boiler", "").await;

    let read = call_tool(&server, &link.token, conversation, "read_issue", json!({"number": 1})).await;
    let commented = call_tool(&server, &link.token, conversation, "comment_on_issue", json!({"number": 1, "body": "On it."})).await;

    assert_eq!((read["isError"].clone(), commented["isError"].clone()), (json!(true), json!(true)));
    assert_eq!(text(&read), "This group has no issue #1. List them with list_issues.");
}

#[tokio::test]
async fn a_conversation_outside_any_group_is_told_issues_belong_to_a_group() {
    let server = Server::start().await;
    let link = server.online_node("atlas").await;
    let conversation = server.create_conversation(link.id, None).await.id;

    let listed = call_tool(&server, &link.token, conversation, "list_issues", json!({})).await;

    assert_eq!((listed["isError"].clone(), text(&listed)), (json!(true), "This conversation is in no group, and issues belong to a group. Nothing was done.".to_string()));
}

#[tokio::test]
async fn an_agent_looks_at_an_image_from_the_issue_and_nothing_else() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let png = b"\x89PNG\r\n\x1a\nnot really a picture".to_vec();
    let (status, uploaded) = server.user.json(server.user.post("/api/v1/group-issues/images?name=phone.png").header("content-type", "image/png").body(png.clone())).await;
    assert_eq!(status, 201, "{uploaded}");
    let link_text = format!("/api/v1/attachments/{}", uploaded["sha256"].as_str().unwrap());
    open_issue(&server.user, &slop, "Chips on the phone", &format!("See ![phone.png]({link_text})")).await;
    let (_, other) = server.user.json(server.user.post("/api/v1/group-issues/images?name=other.png").header("content-type", "image/png").body(b"\x89PNG\r\n\x1a\nanother".to_vec())).await;

    let shown = call_tool(&server, &link.token, conversation, "read_issue_image", json!({"number": 1, "image": link_text})).await;
    let refused = call_tool(&server, &link.token, conversation, "read_issue_image", json!({"number": 1, "image": format!("/api/v1/attachments/{}", other["sha256"].as_str().unwrap())})).await;

    assert_eq!((shown["content"][0]["type"].clone(), shown["content"][0]["mimeType"].clone()), (json!("image"), json!("image/png")));
    assert_eq!(refused["isError"], json!(true));
}

#[tokio::test]
async fn any_file_uploads_for_issues_with_its_name_type_and_size() {
    let server = Server::start().await;

    let (status, uploaded) = server.user.json(server.user.post("/api/v1/group-issues/images?name=device-report.pdf").header("content-type", "application/pdf").body("%PDF-1.7 report")).await;

    assert_eq!(status, 201, "{uploaded}");
    assert_eq!((uploaded["name"].clone(), uploaded["media_type"].clone(), uploaded["size"].clone()), (json!("device-report.pdf"), json!("application/pdf"), json!(15)));
}

#[tokio::test]
async fn reading_an_issue_clears_its_unread_mark() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let issue = open_issue(&server.user, &slop, "Composer has no edge", "").await;
    let id = issue["id"].as_str().unwrap();
    assert_eq!(issue["unread"], json!(false));

    call_tool(&server, &link.token, conversation, "comment_on_issue", json!({"number": 1, "body": "Done."})).await;
    let before = detail(&server.user, id).await["issue"]["unread"].clone();
    let (_, read) = server.user.json(server.user.post(&format!("/api/v1/group-issues/{id}/read"))).await;

    assert_eq!((before, read["unread"].clone()), (json!(true), json!(false)));
}

#[tokio::test]
async fn opening_an_issue_and_commenting_tell_the_groups_assistants() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (provider, _) = assistants::chat_provider(&server).await;
    let assistant = assistants::create(&server.user, json!({"name": "Project Manager", "group_id": slop})).await;
    let chat = assistants::prompt_on(&server.user, assistant["id"].as_str().unwrap(), "Hello", assistants::llama(&provider)).await;
    let chat_id: Uuid = chat["id"].as_str().unwrap().parse().unwrap();
    assistants::finished_turns(&server, chat["id"].as_str().unwrap(), 1).await;

    let issue = open_issue(&server.user, &slop, "Composer has no edge", "").await;
    common::eventually("the assistant to hear about the new issue", || async { server.events(chat_id).await.iter().any(|event| event.to_string().contains("opened issue #1")).then_some(()) }).await;
    server.user.json(server.user.post(&format!("/api/v1/group-issues/{}/comments", issue["id"].as_str().unwrap())).json(&json!({"body": "Check the 360 too."}))).await;

    common::eventually("the assistant to hear about the comment", || async { server.events(chat_id).await.iter().any(|event| event.to_string().contains("commented on issue #1")).then_some(()) }).await;
}

#[tokio::test]
async fn an_agent_comment_does_not_notify_the_assistants() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (provider, _) = assistants::chat_provider(&server).await;
    let assistant = assistants::create(&server.user, json!({"name": "Project Manager", "group_id": slop})).await;
    let chat = assistants::prompt_on(&server.user, assistant["id"].as_str().unwrap(), "Hello", assistants::llama(&provider)).await;
    let chat_id: Uuid = chat["id"].as_str().unwrap().parse().unwrap();
    assistants::finished_turns(&server, chat["id"].as_str().unwrap(), 1).await;
    let (link, conversation) = agent_in(&server, &slop).await;
    open_issue(&server.user, &slop, "Composer has no edge", "").await;
    common::eventually("the assistant to hear about the new issue", || async { server.events(chat_id).await.iter().any(|event| event.to_string().contains("opened issue #1")).then_some(()) }).await;

    call_tool(&server, &link.token, conversation, "comment_on_issue", json!({"number": 1, "body": "On it."})).await;
    let (_, again) = server.user.json(server.user.post("/api/v1/group-issues").json(&json!({"group_id": slop, "title": "Second"}))).await;
    common::eventually("the assistant to hear about the second issue", || async { server.events(chat_id).await.iter().any(|event| event.to_string().contains("opened issue #2")).then_some(()) }).await;

    assert_eq!(again["number"], json!(2));
    assert!(!server.events(chat_id).await.iter().any(|event| event.to_string().contains("commented on issue #1")));
}

#[tokio::test]
async fn a_draft_issue_is_kept_until_the_issue_is_opened() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;

    let (empty, none) = server.user.json(server.user.get("/api/v1/group-issue-draft")).await;
    let saved = server.user.put("/api/v1/group-issue-draft").json(&json!({"group_id": slop, "title": "Chips clip", "body": "On the 360 the chips clip.", "labels": ["UX"]})).send().await.unwrap().status();
    let (_, kept) = server.user.json(server.user.get("/api/v1/group-issue-draft")).await;
    open_issue(&server.user, &slop, "Chips clip", "On the 360 the chips clip.").await;
    let (_, after) = server.user.json(server.user.get("/api/v1/group-issue-draft")).await;

    assert_eq!((empty, none["title"].clone(), saved.as_u16()), (200, json!(""), 204));
    assert_eq!((kept["group_id"].clone(), kept["title"].clone(), kept["body"].clone(), kept["labels"].clone()), (json!(slop), json!("Chips clip"), json!("On the 360 the chips clip."), json!(["UX"])));
    assert_eq!(after["title"], json!(""));
}

#[tokio::test]
async fn a_discarded_draft_issue_is_gone_and_another_person_never_sees_it() {
    let server = Server::start().await;
    let other = server.second_user("alex@example.org").await;
    server.user.put("/api/v1/group-issue-draft").json(&json!({"title": "Half written"})).send().await.unwrap();

    let (_, theirs) = other.json(other.get("/api/v1/group-issue-draft")).await;
    let discarded = server.user.delete("/api/v1/group-issue-draft").send().await.unwrap().status();
    let (_, mine) = server.user.json(server.user.get("/api/v1/group-issue-draft")).await;

    assert_eq!((theirs["title"].clone(), discarded.as_u16(), mine["title"].clone()), (json!(""), 204, json!("")));
}

#[tokio::test]
async fn pinning_an_issue_keeps_its_unread_state_and_unpinning_clears_the_pin() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let issue = open_issue(&server.user, &slop, "Composer has no edge", "").await;
    let id = issue["id"].as_str().unwrap();

    let (status, pinned) = server.user.json(server.user.patch(&format!("/api/v1/group-issues/{id}")).json(&json!({"pinned": true}))).await;
    let (_, unpinned) = server.user.json(server.user.patch(&format!("/api/v1/group-issues/{id}")).json(&json!({"pinned": false}))).await;

    assert_eq!((status, pinned["pinned_at"].is_string(), pinned["unread"].clone(), unpinned["pinned_at"].clone()), (200, true, json!(false), Value::Null));
}

async fn types_of(client: &Client, group: &str) -> Vec<Value> {
    let (status, types) = client.json(client.get(&format!("/api/v1/group-issue-types?group_id={group}"))).await;
    assert_eq!(status, 200, "{types}");

    types.as_array().unwrap().clone()
}

fn type_named<'a>(types: &'a [Value], name: &str) -> &'a str {
    types.iter().find(|found| found["name"] == name).unwrap()["id"].as_str().unwrap()
}

async fn link(client: &Client, id: &str, relation: &str, other: &str) -> (u16, Value) {
    client.json(client.post(&format!("/api/v1/group-issues/{id}/links")).json(&json!({"relation": relation, "issue_id": other}))).await
}

#[tokio::test]
async fn a_new_group_starts_with_bug_feature_and_task_and_an_issue_without_a_type_is_a_task() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;

    let types = types_of(&server.user, &slop).await;
    let issue = open_issue(&server.user, &slop, "Composer has no edge", "").await;

    let names: Vec<&str> = types.iter().map(|found| found["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Bug", "Feature", "Task"]);
    assert_eq!(issue["type_id"].as_str(), Some(type_named(&types, "Task")));
}

#[tokio::test]
async fn an_issue_opens_with_the_chosen_type_and_a_type_change_shows_in_the_timeline() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let types = types_of(&server.user, &slop).await;
    let (status, issue) = server.user.json(server.user.post("/api/v1/group-issues").json(&json!({"group_id": slop, "title": "Chips clip", "type_id": type_named(&types, "Bug")}))).await;
    let id = issue["id"].as_str().unwrap();

    server.user.json(server.user.patch(&format!("/api/v1/group-issues/{id}")).json(&json!({"type_id": type_named(&types, "Feature")}))).await;
    let shown = detail(&server.user, id).await;

    assert_eq!((status, issue["type_id"].as_str()), (201, Some(type_named(&types, "Bug"))));
    assert_eq!((shown["entries"][0]["kind"].clone(), shown["entries"][0]["from"].clone(), shown["entries"][0]["to"].clone()), (json!("type"), json!("Bug"), json!("Feature")));
}

#[tokio::test]
async fn a_type_from_another_group_is_refused() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let home = group(&server.user, "home").await;
    let elsewhere = types_of(&server.user, &home).await;

    let (status, refused) = server.user.json(server.user.post("/api/v1/group-issues").json(&json!({"group_id": slop, "title": "Chips clip", "type_id": type_named(&elsewhere, "Bug")}))).await;

    assert_eq!((status, refused["message"].clone()), (400, json!("Choose a type from the issue's group.")));
}

#[tokio::test]
async fn the_person_adds_renames_recolours_and_reorders_types() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;

    let (created, chore) = server.user.json(server.user.post("/api/v1/group-issue-types").json(&json!({"group_id": slop, "name": "Chore", "colour": "green"}))).await;
    let (duplicate, _) = server.user.json(server.user.post("/api/v1/group-issue-types").json(&json!({"group_id": slop, "name": "bug", "colour": "amber"}))).await;
    let (_, renamed) = server.user.json(server.user.patch(&format!("/api/v1/group-issue-types/{}", chore["id"].as_str().unwrap())).json(&json!({"name": "Upkeep", "colour": "amber"}))).await;
    let types = types_of(&server.user, &slop).await;
    let reversed: Vec<&str> = types.iter().rev().map(|found| found["id"].as_str().unwrap()).collect();
    let (ordered, _) = server.user.json(server.user.put("/api/v1/group-issue-types/order").json(&json!({"group_id": slop, "ids": reversed}))).await;
    let after: Vec<String> = types_of(&server.user, &slop).await.iter().map(|found| format!("{} {}", found["name"].as_str().unwrap(), found["colour"].as_str().unwrap())).collect();

    assert_eq!((created, duplicate, renamed["name"].clone(), ordered), (201, 409, json!("Upkeep"), 200));
    assert_eq!(after, ["Upkeep amber", "Task blue", "Feature violet", "Bug rose"]);
}

#[tokio::test]
async fn deleting_a_type_asks_where_its_issues_go_then_moves_them() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let types = types_of(&server.user, &slop).await;
    let bug = type_named(&types, "Bug");
    let task = type_named(&types, "Task");
    let (_, issue) = server.user.json(server.user.post("/api/v1/group-issues").json(&json!({"group_id": slop, "title": "Chips clip", "type_id": bug}))).await;

    let (asked, question) = server.user.json(server.user.delete(&format!("/api/v1/group-issue-types/{bug}"))).await;
    let moved = server.user.delete(&format!("/api/v1/group-issue-types/{bug}?move_to={task}")).send().await.unwrap().status();
    let shown = detail(&server.user, issue["id"].as_str().unwrap()).await;
    let left: Vec<String> = types_of(&server.user, &slop).await.iter().map(|found| found["name"].as_str().unwrap().to_string()).collect();

    assert_eq!((asked, question["message"].clone(), moved.as_u16()), (400, json!("Choose the type its issues move to."), 204));
    assert_eq!((shown["issue"]["type_id"].as_str(), left), (Some(task), vec!["Feature".to_string(), "Task".to_string()]));
}

#[tokio::test]
async fn sub_issues_count_toward_their_parents_progress() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let parent = open_issue(&server.user, &slop, "Issue dependencies", "").await;
    let first = open_issue(&server.user, &slop, "Blocked by and Blocks", "").await;
    let second = open_issue(&server.user, &slop, "Sub-issues with progress", "").await;
    let parent_id = parent["id"].as_str().unwrap();

    let (added, _) = link(&server.user, parent_id, "sub_issue", first["id"].as_str().unwrap()).await;
    link(&server.user, second["id"].as_str().unwrap(), "parent", parent_id).await;
    server.user.json(server.user.patch(&format!("/api/v1/group-issues/{}", first["id"].as_str().unwrap())).json(&json!({"open": false}))).await;
    let shown = detail(&server.user, parent_id).await;
    let child = detail(&server.user, second["id"].as_str().unwrap()).await;

    assert_eq!((added, shown["issue"]["sub_issues"].clone(), shown["issue"]["sub_issues_done"].clone()), (200, json!(2), json!(1)));
    assert_eq!((child["issue"]["parent"]["number"].clone(), child["entries"][0]["kind"].clone(), child["entries"][0]["to"].clone()), (json!(1), json!("parent"), json!("#1 Issue dependencies")));
}

#[tokio::test]
async fn an_issue_cannot_become_the_parent_of_its_own_ancestor() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let top = open_issue(&server.user, &slop, "Top", "").await;
    let middle = open_issue(&server.user, &slop, "Middle", "").await;
    link(&server.user, top["id"].as_str().unwrap(), "sub_issue", middle["id"].as_str().unwrap()).await;

    let (status, refused) = link(&server.user, middle["id"].as_str().unwrap(), "sub_issue", top["id"].as_str().unwrap()).await;

    assert_eq!((status, refused["error"].clone()), (400, json!("parent_loop")));
}

#[tokio::test]
async fn blocked_by_and_blocks_link_issues_across_groups_until_unlinked() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let home = group(&server.user, "home").await;
    let blocked = open_issue(&server.user, &slop, "Native apps sign in", "").await;
    let blocker = open_issue(&server.user, &home, "Shared sign-in", "").await;
    let blocked_id = blocked["id"].as_str().unwrap();
    let blocker_id = blocker["id"].as_str().unwrap();

    let (status, linked) = link(&server.user, blocked_id, "blocked_by", blocker_id).await;
    let (looped, _) = link(&server.user, blocked_id, "blocks", blocker_id).await;
    let other_side = detail(&server.user, blocker_id).await;
    let (removed, unlinked) = server.user.json(server.user.delete(&format!("/api/v1/group-issues/{blocked_id}/links/blocked_by/{blocker_id}"))).await;

    assert_eq!((status, linked["blocked_by"][0]["title"].clone(), linked["blocked_by"][0]["open"].clone(), looped), (200, json!("Shared sign-in"), json!(true), 400));
    assert_eq!((other_side["issue"]["blocks"][0]["id"].clone(), other_side["entries"][0]["kind"].clone()), (json!(blocked_id), json!("blocks")));
    assert_eq!((removed, unlinked["blocked_by"].clone()), (200, json!([])));
}

#[tokio::test]
async fn the_person_marks_several_issues_read_at_once() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let first = open_issue(&server.user, &slop, "First", "").await;
    let second = open_issue(&server.user, &slop, "Second", "").await;
    let untouched = open_issue(&server.user, &slop, "Third", "").await;
    call_tool(&server, &link.token, conversation, "comment_on_issue", json!({"number": 1, "body": "Done."})).await;
    call_tool(&server, &link.token, conversation, "comment_on_issue", json!({"number": 2, "body": "Done."})).await;
    call_tool(&server, &link.token, conversation, "comment_on_issue", json!({"number": 3, "body": "Done."})).await;

    let (status, marked) = server.user.json(server.user.post("/api/v1/group-issues/read").json(&json!({"ids": [first["id"], second["id"]]}))).await;
    let still = detail(&server.user, untouched["id"].as_str().unwrap()).await["issue"]["unread"].clone();

    let unread: Vec<Value> = marked.as_array().unwrap().iter().map(|issue| issue["unread"].clone()).collect();
    assert_eq!((status, unread, still), (200, vec![json!(false), json!(false)], json!(true)));
}

#[tokio::test]
async fn an_agent_creates_an_issue_and_list_issues_shows_it_with_that_author() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    open_issue(&server.user, &slop, "Issue dependencies", "").await;

    let created = call_tool(&server, &link.token, conversation, "create_issue", json!({"title": "Agents can open issues", "description": "Opened from a **conversation**.", "type": "feature", "labels": ["Agents"], "parent": 1, "status": "building", "owner": "this"})).await;
    let listed = text(&call_tool(&server, &link.token, conversation, "list_issues", json!({})).await);
    let (_, issues) = server.user.json(server.user.get(&format!("/api/v1/group-issues?group_id={slop}"))).await;
    let opened = issues.as_array().unwrap().iter().find(|issue| issue["number"] == 2).unwrap().clone();
    let types = types_of(&server.user, &slop).await;

    assert_eq!((created["isError"].clone(), text(&created)), (json!(false), "Opened issue #2 \"Agents can open issues\". Its number is 2.".to_string()));
    assert!(listed.contains("#2 in slop · Feature · open · status building") && listed.contains("opened by Claude Code") && listed.contains("sub-issue of #1"), "{listed}");
    assert_eq!((opened["author"].clone(), opened["author_conversation_id"].clone(), opened["owner_conversation_id"].clone(), opened["unread"].clone()), (json!("Claude Code"), json!(conversation), json!(conversation), json!(true)));
    assert_eq!((opened["type_id"].as_str(), opened["labels"].clone(), opened["body"].clone(), opened["parent"]["number"].clone()), (Some(type_named(&types, "Feature")), json!(["Agents"]), json!("Opened from a **conversation**."), json!(1)));
}

#[tokio::test]
async fn an_agent_opens_issues_only_in_its_own_or_a_connected_group() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let home = group(&server.user, "home").await;
    let platform = group(&server.user, "platform").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    server.user.json(server.user.post("/api/v1/group-connections").json(&json!({"source_group_id": slop, "target_group_id": platform}))).await;

    let refused = call_tool(&server, &link.token, conversation, "create_issue", json!({"title": "Fix the boiler", "description": "", "group": "home"})).await;
    let opened = call_tool(&server, &link.token, conversation, "create_issue", json!({"title": "Shared sign-in", "description": "", "group": "platform"})).await;
    let (_, in_home) = server.user.json(server.user.get(&format!("/api/v1/group-issues?group_id={home}"))).await;
    let (_, in_platform) = server.user.json(server.user.get(&format!("/api/v1/group-issues?group_id={platform}"))).await;

    assert_eq!((refused["isError"].clone(), text(&refused)), (json!(true), "Nothing was opened. slop is not connected to home. Ask the person to connect them in Settings, Agent connections.".to_string()));
    assert_eq!((opened["isError"].clone(), in_home, in_platform[0]["title"].clone()), (json!(false), json!([]), json!("Shared sign-in")));
}

#[tokio::test]
async fn an_agent_sets_the_type_parent_and_blockers_of_an_issue() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    open_issue(&server.user, &slop, "Parent", "").await;
    open_issue(&server.user, &slop, "Blocker", "").await;
    let issue = open_issue(&server.user, &slop, "Child", "").await;

    let moved = call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 3, "type": "Bug", "parent": 1, "blocked_by": [2]})).await;
    let unknown = call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 3, "type": "Epic"})).await;
    let shown = detail(&server.user, issue["id"].as_str().unwrap()).await;
    let types = types_of(&server.user, &slop).await;

    assert_eq!((moved["isError"].clone(), text(&moved)), (json!(false), "Changed type Bug, parent, blocked by #2 on #3.".to_string()));
    assert_eq!((unknown["isError"].clone(), text(&unknown)), (json!(true), "Nothing was changed. slop has no type called Epic. Its types are Bug, Feature, Task.".to_string()));
    assert_eq!((shown["issue"]["type_id"].as_str(), shown["issue"]["parent"]["number"].clone(), shown["issue"]["blocked_by"][0]["number"].clone()), (Some(type_named(&types, "Bug")), json!(1), json!(2)));
}

#[tokio::test]
async fn an_agent_removes_blockers_in_both_directions() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let before = open_issue(&server.user, &slop, "Sign in", "").await;
    let middle = open_issue(&server.user, &slop, "Accounts", "").await;
    let after = open_issue(&server.user, &slop, "Usage", "").await;
    call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 2, "blocked_by": [1], "blocks": [3]})).await;

    let removed = call_tool(&server, &link.token, conversation, "update_issue", json!({"number": 2, "remove_blocked_by": [1], "remove_blocks": [3]})).await;

    let shown = detail(&server.user, middle["id"].as_str().unwrap()).await;
    let blocker = detail(&server.user, before["id"].as_str().unwrap()).await;
    let blocked = detail(&server.user, after["id"].as_str().unwrap()).await;
    let last = |shown: &Value| {
        let entry = shown["entries"].as_array().unwrap().last().unwrap().clone();

        (entry["kind"].clone(), entry["removed"].clone(), entry["author_conversation_id"].clone())
    };
    assert_eq!((removed["isError"].clone(), text(&removed)), (json!(false), "Changed no longer blocked by #1, no longer blocks #3 on #2.".to_string()));
    assert_eq!((shown["issue"]["blocked_by"].clone(), shown["issue"]["blocks"].clone()), (json!([]), json!([])));
    assert_eq!(last(&shown), (json!("blocks"), json!(["#3 Usage"]), json!(conversation)));
    assert_eq!(last(&blocker), (json!("blocks"), json!(["#2 Accounts"]), json!(conversation)));
    assert_eq!(last(&blocked), (json!("blocked_by"), json!(["#2 Accounts"]), json!(conversation)));
}

async fn replying(server: &Server, id: &str) -> Vec<String> {
    let shown = detail(&server.user, id).await;

    shown["replying"].as_array().unwrap().iter().map(|replier| replier["conversation_id"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn each_agent_reading_an_issue_that_awaits_a_reply_shows_as_replying_until_it_comments_or_its_turn_ends() {
    let server = crate::watches::fast().await;
    let slop = group(&server.user, "slop").await;
    let mut link = server.online_node("atlas").await;
    claim_work(&server, &slop).await;
    let first = crate::watches::begun(&server, &mut link, "Answer the issue").await;
    let second = crate::watches::begun(&server, &mut link, "Answer it too").await;
    let issue = open_issue(&server.user, &slop, "Composer has no edge", "").await;
    let id = issue["id"].as_str().unwrap();
    server.user.json(server.user.post(&format!("/api/v1/group-issues/{id}/comments")).json(&json!({"body": "Check the 360 too."}))).await;
    let mut stream = server.user.stream().await;

    call_tool(&server, &link.token, first, "read_issue", json!({"number": 1})).await;
    let streamed = stream.until(|message| match message {
        mycelium_proto::stream::StreamMessage::IssueReplying { issue_id, replying } if issue_id.to_string() == id => Some(replying),
        _ => None,
    }).await;
    call_tool(&server, &link.token, second, "read_issue", json!({"number": 1})).await;
    let both = replying(&server, id).await;

    call_tool(&server, &link.token, first, "comment_on_issue", json!({"number": 1, "body": "The 360 is fine."})).await;
    let after_comment = replying(&server, id).await;

    crate::watches::end_turn(&mut link, second, 1).await;
    let after_turn = replying(&server, id).await;
    let kinds: Vec<String> = detail(&server.user, id).await["entries"].as_array().unwrap().iter().map(|entry| entry["kind"].as_str().unwrap().to_string()).collect();

    assert_eq!(streamed.iter().map(|replier| replier.conversation_id).collect::<Vec<_>>(), [first]);
    let mut expected = vec![first.to_string(), second.to_string()];
    expected.sort();
    assert_eq!(both, expected);
    assert_eq!(after_comment, [second.to_string()]);
    assert!(after_turn.is_empty(), "{after_turn:?}");
    assert_eq!(kinds, ["comment", "comment"]);
}

#[tokio::test]
async fn an_agent_reading_an_issue_whose_last_comment_is_its_own_is_not_replying() {
    let server = crate::watches::fast().await;
    let slop = group(&server.user, "slop").await;
    let mut link = server.online_node("atlas").await;
    claim_work(&server, &slop).await;
    let agent = crate::watches::begun(&server, &mut link, "Sweep the issues").await;
    let issue = open_issue(&server.user, &slop, "Composer has no edge", "").await;
    let id = issue["id"].as_str().unwrap();
    server.user.json(server.user.post(&format!("/api/v1/group-issues/{id}/comments")).json(&json!({"body": "Check the 360 too."}))).await;
    call_tool(&server, &link.token, agent, "comment_on_issue", json!({"number": 1, "body": "The 360 is fine."})).await;

    call_tool(&server, &link.token, agent, "read_issue", json!({"number": 1})).await;

    assert!(replying(&server, id).await.is_empty());
}
