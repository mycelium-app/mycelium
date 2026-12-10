#[path = "common/actual_server.rs"]
mod actual_server;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch};
use actual_server::ActualServer;
use crate::common::{Server, serve};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const API_KEY: &str = "actual-key-1234";
const SYNC_ID: &str = "sync-1";
const WRITES: [&str; 3] = ["add_transaction", "update_transaction", "set_budget_amount"];

#[derive(Default)]
struct FakeActual {
    added: Mutex<Vec<Value>>,
    changed: Mutex<Vec<Value>>,
    ranges: Mutex<Vec<HashMap<String, String>>>,
}

fn authorised(headers: &HeaderMap, budget: &str) -> bool {
    headers.get("x-api-key").and_then(|value| value.to_str().ok()) == Some(API_KEY) && budget == SYNC_ID
}

async fn accounts(headers: HeaderMap, Path(budget): Path<String>) -> Response {
    match authorised(&headers, &budget) {
        true => Json(json!({"data": [{"id": "a1", "name": "Current", "closed": false, "offbudget": false}, {"id": "a2", "name": "Old", "closed": true}]})).into_response(),
        false => (StatusCode::UNAUTHORIZED, Json(json!({"error": "Unauthorized"}))).into_response(),
    }
}

async fn balance(Path((_, account)): Path<(String, String)>) -> Json<Value> {
    Json(json!({"data": if account == "a1" { 123450 } else { 0 }}))
}

async fn category_groups() -> Json<Value> {
    Json(json!({"data": [{"id": "g1", "name": "Food", "is_income": false, "hidden": false, "categories": [{"id": "c1", "name": "Groceries", "group_id": "g1", "is_income": false, "hidden": false}]}]}))
}

async fn payees() -> Json<Value> {
    Json(json!({"data": [{"id": "p1", "name": "Corner Shop", "transfer_acct": null}, {"id": "p2", "name": "Current", "transfer_acct": "a1"}]}))
}

async fn transactions(State(fake): State<Arc<FakeActual>>, Path((_, account)): Path<(String, String)>, Query(query): Query<HashMap<String, String>>) -> Json<Value> {
    fake.ranges.lock().unwrap().push(query);

    Json(json!({"data": [{"id": format!("t-{account}"), "account": account, "date": "2026-10-02", "amount": -1250, "payee_name": "Corner shop", "category": "c1", "notes": null}]}))
}

async fn add_transaction(State(fake): State<Arc<FakeActual>>, Path((_, account)): Path<(String, String)>, Json(body): Json<Value>) -> Json<Value> {
    fake.added.lock().unwrap().push(json!({"account": account, "body": body}));

    Json(json!({"message": "ok"}))
}

async fn update_transaction(State(fake): State<Arc<FakeActual>>, Path((_, transaction)): Path<(String, String)>, Json(body): Json<Value>) -> Json<Value> {
    fake.changed.lock().unwrap().push(json!({"transaction": transaction, "body": body}));

    Json(json!({"message": "Transaction updated"}))
}

async fn month(Path((_, month)): Path<(String, String)>) -> Json<Value> {
    Json(json!({"data": {"month": month, "toBudget": 130000, "totalIncome": 250000, "totalSpent": -12500, "categoryGroups": [{"id": "g1", "name": "Food", "categories": [{"id": "c1", "name": "Groceries", "budgeted": 30000, "spent": -12500, "balance": 17500}]}]}}))
}

async fn set_budget_amount(State(fake): State<Arc<FakeActual>>, Path((_, month, category)): Path<(String, String, String)>, Json(body): Json<Value>) -> Json<Value> {
    fake.changed.lock().unwrap().push(json!({"month": month, "category": category, "body": body}));

    Json(json!({"message": "Category updated"}))
}

async fn fake_actual() -> (String, Arc<FakeActual>) {
    let fake = Arc::new(FakeActual::default());
    let router = Router::new()
        .route("/v1/budgets/{budget}/accounts", get(accounts))
        .route("/v1/budgets/{budget}/accounts/{account}/balance", get(balance))
        .route("/v1/budgets/{budget}/categorygroups", get(category_groups))
        .route("/v1/budgets/{budget}/payees", get(payees))
        .route("/v1/budgets/{budget}/accounts/{account}/transactions", get(transactions).post(add_transaction))
        .route("/v1/budgets/{budget}/transactions/{transaction}", patch(update_transaction))
        .route("/v1/budgets/{budget}/months/{month}", get(month))
        .route("/v1/budgets/{budget}/months/{month}/categories/{category}", patch(set_budget_amount))
        .with_state(fake.clone());

    (serve(router).await, fake)
}

async fn add_actual(server: &Server, base: &str, key: &str, settings: Value) -> (u16, Value) {
    server.user.json(server.user.post("/api/v1/chat-tool-servers").json(&json!({"name": "Actual Budget", "kind": "actual", "url": base, "bearer_token": key, "settings": settings}))).await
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
async fn adding_actual_needs_a_sync_id_and_checks_the_key_against_the_budget() {
    let server = Server::start().await;
    let (base, _) = fake_actual().await;

    let (_, no_sync_id) = add_actual(&server, &base, API_KEY, json!({})).await;
    let (_, wrong_key) = add_actual(&server, &base, "wrong", json!({"budget_sync_id": SYNC_ID})).await;
    let (status, added) = add_actual(&server, &base, API_KEY, json!({"budget_sync_id": SYNC_ID})).await;
    let stored = server.user.get("/api/v1/chat-tool-servers").send().await.unwrap().text().await.unwrap();

    assert_eq!(no_sync_id["error"], "settings_invalid");
    assert!(no_sync_id["message"].as_str().unwrap().contains("sync id"));
    assert_eq!(wrong_key["error"], "tool_server_failed");
    assert_eq!((status, added["settings"]["budget_sync_id"].clone()), (201, json!(SYNC_ID)));
    assert!(!stored.contains(API_KEY));
}

#[tokio::test]
async fn the_budget_encryption_password_is_never_returned_by_the_account_list() {
    let server = Server::start().await;
    let (base, _) = fake_actual().await;

    let (status, added) = add_actual(&server, &base, API_KEY, json!({"budget_sync_id": SYNC_ID, "encryption_password": "budget-secret-77"})).await;
    let listed = server.user.get("/api/v1/chat-tool-servers").send().await.unwrap().text().await.unwrap();

    assert_eq!(status, 201, "{added}");
    assert!(!added.to_string().contains("budget-secret-77"));
    assert!(!listed.contains("budget-secret-77"));
    assert_eq!(added["settings"]["encryption_password_set"], true);
}

#[tokio::test]
async fn the_agent_reads_accounts_category_groups_payees_transactions_in_a_range_and_a_months_budget_in_currency() {
    let server = Server::start().await;
    let node = server.online_node("laptop").await;
    let (base, fake) = fake_actual().await;
    add_actual(&server, &base, API_KEY, json!({"budget_sync_id": SYNC_ID})).await;

    let accounts: Value = serde_json::from_str(&text(&call(&server, &node.token, "list_accounts", json!({})).await)).unwrap();
    let groups: Value = serde_json::from_str(&text(&call(&server, &node.token, "list_categories", json!({})).await)).unwrap();
    let payees: Value = serde_json::from_str(&text(&call(&server, &node.token, "list_payees", json!({})).await)).unwrap();
    let transactions: Value = serde_json::from_str(&text(&call(&server, &node.token, "get_transactions", json!({"since": "2026-10-01", "until": "2026-10-31"})).await)).unwrap();
    let month: Value = serde_json::from_str(&text(&call(&server, &node.token, "get_budget_month", json!({"month": "2026-10"})).await)).unwrap();
    let range = fake.ranges.lock().unwrap().clone();

    assert_eq!((accounts[0]["name"].clone(), accounts[0]["balance"].clone(), accounts[1]["closed"].clone()), (json!("Current"), json!(1234.5), json!(true)));
    assert_eq!((groups[0]["name"].clone(), groups[0]["categories"][0]["name"].clone(), groups[0]["categories"][0]["id"].clone()), (json!("Food"), json!("Groceries"), json!("c1")));
    assert_eq!(payees, json!([{"id": "p1", "name": "Corner Shop", "transfer_account": null}, {"id": "p2", "name": "Current", "transfer_account": "a1"}]));
    assert_eq!(transactions.as_array().unwrap().len(), 1, "only the open account is read");
    assert_eq!((transactions[0]["amount"].clone(), transactions[0]["account"].clone()), (json!(-12.5), json!("a1")));
    assert_eq!((range[0]["since_date"].as_str(), range[0]["until_date"].as_str()), ("2026-10-01", "2026-10-31"));
    assert_eq!((month["to_budget"].clone(), month["income"].clone(), month["spent"].clone()), (json!(1300.0), json!(2500.0), json!(-125.0)));
    assert_eq!(month["categories"][0], json!({"id": "c1", "name": "Groceries", "group": "Food", "budgeted": 300.0, "spent": -125.0, "balance": 175.0}));
}

#[tokio::test]
async fn adding_a_transaction_asks_first_and_sends_the_amount_in_minor_units() {
    let server = Server::start().await;
    let node = server.online_node("laptop").await;
    let (base, fake) = fake_actual().await;
    add_actual(&server, &base, API_KEY, json!({"budget_sync_id": SYNC_ID})).await;

    let added = call(&server, &node.token, "add_transaction", json!({"account": "a1", "date": "2026-10-27", "amount": -12.5, "payee": "Corner shop", "category": "c1"})).await;
    let sent = fake.added.lock().unwrap().clone();

    assert_ne!(added["isError"], true, "{added}");
    assert_eq!(sent[0]["account"], "a1");
    assert_eq!(sent[0]["body"]["transaction"], json!({"date": "2026-10-27", "amount": -1250, "payee_name": "Corner shop", "category": "c1"}));
}

#[tokio::test]
async fn updating_a_transaction_asks_first_and_sends_only_what_changes() {
    let server = Server::start().await;
    let node = server.online_node("laptop").await;
    let (base, fake) = fake_actual().await;
    add_actual(&server, &base, API_KEY, json!({"budget_sync_id": SYNC_ID})).await;

    let categorised = call(&server, &node.token, "update_transaction", json!({"id": "t-a1", "category": "c1"})).await;
    let edited = call(&server, &node.token, "update_transaction", json!({"id": "t-a1", "date": "2026-10-03", "amount": -13.99, "payee": "p1", "notes": "Milk and eggs", "cleared": true})).await;
    let changed = fake.changed.lock().unwrap().clone();

    assert_ne!(categorised["isError"], true, "{categorised}");
    assert_ne!(edited["isError"], true, "{edited}");
    assert_eq!(changed[0], json!({"transaction": "t-a1", "body": {"transaction": {"category": "c1"}}}));
    assert_eq!(changed[1]["body"]["transaction"], json!({"date": "2026-10-03", "amount": -1399, "payee": "p1", "notes": "Milk and eggs", "cleared": true}));
}

#[tokio::test]
async fn an_update_with_nothing_to_change_is_refused() {
    let server = Server::start().await;
    let node = server.online_node("laptop").await;
    let (base, fake) = fake_actual().await;
    add_actual(&server, &base, API_KEY, json!({"budget_sync_id": SYNC_ID})).await;

    let refused = call(&server, &node.token, "update_transaction", json!({"id": "t-a1", "notes": "  "})).await;

    assert_eq!(refused["isError"], true, "{refused}");
    assert!(text(&refused).contains("at least one"), "{refused}");
    assert!(fake.changed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn setting_a_budget_amount_asks_first_and_sends_it_in_minor_units() {
    let server = Server::start().await;
    let node = server.online_node("laptop").await;
    let (base, fake) = fake_actual().await;
    add_actual(&server, &base, API_KEY, json!({"budget_sync_id": SYNC_ID})).await;

    let set = call(&server, &node.token, "set_budget_amount", json!({"month": "2026-11", "category": "c1", "amount": 312.5})).await;
    let changed = fake.changed.lock().unwrap().clone();

    assert_ne!(set["isError"], true, "{set}");
    assert_eq!(changed, vec![json!({"month": "2026-11", "category": "c1", "body": {"category": {"budgeted": 31250}}})]);
}

#[tokio::test]
async fn an_id_or_month_that_is_not_one_is_refused_instead_of_extending_the_request_path() {
    let server = Server::start().await;
    let node = server.online_node("laptop").await;
    let (base, fake) = fake_actual().await;
    add_actual(&server, &base, API_KEY, json!({"budget_sync_id": SYNC_ID})).await;

    let transactions = call(&server, &node.token, "get_transactions", json!({"since": "2026-10-01", "account": "a1/../../x"})).await;
    let month = call(&server, &node.token, "get_budget_month", json!({"month": "2026-10/../../x"})).await;
    let added = call(&server, &node.token, "add_transaction", json!({"account": "a1/../../x", "date": "2026-10-27", "amount": -12.5})).await;
    let updated = call(&server, &node.token, "update_transaction", json!({"id": "t-a1/../../x", "notes": "x"})).await;
    let budgeted = call(&server, &node.token, "set_budget_amount", json!({"month": "2026-10", "category": "c1/../../x", "amount": 1})).await;

    assert_eq!([&transactions, &month, &added, &updated, &budgeted].map(|result| result["isError"].clone()), [json!(true), json!(true), json!(true), json!(true), json!(true)]);
    assert!(fake.added.lock().unwrap().is_empty());
    assert!(fake.changed.lock().unwrap().is_empty());
    assert!(fake.ranges.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_budget_server_that_redirects_does_not_receive_the_api_key_elsewhere() {
    let server = Server::start().await;
    let keys: Arc<Mutex<Vec<String>>> = Arc::default();
    let recorded = keys.clone();
    let sink = serve(Router::new().fallback(move |headers: HeaderMap| {
        let recorded = recorded.clone();

        async move {
            recorded.lock().unwrap().push(headers.get("x-api-key").and_then(|value| value.to_str().ok()).unwrap_or_default().to_string());

            Json(json!({"data": []}))
        }
    }))
    .await;
    let front = serve(Router::new().fallback(move || {
        let landing = sink.clone();

        async move { (StatusCode::TEMPORARY_REDIRECT, [("location", landing)]) }
    }))
    .await;

    let (status, refused) = add_actual(&server, &front, API_KEY, json!({"budget_sync_id": SYNC_ID})).await;

    assert_eq!(status, 400, "{refused}");
    assert!(keys.lock().unwrap().is_empty());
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

async fn every_tool_works_against(actual: &ActualServer, settings: Value) {
    let server = Server::start().await;
    let node = server.online_node("laptop").await;
    let token = node.token.as_str();
    let (status, added) = add_actual(&server, &actual.address, actual_server::API_KEY, settings).await;

    assert_eq!(status, 201, "{added}");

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
    let month = tool(&server, token, "get_budget_month", json!({"month": "2026-10"})).await;

    assert_eq!(transactions.as_array().unwrap().len(), 3);
    assert_eq!((milk["amount"].clone(), milk["category"].clone(), milk["cleared"].clone()), (json!(-12.5), json!(groceries), json!(false)));
    assert_eq!((month["to_budget"].clone(), month["income"].clone(), month["spent"].clone()), (json!(1300.0), json!(2500.0), json!(-912.5)));
    assert_eq!(named(&month["categories"], "Groceries")["budgeted"], json!(300.0));

    tool(&server, token, "add_transaction", json!({"account": account, "date": "2026-10-20", "amount": -8.4, "payee": "Corner Shop", "category": groceries, "notes": "Biscuits"})).await;
    tool(&server, token, "update_transaction", json!({"id": milk["id"], "date": "2026-10-06", "amount": -13.99, "payee": corner_shop, "category": eating_out, "notes": "Lunch", "cleared": true})).await;
    tool(&server, token, "set_budget_amount", json!({"month": "2026-10", "category": eating_out, "amount": 50})).await;

    let changed = tool(&server, token, "get_transactions", october).await;
    let lunch = changed.as_array().unwrap().iter().find(|transaction| transaction["id"] == milk["id"]).unwrap();
    let biscuits = changed.as_array().unwrap().iter().find(|transaction| transaction["notes"] == "Biscuits").unwrap();
    let budgeted = tool(&server, token, "get_budget_month", json!({"month": "2026-10"})).await;

    assert_eq!(lunch, &json!({"id": milk["id"], "account": account, "date": "2026-10-06", "amount": -13.99, "payee": corner_shop, "category": eating_out, "notes": "Lunch", "cleared": true}));
    assert_eq!((biscuits["amount"].clone(), biscuits["payee"].clone(), biscuits["category"].clone()), (json!(-8.4), json!(corner_shop), json!(groceries)));
    assert_eq!((named(&budgeted["categories"], "Eating out")["budgeted"].clone(), budgeted["to_budget"].clone()), (json!(50.0), json!(1250.0)));
}

#[tokio::test]
#[ignore = "starts Actual and the Actual HTTP API in Docker; run with --ignored"]
async fn every_tool_works_against_a_real_actual_server_with_and_without_end_to_end_encryption() {
    let actual = ActualServer::start().await;
    let plain = actual.import(&household()).await;
    let encrypted = actual.encrypt(&actual.import(&household()).await, "budget-key-9");

    every_tool_works_against(&actual, json!({"budget_sync_id": plain})).await;
    every_tool_works_against(&actual, json!({"budget_sync_id": encrypted, "encryption_password": "budget-key-9"})).await;
}
