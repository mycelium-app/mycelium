use chrono::DateTime;
use chrono::Utc;
use mycelium_proto::conversation::UsageWindow;
use sqlx::types::Json;
use uuid::Uuid;
use mycelium_control::test_support::routing::*;

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn window(name: &str, used: f64, resets: Option<&str>) -> UsageWindow {
    UsageWindow { name: name.into(), used_percent: used, resets_at: resets.map(at), rate_per_hour: None, runs_out_at: None }
}

fn candidate(account: &str, five_used: Option<f64>, week_used: Option<f64>) -> Candidate {
    let now = at("2026-10-27T12:00:00Z");
    let windows: Vec<UsageWindow> = [five_used.map(|used| window(FIVE_HOUR, used, None)), week_used.map(|used| window(SEVEN_DAY, used, None))].into_iter().flatten().collect();

    Candidate { node_id: Uuid::nil(), account: account.into(), usage: usage_of(&windows, now), out_of_credits: false }
}

#[test]
fn the_account_with_the_most_five_hour_usage_left_wins_then_the_weekly_window_breaks_a_tie() {
    let accounts = [candidate("a", Some(60.0), Some(10.0)), candidate("b", Some(20.0), Some(90.0)), candidate("c", Some(20.0), Some(40.0))];

    assert_eq!(best(&accounts).map(|chosen| chosen.account.as_str()), Some("c"));
}

#[test]
fn an_account_at_a_limit_is_never_chosen_while_another_has_usage() {
    let accounts = [candidate("full", Some(100.0), Some(10.0)), candidate("weekly", Some(5.0), Some(100.0)), candidate("ok", Some(95.0), Some(95.0))];

    assert_eq!(best(&accounts).map(|chosen| chosen.account.as_str()), Some("ok"));
    assert_eq!(best(&accounts[..2]), None);
}

#[test]
fn an_account_with_unknown_usage_ranks_after_one_with_a_reading() {
    let accounts = [candidate("unknown", None, None), candidate("known", Some(90.0), Some(90.0))];

    assert_eq!(best(&accounts).map(|chosen| chosen.account.as_str()), Some("known"));
    assert_eq!(best(&accounts[..1]).map(|chosen| chosen.account.as_str()), Some("unknown"));
}

#[test]
fn a_window_that_has_reset_counts_as_unused() {
    let now = at("2026-10-27T12:00:00Z");
    let usage = usage_of(&[window(FIVE_HOUR, 100.0, Some("2026-10-27T11:00:00Z"))], now);

    assert!(!usage.limited);
    assert_eq!(usage.five_left, Some(100.0));
}

#[test]
fn the_account_whose_weekly_window_resets_sooner_wins_while_both_have_usage() {
    let now = at("2026-11-04T13:00:00Z");
    let candidate = |account: &str, week_used: f64, resets: &str| Candidate { node_id: Uuid::nil(), account: account.into(), usage: usage_of(&[window(FIVE_HOUR, 2.0, None), window(SEVEN_DAY, week_used, Some(resets))], now), out_of_credits: false };
    let soon = candidate("work", 81.0, "2026-11-04T15:00:00Z");
    let later = candidate("home", 41.0, "2026-11-07T15:00:00Z");
    let spent = candidate("spent", 100.0, "2026-11-04T14:00:00Z");

    assert_eq!(best(&[later.clone(), soon.clone()]).map(|chosen| chosen.account.as_str()), Some("work"));
    assert_eq!(best(&[later, spent]).map(|chosen| chosen.account.as_str()), Some("home"));
}

#[test]
fn equal_standing_is_settled_by_account_name_so_the_choice_is_stable() {
    let accounts = [candidate("b", Some(10.0), Some(10.0)), candidate("a", Some(10.0), Some(10.0))];

    assert_eq!(best(&accounts).map(|chosen| chosen.account.as_str()), Some("a"));
}

fn reading(windows: Vec<UsageWindow>, read_at: &str, out_of_credits: Option<bool>, recorded_at: Option<&str>, limited_until: Option<&str>) -> LoginReading {
    LoginReading { agent: "claude".into(), node_id: Uuid::nil(), account: "sam@example.com".into(), usage_windows: Json(windows), usage_left: None, usage_read_at: Some(at(read_at)), out_of_credits, limit_recorded_at: recorded_at.map(at), limited_until: limited_until.map(at) }
}

#[test]
fn a_recorded_limit_gives_way_to_a_later_reading_with_room_in_every_window() {
    let now = at("2026-12-07T19:45:00Z");
    let windows = vec![window(FIVE_HOUR, 80.0, Some("2026-12-07T20:40:00Z")), window(SEVEN_DAY, 12.0, Some("2026-12-12T15:00:00Z"))];

    assert!(!usage_of_login(&reading(windows, "2026-12-07T19:44:00Z", None, Some("2026-12-07T14:34:00Z"), Some("2026-12-12T15:01:00Z")), now).limited);
}

#[test]
fn a_recorded_limit_gives_way_only_to_a_reading_with_room_taken_after_it_and_holds_while_a_window_is_spent_or_usage_is_unknown() {
    let now = at("2026-12-07T19:45:00Z");
    let room = vec![window(FIVE_HOUR, 10.0, Some("2026-12-07T22:20:00Z"))];
    let spent = vec![window(FIVE_HOUR, 100.0, Some("2026-12-07T22:20:00Z"))];

    assert!(usage_of_login(&reading(room.clone(), "2026-12-07T19:30:00Z", None, Some("2026-12-07T19:40:00Z"), Some("2026-12-07T22:21:00Z")), now).limited);
    assert!(!usage_of_login(&reading(room, "2026-12-07T19:44:00Z", None, Some("2026-12-07T19:40:00Z"), Some("2026-12-07T22:21:00Z")), now).limited);
    assert!(usage_of_login(&reading(spent, "2026-12-07T19:44:00Z", None, Some("2026-12-07T19:40:00Z"), Some("2026-12-07T22:21:00Z")), now).limited);
    assert!(usage_of_login(&reading(vec![], "2026-12-07T19:44:00Z", None, Some("2026-12-07T19:40:00Z"), Some("2026-12-07T22:21:00Z")), now).limited);
}

#[test]
fn an_empty_credit_balance_alone_leaves_a_codex_account_usable() {
    let now = at("2026-12-07T19:45:00Z");
    let windows = vec![window(FIVE_HOUR, 0.0, Some("2026-12-08T00:45:00Z")), window(SEVEN_DAY, 16.0, Some("2026-12-11T09:00:00Z"))];

    assert!(!usage_of_login(&reading(windows, "2026-12-07T19:44:00Z", Some(true), None, None), now).limited);
}

#[test]
fn a_credits_refusal_gives_way_to_a_contradictory_reading_and_holds_while_a_window_is_spent_or_the_balance_is_still_empty() {
    let now = at("2026-12-07T19:45:00Z");
    let room = vec![window(FIVE_HOUR, 0.0, Some("2026-12-07T23:45:00Z")), window(SEVEN_DAY, 0.0, Some("2026-12-11T09:00:00Z"))];
    let spent = vec![window(FIVE_HOUR, 100.0, Some("2026-12-07T23:45:00Z"))];

    assert!(!usage_of_login(&reading(room.clone(), "2026-12-07T19:44:00Z", Some(true), Some("2026-12-07T21:49:00Z"), None), now).limited);
    assert!(!usage_of_login(&reading(room.clone(), "2026-12-07T19:44:00Z", Some(false), Some("2026-12-07T19:00:00Z"), None), now).limited);
    assert!(usage_of_login(&reading(room, "2026-12-07T19:44:00Z", Some(true), Some("2026-12-07T19:00:00Z"), None), now).limited);
    assert!(usage_of_login(&reading(spent, "2026-12-07T19:44:00Z", Some(true), Some("2026-12-07T19:00:00Z"), None), now).limited);
    assert!(usage_of_login(&reading(vec![], "2026-12-07T19:44:00Z", Some(true), Some("2026-12-07T19:00:00Z"), None), now).limited);
    assert!(!usage_of_login(&reading(vec![], "2026-12-07T19:44:00Z", Some(false), Some("2026-12-07T19:00:00Z"), None), now).limited);
}
