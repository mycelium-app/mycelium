mod budget;
mod sync;

use crate::chat_tool_servers::StoredTool;
use crate::integrations::{CallOutput, Credentials};
use budget::{Budget, Cell, Change, cell_number, cell_text};
use serde_json::{Value, json};
use std::collections::HashMap;
use uuid::Uuid;

const ADD_TRANSACTION: &str = "add_transaction";
const UPDATE_TRANSACTION: &str = "update_transaction";
const SET_BUDGET_AMOUNT: &str = "set_budget_amount";
const WRITES: [&str; 3] = [ADD_TRANSACTION, UPDATE_TRANSACTION, SET_BUDGET_AMOUNT];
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

pub async fn verify(http: &reqwest::Client, credentials: &Credentials) -> Result<(), String> {
    budget::verify(http, credentials).await
}

fn text<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    arguments[key].as_str().map(str::trim).filter(|value| !value.is_empty())
}

fn currency(minor: i64) -> Value {
    json!(minor as f64 / MINOR_UNITS)
}

fn minor_units(amount: f64) -> i64 {
    (amount * MINOR_UNITS).round() as i64
}

fn id_of<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    text(arguments, key).filter(|id| id.len() <= ID_LENGTH && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'))
}

fn month_of(arguments: &Value) -> Option<(&str, i64)> {
    let month = text(arguments, "month")?;
    let (year, number) = month.split_once('-')?;
    let valid = year.len() == 4 && number.len() == 2 && year.bytes().chain(number.bytes()).all(|byte| byte.is_ascii_digit()) && (1..=12).contains(&number.parse::<i64>().ok()?);

    valid.then(|| (month, year.parse::<i64>().unwrap_or_default() * 100 + number.parse::<i64>().unwrap_or_default()))
}

fn day_of(day: &str) -> Option<i64> {
    let parsed = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;

    Some(parsed.format("%Y%m%d").to_string().parse().ok()?)
}

fn day_text(day: i64) -> String {
    format!("{:04}-{:02}-{:02}", day / 10_000, day / 100 % 100, day % 100)
}

fn next_month(month: i64) -> i64 {
    if month % 100 == 12 { (month / 100 + 1) * 100 + 1 } else { month + 1 }
}

fn text_cell(value: &str) -> Cell {
    Cell::Text(value.to_string())
}

fn number_cell(value: i64) -> Cell {
    Cell::Number(value as f64)
}

async fn exists(budget: &mut Budget, table: &'static str, id: &str, what: &str) -> Result<(), String> {
    match budget.row_exists(table, id).await? {
        true => Ok(()),
        false => Err(format!("There is no {what} with id {id}.")),
    }
}

async fn list_accounts(budget: &mut Budget) -> Result<Value, String> {
    let rows = budget
        .rows(
            "select a.id, a.name, a.offbudget, a.closed, coalesce((select sum(t.amount) from transactions t where t.acct = a.id and t.tombstone = 0 and t.isParent = 0), 0) as balance from accounts a where a.tombstone = 0 order by a.name".to_string(),
            &[],
        )
        .await?;

    Ok(Value::Array(rows.iter().map(|row| json!({"id": cell_text(row, "id"), "name": cell_text(row, "name"), "balance": currency(cell_number(row, "balance")), "closed": cell_number(row, "closed") != 0, "off_budget": cell_number(row, "offbudget") != 0})).collect()))
}

async fn list_categories(budget: &mut Budget) -> Result<Value, String> {
    let groups = budget.rows("select id, name, is_income, hidden from category_groups where tombstone = 0 order by is_income, sort_order, id".to_string(), &[]).await?;
    let categories = budget.rows("select id, name, is_income, hidden, cat_group from categories where tombstone = 0 order by sort_order, id".to_string(), &[]).await?;

    Ok(Value::Array(
        groups
            .iter()
            .map(|group| {
                let id = cell_text(group, "id");
                let members: Vec<Value> = categories.iter().filter(|category| cell_text(category, "cat_group") == id).map(|category| json!({"id": cell_text(category, "id"), "name": cell_text(category, "name"), "income": cell_number(category, "is_income") != 0, "hidden": cell_number(category, "hidden") != 0})).collect();

                json!({"id": id, "name": cell_text(group, "name"), "income": cell_number(group, "is_income") != 0, "hidden": cell_number(group, "hidden") != 0, "categories": members})
            })
            .collect(),
    ))
}

async fn list_payees(budget: &mut Budget) -> Result<Value, String> {
    let rows = budget.rows("select id, name, transfer_acct from payees where tombstone = 0 order by lower(name)".to_string(), &[]).await?;

    Ok(Value::Array(rows.iter().map(|row| json!({"id": cell_text(row, "id"), "name": cell_text(row, "name"), "transfer_account": cell_text(row, "transfer_acct")})).collect()))
}

async fn get_transactions(budget: &mut Budget, arguments: &Value) -> Result<Value, String> {
    let Some(since) = text(arguments, "since").and_then(day_of) else {
        return Err("Give the first day in since, as YYYY-MM-DD.".to_string());
    };
    let until = match text(arguments, "until") {
        Some(until) => day_of(until).ok_or_else(|| "Give the last day in until, as YYYY-MM-DD.".to_string())?,
        None => day_of(&chrono::Utc::now().format("%Y-%m-%d").to_string()).unwrap_or(since),
    };
    if text(arguments, "account").is_some() && id_of(arguments, "account").is_none() {
        return Err("Give the account's id in account, as listed by list_accounts.".to_string());
    }

    let account = id_of(arguments, "account").unwrap_or_default();
    let rows = budget
        .rows(
            "select t.id, t.acct, t.date, t.amount, coalesce(pm.targetId, t.description) as payee, coalesce(cm.transferId, t.category) as category, t.notes, t.cleared
             from transactions t join accounts a on a.id = t.acct
             left join payee_mapping pm on pm.id = t.description
             left join category_mapping cm on cm.id = t.category
             where t.tombstone = 0 and t.isParent = 0 and t.date >= cast(?1 as integer) and t.date <= cast(?2 as integer)
             and ((?3 = '' and a.closed = 0 and a.tombstone = 0) or t.acct = ?3)
             order by t.date desc, t.sort_order desc"
                .to_string(),
            &[&since.to_string(), &until.to_string(), account],
        )
        .await?;

    Ok(Value::Array(
        rows.iter()
            .map(|row| json!({"id": cell_text(row, "id"), "account": cell_text(row, "acct"), "date": day_text(cell_number(row, "date")), "amount": currency(cell_number(row, "amount")), "payee": cell_text(row, "payee"), "category": cell_text(row, "category"), "notes": cell_text(row, "notes"), "cleared": cell_number(row, "cleared") != 0}))
            .collect(),
    ))
}

async fn tracking(budget: &mut Budget) -> bool {
    if !budget.has("preferences", "value").await {
        return false;
    }

    let rows = budget.rows("select value from preferences where id = 'budgetType'".to_string(), &[]).await.unwrap_or_default();

    rows.first().and_then(|row| cell_text(row, "value")).is_some_and(|kind| kind == "tracking" || kind == "report")
}

struct CategoryMonth {
    budgeted: i64,
    spent: i64,
    balance: i64,
    carryover: bool,
}

async fn get_budget_month(budget: &mut Budget, arguments: &Value) -> Result<Value, String> {
    let Some((month, target)) = month_of(arguments) else {
        return Err("Give the month in month, as YYYY-MM.".to_string());
    };
    let tracking = tracking(budget).await;
    let table = if tracking { "reflect_budgets" } else { "zero_budgets" };
    let categories = budget
        .rows("select c.id, c.name, c.is_income, g.name as group_name from categories c left join category_groups g on g.id = c.cat_group where c.tombstone = 0 order by g.is_income, g.sort_order, c.sort_order, c.id".to_string(), &[])
        .await?;
    let spent_rows = budget
        .rows(
            "select coalesce(cm.transferId, t.category) as category, t.date / 100 as month, sum(t.amount) as amount
             from transactions t join accounts a on a.id = t.acct left join category_mapping cm on cm.id = t.category
             where t.tombstone = 0 and t.isParent = 0 and a.offbudget = 0 and a.tombstone = 0 and t.date / 100 <= cast(?1 as integer)
             group by 1, 2"
                .to_string(),
            &[&target.to_string()],
        )
        .await?;
    let budget_rows = budget.rows(format!("select month, category, amount, carryover from {table} where month <= cast(?1 as integer)"), &[&target.to_string()]).await?;
    let buffered_rows = if budget.has("zero_budget_months", "buffered").await { budget.rows("select id, buffered from zero_budget_months".to_string(), &[]).await? } else { Vec::new() };
    let spent: HashMap<(String, i64), i64> = spent_rows.iter().filter_map(|row| Some(((cell_text(row, "category")?, cell_number(row, "month")), cell_number(row, "amount")))).collect();
    let planned: HashMap<(String, i64), (i64, bool)> = budget_rows.iter().filter_map(|row| Some(((cell_text(row, "category")?, cell_number(row, "month")), (cell_number(row, "amount"), cell_number(row, "carryover") != 0)))).collect();
    let buffered: HashMap<String, i64> = buffered_rows.iter().filter_map(|row| Some((cell_text(row, "id")?, cell_number(row, "buffered")))).collect();
    let first = spent.keys().chain(planned.keys()).map(|(_, month)| *month).filter(|month| *month > 0).min().unwrap_or(target).min(target);
    let is_income = |row: &sqlx::sqlite::SqliteRow| cell_number(row, "is_income") != 0;
    let mut previous: HashMap<String, CategoryMonth> = HashMap::new();
    let mut to_budget = 0;
    let mut previous_buffered = 0;
    let mut current = first;

    loop {
        let mut months = HashMap::new();
        let mut income = 0;
        let mut overspent = 0;
        let mut budgeted_total = 0;
        let mut automatic_buffer = 0;

        for category in &categories {
            let id = cell_text(category, "id").unwrap_or_default();
            let used = spent.get(&(id.clone(), current)).copied().unwrap_or(0);
            let (budgeted, carryover) = planned.get(&(id.clone(), current)).copied().unwrap_or((0, false));

            if is_income(category) {
                income += used;

                if carryover {
                    automatic_buffer += used;
                }

                continue;
            }

            let carried = match previous.get(&id) {
                Some(last) if last.carryover => last.balance,
                Some(last) if !tracking => last.balance.max(0),
                _ => 0,
            };

            if let Some(last) = previous.get(&id).filter(|last| !last.carryover) {
                overspent += last.balance.min(0);
            }

            budgeted_total += budgeted;
            months.insert(id, CategoryMonth { budgeted, spent: used, balance: budgeted + used + carried, carryover });
        }

        let manual_buffer = buffered.get(&format!("{:04}-{:02}", current / 100, current % 100)).copied().unwrap_or(0);
        let buffer = if manual_buffer != 0 { manual_buffer } else { automatic_buffer };
        to_budget = income + to_budget + previous_buffered + overspent - budgeted_total - buffer;
        previous_buffered = buffer;

        if current >= target {
            let spent_total: i64 = months.values().map(|month| month.spent).sum();
            let listed: Vec<Value> = categories
                .iter()
                .filter(|category| !is_income(category))
                .filter_map(|category| {
                    let id = cell_text(category, "id")?;
                    let month = months.get(&id)?;

                    Some(json!({"id": id, "name": cell_text(category, "name"), "group": cell_text(category, "group_name"), "budgeted": currency(month.budgeted), "spent": currency(month.spent), "balance": currency(month.balance)}))
                })
                .collect();

            return Ok(json!({"month": month, "to_budget": if tracking { Value::Null } else { currency(to_budget) }, "income": currency(income), "spent": currency(spent_total), "categories": listed}));
        }

        previous = months;
        current = next_month(current);
    }
}

async fn payee_named(budget: &mut Budget, name: &str, changes: &mut Vec<Change>) -> Result<String, String> {
    let found = budget.rows("select id from payees where tombstone = 0 and transfer_acct is null and lower(name) = lower(?1) order by id limit 1".to_string(), &[name]).await?;

    if let Some(id) = found.first().and_then(|row| cell_text(row, "id")) {
        return Ok(id);
    }

    let id = Uuid::new_v4().to_string();
    changes.push(Change { dataset: "payees", row: id.clone(), column: "name", value: text_cell(name) });
    changes.push(Change { dataset: "payee_mapping", row: id.clone(), column: "targetId", value: text_cell(&id) });

    Ok(id)
}

async fn add_transaction(http: &reqwest::Client, budget: &mut Budget, arguments: &Value) -> Result<Value, String> {
    let (Some(account), Some(date), Some(amount)) = (id_of(arguments, "account"), text(arguments, "date").and_then(day_of), arguments["amount"].as_f64()) else {
        return Err("Give the account's id from list_accounts, the date as YYYY-MM-DD and the amount.".to_string());
    };
    exists(budget, "accounts", account, "account").await?;

    let id = Uuid::new_v4().to_string();
    let mut changes = Vec::new();
    let mut columns = vec![("acct", text_cell(account)), ("date", number_cell(date)), ("amount", number_cell(minor_units(amount))), ("cleared", number_cell(0)), ("sort_order", number_cell(chrono::Utc::now().timestamp_millis()))];

    if let Some(category) = text(arguments, "category") {
        exists(budget, "categories", category, "category").await?;
        columns.push(("category", text_cell(category)));
    }

    if let Some(name) = text(arguments, "payee") {
        let payee = payee_named(budget, name, &mut changes).await?;
        columns.push(("description", text_cell(&payee)));
    }

    if let Some(notes) = text(arguments, "notes") {
        columns.push(("notes", text_cell(notes)));
    }

    changes.extend(columns.into_iter().map(|(column, value)| Change { dataset: "transactions", row: id.clone(), column, value }));
    budget.write(http, changes).await?;

    Ok(json!({"done": true, "id": id}))
}

async fn update_transaction(http: &reqwest::Client, budget: &mut Budget, arguments: &Value) -> Result<Value, String> {
    let Some(id) = id_of(arguments, "id") else {
        return Err("Give the transaction's id from get_transactions in id.".to_string());
    };
    let mut columns = Vec::new();

    if let Some(date) = text(arguments, "date") {
        columns.push(("date", number_cell(day_of(date).ok_or_else(|| "Give the date as YYYY-MM-DD.".to_string())?)));
    }

    if let Some(amount) = arguments["amount"].as_f64() {
        columns.push(("amount", number_cell(minor_units(amount))));
    }

    if let Some(payee) = text(arguments, "payee") {
        exists(budget, "payees", payee, "payee").await?;
        columns.push(("description", text_cell(payee)));
    }

    if let Some(category) = text(arguments, "category") {
        exists(budget, "categories", category, "category").await?;
        columns.push(("category", text_cell(category)));
    }

    if let Some(notes) = text(arguments, "notes") {
        columns.push(("notes", text_cell(notes)));
    }

    if let Some(cleared) = arguments["cleared"].as_bool() {
        columns.push(("cleared", number_cell(i64::from(cleared))));
    }

    if columns.is_empty() {
        return Err("Give at least one of date, amount, payee, category, notes or cleared to change.".to_string());
    }

    exists(budget, "transactions", id, "transaction").await?;
    budget.write(http, columns.into_iter().map(|(column, value)| Change { dataset: "transactions", row: id.to_string(), column, value }).collect()).await?;

    Ok(json!({"done": true}))
}

async fn set_budget_amount(http: &reqwest::Client, budget: &mut Budget, arguments: &Value) -> Result<Value, String> {
    let (Some((_, month)), Some(category), Some(amount)) = (month_of(arguments), id_of(arguments, "category"), arguments["amount"].as_f64()) else {
        return Err("Give the month as YYYY-MM, the category's id from list_categories and the amount.".to_string());
    };
    exists(budget, "categories", category, "category").await?;

    let table = if tracking(budget).await { "reflect_budgets" } else { "zero_budgets" };
    let row = format!("{month}-{category}");
    let present = !budget.rows(format!("select 1 from {table} where id = ?1"), &[&row]).await?.is_empty();
    let mut changes = Vec::new();

    if !present {
        changes.push(Change { dataset: table, row: row.clone(), column: "month", value: number_cell(month) });
        changes.push(Change { dataset: table, row: row.clone(), column: "category", value: text_cell(category) });
    }

    changes.push(Change { dataset: table, row, column: "amount", value: number_cell(minor_units(amount)) });
    budget.write(http, changes).await?;

    Ok(json!({"done": true}))
}

pub async fn call(http: &reqwest::Client, server: Uuid, credentials: &Credentials, tool: &str, arguments: &Value) -> CallOutput {
    if !tools().iter().any(|known| known.name == tool) {
        return failure(format!("Actual Budget has no tool called {tool}."));
    }

    let mut held = match budget::ready(http, server, credentials).await {
        Ok(held) => held,
        Err(reason) => return failure(reason),
    };
    let Some(budget) = held.as_mut() else {
        return failure("Mycelium could not open the budget. Try again.");
    };
    let outcome = match tool {
        "list_accounts" => list_accounts(budget).await,
        "list_categories" => list_categories(budget).await,
        "list_payees" => list_payees(budget).await,
        "get_transactions" => get_transactions(budget, arguments).await,
        "get_budget_month" => get_budget_month(budget, arguments).await,
        ADD_TRANSACTION => add_transaction(http, budget, arguments).await,
        UPDATE_TRANSACTION => update_transaction(http, budget, arguments).await,
        _ => set_budget_amount(http, budget, arguments).await,
    };

    match outcome {
        Ok(value) => CallOutput { text: value.to_string(), is_error: false, binary: None, images: Vec::new() },
        Err(reason) => failure(reason),
    }
}
