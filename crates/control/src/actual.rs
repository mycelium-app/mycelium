use crate::chat_tool_servers::StoredTool;
use crate::integrations::{CallOutput, Credentials};
use serde_json::{Value, json};
use std::time::Duration;

const ADD_TRANSACTION: &str = "add_transaction";
const UPDATE_TRANSACTION: &str = "update_transaction";
const SET_BUDGET_AMOUNT: &str = "set_budget_amount";
const WRITES: [&str; 3] = [ADD_TRANSACTION, UPDATE_TRANSACTION, SET_BUDGET_AMOUNT];
const TIMEOUT: Duration = Duration::from_secs(60);
const MINOR_UNITS: f64 = 100.0;
const ID_LENGTH: usize = 64;

pub fn normalise_settings(settings: &Value) -> Result<Value, String> {
    let Some(sync_id) = settings["budget_sync_id"].as_str().map(str::trim).filter(|id| !id.is_empty()) else {
        return Err("Enter your budget's sync id, from Settings, Show advanced settings in Actual Budget.".to_string());
    };
    let mut normalised = json!({"budget_sync_id": sync_id});

    if let Some(password) = settings["encryption_password"].as_str().map(str::trim).filter(|password| !password.is_empty()) {
        normalised["encryption_password"] = json!(password);
    }

    Ok(normalised)
}

pub fn tools() -> Vec<StoredTool> {
    let account = json!({"type": "string", "description": "The account's id, from list_accounts."});
    let category = json!({"type": "string", "description": "A category id, from list_categories."});
    let date = json!({"type": "string", "description": "The day, as YYYY-MM-DD."});
    let amount = json!({"type": "number", "description": "In the budget's currency, negative for money out, for example -12.50."});
    let month = json!({"type": "string", "description": "The month, as YYYY-MM."});
    let tool = |name: &str, description: &str, input_schema: Value| StoredTool { name: name.to_string(), description: description.to_string(), input_schema, read_only: None };

    vec![
        tool("list_accounts", "List the budget's accounts with their ids, balances and whether they are closed or off budget. Amounts are in the budget's currency.", json!({"type": "object", "properties": {}})),
        tool("list_categories", "List the budget's category groups, each with its categories and their ids.", json!({"type": "object", "properties": {}})),
        tool("list_payees", "List the budget's payees with their ids. A payee with a transfer account stands for transfers to that account.", json!({"type": "object", "properties": {}})),
        tool(
            "get_transactions",
            "List transactions between two dates, newest first. Give an account, or leave it out for every open account. Amounts are negative for money out.",
            json!({"type": "object", "properties": {"account": account.clone(), "since": {"type": "string", "description": "The first day, as YYYY-MM-DD."}, "until": {"type": "string", "description": "The last day, as YYYY-MM-DD. Defaults to today."}}, "required": ["since"]}),
        ),
        tool(
            "get_budget_month",
            "Get a month's totals, to budget, income and spent, and what each category had budgeted, spent and left.",
            json!({"type": "object", "properties": {"month": month.clone()}, "required": ["month"]}),
        ),
        tool(
            ADD_TRANSACTION,
            "Add a transaction to an account. Always needs the person's approval in chats, even when Always allow is on.",
            json!({"type": "object", "properties": {
                "account": account,
                "date": date.clone(),
                "amount": amount.clone(),
                "payee": {"type": "string", "description": "Who was paid or paid you."},
                "category": category.clone(),
                "notes": {"type": "string"}
            }, "required": ["account", "date", "amount"]}),
        ),
        tool(
            UPDATE_TRANSACTION,
            "Change a transaction's date, amount, payee, category, notes or cleared state, giving only what changes. Categorise a transaction by giving its category. Always needs the person's approval in chats, even when Always allow is on.",
            json!({"type": "object", "properties": {
                "id": {"type": "string", "description": "The transaction's id, from get_transactions."},
                "date": date,
                "amount": amount,
                "payee": {"type": "string", "description": "A payee id, from list_payees."},
                "category": category.clone(),
                "notes": {"type": "string"},
                "cleared": {"type": "boolean"}
            }, "required": ["id"]}),
        ),
        tool(
            SET_BUDGET_AMOUNT,
            "Set how much a category has budgeted in a month. Always needs the person's approval in chats, even when Always allow is on.",
            json!({"type": "object", "properties": {"month": month, "category": category, "amount": {"type": "number", "description": "In the budget's currency, for example 300."}}, "required": ["month", "category", "amount"]}),
        ),
    ]
}

pub fn always_asks(tool: &str) -> bool {
    WRITES.contains(&tool)
}

fn failure(text: impl Into<String>) -> CallOutput {
    CallOutput { text: text.into(), is_error: true, binary: None, images: Vec::new() }
}

fn request(http: &reqwest::Client, credentials: &Credentials, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
    let base = credentials.address.trim_end_matches('/');
    let budget = credentials.settings["budget_sync_id"].as_str().unwrap_or_default();
    let builder = http.request(method, format!("{base}/v1/budgets/{budget}/{path}")).header("x-api-key", &credentials.secret).timeout(TIMEOUT);

    match credentials.settings["encryption_password"].as_str() {
        Some(password) => builder.header("budget-encryption-password", password),
        None => builder,
    }
}

async fn send(builder: reqwest::RequestBuilder) -> Result<Value, String> {
    let response = crate::traces::send(builder).await.map_err(|_| "Mycelium could not reach the Actual HTTP API. Check its address and that it is running, then try again.".to_string())?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);

    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err("The Actual HTTP API did not accept this API key. Check the API_KEY it was started with, then try again.".to_string());
    }

    if !status.is_success() {
        let reason = body["error"].as_str().or_else(|| body["message"].as_str()).map(str::to_string).unwrap_or_else(|| format!("status {}", status.as_u16()));

        return Err(format!("The Actual HTTP API answered with an error: {reason}. Check the budget sync id and the encryption password, if the budget has one."));
    }

    Ok(body["data"].clone())
}

pub async fn verify(http: &reqwest::Client, credentials: &Credentials) -> Result<(), String> {
    send(request(http, credentials, reqwest::Method::GET, "accounts")).await.map(|_| ())
}

fn text<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    arguments[key].as_str().map(str::trim).filter(|value| !value.is_empty())
}

fn currency(minor: &Value) -> Value {
    match minor.as_f64() {
        Some(minor) => json!(minor / MINOR_UNITS),
        None => Value::Null,
    }
}

fn minor_units(amount: f64) -> i64 {
    (amount * MINOR_UNITS).round() as i64
}

fn transaction_of(transaction: &Value) -> Value {
    json!({"id": transaction["id"], "account": transaction["account"], "date": transaction["date"], "amount": currency(&transaction["amount"]), "payee": transaction["payee_name"].as_str().or_else(|| transaction["payee"].as_str()), "category": transaction["category"], "notes": transaction["notes"], "cleared": transaction["cleared"]})
}

fn id_of<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    text(arguments, key).filter(|id| id.len() <= ID_LENGTH && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'))
}

fn month_of<'a>(arguments: &'a Value) -> Option<&'a str> {
    let month = text(arguments, "month")?;
    let (year, number) = month.split_once('-')?;

    (year.len() == 4 && number.len() == 2 && year.bytes().chain(number.bytes()).all(|byte| byte.is_ascii_digit())).then_some(month)
}

fn collect(list: Result<Value, String>, convert: fn(&Value) -> Value) -> Result<Value, String> {
    list.map(|data| Value::Array(data.as_array().into_iter().flatten().map(convert).collect()))
}

pub async fn call(http: &reqwest::Client, credentials: &Credentials, tool: &str, arguments: &Value) -> CallOutput {
    let outcome = match tool {
        "list_accounts" => match send(request(http, credentials, reqwest::Method::GET, "accounts")).await {
            Ok(data) => {
                let mut listed = Vec::new();

                for account in data.as_array().into_iter().flatten() {
                    let id = account["id"].as_str().unwrap_or_default();

                    match send(request(http, credentials, reqwest::Method::GET, &format!("accounts/{id}/balance"))).await {
                        Ok(balance) => listed.push(json!({"id": id, "name": account["name"], "balance": currency(&balance), "closed": account["closed"], "off_budget": account["offbudget"]})),
                        Err(reason) => return failure(reason),
                    }
                }

                Ok(Value::Array(listed))
            }
            Err(reason) => Err(reason),
        },
        "list_categories" => collect(send(request(http, credentials, reqwest::Method::GET, "categorygroups")).await, |group| {
            let categories: Vec<Value> = group["categories"].as_array().into_iter().flatten().map(|category| json!({"id": category["id"], "name": category["name"], "income": category["is_income"], "hidden": category["hidden"]})).collect();

            json!({"id": group["id"], "name": group["name"], "income": group["is_income"], "hidden": group["hidden"], "categories": categories})
        }),
        "list_payees" => collect(send(request(http, credentials, reqwest::Method::GET, "payees")).await, |payee| json!({"id": payee["id"], "name": payee["name"], "transfer_account": payee["transfer_acct"]})),
        "get_transactions" => {
            let Some(since) = text(arguments, "since") else {
                return failure("Give the first day in since, as YYYY-MM-DD.");
            };
            let until = text(arguments, "until").map(str::to_string).unwrap_or_else(|| chrono::Utc::now().format("%Y-%m-%d").to_string());
            if text(arguments, "account").is_some() && id_of(arguments, "account").is_none() {
                return failure("Give the account's id in account, as listed by list_accounts.");
            }

            let accounts = match id_of(arguments, "account") {
                Some(account) => Ok(vec![account.to_string()]),
                None => send(request(http, credentials, reqwest::Method::GET, "accounts")).await.map(|data| data.as_array().into_iter().flatten().filter(|account| account["closed"] != true).filter_map(|account| account["id"].as_str().map(str::to_string)).collect()),
            };
            let mut found: Vec<Value> = Vec::new();
            let mut failed = None;

            for account in accounts.unwrap_or_else(|reason| {
                failed = Some(reason);
                Vec::new()
            }) {
                let path = format!("accounts/{account}/transactions?{}", url::form_urlencoded::Serializer::new(String::new()).append_pair("since_date", since).append_pair("until_date", &until).finish());

                match send(request(http, credentials, reqwest::Method::GET, &path)).await {
                    Ok(data) => found.extend(data.as_array().into_iter().flatten().map(transaction_of)),
                    Err(reason) => {
                        failed = Some(reason);
                        break;
                    }
                }
            }

            found.sort_by(|left, right| right["date"].as_str().cmp(&left["date"].as_str()));

            match failed {
                Some(reason) => Err(reason),
                None => Ok(Value::Array(found)),
            }
        }
        "get_budget_month" => {
            let Some(month) = month_of(arguments) else {
                return failure("Give the month in month, as YYYY-MM.");
            };

            send(request(http, credentials, reqwest::Method::GET, &format!("months/{month}"))).await.map(|budget| {
                let categories: Vec<Value> = budget["categoryGroups"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .flat_map(|group| group["categories"].as_array().into_iter().flatten().map(|category| json!({"id": category["id"], "name": category["name"], "group": group["name"], "budgeted": currency(&category["budgeted"]), "spent": currency(&category["spent"]), "balance": currency(&category["balance"])})))
                    .collect();

                json!({"month": month, "to_budget": currency(&budget["toBudget"]), "income": currency(&budget["totalIncome"]), "spent": currency(&budget["totalSpent"]), "categories": categories})
            })
        }
        ADD_TRANSACTION => {
            let (Some(account), Some(date), Some(amount)) = (id_of(arguments, "account"), text(arguments, "date"), arguments["amount"].as_f64()) else {
                return failure("Give the account's id from list_accounts, the date and the amount.");
            };
            let mut transaction = json!({"date": date, "amount": minor_units(amount)});

            for (argument, field) in [("payee", "payee_name"), ("category", "category"), ("notes", "notes")] {
                if let Some(value) = text(arguments, argument) {
                    transaction[field] = json!(value);
                }
            }

            send(request(http, credentials, reqwest::Method::POST, &format!("accounts/{account}/transactions")).json(&json!({"transaction": transaction}))).await.map(|_| json!({"done": true}))
        }
        UPDATE_TRANSACTION => {
            let Some(id) = id_of(arguments, "id") else {
                return failure("Give the transaction's id from get_transactions in id.");
            };
            let mut transaction = json!({});

            for field in ["date", "payee", "category", "notes"] {
                if let Some(value) = text(arguments, field) {
                    transaction[field] = json!(value);
                }
            }

            if let Some(amount) = arguments["amount"].as_f64() {
                transaction["amount"] = json!(minor_units(amount));
            }

            if let Some(cleared) = arguments["cleared"].as_bool() {
                transaction["cleared"] = json!(cleared);
            }

            if transaction.as_object().is_some_and(serde_json::Map::is_empty) {
                return failure("Give at least one of date, amount, payee, category, notes or cleared to change.");
            }

            send(request(http, credentials, reqwest::Method::PATCH, &format!("transactions/{id}")).json(&json!({"transaction": transaction}))).await.map(|_| json!({"done": true}))
        }
        SET_BUDGET_AMOUNT => {
            let (Some(month), Some(category), Some(amount)) = (month_of(arguments), id_of(arguments, "category"), arguments["amount"].as_f64()) else {
                return failure("Give the month as YYYY-MM, the category's id from list_categories and the amount.");
            };

            send(request(http, credentials, reqwest::Method::PATCH, &format!("months/{month}/categories/{category}")).json(&json!({"category": {"budgeted": minor_units(amount)}}))).await.map(|_| json!({"done": true}))
        }
        _ => Err(format!("The Actual HTTP API has no tool called {tool}.")),
    };

    match outcome {
        Ok(value) => CallOutput { text: value.to_string(), is_error: false, binary: None, images: Vec::new() },
        Err(reason) => failure(reason),
    }
}
