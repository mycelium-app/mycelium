use super::sync::{self, Failure, Message, Remote, Stamped};
use crate::integrations::Credentials;
use sha2::{Digest, Sha256};
use sqlx::sqlite::{SqliteConnection, SqliteOwnedBuf};
use sqlx::{Connection, Row};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::{Arc, LazyLock, Mutex};
use uuid::Uuid;

const DRIFT_MILLIS: i64 = 5 * 60 * 1000;
const FIRST_TIMESTAMP: &str = "1970-01-01T00:00:00.000Z-0000-0000000000000000";
const IGNORED_DATASETS: [&str; 2] = ["prefs", "spreadsheet_cells"];
const DATABASE_ENTRY: &str = "db.sqlite";
const WAL_FORMAT: u8 = 2;
const ROLLBACK_FORMAT: u8 = 1;
const FORMAT_BYTES: [usize; 2] = [18, 19];

type Slot = Arc<tokio::sync::Mutex<Option<Budget>>>;

static OPEN: LazyLock<Mutex<HashMap<Uuid, Slot>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Null,
    Number(f64),
    Text(String),
}

impl Cell {
    fn decode(value: &str) -> Option<Cell> {
        match value.split_at_checked(2)? {
            ("0:", _) => Some(Cell::Null),
            ("N:", number) => number.parse().ok().map(Cell::Number),
            ("S:", text) => Some(Cell::Text(text.to_string())),
            _ => None,
        }
    }

    fn encode(&self) -> String {
        match self {
            Cell::Null => "0:".to_string(),
            Cell::Number(number) => format!("N:{number}"),
            Cell::Text(text) => format!("S:{text}"),
        }
    }
}

pub struct Change {
    pub dataset: &'static str,
    pub row: String,
    pub column: &'static str,
    pub value: Cell,
}

pub struct Budget {
    pub database: SqliteConnection,
    address: String,
    password: String,
    token: String,
    remote: Remote,
    since: String,
    node: String,
    last_millis: i64,
    counter: u16,
    fingerprint: [u8; 32],
    columns: HashMap<String, HashSet<String>>,
}

fn fingerprint(credentials: &Credentials) -> [u8; 32] {
    let mut hash = Sha256::new();

    for part in [credentials.address.as_str(), credentials.secret.as_str(), credentials.settings["budget_sync_id"].as_str().unwrap_or_default(), credentials.settings["encryption_password"].as_str().unwrap_or_default()] {
        hash.update(part.len().to_le_bytes());
        hash.update(part.as_bytes());
    }

    hash.finalize().into()
}

fn quoted(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn timestamp_at(millis: i64, counter: u16, node: &str) -> String {
    let at = chrono::DateTime::from_timestamp_millis(millis).unwrap_or_default();

    format!("{}-{counter:04X}-{node}", at.format("%Y-%m-%dT%H:%M:%S%.3fZ"))
}

fn millis_of(timestamp: &str) -> Option<i64> {
    let at = timestamp.get(..24)?;

    chrono::DateTime::parse_from_rfc3339(at).ok().map(|at| at.timestamp_millis())
}

fn since_before(millis: i64) -> String {
    timestamp_at(millis.saturating_sub(DRIFT_MILLIS).max(0), 0, "0000000000000000")
}

fn database_of(zipped: &[u8]) -> Result<Vec<u8>, Failure> {
    let unreadable = || Failure::Said("The budget file the Actual server sent is not one Mycelium can open. Open the budget in Actual Budget once so it uploads a fresh copy, then try again.".to_string());
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zipped)).map_err(|_| unreadable())?;
    let mut database = Vec::new();
    archive.by_name(DATABASE_ENTRY).map_err(|_| unreadable())?.read_to_end(&mut database).map_err(|_| unreadable())?;

    for byte in FORMAT_BYTES {
        if database.get(byte) == Some(&WAL_FORMAT) {
            database[byte] = ROLLBACK_FORMAT;
        }
    }

    Ok(database)
}

impl Budget {
    async fn open(http: &reqwest::Client, credentials: &Credentials) -> Result<Budget, String> {
        let sync_id = credentials.settings["budget_sync_id"].as_str().unwrap_or_default();
        let password = credentials.settings["encryption_password"].as_str();
        let token = sync::sign_in(http, &credentials.address, &credentials.secret).await?;
        let remote = sync::find(http, &credentials.address, &token, sync_id, password).await.map_err(Budget::reason)?;
        let zipped = sync::download(http, &credentials.address, &token, &remote).await.map_err(Budget::reason)?;
        let mut database = SqliteConnection::connect("sqlite::memory:").await.map_err(|error| format!("Mycelium could not open the budget: {error}"))?;
        let buffer = SqliteOwnedBuf::try_from(database_of(&zipped).map_err(Budget::reason)?.as_slice()).map_err(|error| format!("Mycelium could not open the budget: {error}"))?;
        database.deserialize(None, buffer, false).await.map_err(|_| "The budget file the Actual server sent is not one Mycelium can open. Open the budget in Actual Budget once so it uploads a fresh copy, then try again.".to_string())?;
        let newest: Option<String> = sqlx::query_scalar("select max(timestamp) from messages_crdt").fetch_one(&mut database).await.ok().flatten();
        let since = newest.as_deref().and_then(millis_of).map_or_else(|| FIRST_TIMESTAMP.to_string(), since_before);
        let mut budget = Budget {
            database,
            address: credentials.address.clone(),
            password: credentials.secret.clone(),
            token,
            remote,
            since,
            node: Uuid::new_v4().simple().to_string()[16..].to_string(),
            last_millis: 0,
            counter: 0,
            fingerprint: fingerprint(credentials),
            columns: HashMap::new(),
        };

        budget.exchange(http, Vec::new()).await.map_err(Budget::reason)?;

        Ok(budget)
    }

    fn reason(failure: Failure) -> String {
        match failure {
            Failure::SignedOut => "The Actual server signed Mycelium out. Check the server password, then try again.".to_string(),
            Failure::Stale => "The budget changed on the Actual server in a way Mycelium has to download again. Try again.".to_string(),
            Failure::Said(reason) => reason,
        }
    }

    fn stamp(&mut self) -> String {
        let now = chrono::Utc::now().timestamp_millis();

        if now > self.last_millis {
            self.last_millis = now;
            self.counter = 0;
        } else {
            self.counter = self.counter.wrapping_add(1);
        }

        timestamp_at(self.last_millis, self.counter, &self.node)
    }

    async fn exchange(&mut self, http: &reqwest::Client, outgoing: Vec<Stamped>) -> Result<(), Failure> {
        let started = chrono::Utc::now().timestamp_millis();
        let incoming = match sync::sync(http, &self.address, &self.token, &self.remote, &self.since, &outgoing).await {
            Err(Failure::SignedOut) => {
                self.token = sync::sign_in(http, &self.address, &self.password).await?;

                sync::sync(http, &self.address, &self.token, &self.remote, &self.since, &outgoing).await?
            }
            answer => answer?,
        };

        for stamped in outgoing.iter().chain(&incoming) {
            self.apply(stamped).await?;
        }

        self.since = since_before(started);

        Ok(())
    }

    async fn known_columns(&mut self, dataset: &str) -> Result<&HashSet<String>, Failure> {
        if !self.columns.contains_key(dataset) {
            let names: Vec<String> = sqlx::query_scalar("select name from pragma_table_info(?)").bind(dataset).fetch_all(&mut self.database).await.map_err(|error| Failure::Said(format!("Mycelium could not read the budget: {error}")))?;
            self.columns.insert(dataset.to_string(), names.into_iter().collect());
        }

        Ok(&self.columns[dataset])
    }

    async fn apply(&mut self, stamped: &Stamped) -> Result<(), Failure> {
        let Message { dataset, row, column, value } = &stamped.message;
        let Some(cell) = Cell::decode(value) else {
            return Ok(());
        };

        if IGNORED_DATASETS.contains(&dataset.as_str()) || !self.known_columns(dataset).await?.contains(column) {
            return Ok(());
        }

        let failed = |error: sqlx::Error| Failure::Said(format!("Mycelium could not apply a change to the budget: {error}"));
        let recorded: Option<i64> = sqlx::query_scalar("select 1 from messages_crdt where timestamp = ?").bind(&stamped.timestamp).fetch_optional(&mut self.database).await.map_err(failed)?;

        if recorded.is_some() {
            return Ok(());
        }

        let newer: Option<i64> = sqlx::query_scalar("select 1 from messages_crdt where dataset = ? and row = ? and column = ? and timestamp > ? limit 1")
            .bind(dataset)
            .bind(row)
            .bind(column)
            .bind(&stamped.timestamp)
            .fetch_optional(&mut self.database)
            .await
            .map_err(failed)?;

        if newer.is_none() {
            let table = quoted(dataset);
            let field = quoted(column);
            let exists: Option<i64> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("select 1 from {table} where id = ?"))).bind(row).fetch_optional(&mut self.database).await.map_err(failed)?;
            let statement = match exists {
                Some(_) => format!("update {table} set {field} = ? where id = ?"),
                None => format!("insert into {table} ({field}, id) values (?, ?)"),
            };
            let query = sqlx::query(sqlx::AssertSqlSafe(statement));
            let query = match &cell {
                Cell::Null => query.bind(None::<String>),
                Cell::Number(number) if number.fract() == 0.0 && number.abs() < i64::MAX as f64 => query.bind(*number as i64),
                Cell::Number(number) => query.bind(*number),
                Cell::Text(text) => query.bind(text.clone()),
            };

            query.bind(row).execute(&mut self.database).await.map_err(failed)?;
        }

        sqlx::query("insert into messages_crdt (timestamp, dataset, row, column, value) values (?, ?, ?, ?, ?)")
            .bind(&stamped.timestamp)
            .bind(dataset)
            .bind(row)
            .bind(column)
            .bind(value.as_bytes())
            .execute(&mut self.database)
            .await
            .map_err(failed)?;

        Ok(())
    }

    pub async fn write(&mut self, http: &reqwest::Client, changes: Vec<Change>) -> Result<(), String> {
        let outgoing = changes
            .into_iter()
            .map(|change| Stamped { timestamp: self.stamp(), message: Message { dataset: change.dataset.to_string(), row: change.row, column: change.column.to_string(), value: change.value.encode() } })
            .collect();

        self.exchange(http, outgoing).await.map_err(Budget::reason)
    }

    pub async fn has(&mut self, table: &str, column: &str) -> bool {
        self.known_columns(table).await.is_ok_and(|columns| columns.contains(column))
    }

    pub async fn row_exists(&mut self, table: &'static str, id: &str) -> Result<bool, String> {
        let found: Option<i64> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("select 1 from {} where id = ? and coalesce(tombstone, 0) = 0", quoted(table))))
            .bind(id)
            .fetch_optional(&mut self.database)
            .await
            .map_err(|error| format!("Mycelium could not read the budget: {error}"))?;

        Ok(found.is_some())
    }

    pub async fn rows(&mut self, statement: String, binds: &[&str]) -> Result<Vec<sqlx::sqlite::SqliteRow>, String> {
        let mut query = sqlx::query(sqlx::AssertSqlSafe(statement));

        for bind in binds {
            query = query.bind(bind.to_string());
        }

        query.fetch_all(&mut self.database).await.map_err(|error| format!("Mycelium could not read the budget: {error}"))
    }
}

pub fn cell_text(row: &sqlx::sqlite::SqliteRow, column: &str) -> Option<String> {
    row.try_get::<Option<String>, _>(column).ok().flatten()
}

pub fn cell_number(row: &sqlx::sqlite::SqliteRow, column: &str) -> i64 {
    row.try_get::<Option<i64>, _>(column).ok().flatten().or_else(|| row.try_get::<Option<f64>, _>(column).ok().flatten().map(|number| number.round() as i64)).unwrap_or(0)
}

pub async fn verify(http: &reqwest::Client, credentials: &Credentials) -> Result<(), String> {
    Budget::open(http, credentials).await.map(|_| ())
}

pub async fn ready(http: &reqwest::Client, server: Uuid, credentials: &Credentials) -> Result<tokio::sync::OwnedMutexGuard<Option<Budget>>, String> {
    let slot = OPEN.lock().expect("the open budgets lock is never poisoned").entry(server).or_default().clone();
    let mut held = slot.lock_owned().await;
    let current = held.as_ref().is_some_and(|budget| budget.fingerprint == fingerprint(credentials));
    let refreshed = match held.as_mut().filter(|_| current) {
        Some(budget) => match budget.exchange(http, Vec::new()).await {
            Ok(()) => true,
            Err(Failure::Stale) => false,
            Err(failure) => return Err(Budget::reason(failure)),
        },
        None => false,
    };

    if !refreshed {
        *held = None;
        *held = Some(Budget::open(http, credentials).await?);
    }

    Ok(held)
}
