use mycelium_control::test_support::mcp::arguments::typed_arguments;
use mycelium_control::test_support::mcp::*;
use serde_json::{Value, json};

#[test]
fn every_defined_tool_has_an_area() {
    let definitions = tool_definitions();
    let unrouted: Vec<&str> = definitions.as_array().into_iter().flatten().filter_map(|tool| tool["name"].as_str()).filter(|name| *name != "call_integration_tool" && area_of(name).is_none()).collect();

    assert!(unrouted.is_empty(), "no area for {unrouted:?}");
}

#[test]
fn text_becomes_the_type_a_parameter_asks_for_only_on_an_exact_match() {
    let converted = typed_arguments("update_issue", json!({"number": "12", "open": "true", "status": " live ", "blocks": "[\"3\", 4]", "parent": null, "branch": "true", "unknown": "1"}));

    assert_eq!(converted, Ok(json!({"number": 12, "open": true, "status": "live", "blocks": [3, 4], "parent": null, "branch": "true", "unknown": "1"})));

    for open in ["True", " true", "1", "yes", ""] {
        assert_eq!(typed_arguments("update_issue", json!({"number": 1, "open": open})), Err("update_issue did nothing. open must be a boolean, true or false.".to_string()), "{open}");
    }

    for number in ["1e3", " 1", "1.5", "0x1", "one"] {
        assert_eq!(typed_arguments("update_issue", json!({"number": number})), Err("update_issue did nothing. number must be an integer.".to_string()), "{number}");
    }
}

#[test]
fn a_value_of_the_wrong_type_is_refused_wherever_it_is_nested() {
    let refusal = |tool, arguments| typed_arguments(tool, arguments).unwrap_err();

    assert_eq!(refusal("update_issue", json!({"number": 1, "add_labels": "UX"})), "update_issue did nothing. add_labels must be a list.");
    assert_eq!(refusal("update_issue", json!({"number": 1, "blocks": [2, "x"]})), "update_issue did nothing. blocks[1] must be an integer.");
    assert_eq!(refusal("update_issue", json!({"number": 1, "branch": 7})), "update_issue did nothing. branch must be text.");
    assert_eq!(refusal("decide", json!({"state": 1, "questions": {"late": {"type": 3, "instructions": "Late?"}}})), "decide did nothing. questions.late.type must be one of noul, choice, score, box.");
    assert_eq!(refusal("request_api_access", json!({"scopes": ["full"], "reason": "r", "hours": 2.5})), "request_api_access did nothing. hours must be an integer.");
}

#[test]
fn a_parameter_that_takes_either_a_list_or_a_word_accepts_both() {
    assert_eq!(typed_arguments("recall", json!({"query": "x", "groups": "all"})), Ok(json!({"query": "x", "groups": "all"})));
    assert_eq!(typed_arguments("recall", json!({"query": "x", "groups": "[\"slop\"]"})), Ok(json!({"query": "x", "groups": ["slop"]})));
    assert_eq!(typed_arguments("recall", json!({"query": "x", "groups": "slop"})), Err("recall did nothing. groups must be a list, or one of all.".to_string()));
}

fn choices_in(schema: &Value, wrap: &dyn Fn(Value) -> Value, found: &mut Vec<(Value, Value, Value)>) {
    if let Some(choices) = schema["enum"].as_array() {
        for choice in choices {
            found.push((wrap(choice.clone()), wrap(json!("no such choice")), choice.clone()));
        }
    }

    for (name, property) in schema["properties"].as_object().into_iter().flatten() {
        choices_in(property, &|value| wrap(json!({name: value})), found);
    }

    if schema["items"].is_object() {
        choices_in(&schema["items"], &|value| wrap(json!([value])), found);
    }

    if schema["additionalProperties"].is_object() {
        choices_in(&schema["additionalProperties"], &|value| wrap(json!({"any": value})), found);
    }
}

#[test]
fn every_listed_choice_is_accepted_and_an_unknown_one_is_refused() {
    let definitions = tool_definitions();
    let mut checked = 0;

    for tool in definitions.as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        let mut found = Vec::new();
        choices_in(&tool["inputSchema"], &|value| value, &mut found);

        for (accepted, unknown, choice) in found {
            assert_eq!(typed_arguments(name, accepted.clone()), Ok(accepted), "{name}");
            let refusal = typed_arguments(name, unknown).unwrap_err();
            assert!(refusal.contains("must be one of") && refusal.contains(choice.as_str().unwrap()), "{refusal}");
            checked += 1;
        }
    }

    assert!(checked > 60, "only {checked} choices were found");
}

#[test]
fn choices_a_tool_accepted_without_listing_them_still_work() {
    for (tool, arguments) in [
        ("request_api_access", json!({"scopes": ["read", "write"], "integration": "Lab", "reason": "r"})),
        ("walkthrough", json!({"scope": "last_commit", "steps": []})),
        ("decide", json!({"state": "s", "questions": {"where": {"type": "box", "instructions": "The button"}}})),
        ("start_conversation", json!({"group": "slop", "prompt": "Go", "reason": "r", "agent": "opencode"})),
    ] {
        assert_eq!(typed_arguments(tool, arguments.clone()), Ok(arguments));
    }
}
