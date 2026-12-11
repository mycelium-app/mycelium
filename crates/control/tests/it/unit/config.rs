use std::path::PathBuf;
use std::time::Duration;
use anyhow::Result;
use mycelium_control::test_support::config::*;
use std::collections::HashMap;

fn config_from(pairs: &[(&str, &str)]) -> Result<Config> {
    let values: HashMap<String, String> = pairs.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect();

    Config::from_lookup(&|name| values.get(name).cloned())
}

#[test]
fn dev_login_is_refused_on_a_public_address() {
    let result = config_from(&[
        ("MYCELIUM_DATABASE_URL", "postgres://x"),
        ("MYCELIUM_PUBLIC_URL", "https://mycelium.example.com"),
        ("MYCELIUM_DEV_LOGIN", "me@example.com"),
    ]);

    assert!(result.is_err());
}

#[test]
fn dev_login_is_allowed_on_localhost_without_oidc() {
    let config = config_from(&[
        ("MYCELIUM_DATABASE_URL", "postgres://x"),
        ("MYCELIUM_PUBLIC_URL", "http://127.0.0.1:8080"),
        ("MYCELIUM_DEV_LOGIN", "me@example.com"),
    ])
    .unwrap();

    assert!(config.oidc.is_none());
    assert_eq!(config.dev_login.as_deref(), Some("me@example.com"));
}

#[test]
fn extra_origins_are_kept_as_scheme_and_host() {
    let config = config_from(&[
        ("MYCELIUM_DATABASE_URL", "postgres://x"),
        ("MYCELIUM_PUBLIC_URL", "https://mycelium.example.com"),
        ("MYCELIUM_OIDC_ISSUER", "https://id.example.com"),
        ("MYCELIUM_OIDC_CLIENT_ID", "mycelium"),
        ("MYCELIUM_EXTRA_ORIGINS", " http://mycelium.example.test/ , http://atlas.example.test:8080,"),
    ])
    .unwrap();

    assert_eq!(config.extra_origins, ["http://mycelium.example.test", "http://atlas.example.test:8080"]);
}

#[test]
fn an_extra_origin_that_is_not_an_origin_is_refused() {
    let result = config_from(&[
        ("MYCELIUM_DATABASE_URL", "postgres://x"),
        ("MYCELIUM_PUBLIC_URL", "https://mycelium.example.com"),
        ("MYCELIUM_OIDC_ISSUER", "https://id.example.com"),
        ("MYCELIUM_OIDC_CLIENT_ID", "mycelium"),
        ("MYCELIUM_EXTRA_ORIGINS", "mycelium.example.test"),
    ]);

    assert!(result.unwrap_err().to_string().contains("MYCELIUM_EXTRA_ORIGINS has mycelium.example.test, which is not an origin"));
}

#[test]
fn the_first_allowed_email_is_the_operator_unless_operators_are_listed() {
    let base = [("MYCELIUM_DATABASE_URL", "postgres://x"), ("MYCELIUM_PUBLIC_URL", "http://127.0.0.1:8080"), ("MYCELIUM_DEV_LOGIN", "dev@example.com")];
    assert!(config_from(&base).unwrap().is_operator("Dev@Example.com"));

    let mut allowed = base.to_vec();
    allowed.push(("MYCELIUM_ALLOWED_EMAILS", "Sam@example.com, alex@example.com"));
    let config = config_from(&allowed).unwrap();

    assert!(config.is_operator("sam@example.com"));
    assert!(!config.is_operator("alex@example.com"));

    allowed.push(("MYCELIUM_OPERATORS", "alex@example.com"));
    let config = config_from(&allowed).unwrap();

    assert!(config.is_operator("Alex@example.com"));
    assert!(!config.is_operator("sam@example.com"));
}

#[test]
fn allowed_emails_are_split_trimmed_and_lowercased() {
    let config = config_from(&[
        ("MYCELIUM_DATABASE_URL", "postgres://x"),
        ("MYCELIUM_PUBLIC_URL", "http://127.0.0.1:8080"),
        ("MYCELIUM_DEV_LOGIN", "me@example.com"),
        ("MYCELIUM_ALLOWED_EMAILS", " Me@Example.com, you@example.com ,"),
    ])
    .unwrap();

    assert_eq!(config.allowed_emails, ["me@example.com", "you@example.com"]);
}

#[test]
fn trusted_proxies_default_to_none_and_parse_ranges_and_single_addresses() {
    let base = [("MYCELIUM_DATABASE_URL", "postgres://x"), ("MYCELIUM_PUBLIC_URL", "http://127.0.0.1:8080"), ("MYCELIUM_DEV_LOGIN", "me@example.com")];
    assert!(config_from(&base).unwrap().trusted_proxies.is_empty());

    let mut listed = base.to_vec();
    listed.push(("MYCELIUM_TRUSTED_PROXIES", "10.0.0.0/8, ::1, 192.168.1.7"));
    let proxies = config_from(&listed).unwrap().trusted_proxies;

    assert!(proxies[0].contains("10.200.0.1".parse().unwrap()));
    assert!(!proxies[0].contains("11.0.0.1".parse().unwrap()));
    assert!(proxies[1].contains("::1".parse().unwrap()));
    assert!(proxies[2].contains("192.168.1.7".parse().unwrap()));
    assert!(!proxies[2].contains("192.168.1.8".parse().unwrap()));
}

#[test]
fn a_trusted_proxy_range_that_is_not_one_is_refused_with_a_fix() {
    let mut values = vec![("MYCELIUM_DATABASE_URL", "postgres://x"), ("MYCELIUM_PUBLIC_URL", "http://127.0.0.1:8080"), ("MYCELIUM_DEV_LOGIN", "me@example.com")];
    values.push(("MYCELIUM_TRUSTED_PROXIES", "10.0.0.0/33"));

    assert!(config_from(&values).unwrap_err().to_string().contains("prefix length"));
}

#[test]
fn the_database_pool_defaults_and_can_be_set_from_the_environment() {
    let base = [("MYCELIUM_DATABASE_URL", "postgres://x"), ("MYCELIUM_PUBLIC_URL", "http://127.0.0.1:8080"), ("MYCELIUM_DEV_LOGIN", "me@example.com")];
    let defaults = config_from(&base).unwrap();

    assert_eq!(defaults.database_pool_size, 10);
    assert_eq!(defaults.database_acquire_timeout, Duration::from_secs(3));

    let mut tuned = base.to_vec();
    tuned.push(("MYCELIUM_DATABASE_POOL_SIZE", "25"));
    tuned.push(("MYCELIUM_DATABASE_ACQUIRE_TIMEOUT_SECONDS", "30"));
    let tuned = config_from(&tuned).unwrap();

    assert_eq!(tuned.database_pool_size, 25);
    assert_eq!(tuned.database_acquire_timeout, Duration::from_secs(30));
}

#[test]
fn a_hostname_that_only_starts_with_localhost_is_not_localhost() {
    assert!(!is_localhost("http://localhost.evil.example"));
    assert!(is_localhost("http://localhost:3000"));
}

#[test]
fn the_artifact_domain_is_lowercased_and_loses_surrounding_dots() {
    let config = config_from(&[
        ("MYCELIUM_DATABASE_URL", "postgres://x"),
        ("MYCELIUM_PUBLIC_URL", "http://127.0.0.1:8080"),
        ("MYCELIUM_DEV_LOGIN", "me@example.com"),
        ("MYCELIUM_ARTIFACT_DOMAIN", " .Artifacts.Example.com. "),
    ])
    .unwrap();

    assert_eq!(config.artifact_domain.as_deref(), Some("artifacts.example.com"));
}

#[test]
fn oidc_settings_are_required_without_dev_login() {
    let result = config_from(&[("MYCELIUM_DATABASE_URL", "postgres://x"), ("MYCELIUM_PUBLIC_URL", "https://mycelium.example.com")]);

    assert!(result.unwrap_err().to_string().contains("MYCELIUM_OIDC_ISSUER"));
}

#[test]
fn defaults_apply_and_the_public_url_loses_its_trailing_slash() {
    let config = config_from(&[
        ("MYCELIUM_DATABASE_URL", "postgres://x"),
        ("MYCELIUM_PUBLIC_URL", "https://mycelium.example.com/"),
        ("MYCELIUM_OIDC_ISSUER", "https://id.example.com"),
        ("MYCELIUM_OIDC_CLIENT_ID", "mycelium"),
    ])
    .unwrap();

    assert_eq!(config.public_url, "https://mycelium.example.com");
    assert_eq!(config.listen.to_string(), "0.0.0.0:8080");
    assert_eq!(config.web_dir, PathBuf::from("/usr/share/mycelium/web"));
    assert_eq!(config.editor_dir, PathBuf::from("/usr/share/mycelium/editor"));
    assert!(config.artifact_domain.is_none());
    assert!(config.artifact_host_token.is_none());
    assert!(!config.skip_migrations);
}
