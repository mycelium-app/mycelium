use crate::memories_contract::{KnownGroup, Rules};
use crate::memories_export::readers;
use chrono::{DateTime, Utc};
use mycelium_proto::api::{MemoriesRow, MemoriesRowState, MemoryPlace};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

pub(crate) const MAX_MEMORY_CHARACTERS: usize = 4000;
const EVERY_GROUP: &str = "every_group";
const PRIVATE: &str = "private";
const TOO_LONG: &str = "too_long";
const GROUP_DELETED: &str = "group_deleted";

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub(crate) struct OwnMemory {
    pub id: Uuid,
    pub text: String,
    pub scopes: Vec<String>,
    pub bank_class: Option<String>,
    pub bank_groups: Option<Vec<Uuid>>,
    pub project_name: Option<String>,
    pub conversation_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub(crate) struct Sorted {
    pub rows: Vec<MemoriesRow>,
    pub members: HashMap<String, Vec<OwnMemory>>,
    pub group_places: HashMap<Uuid, Uuid>,
}

pub(crate) fn kept_text(text: &str) -> String {
    let printable: String = text.chars().filter(|character| !character.is_control() || matches!(character, '\n' | '\t')).collect();

    printable.trim().to_string()
}

fn listed(names: &[&str]) -> String {
    match names {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

pub(crate) fn sort(memories: &[OwnMemory], groups: &HashMap<Uuid, String>, rules: Option<&Rules>, choices: &HashMap<String, Option<Uuid>>) -> Sorted {
    let here: Vec<&KnownGroup> = rules.map(|rules| rules.groups.iter().filter(|group| group.is_here).collect()).unwrap_or_default();
    let chosen = |key: &str| choices.get(key).copied().filter(|choice| choice.is_none_or(|choice| here.iter().any(|group| group.id == choice)));
    let goal_of_group = |group_id: Uuid, name: &str| {
        chosen(&group_id.to_string()).unwrap_or_else(|| {
            let named: Vec<&&KnownGroup> = here.iter().filter(|group| group.name.to_lowercase() == name.to_lowercase()).collect();

            here.iter().find(|group| group.id == group_id).map(|group| group.id).or_else(|| match named.as_slice() {
                [only] => Some(only.id),
                _ => None,
            })
        })
    };
    let mut members: HashMap<String, Vec<OwnMemory>> = HashMap::new();
    let mut sets: BTreeMap<(bool, String, String), Vec<Uuid>> = BTreeMap::new();

    for memory in memories {
        let (is_for_every_group, reading) = readers(&memory.scopes, memory.bank_groups.as_deref());
        let mut reading: Vec<Uuid> = reading.into_iter().filter(|group_id| groups.contains_key(group_id)).collect();
        reading.sort();
        reading.dedup();

        let key = if memory.bank_class.as_deref().is_some_and(|class| class != "cloud") {
            PRIVATE.to_string()
        } else if kept_text(&memory.text).chars().count() > MAX_MEMORY_CHARACTERS {
            TOO_LONG.to_string()
        } else if is_for_every_group {
            EVERY_GROUP.to_string()
        } else if reading.is_empty() {
            GROUP_DELETED.to_string()
        } else {
            let key = reading.iter().map(Uuid::to_string).collect::<Vec<String>>().join("+");
            let mut names: Vec<&str> = reading.iter().filter_map(|group_id| groups.get(group_id)).map(String::as_str).collect();
            names.sort_by_key(|name| name.to_lowercase());
            let name = listed(&names);
            sets.insert((reading.len() > 1, name.to_lowercase(), key.clone()), reading);

            key
        };
        members.entry(key).or_default().push(memory.clone());
    }

    let row = |key: &str, name: &str, to: Option<MemoryPlace>, can_choose: bool| {
        members.get(key).map(|held| MemoriesRow { key: key.to_string(), name: name.to_string(), here: held.len() as i64, there: 0, to, can_choose, state: MemoriesRowState::None })
    };
    let mut rows: Vec<MemoriesRow> = row(EVERY_GROUP, "Every group", Some(MemoryPlace::EveryGroup), false).into_iter().collect();

    for ((is_set, _, key), reading) in &sets {
        let mut names: Vec<&str> = reading.iter().filter_map(|group_id| groups.get(group_id)).map(String::as_str).collect();
        names.sort_by_key(|name| name.to_lowercase());
        let goal = match reading.first() {
            Some(group_id) if !is_set => goal_of_group(*group_id, &listed(&names)),
            _ => chosen(key).flatten(),
        };

        rows.extend(row(key, &listed(&names), goal.map(MemoryPlace::Group), true));
    }

    rows.extend(row(PRIVATE, "Only for private models", None, false));
    rows.extend(row(TOO_LONG, "Too long", None, false));
    rows.extend(row(GROUP_DELETED, "Group deleted", None, false));

    let group_places = groups.iter().filter_map(|(group_id, name)| Some((*group_id, goal_of_group(*group_id, name)?))).collect();

    Sorted { rows, members, group_places }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ATLAS: Uuid = Uuid::from_u128(1);
    const ORION: Uuid = Uuid::from_u128(2);
    const WORK: Uuid = Uuid::from_u128(3);
    const THERE: Uuid = Uuid::from_u128(11);
    const ELSEWHERE: Uuid = Uuid::from_u128(12);

    fn groups() -> HashMap<Uuid, String> {
        HashMap::from([(ATLAS, "atlas".to_string()), (ORION, "Orion".to_string()), (WORK, "work".to_string())])
    }

    fn rules(known: &[(Uuid, &str, bool)]) -> Rules {
        let groups: Vec<_> = known.iter().map(|(id, name, is_here)| json!({"id": id, "name": name, "is_here": is_here})).collect();

        serde_json::from_value(json!({"groups": groups, "agents": []})).unwrap()
    }

    fn memory(text: &str, scopes: &[&str]) -> OwnMemory {
        OwnMemory { id: Uuid::new_v4(), text: text.to_string(), scopes: scopes.iter().map(|scope| scope.to_string()).collect(), bank_class: None, bank_groups: None, project_name: None, conversation_id: None, created_at: DateTime::UNIX_EPOCH, updated_at: DateTime::UNIX_EPOCH }
    }

    fn in_group(group: Uuid) -> OwnMemory {
        memory("Sam tests on atlas", &[&format!("group:{group}")])
    }

    fn goals(sorted: &Sorted) -> Vec<(&str, Option<MemoryPlace>)> {
        sorted.rows.iter().map(|row| (row.name.as_str(), row.to)).collect()
    }

    #[test]
    fn every_memory_is_in_one_row_and_rows_come_in_order() {
        let banked = |class: &str, held: &[Uuid], text: &str| OwnMemory { bank_class: Some(class.to_string()), bank_groups: Some(held.to_vec()), ..memory(text, &["global"]) };
        let long = "a".repeat(MAX_MEMORY_CHARACTERS + 1);
        let memories = [
            in_group(Uuid::from_u128(99)),
            memory(&long, &["global"]),
            banked("private", &[], &long),
            memory("Both", &[&format!("group:{ORION}"), &format!("group:{ATLAS}")]),
            memory("All", &[&format!("group:{WORK}"), &format!("group:{ORION}"), &format!("group:{ATLAS}")]),
            in_group(ORION),
            banked("cloud", &[ATLAS], "Banked"),
            banked("cloud", &[], "Open"),
        ];

        let sorted = sort(&memories, &groups(), None, &HashMap::new());

        let names: Vec<(&str, i64, bool)> = sorted.rows.iter().map(|row| (row.name.as_str(), row.here, row.can_choose)).collect();
        assert_eq!(names, [("Every group", 1, false), ("atlas", 1, true), ("Orion", 1, true), ("atlas and Orion", 1, true), ("atlas, Orion and work", 1, true), ("Only for private models", 1, false), ("Too long", 1, false), ("Group deleted", 1, false)]);
        assert_eq!(sorted.rows[3].key, format!("{ATLAS}+{ORION}"));
    }

    #[test]
    fn a_group_goes_to_the_same_id_or_the_only_same_name_and_a_set_stays_until_chosen() {
        let memories = [in_group(ATLAS), in_group(ORION), in_group(WORK), memory("Both", &[&format!("group:{ORION}"), &format!("group:{ATLAS}")])];
        let known = rules(&[(ATLAS, "renamed", true), (THERE, "orion", true), (ELSEWHERE, "work", false)]);

        let sorted = sort(&memories, &groups(), Some(&known), &HashMap::new());

        assert_eq!(goals(&sorted), [("atlas", Some(MemoryPlace::Group(ATLAS))), ("Orion", Some(MemoryPlace::Group(THERE))), ("work", None), ("atlas and Orion", None)]);
        assert_eq!(sorted.group_places, HashMap::from([(ATLAS, ATLAS), (ORION, THERE)]));
    }

    #[test]
    fn a_name_that_two_groups_have_matches_neither() {
        let known = rules(&[(THERE, "orion", true), (ELSEWHERE, "ORION", true)]);

        let sorted = sort(&[in_group(ORION)], &groups(), Some(&known), &HashMap::new());

        assert_eq!(goals(&sorted), [("Orion", None)]);
    }

    #[test]
    fn a_choice_counts_while_it_is_possible() {
        let memories = [in_group(ATLAS), in_group(ORION), in_group(WORK)];
        let known = rules(&[(ATLAS, "atlas", true), (THERE, "orion", true), (ELSEWHERE, "work", false)]);
        let choices = HashMap::from([(ATLAS.to_string(), None), (ORION.to_string(), Some(ATLAS)), (WORK.to_string(), Some(ELSEWHERE))]);

        let sorted = sort(&memories, &groups(), Some(&known), &choices);

        assert_eq!(goals(&sorted), [("atlas", None), ("Orion", Some(MemoryPlace::Group(ATLAS))), ("work", None)]);
    }
}
