use tokio::sync::oneshot;
use uuid::Uuid;
use mycelium_control::test_support::state::*;

#[test]
fn terminal_offsets_continue_from_the_total_the_node_reported() {
    let hub = Hub::default();
    let terminal_id = Uuid::new_v4();
    hub.track_terminal(terminal_id, Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4(), 300_000);

    assert_eq!(hub.append_terminal_output(terminal_id, b"abc"), Some(300_000));
    assert_eq!(hub.append_terminal_output(terminal_id, b"de"), Some(300_003));
}

#[test]
fn a_backup_requested_while_one_runs_makes_it_run_again_once() {
    let hub = Hub::default();
    let assistant = Uuid::new_v4();

    assert!(hub.begin_backup(assistant));
    assert!(!hub.begin_backup(assistant));
    assert!(!hub.begin_backup(assistant));
    assert!(hub.end_backup(assistant));
    assert!(!hub.end_backup(assistant));
    assert!(hub.begin_backup(assistant));
}

#[test]
fn an_answer_from_another_node_is_ignored() {
    let pending = PendingRequests::<String>::default();
    let asked = Uuid::new_v4();
    let (request_id, mut answered) = pending.register(asked);

    pending.answer(Uuid::new_v4(), request_id, "wrong".into());

    assert!(answered.try_recv().is_err());

    pending.answer(asked, request_id, "right".into());

    assert_eq!(answered.try_recv().ok().as_deref(), Some("right"));
}

#[test]
fn a_forgotten_request_is_dropped() {
    let pending = PendingRequests::<String>::default();
    let asked = Uuid::new_v4();
    let (request_id, mut answered) = pending.register(asked);

    pending.forget(request_id);
    pending.answer(asked, request_id, "late".into());

    assert!(matches!(answered.try_recv(), Err(oneshot::error::TryRecvError::Closed)));
}
