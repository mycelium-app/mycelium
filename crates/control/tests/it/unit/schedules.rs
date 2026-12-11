use chrono_tz::Tz;
use mycelium_control::test_support::schedules::*;

fn utc(text: &str) -> chrono::DateTime<chrono::Utc> {
    text.parse().unwrap()
}

#[test]
fn presets_become_cron_expressions_and_anything_else_is_not_a_preset() {
    assert_eq!(preset_cron("Weekdays at 20:00").as_deref(), Some("0 20 * * 1-5"));
    assert_eq!(preset_cron("daily at 9:05").as_deref(), Some("5 9 * * *"));
    assert_eq!(preset_cron("Fridays at 16:00").as_deref(), Some("0 16 * * 5"));
    assert_eq!(preset_cron("every 15 minutes").as_deref(), Some("*/15 * * * *"));
    assert_eq!(preset_cron("every 2 hours").as_deref(), Some("0 */2 * * *"));

    for text in ["weekdays at 25:00", "daily at noon", "every 0 minutes", "every 60 minutes", "every day", "fortnightly"] {
        assert_eq!(preset_cron(text), None, "{text}");
    }
}

#[test]
fn a_cron_expression_is_described_the_way_a_preset_names_it() {
    assert_eq!(describe_cron("0 8 * * 1-5"), "Weekdays at 08:00");
    assert_eq!(describe_cron("5 9 * * *"), "Daily at 09:05");
    assert_eq!(describe_cron("0 16 * * 5"), "Fridays at 16:00");
    assert_eq!(describe_cron("*/15 * * * *"), "Every 15 minutes");
    assert_eq!(describe_cron("0 */2 * * *"), "Every 2 hours");
    assert_eq!(describe_cron("0 8 1 * *"), "0 8 1 * *");
}

#[test]
fn a_schedule_keeps_its_local_time_across_the_clocks_going_forward_and_back() {
    let london = Tz::Europe__London;

    let before_spring = next_run_after("0 20 * * *", london, utc("2026-03-27T12:00:00Z")).unwrap();
    let after_spring = next_run_after("0 20 * * *", london, utc("2026-03-28T21:00:00Z")).unwrap();
    let before_autumn = next_run_after("0 20 * * *", london, utc("2026-10-24T12:00:00Z")).unwrap();
    let after_autumn = next_run_after("0 20 * * *", london, utc("2026-10-25T21:00:00Z")).unwrap();

    assert_eq!(before_spring, utc("2026-03-27T20:00:00Z"));
    assert_eq!(after_spring, utc("2026-03-29T19:00:00Z"));
    assert_eq!(before_autumn, utc("2026-10-24T19:00:00Z"));
    assert_eq!(after_autumn, utc("2026-10-26T20:00:00Z"));
}

#[test]
fn weekday_schedules_skip_the_weekend_in_the_zone_and_not_in_utc() {
    let sydney = Tz::Australia__Sydney;

    let next = next_run_after("0 8 * * 1-5", sydney, utc("2026-10-23T22:00:00Z")).unwrap();

    assert_eq!(next, utc("2026-10-25T21:00:00Z"));
}
