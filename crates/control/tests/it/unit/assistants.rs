use mycelium_control::test_support::assistants::*;

#[test]
fn secret_names_must_be_environment_variable_names() {
    assert!(valid_secret_name("GITHUB_TOKEN").is_ok());
    assert!(valid_secret_name("_X1").is_ok());
    assert!(valid_secret_name("github_token").is_err());
    assert!(valid_secret_name("1TOKEN").is_err());
    assert!(valid_secret_name("A-B").is_err());
    assert!(valid_secret_name("").is_err());
}
