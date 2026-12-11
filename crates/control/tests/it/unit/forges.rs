use mycelium_control::test_support::forges::{ForgeError, normalised_base_url};
use mycelium_proto::api::ForgeKind;

#[test]
fn an_omitted_or_blank_forge_address_uses_that_forges_public_host() {
    for (kind, expected) in [(ForgeKind::Github, "https://github.com"), (ForgeKind::Gitlab, "https://gitlab.com"), (ForgeKind::Forgejo, "https://codeberg.org")] {
        for entered in [None, Some(""), Some("   ")] {
            assert_eq!(normalised_base_url(kind, entered).unwrap(), expected);
        }
    }
}

#[test]
fn a_forgejo_connection_keeps_its_entered_address() {
    assert_eq!(normalised_base_url(ForgeKind::Forgejo, Some("  https://forge.example.org/  ")).unwrap(), "https://forge.example.org");
}

#[test]
fn forgejo_failures_name_the_forge_that_refused_the_operation() {
    let rejected = ForgeError::Rejected.into_api(ForgeKind::Forgejo, "https://forge.example.org");
    let conflict = ForgeError::Conflict.into_api(ForgeKind::Forgejo, "https://forge.example.org");

    assert!(rejected.message().starts_with("Forgejo did not accept this token."));
    assert!(conflict.message().contains("changed on Forgejo"));
}
