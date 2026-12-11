use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use mycelium_control::test_support::config::Config;
use std::path::Path;
use mycelium_control::test_support::secrets::*;
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;

fn config_in(directory: &Path) -> Config {
    let values: HashMap<String, String> = [("MYCELIUM_DATABASE_URL", "postgres://x"), ("MYCELIUM_PUBLIC_URL", "http://127.0.0.1:8080"), ("MYCELIUM_DEV_LOGIN", "dev@example.com"), ("MYCELIUM_DATA_DIR", directory.to_str().unwrap())].iter().map(|(key, value)| (key.to_string(), value.to_string())).collect();

    Config::from_lookup(&|name| values.get(name).cloned()).unwrap()
}

#[test]
fn a_sealed_value_opens_to_what_was_sealed_and_never_shows_it() {
    let ring = KeyRing::parse(&generate_key(), &[]).unwrap();
    let sealed = ring.seal("glpat-example");

    assert!(sealed.starts_with(PREFIX) && !sealed.contains("glpat-example"));
    assert_eq!(ring.open(&sealed).unwrap(), "glpat-example");
}

#[test]
fn a_value_that_was_never_sealed_opens_as_it_is() {
    let ring = KeyRing::parse(&generate_key(), &[]).unwrap();

    assert_eq!(ring.open("plain-token").unwrap(), "plain-token");
}

#[test]
fn a_value_sealed_under_a_retired_key_opens_while_that_key_is_listed_and_not_after() {
    let old = generate_key();
    let sealed = KeyRing::parse(&old, &[]).unwrap().seal("old-secret");
    let rotated = KeyRing::parse(&generate_key(), std::slice::from_ref(&old)).unwrap();
    let forgotten = KeyRing::parse(&generate_key(), &[]).unwrap();

    assert_eq!(rotated.open(&sealed).unwrap(), "old-secret");
    assert!(!rotated.is_current(&sealed));
    assert!(forgotten.open(&sealed).unwrap_err().to_string().contains("MYCELIUM_SECRET_KEY_PREVIOUS"));
}

#[test]
fn a_key_that_is_not_thirty_two_bytes_is_refused() {
    assert!(KeyRing::parse(&STANDARD.encode([1u8; 16]), &[]).is_err());
}

#[test]
fn without_a_configured_key_one_is_generated_into_the_data_directory_readable_only_by_its_owner() {
    let directory = tempfile::tempdir().unwrap();
    let config = config_in(directory.path());

    let first = load(&config).unwrap();
    let second = load(&config).unwrap();
    let mode = std::fs::metadata(directory.path().join(KEY_FILE)).unwrap().permissions().mode() & 0o777;

    assert_eq!(mode, 0o600);
    assert_eq!(second.open(&first.seal("kept")).unwrap(), "kept");
}

#[test]
fn retiring_the_generated_key_keeps_the_old_one_readable() {
    let directory = tempfile::tempdir().unwrap();
    let config = config_in(directory.path());
    let sealed = load(&config).unwrap().seal("kept");

    let rotated = retire_current_key(&config).unwrap();

    assert!(!rotated.is_current(&sealed));
    assert_eq!(rotated.open(&sealed).unwrap(), "kept");
}
