use chrono::TimeZone;
use chrono::Duration;
use chrono::NaiveDateTime;
use chrono::Utc;
use chrono_tz::Tz;
use mycelium_proto::api::Hours;
use mycelium_proto::api::HoursDay;
use mycelium_control::test_support::wellness::*;

fn at(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap()
}

fn workdays() -> Hours {
    Hours { always_open: false, ..default_hours() }
}

fn night_shift() -> Hours {
    Hours { always_open: false, days: (0..7u8).map(|weekday| HoursDay { weekday, closed: false, opens: "22:00".into(), closes: "06:00".into() }).collect() }
}

#[test]
fn always_open_hours_are_open_at_any_time() {
    assert!(is_open(&default_hours(), at("2026-10-31 03:00")));
}

#[test]
fn weekday_hours_close_in_the_evening_and_stay_closed_at_the_weekend() {
    assert!(is_open(&workdays(), at("2026-10-27 09:00")));
    assert!(is_open(&workdays(), at("2026-10-27 17:59")));
    assert!(!is_open(&workdays(), at("2026-10-27 18:00")));
    assert!(!is_open(&workdays(), at("2026-10-27 08:59")));
    assert!(!is_open(&workdays(), at("2026-10-31 12:00")));
}

#[test]
fn a_closing_time_before_the_opening_time_runs_past_midnight() {
    assert!(is_open(&night_shift(), at("2026-10-27 23:00")));
    assert!(is_open(&night_shift(), at("2026-10-28 05:59")));
    assert!(!is_open(&night_shift(), at("2026-10-28 06:00")));
}

#[test]
fn closing_at_24_00_covers_the_last_minute_of_the_day() {
    let mut hours = workdays();

    hours.days[1].closes = "24:00".into();

    assert!(is_open(&hours, at("2026-10-27 23:59")));
    assert!(!is_open(&hours, at("2026-10-28 00:00")));
}

#[test]
fn the_next_change_is_the_closing_time_while_open_and_the_opening_time_while_closed() {
    assert_eq!(next_change(&[&workdays()], at("2026-10-27 12:00")), Some(at("2026-10-27 18:00")));
    assert_eq!(next_change(&[&workdays()], at("2026-10-27 19:00")), Some(at("2026-10-28 09:00")));
    assert_eq!(next_change(&[&workdays()], at("2026-10-30 19:00")), Some(at("2026-11-02 09:00")));
    assert_eq!(next_change(&[&default_hours()], at("2026-10-27 12:00")), None);
}

#[test]
fn a_group_is_closed_while_the_app_is_closed_unless_it_was_opened_out_of_hours() {
    let app = workdays();
    let group = default_hours();
    let evening = Utc.with_ymd_and_hms(2026, 10, 27, 19, 0, 0).unwrap();

    assert!(!status_of(&app, Some(&group), None, Tz::UTC, evening).open_now);
    assert!(status_of(&app, Some(&group), Some(evening + Duration::minutes(10)), Tz::UTC, evening).open_now);
    assert!(!status_of(&app, Some(&group), Some(evening - Duration::minutes(1)), Tz::UTC, evening).open_now);
}
