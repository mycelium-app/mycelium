use mycelium_control::test_support::lastfm::signature;

#[test]
fn api_sig_sorts_parameters_and_appends_the_secret() {
    let parameters = [("method", "auth.getSession".to_string()), ("token", "abc".to_string()), ("api_key", "key".to_string()), ("format", "json".to_string())];

    assert_eq!(signature(&parameters, "secret"), "6629efc98b97f7c35ff32314185ffaa1");
}
