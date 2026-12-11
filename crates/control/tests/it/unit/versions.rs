use mycelium_control::test_support::versions::*;

#[test]
fn a_version_is_newer_by_number_not_by_text() {
    assert_eq!(newer("v0.1.9", Some("v0.1.10".into())).as_deref(), Some("v0.1.10"));
    assert_eq!(newer("v0.1.10", Some("v0.1.9".into())), None);
    assert_eq!(newer("v0.1.10", Some("v0.1.10".into())), None);
}

#[test]
fn the_installed_version_may_carry_a_package_name_or_a_v() {
    assert_eq!(newer("@agentclientprotocol/codex-acp 2.2.2", Some("2.3.0".into())).as_deref(), Some("2.3.0"));
    assert_eq!(newer("0.94.0", Some("v0.95.0".into())).as_deref(), Some("v0.95.0"));
}

#[test]
fn a_release_is_newer_than_its_own_prerelease() {
    assert_eq!(newer("1.0.0-rc.1", Some("1.0.0".into())).as_deref(), Some("1.0.0"));
    assert_eq!(newer("1.0.0", Some("1.0.0-rc.1".into())), None);
}

#[test]
fn nothing_is_newer_when_either_side_is_not_a_version() {
    assert_eq!(newer("a1b2c3d", Some("v0.1.16".into())), None);
    assert_eq!(newer("v0.1.0", Some("<html>".into())), None);
    assert_eq!(newer("v0.1.0", None), None);
}
