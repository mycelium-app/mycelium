use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use uuid::Uuid;

pub(crate) const CONTRACT: u32 = 1;
const LONGEST_KIND: usize = 40;

#[derive(Serialize)]
#[serde(transparent)]
pub(crate) struct Token(pub String);

impl std::fmt::Debug for Token {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Token(..)")
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FromApp {
    Connect { contract: u32, app: &'static str, address: String, token: Token, ask: bool },
    Applied,
    Ask { id: u64, request: AppRequest },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AppRequest {
    Disconnect,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ToApp {
    Waiting,
    Denied,
    Expired,
    NotConnected,
    NoNetwork,
    OtherContract {},
    Refused {},
    Connected,
    Rules(Value),
    Update { memories: BTreeMap<Uuid, Option<Copied>> },
    Complete,
    InReach(bool),
    Answer { id: u64, answer: AppAnswer },
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AppAnswer {
    Done,
    AskFirst,
    Refused {},
    Unavailable {},
}

#[derive(Debug, Deserialize)]
pub(crate) struct Copied {
    pub original: Option<Uuid>,
    pub text: String,
    pub filed: Filed,
    pub learned: Learned,
    pub checked_at: Option<Moment>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Filed {
    pub place: Place,
    pub subject: String,
    pub heading: String,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Place {
    EveryGroup,
    Group(Uuid),
}

#[derive(Debug, Deserialize)]
pub(crate) struct Learned {
    pub at: Moment,
    pub by: By,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum By {
    Person,
    Agent(Uuid),
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(try_from = "u64")]
pub(crate) struct Moment(pub DateTime<Utc>);

impl TryFrom<u64> for Moment {
    type Error = &'static str;

    fn try_from(milliseconds: u64) -> Result<Self, Self::Error> {
        i64::try_from(milliseconds).ok().and_then(DateTime::from_timestamp_millis).map(Moment).ok_or("a time out of range")
    }
}

pub(crate) fn read(line: &str) -> Result<ToApp, String> {
    let value: Value = serde_json::from_str(line).map_err(|_| "a line that is not JSON".to_string())?;
    let named = value.as_str().or_else(|| value.as_object().and_then(|fields| fields.keys().next()).map(String::as_str));
    let kind: String = named.unwrap_or("a message without a kind").chars().take(LONGEST_KIND).collect();

    serde_json::from_value(value).map_err(|_| kind)
}
