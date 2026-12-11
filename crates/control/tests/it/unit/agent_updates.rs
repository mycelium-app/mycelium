use std::time::Duration;
use std::time::Instant;
use mycelium_control::test_support::agent_updates::*;

#[test]
fn the_same_update_is_offered_again_after_a_wait_that_doubles_up_to_a_day() {
    let start = Instant::now();
    let hour = Duration::from_secs(3600);
    let first = Offer::next(None, "2.0.0", start, hour).unwrap();
    let second = Offer::next(Some(&first), "2.0.0", start + hour, hour).unwrap();
    let tenth = Offer { attempts: 10, ..first.clone() };

    assert!(Offer::next(Some(&first), "2.0.0", start + hour / 2, hour).is_none());
    assert!(Offer::next(Some(&second), "2.0.0", start + hour * 2, hour).is_none());
    assert!(Offer::next(Some(&second), "2.0.0", start + hour * 3, hour).is_some());
    assert!(Offer::next(Some(&tenth), "2.0.0", start + hour * 23, hour).is_none());
    assert!(Offer::next(Some(&tenth), "2.0.0", start + hour * 24, hour).is_some());
}

#[test]
fn a_newer_release_is_offered_at_once() {
    let start = Instant::now();
    let first = Offer::next(None, "2.0.0", start, LONGEST_RETRY).unwrap();

    assert_eq!(Offer::next(Some(&first), "2.1.0", start, LONGEST_RETRY).unwrap().attempts, 1);
}
