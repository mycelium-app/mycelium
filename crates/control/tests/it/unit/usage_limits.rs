use chrono::DateTime;
use chrono::Utc;
use chrono_tz::Tz;
use mycelium_proto::conversation::UsageWindow;
use mycelium_control::test_support::usage_limits::*;

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn detected(message: &str, now: &str) -> Option<UsageLimit> {
    detect(message, at(now), Tz::UTC)
}

fn window(name: &str, used: f64, resets: &str) -> UsageWindow {
    UsageWindow { name: name.into(), used_percent: used, resets_at: Some(at(resets)), rate_per_hour: None, runs_out_at: None }
}

#[test]
fn a_limit_without_a_reset_waits_for_the_fullest_window_and_never_for_a_quiet_weekly_one() {
    let now = at("2026-12-07T15:00:00Z");
    let five_hour_read_before_its_reset = window("five_hour", 100.0, "2026-12-07T14:40:00Z");
    let quiet_week = window("seven_day", 12.0, "2026-12-12T15:00:00Z");

    assert_eq!(limiting_reset(&[five_hour_read_before_its_reset, quiet_week.clone()], "usage", now), Some(at("2026-12-07T16:00:00Z")));
    assert_eq!(limiting_reset(&[window("five_hour", 100.0, "2026-12-07T20:40:00Z"), quiet_week], "usage", now), Some(at("2026-12-07T20:40:00Z")));
    assert_eq!(limiting_reset(&[window("five_hour", 40.0, "2026-12-07T20:40:00Z"), window("seven_day", 100.0, "2026-12-09T18:00:00Z")], "seven_day", now), Some(at("2026-12-09T18:00:00Z")));
    assert_eq!(limiting_reset(&[window("seven_day", 12.0, "2026-12-12T15:00:00Z")], "usage", now), Some(at("2026-12-07T16:00:00Z")));
    assert_eq!(limiting_reset(&[], "usage", now), None);
}

#[test]
fn a_session_limit_without_a_date_resets_later_today_in_its_zone() {
    let limit = detected("Internal error: You've hit your session limit · resets 4:30pm (Europe/London)", "2026-10-23T12:00:00Z").unwrap();

    assert_eq!(limit, UsageLimit { window: "five_hour".into(), resets_at: Some(at("2026-10-23T15:30:00Z")) });
}

#[test]
fn a_time_that_has_passed_today_means_tomorrow() {
    let limit = detected("You've hit your session limit · resets 4:30pm (Europe/London)", "2026-10-23T16:00:00Z").unwrap();

    assert_eq!(limit.resets_at, Some(at("2026-10-24T15:30:00Z")));
}

#[test]
fn a_reset_just_after_midnight_is_found_across_midnight() {
    let limit = detected("You've hit your session limit · resets 12:15am (Europe/London)", "2026-10-23T22:50:00Z").unwrap();

    assert_eq!(limit.resets_at, Some(at("2026-10-23T23:15:00Z")));
}

#[test]
fn other_zones_are_read_as_their_own_local_time() {
    let limit = detected("You've hit your session limit · resets 9am (America/New_York)", "2026-10-23T05:00:00Z").unwrap();

    assert_eq!(limit.resets_at, Some(at("2026-10-23T13:00:00Z")));
}

#[test]
fn a_weekly_limit_with_a_date_resets_on_that_date() {
    let limit = detected("You've hit your weekly limit · resets Oct 28, 9am (Europe/London)", "2026-10-23T12:00:00Z").unwrap();

    assert_eq!(limit, UsageLimit { window: "seven_day".into(), resets_at: Some(at("2026-10-28T09:00:00Z")) });
}

#[test]
fn a_date_that_has_passed_this_year_means_next_year() {
    let limit = detected("You've hit your weekly limit · resets Jan 2 at 9am (UTC)", "2026-12-30T12:00:00Z").unwrap();

    assert_eq!(limit.resets_at, Some(at("2027-01-02T09:00:00Z")));
}

#[test]
fn an_opus_limit_is_its_own_window() {
    let limit = detected("You've hit your Opus limit · resets 3pm (UTC)", "2026-10-23T12:00:00Z").unwrap();

    assert_eq!(limit.window, "seven_day_opus");
}

#[test]
fn a_message_without_a_zone_uses_the_fallback_zone() {
    let limit = detect("You've hit your session limit · resets 4:30pm", at("2026-10-23T12:00:00Z"), Tz::Europe__London).unwrap();

    assert_eq!(limit.resets_at, Some(at("2026-10-23T15:30:00Z")));
}

#[test]
fn the_older_message_carries_the_reset_as_an_epoch() {
    let limit = detected("Claude AI usage limit reached|1792000000", "2026-10-23T12:00:00Z").unwrap();

    assert_eq!(limit.resets_at, DateTime::from_timestamp(1792000000, 0));
}

#[test]
fn a_usage_limit_without_a_reset_time_is_still_a_usage_limit() {
    let limit = detected("You've hit your usage limit. Upgrade to Pro or try again later.", "2026-10-23T12:00:00Z").unwrap();

    assert_eq!(limit, UsageLimit { window: "usage".into(), resets_at: None });
}

#[test]
fn exhausted_credits_are_a_limit_without_a_reset_time() {
    let limit = detected("This workspace is out of credits. Refill the balance to continue.", "2026-10-23T12:00:00Z").unwrap();

    assert_eq!(limit, UsageLimit { window: "credits".into(), resets_at: None });
}

#[test]
fn other_failures_are_not_usage_limits() {
    assert_eq!(detected("Internal error: the keeper is unreachable", "2026-10-23T12:00:00Z"), None);
    assert_eq!(detected("The agent could not start: Method not found", "2026-10-23T12:00:00Z"), None);
}

#[test]
fn the_refusals_of_each_agent_are_recognised_as_a_whole_reply() {
    for refusal in [
        "You've hit your session limit · resets 4:30pm (Europe/London)",
        "You\u{2019}ve hit your weekly limit · resets Oct 28, 9am (Europe/London)",
        "You've hit your Opus limit · resets 3pm (UTC)",
        "You've hit your limit · resets 3pm (UTC)",
        "Internal error: You've hit your session limit · resets 4:30pm (UTC)",
        "Claude AI usage limit reached|1792000000",
        "5-hour limit reached ∙ resets 3am",
        "You've hit your usage limit. Upgrade to Pro or try again later.",
        "You've hit your usage limit for GPT-6. Try again later.",
        "Your workspace is out of credits. Add credits to keep going.",
        "This workspace is out of credits. Refill the balance to continue.",
        "You're out of Vibe allowance. It resets on January 3, 2027.",
    ] {
        assert_eq!(refusal_in_reply(refusal), Some(refusal));
        assert!(detected(refusal, "2026-12-30T12:00:00Z").is_some(), "{refusal}");
    }
}

#[test]
fn a_refusal_after_other_text_is_found_on_its_own_line_and_joined_to_the_text_before_it() {
    let refusal = "You've hit your session limit · resets 4:30pm (UTC)";

    assert_eq!(refusal_in_reply(&format!("I will read the file.\n\n{refusal}\n")), Some(refusal));
    assert_eq!(refusal_in_reply(&format!("I will read the file.{refusal}")), Some(refusal));
}

#[test]
fn a_reply_that_writes_about_limits_is_not_a_refusal() {
    for reply in [
        "Claude 1 has used 74% of its weekly limit.",
        "The build is done.\n\nThe account has used 74% of its weekly limit, so I start no new agents.",
        "The chat stopped with \"You've hit your session limit · resets 3pm (UTC)\".",
        "The chat said: You've hit your weekly limit · resets 3pm (UTC)",
        "You've hit your weekly limit on Claude 1, so I moved the work to Claude 2.",
        "Weekly limit: 60%",
        "The 5-hour limit reached 80% at noon.",
        "The review could not run because your workspace is out of credits.",
        "- You've hit your usage limit",
    ] {
        assert_eq!(refusal_in_reply(reply), None, "{reply}");
    }
}
