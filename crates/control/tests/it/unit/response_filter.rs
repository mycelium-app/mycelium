use mycelium_control::test_support::response_filter::*;
use serde_json::json;

#[test]
fn a_path_expression_selects_paths_without_changing_the_value() {
    let input = json!({"messages": [{"content": "lunch at one"}, {"content": "standup"}]});
    let selection = select(".messages[] | select(.content | test(\"lunch\"))", &input).unwrap();

    assert_eq!(selection, Selection::Paths(vec![vec![json!("messages"), json!(0)]]));
}

#[test]
fn a_filter_matching_nothing_selects_no_paths() {
    let selection = select(".[] | select(. > 9)", &json!([1, 2])).unwrap();

    assert_eq!(selection, Selection::Paths(vec![]));
}

#[test]
fn a_filter_that_builds_new_values_replaces_the_value() {
    let input = json!([{"name": "a", "extra": 1}, {"name": "b", "extra": 2}]);
    let selection = select("map(.name)", &input).unwrap();

    assert_eq!(selection, Selection::Value(json!(["a", "b"])));
}

#[test]
fn several_outputs_become_a_list() {
    let selection = select(".[] | .n + 1", &json!([{"n": 1}, {"n": 2}])).unwrap();

    assert_eq!(selection, Selection::Value(json!([2, 3])));
}

#[test]
fn a_filter_that_does_not_parse_is_an_error_with_a_message() {
    let error = select(".messages[", &json!({})).unwrap_err();

    assert!(!error.is_empty());
}

#[test]
fn an_unknown_filter_name_is_an_error() {
    let error = select("nonsense", &json!({})).unwrap_err();

    assert!(error.contains("nonsense"), "{error}");
}

#[test]
fn a_runtime_error_is_reported() {
    assert!(select(".a.b", &json!({"a": "text"})).is_err());
}

#[test]
fn output_beyond_the_size_limit_is_refused() {
    let error = select("[range(0; 20000000)]", &json!(null)).unwrap_err();

    assert!(error.contains("too much") || error.contains("too long"), "{error}");
}

#[tokio::test]
async fn the_limited_form_returns_the_same_selection() {
    let selection = select_limited(".[0]".to_string(), json!([5])).await.unwrap();

    assert_eq!(selection, Selection::Paths(vec![vec![json!(0)]]));
}
