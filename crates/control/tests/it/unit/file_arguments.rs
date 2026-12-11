use std::collections::HashMap;
use mycelium_control::test_support::file_arguments::*;
use serde_json::json;

#[test]
fn only_objects_holding_just_a_file_are_file_arguments() {
    let arguments = json!({"title": "Notes", "text": {"file": "notes/a.md"}, "nested": [{"body": {"file": "b.txt"}}], "options": {"file": "x", "other": 1}});
    let mut found = Vec::new();

    files_in(&arguments, &mut found);

    assert_eq!(found, vec![("b.txt".to_string(), false), ("notes/a.md".to_string(), false)]);
}

#[test]
fn any_in_finds_a_file_argument_anywhere() {
    assert!(any_in(&json!({"a": [{"b": {"file": "x"}}]})));
    assert!(!any_in(&json!({"a": "x"})));
}

#[test]
fn each_file_argument_is_replaced_by_its_content_and_the_rest_is_untouched() {
    let arguments = json!({"title": "Notes", "text": {"file": "notes/a.md"}, "options": {"file": "x", "other": 1}});
    let contents = HashMap::from([(("notes/a.md".to_string(), false), "# Exact\n".to_string())]);

    assert_eq!(replaced(&arguments, &contents), json!({"title": "Notes", "text": "# Exact\n", "options": {"file": "x", "other": 1}}));
}

#[test]
fn a_file_argument_asking_for_base64_is_found_and_other_extra_fields_are_not_file_arguments() {
    let arguments = json!({"attachment": {"data": {"file": "scan.pdf", "encoding": "base64"}, "file_name": "scan.pdf"}, "other": {"file": "x", "encoding": "hex"}});
    let mut found = Vec::new();

    files_in(&arguments, &mut found);

    assert_eq!(found, vec![("scan.pdf".to_string(), true)]);
}

#[test]
fn attachment_tools_take_bytes() {
    assert!(takes_bytes("create_attachment"));
    assert!(!takes_bytes("create_document"));
}
