use chrono::DateTime;
use chrono::Duration;
use chrono::Utc;
use mycelium_proto::conversation::AgentId;
use mycelium_control::test_support::usage_history::*;

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn reading(time: &str, percent: f64, resets: &str) -> Reading {
    Reading { at: at(time), percent, resets_at: Some(at(resets)) }
}

fn turn(time: &str, tokens: i64) -> Turn {
    Turn { at: at(time), tokens, cost_usd: Some(tokens as f64 / 1000.0) }
}

#[test]
fn readings_that_share_a_reset_time_are_one_window_and_a_new_reset_time_starts_the_next() {
    let found = cycles(
        &[
            reading("2026-10-26T08:05:00Z", 2.0, "2026-10-26T13:00:00.200Z"),
            reading("2026-10-26T10:00:00Z", 30.0, "2026-10-26T13:00:00.900Z"),
            reading("2026-10-26T13:10:00Z", 1.0, "2026-10-26T18:00:00Z"),
        ],
        Duration::hours(5),
    );

    assert_eq!(found.len(), 2);
    assert_eq!((found[0].peak_percent, found[0].started_at), (30.0, at("2026-10-26T08:00:00.200Z")));
    assert_eq!(found[1].first_percent, 1.0);
}

#[test]
fn a_fall_in_percent_without_reset_times_starts_a_new_window() {
    let found = cycles(
        &[
            Reading { at: at("2026-10-26T08:00:00Z"), percent: 40.0, resets_at: None },
            Reading { at: at("2026-10-26T09:00:00Z"), percent: 60.0, resets_at: None },
            Reading { at: at("2026-10-26T14:00:00Z"), percent: 3.0, resets_at: None },
        ],
        Duration::hours(5),
    );

    assert_eq!(found.iter().map(|cycle| cycle.peak_percent).collect::<Vec<_>>(), [60.0, 3.0]);
}

#[test]
fn tokens_per_point_divides_the_tokens_between_the_first_and_last_reading_by_the_rise() {
    let cycle = &cycles(&[reading("2026-10-26T08:00:00Z", 10.0, "2026-10-26T13:00:00Z"), reading("2026-10-26T10:00:00Z", 30.0, "2026-10-26T13:00:00Z")], Duration::hours(5))[0];
    let turns = [turn("2026-10-26T07:00:00Z", 999_999), turn("2026-10-26T09:00:00Z", 1_000_000), turn("2026-10-26T10:00:00Z", 1_000_000)];

    assert_eq!(tokens_per_point(cycle, &turns), Some(100_000.0));
}

#[test]
fn a_window_that_rose_less_than_five_points_gives_no_sample() {
    let cycle = &cycles(&[reading("2026-10-26T08:00:00Z", 10.0, "2026-10-26T13:00:00Z"), reading("2026-10-26T10:00:00Z", 14.0, "2026-10-26T13:00:00Z")], Duration::hours(5))[0];

    assert_eq!(tokens_per_point(cycle, &[turn("2026-10-26T09:00:00Z", 500_000)]), None);
}

#[test]
fn the_median_of_an_even_count_is_the_mean_of_the_middle_two() {
    assert_eq!((median(vec![3.0, 1.0, 2.0]), median(vec![4.0, 1.0, 2.0, 3.0]), median(vec![])), (Some(2.0), Some(2.5), None));
}

#[test]
fn only_a_published_plan_has_a_price() {
    assert_eq!((plan_price(AgentId::Claude, "max_5x"), plan_price(AgentId::Codex, "pro"), plan_price(AgentId::Claude, "enterprise")), (Some(100.0), Some(200.0), None));
}

#[test]
fn the_cost_of_a_window_adds_up_only_the_turns_that_have_one() {
    let turns = [turn("2026-10-26T09:00:00Z", 1_000), Turn { at: at("2026-10-26T09:30:00Z"), tokens: 5, cost_usd: None }];

    assert_eq!(cost_between(&turns, at("2026-10-26T08:00:00Z"), at("2026-10-26T13:00:00Z")), Some(1.0));
    assert_eq!(cost_between(&turns, at("2026-10-27T08:00:00Z"), at("2026-10-27T13:00:00Z")), None);
}
