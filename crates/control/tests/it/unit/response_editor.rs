use serde_json::json;
use mycelium_control::test_support::response_editor::*;

#[test]
fn the_filter_property_is_added_to_a_schema_with_properties() {
    let schema = with_filter_property(json!({"type": "object", "properties": {"city": {"type": "string"}}}));

    assert_eq!(schema["properties"][FILTER_PROPERTY]["type"], "string");
    assert_eq!(schema["properties"]["city"]["type"], "string");
}

#[test]
fn a_schema_without_properties_is_left_alone() {
    assert_eq!(with_filter_property(json!({"type": "object"})), json!({"type": "object"}));
}

#[test]
fn taking_the_filter_strips_it_from_the_arguments() {
    let mut arguments = json!({"city": "Paris", "response_filter": " .[0] "});

    assert_eq!(take_filter(&mut arguments), Some(".[0]".to_string()));
    assert_eq!(arguments, json!({"city": "Paris"}));
}

#[test]
fn a_blank_filter_is_stripped_and_ignored() {
    let mut arguments = json!({"response_filter": "  "});

    assert_eq!(take_filter(&mut arguments), None);
    assert_eq!(arguments, json!({}));
}

#[test]
fn plain_text_is_held_as_a_string_and_json_as_json() {
    assert_eq!(value_of("Sent."), json!("Sent."));
    assert_eq!(value_of(r#"{"a":1}"#), json!({"a": 1}));
}
