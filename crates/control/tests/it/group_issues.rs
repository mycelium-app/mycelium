use crate::assistants;
use crate::common::{self, Client, NodeLink, Server, call_tool};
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

async fn agent_in(server: &Server, group: &str) -> (NodeLink, Uuid) {
    let link = server.online_node("atlas").await;
    let conversation = server.create_conversation(link.id, None).await.id;
    let (status, claimed) = server.user.json(server.user.post(&format!("/api/v1/groups/{group}/folders")).json(&json!({"prefix": "/work"}))).await;
    assert_eq!(status, 201, "{claimed}");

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
async fn agents_have_no_tools_to_create_edit_close_or_delete_issues() {
    let server = Server::start().await;
    let slop = group(&server.user, "slop").await;
    let (link, conversation) = agent_in(&server, &slop).await;
    let listed = server.agent_mcp(&link.token, conversation, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await;
    let names: Vec<String> = listed["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap().to_string()).filter(|name| name.contains("issue")).collect();

    assert_eq!(names, ["list_issues", "read_issue", "read_issue_image", "comment_on_issue", "update_issue"]);

    let schema = listed["result"]["tools"].as_array().unwrap().iter().find(|tool| tool["name"] == "update_issue").unwrap()["inputSchema"]["properties"].clone();
    assert!(schema.get("open").is_none() && schema.get("title").is_none() && schema.get("remove_labels").is_none(), "{schema}");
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
async fn only_images_upload_for_issues() {
    let server = Server::start().await;

    let (status, refused) = server.user.json(server.user.post("/api/v1/group-issues/images?name=notes.txt").header("content-type", "text/plain").body("hello")).await;

    assert_eq!((status, refused["message"].clone()), (400, json!("Choose a PNG, JPEG, GIF or WebP image.")));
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
