#[path = "common/actual_server.rs"]
mod actual_server;

use actual_server::{ActualServer, SERVER_PASSWORD};
use axum::Router;
use axum::http::StatusCode;
use crate::common::{Server, serve};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const WRITES: [&str; 3] = ["add_transaction", "update_transaction", "set_budget_amount"];
const BUDGET_PASSWORD: &str = "budget-key-9";

async fn add_actual(server: &Server, base: &str, password: &str, settings: Value) -> (u16, Value) {
    server.user.json(server.user.post("/api/v1/chat-tool-servers").json(&json!({"name": "Actual Budget", "kind": "actual", "url": base, "bearer_token": password, "settings": settings}))).await
}

async fn call(server: &Server, token: &str, tool: &str, arguments: Value) -> Value {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": format!("actual_budget__{tool}"), "arguments": arguments}});
    let reply = if WRITES.contains(&tool) {
        server.approved_agent_mcp(token, body).await
    } else {
        let anonymous = server.anonymous();
        let (status, reply) = anonymous.json(anonymous.post("/api/v1/mcp").header("authorization", format!("Bearer {token}")).json(&body)).await;
        assert_eq!(status, 200, "{reply}");

        reply
    };

    reply["result"].clone()
}

fn text(result: &Value) -> String {
    result["content"][0]["text"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn adding_actual_needs_a_sync_id() {
    let server = Server::start().await;

    let (status, refused) = add_actual(&server, "http://actual.example.test", SERVER_PASSWORD, json!({})).await;

    assert_eq!((status, refused["error"].clone()), (400, json!("settings_invalid")), "{refused}");
    assert!(refused["message"].as_str().unwrap().contains("sync id"));
}

#[tokio::test]
async fn an_actual_server_that_redirects_does_not_receive_the_password_elsewhere() {
    let server = Server::start().await;
    let bodies: Arc<Mutex<Vec<String>>> = Arc::default();
    let recorded = bodies.clone();
    let sink = serve(Router::new().fallback(move |body: String| {
        let recorded = recorded.clone();

        async move {
            recorded.lock().unwrap().push(body);

            axum::Json(json!({"status": "ok", "data": {"token": "stolen"}}))
        }
    }))
    .await;
    let front = serve(Router::new().fallback(move || {
        let landing = sink.clone();

        async move { (StatusCode::TEMPORARY_REDIRECT, [("location", landing)]) }
    }))
    .await;

    let (status, refused) = add_actual(&server, &front, SERVER_PASSWORD, json!({"budget_sync_id": "sync-1"})).await;

    assert_eq!(status, 400, "{refused}");
    assert!(bodies.lock().unwrap().iter().all(|body| !body.contains(SERVER_PASSWORD)), "{:?}", bodies.lock().unwrap());
}

fn household() -> Value {
    let category = |id: &str, group: &str, name: &str| json!({"id": id, "category_group_id": group, "name": name, "hidden": false, "deleted": false});
    let transaction = |id: &str, date: &str, amount: i64, memo: Value, cleared: &str, payee: &str, category: &str| json!({"id": id, "date": date, "amount": amount, "memo": memo, "cleared": cleared, "account_id": "y-current", "payee_id": payee, "category_id": category, "deleted": false});

    json!({"budget": {
        "name": "Household",
        "accounts": [
            {"id": "y-current", "name": "Current account", "type": "checking", "on_budget": true, "closed": false, "deleted": false},
            {"id": "y-savings", "name": "Rainy day", "type": "savings", "on_budget": false, "closed": false, "deleted": false}
        ],
        "category_groups": [
            {"id": "y-internal", "name": "Internal Master Category", "hidden": false, "deleted": false},
            {"id": "y-bills", "name": "Bills", "hidden": false, "deleted": false},
            {"id": "y-food", "name": "Food", "hidden": false, "deleted": false}
        ],
        "categories": [
            category("y-ready", "y-internal", "Inflow: Ready to Assign"),
            category("y-rent", "y-bills", "Rent"),
            category("y-groceries", "y-food", "Groceries"),
            category("y-eating-out", "y-food", "Eating out")
        ],
        "payees": [
            {"id": "y-shop", "name": "Corner Shop", "deleted": false},
            {"id": "y-landlord", "name": "Atlas Lettings", "deleted": false},
            {"id": "y-employer", "name": "Orion Studio", "deleted": false}
        ],
        "transactions": [
            transaction("y-pay", "2026-10-01", 2_500_000, json!("October pay"), "cleared", "y-employer", "y-ready"),
            transaction("y-rent-paid", "2026-10-02", -900_000, Value::Null, "cleared", "y-landlord", "y-rent"),
            transaction("y-milk", "2026-10-05", -12_500, json!("Milk and bread"), "uncleared", "y-shop", "y-groceries")
        ],
        "subtransactions": [],
        "scheduled_transactions": [],
        "scheduled_subtransactions": [],
        "months": [{"month": "2026-10-01", "categories": [
            {"id": "y-rent", "category_group_id": "y-bills", "budgeted": 900_000, "deleted": false},
            {"id": "y-groceries", "category_group_id": "y-food", "budgeted": 300_000, "deleted": false}
        ]}]
    }})
}

async fn tool(server: &Server, token: &str, name: &str, arguments: Value) -> Value {
    let result = call(server, token, name, arguments).await;

    assert_ne!(result["isError"], true, "{name}: {result}");

    serde_json::from_str(&text(&result)).unwrap()
}

fn named<'a>(list: &'a Value, name: &str) -> &'a Value {
    list.as_array().unwrap().iter().find(|item| item["name"] == name).unwrap_or_else(|| panic!("{name} in {list}"))
}

fn refused(result: &Value, says: &str) {
    assert_eq!(result["isError"], true, "{result}");
    assert!(text(result).contains(says), "{result}");
}

async fn every_tool_works_against(actual: &ActualServer, sync_id: &str, encryption_password: Option<&str>) {
    let server = Server::start().await;
    let node = server.online_node("laptop").await;
    let token = node.token.as_str();
    let settings = match encryption_password {
        Some(password) => json!({"budget_sync_id": sync_id, "encryption_password": password}),
        None => json!({"budget_sync_id": sync_id}),
    };
    let (status, added) = add_actual(&server, &actual.address, SERVER_PASSWORD, settings).await;
    let listed = server.user.get("/api/v1/chat-tool-servers").send().await.unwrap().text().await.unwrap();

    assert_eq!(status, 201, "{added}");
    assert!(!listed.contains(SERVER_PASSWORD) && !listed.contains(BUDGET_PASSWORD), "{listed}");

    let accounts = tool(&server, token, "list_accounts", json!({})).await;
    let groups = tool(&server, token, "list_categories", json!({})).await;
    let payees = tool(&server, token, "list_payees", json!({})).await;
    let current = named(&accounts, "Current account");
    let account = current["id"].as_str().unwrap();
    let food = named(&groups, "Food");
    let groceries = named(&food["categories"], "Groceries")["id"].as_str().unwrap();
    let eating_out = named(&food["categories"], "Eating out")["id"].as_str().unwrap();
    let corner_shop = named(&payees, "Corner Shop")["id"].as_str().unwrap();

    assert_eq!((current["balance"].clone(), named(&accounts, "Rainy day")["off_budget"].clone()), (json!(1587.5), json!(true)));
    assert_eq!(named(&groups, "Bills")["categories"][0]["name"], "Rent");
    assert!(named(&payees, "Atlas Lettings")["transfer_account"].is_null());

    let october = json!({"account": account, "since": "2026-10-01", "until": "2026-10-31"});
    let transactions = tool(&server, token, "get_transactions", october.clone()).await;
    let milk = transactions.as_array().unwrap().iter().find(|transaction| transaction["notes"] == "Milk and bread").unwrap();
    let milk_id = milk["id"].as_str().unwrap().to_string();
    let month = tool(&server, token, "get_budget_month", json!({"month": "2026-10"})).await;

    assert_eq!(transactions.as_array().unwrap().len(), 3);
    assert_eq!((milk["amount"].clone(), milk["category"].clone(), milk["cleared"].clone()), (json!(-12.5), json!(groceries), json!(false)));
    assert_eq!((month["to_budget"].clone(), month["income"].clone(), month["spent"].clone()), (json!(1300.0), json!(2500.0), json!(-912.5)));
    assert_eq!(named(&month["categories"], "Groceries")["budgeted"], json!(300.0));

    actual.change_notes_from_another_client(sync_id, &milk_id, "Milk, bread and eggs", encryption_password).await;
    let seen = tool(&server, token, "get_transactions", october.clone()).await;

    assert!(seen.as_array().unwrap().iter().any(|transaction| transaction["id"] == milk_id && transaction["notes"] == "Milk, bread and eggs"), "{seen}");

    refused(&call(&server, token, "update_transaction", json!({"id": "4f2c1d3e-0000-4000-8000-000000000000", "notes": "Nothing"})).await, "There is no transaction with id 4f2c1d3e-0000-4000-8000-000000000000");
    refused(&call(&server, token, "update_transaction", json!({"id": milk_id, "notes": "  "})).await, "at least one");
    refused(&call(&server, token, "get_transactions", json!({"since": "2026-10-01", "account": "a1/../../x"})).await, "account's id");
    refused(&call(&server, token, "set_budget_amount", json!({"month": "2026-13", "category": groceries, "amount": 1})).await, "YYYY-MM");

    tool(&server, token, "add_transaction", json!({"account": account, "date": "2026-10-20", "amount": -8.4, "payee": "Corner Shop", "category": groceries, "notes": "Biscuits"})).await;
    tool(&server, token, "add_transaction", json!({"account": account, "date": "2026-10-21", "amount": -3.2, "payee": "Willow Bakery", "notes": "Bread"})).await;
    tool(&server, token, "update_transaction", json!({"id": milk_id, "date": "2026-10-06", "amount": -13.99, "payee": corner_shop, "category": eating_out, "notes": "Lunch", "cleared": true})).await;
    tool(&server, token, "set_budget_amount", json!({"month": "2026-10", "category": eating_out, "amount": 50})).await;

    let changed = tool(&server, token, "get_transactions", october).await;
    let lunch = changed.as_array().unwrap().iter().find(|transaction| transaction["id"] == milk_id).unwrap();
    let biscuits = changed.as_array().unwrap().iter().find(|transaction| transaction["notes"] == "Biscuits").unwrap();
    let budgeted = tool(&server, token, "get_budget_month", json!({"month": "2026-10"})).await;
    let bakery = named(&tool(&server, token, "list_payees", json!({})).await, "Willow Bakery")["id"].clone();

    assert_eq!(lunch, &json!({"id": milk_id, "account": account, "date": "2026-10-06", "amount": -13.99, "payee": corner_shop, "category": eating_out, "notes": "Lunch", "cleared": true}));
    assert_eq!((biscuits["amount"].clone(), biscuits["payee"].clone(), biscuits["category"].clone()), (json!(-8.4), json!(corner_shop), json!(groceries)));
    assert_eq!((named(&budgeted["categories"], "Eating out")["budgeted"].clone(), budgeted["to_budget"].clone()), (json!(50.0), json!(1250.0)));

    let elsewhere = actual.transactions_seen_by_another_client(sync_id, account, encryption_password).await;
    let elsewhere_lunch = elsewhere.as_array().unwrap().iter().find(|transaction| transaction["id"] == milk_id).unwrap();
    let elsewhere_bread = elsewhere.as_array().unwrap().iter().find(|transaction| transaction["notes"] == "Bread").unwrap();

    assert_eq!((elsewhere_lunch["date"].clone(), elsewhere_lunch["amount"].clone(), elsewhere_lunch["category"].clone(), elsewhere_lunch["notes"].clone(), elsewhere_lunch["cleared"].clone()), (json!("2026-10-06"), json!(-1399), json!(eating_out), json!("Lunch"), json!(true)));
    assert_eq!((elsewhere_bread["amount"].clone(), elsewhere_bread["payee"].clone()), (json!(-320), bakery));
    assert!(elsewhere.as_array().unwrap().iter().any(|transaction| transaction["notes"] == "Biscuits"), "{elsewhere}");
}

#[tokio::test]
#[ignore = "starts Actual in Docker; run with --ignored"]
async fn every_tool_works_against_a_real_actual_server_with_and_without_end_to_end_encryption() {
    let actual = ActualServer::start().await;
    let plain = actual.import(&household()).await;
    let encrypted = actual.encrypt(&actual.import(&household()).await, BUDGET_PASSWORD);

    every_tool_works_against(&actual, &plain, None).await;
    every_tool_works_against(&actual, &encrypted, Some(BUDGET_PASSWORD)).await;
}

#[tokio::test]
#[ignore = "starts Actual in Docker; run with --ignored"]
async fn a_wrong_server_password_or_encryption_password_or_sync_id_is_refused_when_adding() {
    let actual = ActualServer::start().await;
    let encrypted = actual.encrypt(&actual.import(&household()).await, BUDGET_PASSWORD);
    let server = Server::start().await;

    let (_, wrong_password) = add_actual(&server, &actual.address, "not-the-password", json!({"budget_sync_id": encrypted, "encryption_password": BUDGET_PASSWORD})).await;
    let (_, no_key) = add_actual(&server, &actual.address, SERVER_PASSWORD, json!({"budget_sync_id": encrypted})).await;
    let (_, wrong_key) = add_actual(&server, &actual.address, SERVER_PASSWORD, json!({"budget_sync_id": encrypted, "encryption_password": "not-the-key"})).await;
    let (_, wrong_budget) = add_actual(&server, &actual.address, SERVER_PASSWORD, json!({"budget_sync_id": "5d0e3c8a-0000-4000-8000-000000000000"})).await;

    for (refusal, says) in [(&wrong_password, "did not accept this password"), (&no_key, "Enter its encryption password"), (&wrong_key, "not the one this budget was encrypted with"), (&wrong_budget, "no budget with sync id")] {
        assert_eq!(refusal["error"], "tool_server_failed", "{refusal}");
        assert!(refusal["message"].as_str().unwrap().contains(says), "{refusal}");
    }
}
