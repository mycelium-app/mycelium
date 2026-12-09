use crate::common::{Client, Server};
use serde_json::{Value, json};

async fn views(client: &Client) -> Vec<String> {
    let (status, views) = client.json(client.get("/api/v1/issue-views")).await;
    assert_eq!(status, 200, "{views}");

    views.as_array().unwrap().iter().map(|view| format!("{}: {}", view["name"].as_str().unwrap(), view["query"].as_str().unwrap())).collect()
}

async fn save(client: &Client, name: &str, query: &str) -> Value {
    let (status, view) = client.json(client.post("/api/v1/issue-views").json(&json!({"name": name, "query": query}))).await;
    assert_eq!(status, 201, "{view}");

    view
}

#[tokio::test]
async fn the_person_saves_renames_and_updates_their_own_views() {
    let server = Server::start().await;
    let bugs = save(&server.user, "Calendar bugs", "is:open label:Calendar type:Bug").await;
    save(&server.user, "Mine", "is:open author:you").await;
    let id = bugs["id"].as_str().unwrap();

    let (renamed, _) = server.user.json(server.user.patch(&format!("/api/v1/issue-views/{id}")).json(&json!({"name": "Calendar"}))).await;
    let (updated, _) = server.user.json(server.user.patch(&format!("/api/v1/issue-views/{id}")).json(&json!({"query": "is:closed label:Calendar"}))).await;
    let (duplicate, refused) = server.user.json(server.user.post("/api/v1/issue-views").json(&json!({"name": "mine", "query": "is:open"}))).await;

    assert_eq!((renamed, updated, duplicate, refused["message"].clone()), (200, 200, 409, json!("You already have a view called mine. Choose another name.")));
    assert_eq!(views(&server.user).await, ["Calendar: is:closed label:Calendar", "Mine: is:open author:you"]);
}

#[tokio::test]
async fn saved_views_belong_to_the_person_who_saved_them() {
    let server = Server::start().await;
    let view = save(&server.user, "Calendar bugs", "is:open label:Calendar").await;
    let other = server.second_user("sam@example.com").await;

    let deleted = other.delete(&format!("/api/v1/issue-views/{}", view["id"].as_str().unwrap())).send().await.unwrap().status();

    assert_eq!((views(&other).await.len(), deleted.as_u16()), (0, 404));
    assert_eq!(views(&server.user).await, ["Calendar bugs: is:open label:Calendar"]);
}

#[tokio::test]
async fn a_built_in_view_refuses_rename_update_and_delete() {
    let server = Server::start().await;
    let path = "/api/v1/issue-views/builtin:label:needs%20you";

    let (renamed, refused) = server.user.json(server.user.patch(path).json(&json!({"name": "Mine"}))).await;
    let (updated, _) = server.user.json(server.user.patch("/api/v1/issue-views/builtin:all-open").json(&json!({"query": "is:closed"}))).await;
    let deleted = server.user.delete(path).send().await.unwrap().status();

    assert_eq!((renamed, updated, deleted.as_u16()), (403, 403, 403));
    assert_eq!(refused["message"], json!("Built-in views can't be renamed, updated or deleted. Save the filter as your own view instead."));
}

#[tokio::test]
async fn deleting_a_view_then_undoing_restores_it_in_its_place() {
    let server = Server::start().await;
    save(&server.user, "First", "is:open").await;
    let middle = save(&server.user, "Calendar bugs", "is:open label:Calendar").await;
    save(&server.user, "Last", "is:closed").await;

    let deleted = server.user.delete(&format!("/api/v1/issue-views/{}", middle["id"].as_str().unwrap())).send().await.unwrap().status();
    let after_delete = views(&server.user).await.len();
    let (restored, _) = server.user.json(server.user.post("/api/v1/issue-views").json(&json!({"name": "Calendar bugs", "query": "is:open label:Calendar", "position": middle["position"]}))).await;

    assert_eq!((deleted.as_u16(), after_delete, restored), (204, 2, 201));
    assert_eq!(views(&server.user).await, ["First: is:open", "Calendar bugs: is:open label:Calendar", "Last: is:closed"]);
}
