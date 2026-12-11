use mycelium_control::test_support::stoat::*;

#[test]
fn the_events_address_must_sit_on_the_servers_own_domain() {
    let events = |address: &str| url::Url::parse(address).unwrap();

    assert!(events_host_belongs_to(&events("wss://stoat.chat/events"), "https://stoat.chat/api"));
    assert!(events_host_belongs_to(&events("wss://ws.stoat.chat"), "https://api.stoat.chat"));
    assert!(events_host_belongs_to(&events("ws://127.0.0.1:9000"), "http://127.0.0.1:9001"));
    assert!(!events_host_belongs_to(&events("wss://evil.example.net/events"), "https://api.stoat.chat"));
    assert!(!events_host_belongs_to(&events("wss://stoat.chat.evil.example.net"), "https://stoat.chat"));
    assert!(!events_host_belongs_to(&events("ws://127.0.0.2:9000"), "http://127.0.0.1:9001"));
}
