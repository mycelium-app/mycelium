use crate::common::{Client, NodeLink, Server, call_tool};
use mycelium_proto::link::{ControlToNode, GitCommand, NodeToControl};
use serde_json::{Value, json};
use uuid::Uuid;

async fn call_raw_with(anonymous: &Client, token: &str, conversation: Option<Uuid>, arguments: Value) -> Value {
    let mut request = anonymous.post("/api/v1/mcp").header("authorization", format!("Bearer {token}")).json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "walkthrough", "arguments": arguments}}));

    if let Some(conversation) = conversation {
        request = request.header("x-mycelium-conversation", conversation.to_string());
    }

    let (status, body) = anonymous.json(request).await;
    assert_eq!(status, 200, "{body}");

    body["result"].clone()
}

async fn call_raw(server: &Server, token: &str, conversation: Option<Uuid>, arguments: Value) -> Value {
    call_raw_with(&server.anonymous(), token, conversation, arguments).await
}

fn diff_echoing(arguments: &Value) -> String {
    let mut diff = String::new();

    for step in arguments["steps"].as_array().unwrap() {
        for file in step["files"].as_array().into_iter().flatten() {
            let text = file["diff"].as_str().map(str::to_string).unwrap_or_else(|| file["hunks"].as_array().map(|hunks| hunks.iter().map(|hunk| hunk.as_str().unwrap()).collect::<Vec<_>>().join("\n")).unwrap_or_default());
            let path = file["path"].as_str().unwrap();

            if !diff.contains(&format!("diff --git a/{path} ")) {
                diff += &format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n{text}\n");
            }
        }
    }

    diff
}

async fn call_with_diff(server: &Server, link: &mut NodeLink, conversation: Option<Uuid>, arguments: Value, diff: &str) -> Value {
    let anonymous = server.anonymous();
    let token = link.token.clone();
    let asking = tokio::spawn(async move { call_raw_with(&anonymous, &token, conversation, arguments).await });

    loop {
        if let ControlToNode::Git { request_id, command, .. } = link.next().await {
            assert!(matches!(command, GitCommand::ScopeDiff { .. }), "{command:?}");
            link.send(NodeToControl::GitResult { request_id, ok: true, output: json!({"diff": diff, "truncated": false}), error: None }).await;

            break;
        }
    }

    asking.await.unwrap()
}

async fn call(server: &Server, link: &mut NodeLink, conversation: Option<Uuid>, arguments: Value) -> Value {
    let diff = diff_echoing(&arguments);

    call_with_diff(server, link, conversation, arguments, &diff).await
}

async fn latest(server: &Server, conversation: Uuid) -> Value {
    let (status, body) = server.user.json(server.user.get(&format!("/api/v1/conversations/{conversation}/walkthrough"))).await;
    assert_eq!(status, 200, "{body}");

    body
}

fn steps() -> Value {
    json!({"steps": [
        {"title": "Add the shared strings file", "explanation": "New file.", "files": [{"path": "src/strings.ts", "diff": "+export const strings = {}"}]},
        {"title": "Restore reads its copy from strings", "key": true, "explanation": "The change itself.", "files": [{"path": "src/Screen.tsx", "hunks": ["-const title = \"Restore\"", "+const title = strings.title"]}]},
    ]})
}

#[tokio::test]
async fn the_walkthrough_tool_is_listed_with_a_description_that_says_when_to_use_it() {
    let server = Server::start().await;
    let (_, token) = server.join("node", "laptop").await;
    let anonymous = server.anonymous();

    let (_, tools) = anonymous.json(anonymous.post("/api/v1/mcp").header("authorization", format!("Bearer {token}")).json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))).await;

    let tool = tools["result"]["tools"].as_array().unwrap().iter().find(|tool| tool["name"] == "walkthrough").unwrap().clone();
    assert!(tool["description"].as_str().unwrap().contains("when the person asks for one"));
}

#[tokio::test]
async fn a_walkthrough_is_stored_for_the_conversation_with_steps_in_order_and_the_key_step_marked() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;

    let result = call(&server, &mut link, Some(conversation.id), steps()).await;

    assert_eq!(result["isError"], false, "{result}");
    let stored = latest(&server, conversation.id).await;
    let titles: Vec<&str> = stored["steps"].as_array().unwrap().iter().map(|step| step["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Add the shared strings file", "Restore reads its copy from strings"]);
    assert_eq!((stored["steps"][0]["key"].clone(), stored["steps"][1]["key"].clone()), (json!(false), json!(true)));
    assert_eq!(stored["steps"][0]["files"][0], json!({"path": "src/strings.ts", "diff": "@@ -1 +1 @@\n+export const strings = {}", "unchanged": false}));
}

#[tokio::test]
async fn hunks_are_joined_into_the_files_diff() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;

    call(&server, &mut link, Some(conversation.id), steps()).await;

    let stored = latest(&server, conversation.id).await;
    assert_eq!(stored["steps"][1]["files"][0]["diff"], "@@ -1 +1 @@\n-const title = \"Restore\"\n+const title = strings.title");
}

#[tokio::test]
async fn a_later_walkthrough_replaces_the_earlier_one_and_the_earlier_one_is_kept() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    call(&server, &mut link, Some(conversation.id), steps()).await;

    call(&server, &mut link, Some(conversation.id), json!({"steps": [{"title": "Only step", "files": [{"path": "a.rs", "diff": "+a"}]}]})).await;

    let stored = latest(&server, conversation.id).await;
    assert_eq!(stored["steps"].as_array().unwrap().len(), 1);
    let kept = sqlx::query_scalar::<_, i64>("select count(*) from walkthroughs where conversation_id = $1").bind(conversation.id).fetch_one(&server.pool).await.unwrap();
    assert_eq!(kept, 2);
}

#[tokio::test]
async fn a_conversation_without_a_walkthrough_has_none() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;

    assert_eq!(latest(&server, conversation.id).await, Value::Null);
}

#[tokio::test]
async fn a_walkthrough_without_steps_is_refused_with_how_to_fix_it() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;

    let result = call_raw(&server, &link.token, Some(conversation.id), json!({"steps": []})).await;

    assert_eq!(result["isError"], true);
    assert!(result["content"][0]["text"].as_str().unwrap().contains("Give the walkthrough's steps"));
    assert_eq!(latest(&server, conversation.id).await, Value::Null);
}

#[tokio::test]
async fn a_step_without_a_title_is_refused_and_nothing_is_stored() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;

    let untitled = call_raw(&server, &link.token, Some(conversation.id), json!({"steps": [{"explanation": "x"}]})).await;
    assert_eq!(untitled["isError"], true);
    assert!(untitled["content"][0]["text"].as_str().unwrap().contains("Step 1 has no title"));

    assert_eq!(latest(&server, conversation.id).await, Value::Null);
}

#[tokio::test]
async fn sections_and_their_icons_are_stored_on_each_step_and_an_unknown_icon_is_refused() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    let arguments = json!({"steps": [
        {"title": "Retry once", "section": "Retry logic", "icon": "logic", "files": [{"path": "a.rs", "diff": "+a"}]},
        {"title": "Cover it", "section": " Tests ", "icon": "", "files": [{"path": "b.rs", "diff": "+b"}]},
        {"title": "Loose end", "files": [{"path": "c.rs", "diff": "+c"}]},
    ]});

    call(&server, &mut link, Some(conversation.id), arguments).await;
    let refused = call_tool(&server, &link.token, conversation.id, "walkthrough", json!({"steps": [{"title": "Shine", "icon": "sparkles", "files": [{"path": "a.rs"}]}]})).await;

    assert_eq!(refused["content"][0]["text"], "walkthrough did nothing. steps[0].icon must be one of logic, tests, docs, config, ui, data, other.");
    let stored = latest(&server, conversation.id).await;
    assert_eq!((stored["steps"][0]["section"].clone(), stored["steps"][0]["icon"].clone()), (json!("Retry logic"), json!("logic")));
    assert_eq!((stored["steps"][1]["section"].clone(), stored["steps"][1]["icon"].clone()), (json!("Tests"), Value::Null));
    assert_eq!(stored["steps"][2]["section"], Value::Null);
}

#[tokio::test]
async fn the_tool_description_tells_agents_to_group_steps_into_sections_and_mark_one_key_change() {
    let server = Server::start().await;
    let (_, token) = server.join("node", "laptop").await;
    let anonymous = server.anonymous();

    let (_, tools) = anonymous.json(anonymous.post("/api/v1/mcp").header("authorization", format!("Bearer {token}")).json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))).await;

    let tool = tools["result"]["tools"].as_array().unwrap().iter().find(|tool| tool["name"] == "walkthrough").unwrap().clone();
    let description = tool["description"].as_str().unwrap();
    assert!(description.contains("named sections") && description.contains("exactly one step as the key change"));
    assert!(tool["inputSchema"]["properties"]["steps"]["items"]["properties"]["icon"]["enum"].as_array().unwrap().contains(&json!("tests")));
}

async fn stored_id(server: &Server, conversation: Uuid) -> Uuid {
    latest(server, conversation).await["id"].as_str().unwrap().parse().unwrap()
}

#[tokio::test]
async fn a_reviewed_step_is_kept_on_the_walkthrough_and_can_be_cleared() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    call(&server, &mut link, Some(conversation.id), steps()).await;
    let id = stored_id(&server, conversation.id).await;
    assert_eq!(latest(&server, conversation.id).await["reviewed"], json!([]));

    for step in [1, 1, 0] {
        let (status, _) = server.user.json(server.user.put(&format!("/api/v1/walkthroughs/{id}/reviewed/{step}"))).await;
        assert_eq!(status, 200);
    }

    let (status, cleared) = server.user.json(server.user.delete(&format!("/api/v1/walkthroughs/{id}/reviewed/1"))).await;

    assert_eq!((status, cleared["reviewed"].clone()), (200, json!([0])));
    assert_eq!(latest(&server, conversation.id).await["reviewed"], json!([0]));
}

#[tokio::test]
async fn calling_walkthrough_again_starts_every_step_unreviewed() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    call(&server, &mut link, Some(conversation.id), steps()).await;
    let first = stored_id(&server, conversation.id).await;
    server.user.json(server.user.put(&format!("/api/v1/walkthroughs/{first}/reviewed/0"))).await;

    call(&server, &mut link, Some(conversation.id), steps()).await;

    let replaced = latest(&server, conversation.id).await;
    assert_ne!(replaced["id"], json!(first));
    assert_eq!(replaced["reviewed"], json!([]));
}

#[tokio::test]
async fn a_step_the_walkthrough_does_not_have_is_refused_with_the_range_to_choose_from() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    call(&server, &mut link, Some(conversation.id), steps()).await;
    let id = stored_id(&server, conversation.id).await;

    let (status, body) = server.user.json(server.user.put(&format!("/api/v1/walkthroughs/{id}/reviewed/2"))).await;

    assert_eq!(status, 400);
    assert!(body["message"].as_str().unwrap().contains("Choose a step from 0 to 1"), "{body}");
}

#[tokio::test]
async fn only_the_owner_can_review_a_walkthroughs_steps() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    call(&server, &mut link, Some(conversation.id), steps()).await;
    let id = stored_id(&server, conversation.id).await;
    let other = server.second_user("other@example.com").await;

    let (review_status, _) = other.json(other.put(&format!("/api/v1/walkthroughs/{id}/reviewed/0"))).await;
    let (clear_status, _) = other.json(other.delete(&format!("/api/v1/walkthroughs/{id}/reviewed/0"))).await;

    assert_eq!((review_status, clear_status), (404, 404));
}

#[tokio::test]
async fn dismissing_a_walkthrough_hides_it_until_it_is_reopened_and_is_published_each_time() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    call(&server, &mut link, Some(conversation.id), steps()).await;
    let id = stored_id(&server, conversation.id).await;
    assert_eq!(latest(&server, conversation.id).await["dismissed"], false);
    let mut stream = server.user.stream().await;

    let (dismissed_status, _) = server.user.json(server.user.put(&format!("/api/v1/walkthroughs/{id}/dismissal"))).await;
    let dismissed = stream.until(|message| match message {
        mycelium_proto::stream::StreamMessage::Walkthrough(walkthrough) => Some(walkthrough.dismissed),
        _ => None,
    }).await;

    assert_eq!((dismissed_status, dismissed), (204, true));
    assert_eq!(latest(&server, conversation.id).await["dismissed"], true);

    let (reopened_status, _) = server.user.json(server.user.delete(&format!("/api/v1/walkthroughs/{id}/dismissal"))).await;

    assert_eq!(reopened_status, 204);
    assert_eq!(latest(&server, conversation.id).await["dismissed"], false);
}

#[tokio::test]
async fn a_new_walkthrough_is_shown_even_when_the_one_before_was_dismissed() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    call(&server, &mut link, Some(conversation.id), steps()).await;
    let id = stored_id(&server, conversation.id).await;
    server.user.json(server.user.put(&format!("/api/v1/walkthroughs/{id}/dismissal"))).await;

    call(&server, &mut link, Some(conversation.id), steps()).await;

    assert_eq!(latest(&server, conversation.id).await["dismissed"], false);
}

#[tokio::test]
async fn only_the_owner_can_dismiss_a_walkthrough() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    call(&server, &mut link, Some(conversation.id), steps()).await;
    let id = stored_id(&server, conversation.id).await;
    let other = server.second_user("other@example.com").await;

    let (status, _) = other.json(other.put(&format!("/api/v1/walkthroughs/{id}/dismissal"))).await;

    assert_eq!(status, 404);
}

const SCREEN: &str = "diff --git a/src/Screen.tsx b/src/Screen.tsx
--- a/src/Screen.tsx
+++ b/src/Screen.tsx
@@ -1,3 +1,3 @@ import
 import { strings } from './strings'
-const title = \"Restore\"
+const title = strings.title
 export const Screen = 1
@@ -40,2 +40,3 @@ footer
 const footer = 1
+const caption = strings.caption
 export default Screen
diff --git a/src/strings.ts b/src/strings.ts
new file mode 100644
--- /dev/null
+++ b/src/strings.ts
@@ -0,0 +1 @@
+export const strings = {}
";

#[tokio::test]
async fn a_file_given_only_by_path_gets_its_real_hunks_from_the_nodes_diff() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    let arguments = json!({"steps": [{"title": "Everything", "files": [{"path": "src/Screen.tsx"}, {"path": "src/strings.ts"}]}]});

    let result = call_with_diff(&server, &mut link, Some(conversation.id), arguments, SCREEN).await;

    assert_eq!(result["isError"], false, "{result}");
    let files = latest(&server, conversation.id).await["steps"][0]["files"].clone();
    let screen = files[0]["diff"].as_str().unwrap();
    assert!(screen.starts_with("@@ -1,3 +1,3 @@ import\n import { strings }") && screen.contains("+const caption = strings.caption"), "{screen}");
    assert_eq!(files[1]["diff"], "@@ -0,0 +1 @@\n+export const strings = {}");
    assert_eq!(files[0]["unchanged"], false);
}

#[tokio::test]
async fn a_file_split_across_steps_gets_only_the_hunks_each_step_is_about() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    let arguments = json!({"steps": [
        {"title": "Title", "files": [{"path": "src/Screen.tsx", "diff": "-const title = \"Restore\"\n+const title = strings.title"}, {"path": "src/strings.ts"}]},
        {"title": "Footer", "files": [{"path": "src/Screen.tsx", "hunks": ["@@ -40,2 +40,3 @@", "+anything"]}]},
    ]});

    call_with_diff(&server, &mut link, Some(conversation.id), arguments, SCREEN).await;

    let steps = latest(&server, conversation.id).await["steps"].clone();
    let title = steps[0]["files"][0]["diff"].as_str().unwrap();
    let footer = steps[1]["files"][0]["diff"].as_str().unwrap();
    assert!(title.contains("+const title") && !title.contains("caption"), "{title}");
    assert!(footer.starts_with("@@ -40,2 +40,3 @@") && footer.contains("+const caption") && !footer.contains("+const title"), "{footer}");
}

#[tokio::test]
async fn a_file_with_no_change_in_the_scope_is_marked_unchanged_and_carries_no_diff() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    let arguments = json!({"steps": [{"title": "Screen", "files": [{"path": "src/Screen.tsx"}, {"path": "src/strings.ts"}, {"path": "src/untouched.ts", "diff": "+x"}]}]});

    call_with_diff(&server, &mut link, Some(conversation.id), arguments, SCREEN).await;

    let file = latest(&server, conversation.id).await["steps"][0]["files"][2].clone();
    assert_eq!((file["unchanged"].clone(), file["diff"].clone()), (json!(true), json!("")));
}

#[tokio::test]
async fn when_the_node_cannot_give_the_diff_the_walkthrough_is_stored_as_written_with_a_note() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    let anonymous = server.anonymous();
    let token = link.token.clone();
    let id = conversation.id;
    let asking = tokio::spawn(async move { call_raw_with(&anonymous, &token, Some(id), json!({"steps": [{"title": "t", "files": [{"path": "a.rs", "diff": "+a"}]}]})).await });

    loop {
        if let ControlToNode::Git { request_id, .. } = link.next().await {
            link.send(NodeToControl::GitResult { request_id, ok: false, output: json!({}), error: Some("not a repository".into()) }).await;
            break;
        }
    }

    assert_eq!(asking.await.unwrap()["isError"], false);
    let stored = latest(&server, conversation.id).await;
    assert_eq!(stored["steps"][0]["files"][0]["diff"], "+a");
    assert!(stored["note"].as_str().unwrap().contains("could not be read"), "{stored}");
}

#[tokio::test]
async fn a_file_without_a_diff_is_refused_when_the_node_cannot_give_one_either() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    let anonymous = server.anonymous();
    let token = link.token.clone();
    let id = conversation.id;
    let asking = tokio::spawn(async move { call_raw_with(&anonymous, &token, Some(id), json!({"steps": [{"title": "t", "files": [{"path": "a.rs"}]}]})).await });

    loop {
        if let ControlToNode::Git { request_id, .. } = link.next().await {
            link.send(NodeToControl::GitResult { request_id, ok: false, output: json!({}), error: Some("not a repository".into()) }).await;
            break;
        }
    }

    let result = asking.await.unwrap();
    assert_eq!(result["isError"], true);
    assert!(result["content"][0]["text"].as_str().unwrap().contains("a.rs in step 1 has no diff"));
}

#[tokio::test]
async fn the_scope_is_sent_to_the_node_and_kept_with_the_walkthrough() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    let anonymous = server.anonymous();
    let token = link.token.clone();
    let id = conversation.id;
    let asking = tokio::spawn(async move { call_raw_with(&anonymous, &token, Some(id), json!({"scope": "last_commit", "steps": [{"title": "t", "files": [{"path": "src/strings.ts"}]}]})).await });

    let asked = loop {
        if let ControlToNode::Git { request_id, command, .. } = link.next().await {
            link.send(NodeToControl::GitResult { request_id, ok: true, output: json!({"diff": SCREEN.split("diff --git a/src/strings.ts").nth(1).map(|rest| format!("diff --git a/src/strings.ts{rest}")).unwrap(), "truncated": false}), error: None }).await;
            break command;
        }
    };

    asking.await.unwrap();
    assert_eq!(asked, GitCommand::ScopeDiff { scope: "last_commit".into(), revision: None });
    assert_eq!(latest(&server, conversation.id).await["scope"], "last_commit");
}

#[tokio::test]
async fn a_walkthrough_of_a_scope_with_no_changes_is_refused_and_keeps_the_one_before() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    call(&server, &mut link, Some(conversation.id), json!({"steps": [{"title": "Earlier", "files": [{"path": "src/a.ts", "diff": "+a"}]}]})).await;

    let result = call_with_diff(&server, &mut link, Some(conversation.id), json!({"scope": "branch", "steps": [{"title": "Stub", "files": [{"path": "src/a.ts", "diff": "+a"}]}]}), "").await;

    assert_eq!(result["isError"], true);
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("Nothing was stored.") && text.contains("no changes"), "{text}");
    assert_eq!(latest(&server, conversation.id).await["steps"][0]["title"], "Earlier");
}

#[tokio::test]
async fn a_walkthrough_that_leaves_changes_out_is_refused_with_the_uncovered_files_and_hunks() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    let arguments = json!({"steps": [{"title": "Title", "files": [{"path": "src/Screen.tsx", "diff": "-const title = \"Restore\"\n+const title = strings.title"}]}]});

    let result = call_with_diff(&server, &mut link, Some(conversation.id), arguments, SCREEN).await;

    assert_eq!(result["isError"], true);
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("Nothing was stored."), "{text}");
    assert!(text.contains("src/Screen.tsx: @@ -40,2 +40,3 @@ footer") && text.contains("src/strings.ts: @@ -0,0 +1 @@"), "{text}");
    assert!(!text.contains("@@ -1,3 +1,3 @@"), "{text}");
    assert!(text.contains("Add them to a step"), "{text}");
    assert_eq!(latest(&server, conversation.id).await, Value::Null);
}

#[tokio::test]
async fn a_walkthrough_that_covers_every_hunk_is_accepted() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    let arguments = json!({"steps": [
        {"title": "Title", "files": [{"path": "src/Screen.tsx", "diff": "-const title = \"Restore\"\n+const title = strings.title"}]},
        {"title": "The rest", "files": [{"path": "src/Screen.tsx", "diff": "+const caption = strings.caption"}, {"path": "src/strings.ts"}]},
    ]});

    let result = call_with_diff(&server, &mut link, Some(conversation.id), arguments, SCREEN).await;

    assert_eq!(result["isError"], false, "{result}");
}

#[tokio::test]
async fn changes_made_after_the_walkthrough_was_stored_are_served_as_not_covered_yet() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    let arguments = json!({"steps": [{"title": "Everything", "files": [{"path": "src/Screen.tsx"}, {"path": "src/strings.ts"}]}]});
    call_with_diff(&server, &mut link, Some(conversation.id), arguments, SCREEN).await;
    let user = server.user.clone();
    let id = stored_id(&server, conversation.id).await;
    let asking = tokio::spawn(async move { user.json(user.get(&format!("/api/v1/walkthroughs/{id}/uncovered"))).await });
    let later = format!("{SCREEN}diff --git a/src/new.ts b/src/new.ts\nnew file mode 100644\n--- /dev/null\n+++ b/src/new.ts\n@@ -0,0 +1 @@\n+added later\n");

    loop {
        if let ControlToNode::Git { request_id, .. } = link.next().await {
            link.send(NodeToControl::GitResult { request_id, ok: true, output: json!({"diff": later, "truncated": false}), error: None }).await;
            break;
        }
    }

    let (status, body) = asking.await.unwrap();
    assert_eq!(status, 200);
    assert_eq!(body, json!([{"path": "src/new.ts", "diff": "@@ -0,0 +1 @@\n+added later", "unchanged": false}]));
}

#[tokio::test]
async fn the_tool_description_says_every_change_must_be_covered() {
    let server = Server::start().await;
    let (_, token) = server.join("node", "laptop").await;
    let anonymous = server.anonymous();

    let (_, tools) = anonymous.json(anonymous.post("/api/v1/mcp").header("authorization", format!("Bearer {token}")).json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))).await;

    let tool = tools["result"]["tools"].as_array().unwrap().iter().find(|tool| tool["name"] == "walkthrough").unwrap().clone();
    assert!(tool["description"].as_str().unwrap().contains("Every change in the scope must be covered by a step"));
}

async fn walkthrough_with_two_steps(server: &Server) -> (Uuid, Uuid) {
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    call(server, &mut link, Some(conversation.id), steps()).await;

    (conversation.id, stored_id(server, conversation.id).await)
}

#[tokio::test]
async fn an_annotation_on_lines_and_a_free_note_are_kept_on_their_steps_and_listed_in_order() {
    let server = Server::start().await;
    let (_, id) = walkthrough_with_two_steps(&server).await;

    let (annotated_status, annotated) = server.user.json(server.user.post(&format!("/api/v1/walkthroughs/{id}/notes")).json(&json!({"step": 1, "file": "src/Screen.tsx", "line_start": 12, "line_end": 18, "quote": "const title", "comment": "Keep the old copy"}))).await;
    let (note_status, note) = server.user.json(server.user.post(&format!("/api/v1/walkthroughs/{id}/notes")).json(&json!({"step": 0, "comment": "Is this file needed?"}))).await;
    let (_, listed) = server.user.json(server.user.get(&format!("/api/v1/walkthroughs/{id}/notes"))).await;

    assert_eq!((annotated_status, note_status), (201, 201));
    assert_eq!((annotated["file"].clone(), annotated["line_start"].clone(), annotated["line_end"].clone(), annotated["sent"].clone()), (json!("src/Screen.tsx"), json!(12), json!(18), json!(false)));
    assert_eq!(note["file"], Value::Null);
    let comments: Vec<&str> = listed.as_array().unwrap().iter().map(|note| note["comment"].as_str().unwrap()).collect();
    assert_eq!(comments, ["Keep the old copy", "Is this file needed?"]);
}

#[tokio::test]
async fn a_note_for_a_step_that_does_not_exist_or_with_nothing_in_it_is_refused_with_how_to_fix_it() {
    let server = Server::start().await;
    let (_, id) = walkthrough_with_two_steps(&server).await;
    let post = |body: Value| {
        let request = server.user.post(&format!("/api/v1/walkthroughs/{id}/notes")).json(&body);
        server.user.json(request)
    };

    let (far_status, far) = post(json!({"step": 2, "comment": "x"})).await;
    let (empty_status, empty) = post(json!({"step": 0, "comment": "  "})).await;

    assert_eq!((far_status, empty_status), (400, 400));
    assert!(far["message"].as_str().unwrap().contains("Choose a step from 0 to 1"), "{far}");
    assert!(empty["message"].as_str().unwrap().contains("Write a note"), "{empty}");
}

#[tokio::test]
async fn a_note_can_be_removed_and_marking_notes_sent_leaves_them_listed_as_sent() {
    let server = Server::start().await;
    let (_, id) = walkthrough_with_two_steps(&server).await;
    let (_, first) = server.user.json(server.user.post(&format!("/api/v1/walkthroughs/{id}/notes")).json(&json!({"step": 0, "comment": "one"}))).await;
    server.user.json(server.user.post(&format!("/api/v1/walkthroughs/{id}/notes")).json(&json!({"step": 1, "comment": "two"}))).await;
    let note_id = first["id"].as_str().unwrap();

    let (removed, _) = server.user.json(server.user.delete(&format!("/api/v1/walkthroughs/{id}/notes/{note_id}"))).await;
    let (marked, _) = server.user.json(server.user.post(&format!("/api/v1/walkthroughs/{id}/notes/sent"))).await;
    let (_, listed) = server.user.json(server.user.get(&format!("/api/v1/walkthroughs/{id}/notes"))).await;

    assert_eq!((removed, marked), (204, 204));
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!((listed[0]["comment"].clone(), listed[0]["sent"].clone()), (json!("two"), json!(true)));
}

#[tokio::test]
async fn only_the_owner_can_read_or_add_walkthrough_notes() {
    let server = Server::start().await;
    let (_, id) = walkthrough_with_two_steps(&server).await;
    let other = server.second_user("other@example.com").await;

    let (read, _) = other.json(other.get(&format!("/api/v1/walkthroughs/{id}/notes"))).await;
    let (add, _) = other.json(other.post(&format!("/api/v1/walkthroughs/{id}/notes")).json(&json!({"step": 0, "comment": "x"}))).await;

    assert_eq!((read, add), (404, 404));
}

const NUMBERED: [&str; 20] = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen", "twenty"];

fn numbered_with(changed: &[usize]) -> String {
    NUMBERED.iter().enumerate().map(|(index, word)| if changed.contains(&index) { format!("{}\n", word.to_uppercase()) } else { format!("{word}\n") }).collect()
}

fn git_in(dir: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git").args(args).current_dir(dir).status().unwrap();
    assert!(status.success(), "git {args:?}");
}

fn staged_and_unstaged_in_one_file() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git_in(dir.path(), &["init", "-q", "-b", "main"]);
    git_in(dir.path(), &["config", "user.name", "Tester"]);
    git_in(dir.path(), &["config", "user.email", "tester@example.com"]);
    git_in(dir.path(), &["config", "commit.gpgsign", "false"]);
    std::fs::write(dir.path().join("words.txt"), numbered_with(&[])).unwrap();
    git_in(dir.path(), &["add", "-A"]);
    git_in(dir.path(), &["commit", "-q", "-m", "base"]);
    std::fs::write(dir.path().join("words.txt"), numbered_with(&[1, 9])).unwrap();
    git_in(dir.path(), &["add", "words.txt"]);
    std::fs::write(dir.path().join("words.txt"), numbered_with(&[1, 9, 17])).unwrap();

    dir
}

async fn call_on_repository(server: &Server, link: &mut NodeLink, conversation: Uuid, repository: &std::path::Path, arguments: Value) -> (Value, GitCommand) {
    let anonymous = server.anonymous();
    let token = link.token.clone();
    let asking = tokio::spawn(async move { call_raw_with(&anonymous, &token, Some(conversation), arguments).await });

    let asked = loop {
        if let ControlToNode::Git { request_id, command, .. } = link.next().await {
            let output = mycelium_node::git::run(repository, command.clone()).unwrap();
            link.send(NodeToControl::GitResult { request_id, ok: true, output, error: None }).await;

            break command;
        }
    };

    (asking.await.unwrap(), asked)
}

#[tokio::test]
async fn a_staged_walkthrough_covers_only_the_staged_hunks_of_a_file_that_also_has_unstaged_ones() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    let repository = staged_and_unstaged_in_one_file();
    let staged_hunks = json!({"scope": "staged", "steps": [{"title": "Shout two words", "key": true, "files": [{"path": "words.txt", "hunks": ["+TWO", "+TEN"]}]}]});

    let (accepted, asked) = call_on_repository(&server, &mut link, conversation.id, repository.path(), staged_hunks).await;

    assert_ne!(accepted["isError"], true, "{accepted}");
    assert_eq!(asked, GitCommand::ScopeDiff { scope: "staged".into(), revision: None });
    let shown = latest(&server, conversation.id).await;
    assert_eq!(shown["scope"], "staged");
    assert!(!shown["steps"][0]["files"][0]["diff"].as_str().unwrap().contains("+EIGHTEEN"), "{shown}");
}

#[tokio::test]
async fn a_staged_walkthrough_missing_a_staged_hunk_is_refused_and_names_it() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    let repository = staged_and_unstaged_in_one_file();
    let one_hunk = json!({"scope": "staged", "steps": [{"title": "Shout two", "key": true, "files": [{"path": "words.txt", "hunks": ["+TWO"]}]}]});

    let (refused, _) = call_on_repository(&server, &mut link, conversation.id, repository.path(), one_hunk).await;

    assert_eq!(refused["isError"], true, "{refused}");
    let text = refused["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("words.txt: @@ -7,7 +7,7 @@"), "{text}");
    assert!(!text.contains("@@ -15"), "{text}");
}

#[tokio::test]
async fn a_walkthrough_without_a_scope_covers_the_working_tree() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    let repository = staged_and_unstaged_in_one_file();
    let staged_only = json!({"steps": [{"title": "Shout two words", "key": true, "files": [{"path": "words.txt", "hunks": ["+TWO", "+TEN"]}]}]});

    let (refused, asked) = call_on_repository(&server, &mut link, conversation.id, repository.path(), staged_only).await;

    assert_eq!(asked, GitCommand::ScopeDiff { scope: "uncommitted".into(), revision: None });
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(refused["content"][0]["text"].as_str().unwrap().contains("@@ -15,"), "{refused}");
}

#[tokio::test]
async fn a_commit_or_range_revision_reaches_the_node_and_is_kept_with_the_walkthrough() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;
    let repository = staged_and_unstaged_in_one_file();
    git_in(repository.path(), &["switch", "-q", "-c", "topic"]);
    git_in(repository.path(), &["commit", "-q", "-m", "shout"]);
    let range = json!({"scope": "branch", "revision": "main..topic", "steps": [{"title": "Shout", "key": true, "files": [{"path": "words.txt"}]}]});

    let (accepted, asked) = call_on_repository(&server, &mut link, conversation.id, repository.path(), range).await;

    assert_ne!(accepted["isError"], true, "{accepted}");
    assert_eq!(asked, GitCommand::ScopeDiff { scope: "branch".into(), revision: Some("main..topic".into()) });
    assert_eq!(latest(&server, conversation.id).await["revision"], "main..topic");
}

#[tokio::test]
async fn a_revision_for_the_working_tree_is_refused() {
    let server = Server::start().await;
    let link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, None).await;

    let refused = call_raw(&server, &link.token, Some(conversation.id), json!({"scope": "staged", "revision": "HEAD", "steps": [{"title": "t", "files": [{"path": "a.txt", "diff": "+a"}]}]})).await;

    assert_eq!(refused["isError"], true, "{refused}");
    assert!(refused["content"][0]["text"].as_str().unwrap().contains("A revision goes only with the commit or branch scope"), "{refused}");
}
