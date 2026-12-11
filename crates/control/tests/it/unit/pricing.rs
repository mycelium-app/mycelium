use mycelium_control::test_support::pricing::*;

#[test]
fn a_model_id_with_a_date_suffix_uses_the_longest_matching_price() {
    let tokens = Tokens { input: 1_000_000, output: 1_000_000, cache_read: 1_000_000, cache_write_5m: 1_000_000, cache_write_1h: 1_000_000 };

    assert_eq!(estimated_cost("claude-opus-5-5-20261001", &tokens), Some(4.0 + 20.0 + 0.2 + 5.0 + 8.0));
    assert_eq!(estimated_cost("claude-opus-5", &tokens), Some(5.0 + 25.0 + 0.5 + 6.25 + 10.0));
    assert_eq!(estimated_cost("gpt-5.4-mini", &Tokens { input: 1_000_000, ..Tokens::default() }), Some(0.75));
}

#[test]
fn an_unknown_model_has_no_cost() {
    assert_eq!(estimated_cost("some-local-model", &Tokens::default()), None);
    assert_eq!(estimated_cost("", &Tokens::default()), None);
}
