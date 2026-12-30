use chrono::{DateTime, Utc};
use mycelium_proto::api::MemoryPlace;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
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
    Remember(Remember),
    Import { memories: Vec<FromMycelium> },
    Used { chat: Uuid, group: Option<Uuid>, memories: Vec<Uuid> },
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AppAnswer {
    Saved { memory: Copied, is_asked: bool },
    AskFirst,
    Refused { message: String },
    Unavailable {},
    Imported(Vec<Outcome>),
    Done,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Copied {
    pub id: Uuid,
    pub original: Option<Uuid>,
    pub text: String,
    pub filed: Filed,
    pub learned: Learned,
    pub checked_at: Option<Moment>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Filed {
    pub place: MemoryPlace,
    pub subject: String,
    pub heading: String,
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

#[derive(Debug, Serialize)]
pub(crate) struct Remember {
    pub id: Uuid,
    pub at: i64,
    pub chat: Uuid,
    pub group: Option<Uuid>,
    pub project: Option<String>,
    pub text: String,
    #[serde(rename = "for")]
    pub audience: Audience,
    pub approved: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Audience {
    Group,
    EveryGroup,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct FromMycelium {
    pub original: Uuid,
    pub text: String,
    pub place: MemoryPlace,
    pub project: Option<String>,
    pub chat: Option<Uuid>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Added,
    Known,
    Replaced,
    Refused { message: String },
}

#[derive(Debug, Deserialize)]
pub(crate) struct Rules {
    pub groups: Vec<KnownGroup>,
    pub agents: Vec<Rule>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct KnownGroup {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub is_here: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Rule {
    pub group: Option<Uuid>,
    pub read: Vec<MemoryPlace>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Standing {
    Unnamed,
    NoGroup,
    Group(Uuid),
}

pub(crate) fn scopes_seen(rules: Option<&Rules>, group_places: &HashMap<Uuid, Uuid>, standing: Standing) -> Vec<String> {
    let Some(rules) = rules else {
        return Vec::new();
    };
    let runtime_group = match standing {
        Standing::Unnamed => return vec!["global".to_string()],
        Standing::NoGroup => None,
        Standing::Group(group) => match group_places.get(&group) {
            Some(runtime_group) => Some(*runtime_group),
            None => return vec!["global".to_string()],
        },
    };
    let read = rules.agents.iter().find(|rule| rule.group == runtime_group).map(|rule| rule.read.as_slice()).unwrap_or_default();

    read.iter()
        .map(|place| match place {
            MemoryPlace::EveryGroup => "global".to_string(),
            MemoryPlace::Group(group) => format!("place:{group}"),
        })
        .collect()
}

pub(crate) fn read(line: &str) -> Result<ToApp, String> {
    let value: Value = serde_json::from_str(line).map_err(|_| "a line that is not JSON".to_string())?;
    let named = value.as_str().or_else(|| value.as_object().and_then(|fields| fields.keys().next()).map(String::as_str));
    let kind: String = named.unwrap_or("a message without a kind").chars().take(LONGEST_KIND).collect();

    serde_json::from_value(value).map_err(|_| kind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ATLAS: Uuid = Uuid::from_u128(1);
    const ORION: Uuid = Uuid::from_u128(2);
    const WORK: Uuid = Uuid::from_u128(3);

    fn rules() -> Rules {
        serde_json::from_value(json!({
            "groups": [{"id": ATLAS, "name": "atlas", "is_here": true}, {"id": ORION, "name": "orion", "is_here": true}],
            "agents": [
                {"group": null, "read": ["every_group"], "ask": [], "add": []},
                {"group": ATLAS, "read": [{"group": ATLAS}], "ask": [{"group": ORION}], "add": []},
            ],
        }))
        .unwrap()
    }

    fn seen(standing: Standing) -> Vec<String> {
        scopes_seen(Some(&rules()), &HashMap::from([(WORK, ATLAS), (ORION, ORION)]), standing)
    }

    #[test]
    fn a_chat_reads_what_the_rule_of_its_runtime_group_reads_and_nothing_under_ask() {
        assert_eq!(seen(Standing::Group(WORK)), [format!("place:{ATLAS}")]);
    }

    #[test]
    fn a_chat_without_a_group_uses_the_rule_without_one() {
        assert_eq!(seen(Standing::NoGroup), ["global"]);
    }

    #[test]
    fn a_chat_that_is_unnamed_or_in_a_group_without_a_place_reads_what_every_group_knows() {
        assert_eq!(seen(Standing::Unnamed), ["global"]);
        assert_eq!(seen(Standing::Group(Uuid::from_u128(9))), ["global"]);
    }

    #[test]
    fn nothing_is_read_without_rules_or_without_the_rule_of_the_group() {
        assert!(scopes_seen(None, &HashMap::new(), Standing::Unnamed).is_empty());
        assert!(seen(Standing::Group(ORION)).is_empty());
    }
}
