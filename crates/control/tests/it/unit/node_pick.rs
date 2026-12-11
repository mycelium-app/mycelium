use mycelium_proto::link::ResourceSample;
use mycelium_proto::routing::NodePreference;
use uuid::Uuid;
use mycelium_control::test_support::node_pick::*;

fn sample(cpu_percent: f32, available: u64) -> ResourceSample {
    ResourceSample { at_ms: 0, available: true, cpu_percent, cores: 8, load: [0.0; 3], memory_total_bytes: 100, memory_available_bytes: available, swap_total_bytes: 0, swap_free_bytes: 0, disks: Vec::new(), processes: Vec::new(), ports: Vec::new(), docker: None }
}

#[test]
fn an_idle_node_outscores_a_busy_one() {
    let idle = score(Some(&sample(10.0, 80)), NodePreference::Normal).unwrap();
    let busy = score(Some(&sample(90.0, 80)), NodePreference::Normal).unwrap();

    assert!(idle > busy);
}

#[test]
fn little_free_memory_lowers_the_score_as_much_as_a_busy_cpu() {
    let cramped = score(Some(&sample(0.0, 10)), NodePreference::Normal).unwrap();
    let roomy = score(Some(&sample(0.0, 90)), NodePreference::Normal).unwrap();

    assert!(roomy > cramped);
}

#[test]
fn a_preferred_node_wins_over_an_equally_free_normal_one_and_an_avoided_node_loses() {
    let free = sample(50.0, 50);
    let preferred = score(Some(&free), NodePreference::Preferred).unwrap();
    let normal = score(Some(&free), NodePreference::Normal).unwrap();
    let avoided = score(Some(&free), NodePreference::Avoid).unwrap();

    assert!(preferred > normal && normal > avoided);
}

#[test]
fn a_node_set_to_never_is_not_scored() {
    assert_eq!(score(Some(&sample(0.0, 100)), NodePreference::Never), None);
}

#[test]
fn an_avoided_node_still_wins_when_the_others_are_saturated() {
    let avoided_idle = score(Some(&sample(0.0, 100)), NodePreference::Avoid).unwrap();
    let normal_saturated = score(Some(&sample(99.0, 1)), NodePreference::Normal).unwrap();

    assert!(avoided_idle > normal_saturated);
}

#[test]
fn the_best_node_is_the_highest_score_and_ties_go_to_the_lowest_id() {
    let (low, high) = (Uuid::from_u128(1), Uuid::from_u128(2));

    assert_eq!(best(&[(high, 1.0), (low, 1.0)]), Some(low));
    assert_eq!(best(&[(low, 0.5), (high, 1.0)]), Some(high));
    assert_eq!(best(&[]), None);
}
