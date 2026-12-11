use mycelium_control::test_support::rfb::*;

const KEY_EVENT: [u8; 8] = [4, 1, 0, 0, 0, 0, 0, 97];
const POINTER_EVENT: [u8; 6] = [5, 1, 0, 10, 0, 10];
const REFRESH_REQUEST: [u8; 10] = [3, 1, 0, 0, 0, 0, 0, 100, 0, 100];
const CONTINUOUS_UPDATES_REQUEST: [u8; 10] = [150, 1, 0, 0, 0, 0, 0, 100, 0, 100];

fn shaken() -> ClientFilter {
    let mut filter = ClientFilter::default();

    assert_eq!(filter.pass(&[0; HANDSHAKE_LENGTH], false).len(), HANDSHAKE_LENGTH);

    filter
}

#[test]
fn the_handshake_is_forwarded_as_it_arrives_whoever_controls() {
    let mut filter = ClientFilter::default();

    assert_eq!(filter.pass(b"RFB 003.008\n", false), b"RFB 003.008\n".to_vec());
    assert_eq!(filter.pass(&[1], false), vec![1]);
    assert_eq!(filter.pass(&[1], false), vec![1]);
}

#[test]
fn input_is_dropped_while_the_agent_controls_but_the_view_keeps_updating() {
    let mut filter = shaken();
    let batch = [REFRESH_REQUEST.to_vec(), KEY_EVENT.to_vec(), POINTER_EVENT.to_vec()].concat();

    assert_eq!(filter.pass(&batch, false), REFRESH_REQUEST.to_vec());
}

#[test]
fn a_continuous_updates_request_keeps_the_view_updating_while_the_agent_controls() {
    let mut filter = shaken();
    let batch = [CONTINUOUS_UPDATES_REQUEST.to_vec(), KEY_EVENT.to_vec(), REFRESH_REQUEST.to_vec()].concat();

    assert_eq!(filter.pass(&batch, false), [CONTINUOUS_UPDATES_REQUEST.to_vec(), REFRESH_REQUEST.to_vec()].concat());
}

#[test]
fn input_passes_while_the_person_controls() {
    let mut filter = shaken();

    assert_eq!(filter.pass(&KEY_EVENT, true), KEY_EVENT.to_vec());
    assert_eq!(filter.pass(&POINTER_EVENT, true), POINTER_EVENT.to_vec());
}

#[test]
fn a_message_split_across_frames_is_judged_whole() {
    let mut filter = shaken();

    assert!(filter.pass(&KEY_EVENT[..3], false).is_empty());
    assert!(filter.pass(&KEY_EVENT[3..], false).is_empty());
    assert_eq!(filter.pass(&POINTER_EVENT, true), POINTER_EVENT.to_vec());
}

#[test]
fn an_unrecognised_message_is_dropped_for_the_agent_and_forwarded_for_the_person() {
    let mut agent = shaken();
    let mut person = shaken();

    assert!(agent.pass(&[200, 1, 2], false).is_empty());
    assert!(agent.pass(&KEY_EVENT, false).is_empty());
    assert_eq!(person.pass(&[200, 1, 2], true), vec![200, 1, 2]);
}
