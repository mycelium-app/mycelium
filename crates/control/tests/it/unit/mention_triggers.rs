use uuid::Uuid;
use mycelium_control::test_support::mention_triggers::*;

fn rule(position: i32, server_id: Option<Uuid>, guild: Option<&str>, senders: &[&str]) -> TriggerRow {
    TriggerRow {
        id: Uuid::new_v4(),
        integration: "discord".to_string(),
        position,
        server_id,
        guild_id: guild.map(str::to_string),
        guild_name: None,
        assistant_id: Some(Uuid::new_v4()),
        project_id: None,
        agent: None,
        channels: Vec::new(),
        senders: senders.iter().map(|sender| sender.to_string()).collect(),
        sender_names: Vec::new(),
        created_at: chrono::Utc::now(),
    }
}

fn mention(guild: Option<&str>, author: &str) -> Mention {
    Mention { id: "100".to_string(), direct: guild.is_none(), guild: guild.map(str::to_string), channel: "20".to_string(), author_id: author.to_string(), author: author.to_string(), content: "hello".to_string() }
}

#[test]
fn the_first_rule_that_matches_wins_even_when_a_later_one_also_matches() {
    let account = Uuid::new_v4();
    let rules = vec![rule(0, None, Some("70"), &["2"]), rule(1, None, Some("70"), &[]), rule(2, None, None, &[])];

    assert_eq!(first_match(&rules, account, &mention(Some("70"), "2")).map(|rule| rule.position), Some(0));
    assert_eq!(first_match(&rules, account, &mention(Some("70"), "3")).map(|rule| rule.position), Some(1));
    assert_eq!(first_match(&rules, account, &mention(Some("71"), "3")).map(|rule| rule.position), Some(2));
}

#[test]
fn any_server_also_takes_direct_messages_and_a_named_server_does_not() {
    let account = Uuid::new_v4();
    let named = vec![rule(0, None, Some("70"), &[])];
    let any = vec![rule(0, None, None, &[])];

    assert!(first_match(&named, account, &mention(None, "2")).is_none());
    assert!(first_match(&any, account, &mention(None, "2")).is_some());
}

#[test]
fn an_empty_sender_list_means_everyone_and_nothing_matching_is_ignored() {
    let account = Uuid::new_v4();
    let rules = vec![rule(0, None, Some("70"), &["2"])];

    assert!(first_match(&rules, account, &mention(Some("70"), "3")).is_none());
    assert!(first_match(&[rule(0, None, Some("70"), &[])], account, &mention(Some("70"), "3")).is_some());
}

#[test]
fn a_rule_kept_for_one_account_ignores_the_others() {
    let (kept, other) = (Uuid::new_v4(), Uuid::new_v4());
    let rules = vec![rule(0, Some(kept), None, &[])];

    assert!(first_match(&rules, kept, &mention(Some("70"), "2")).is_some());
    assert!(first_match(&rules, other, &mention(Some("70"), "2")).is_none());
}
