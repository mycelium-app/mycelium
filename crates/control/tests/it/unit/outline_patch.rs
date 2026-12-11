use mycelium_control::test_support::outline_patch::refusal;
use serde_json::json;

#[test]
fn a_patch_that_blanks_one_table_row_is_refused_and_names_the_row() {
    let refused = refusal("update_document", &json!({"id": "doc", "editMode": "patch", "findText": "| Jest | done |", "text": "\n"})).unwrap();

    assert!(refused.starts_with("Nothing was changed. This patch would delete 1 table row. These rows are in findText but not in text:\n| Jest | done |\n"), "{refused}");
    assert!(refused.contains("set findText to the entire table"), "{refused}");
}

#[test]
fn a_patch_of_the_whole_table_that_drops_rows_is_refused_with_every_lost_row() {
    let table = "| Tool | State |\n| --- | --- |\n| Jest | done |\n| Vitest | open |\n| Mocha | open |";
    let refused = refusal("update_document", &json!({"editMode": "patch", "findText": table, "text": "| Tool | State |\n| --- | --- |\n| Jest | done |"})).unwrap();

    assert!(refused.contains("delete 2 table rows. These rows are in findText but not in text:\n| Vitest | open |\n| Mocha | open |\n"), "{refused}");
}

#[test]
fn a_patch_that_keeps_or_changes_rows_goes_through() {
    let table = "| Tool | State |\n| --- | --- |\n| Jest | open |";

    assert_eq!(refusal("update_document", &json!({"editMode": "patch", "findText": table, "text": format!("{table}\n| Vitest | open |")})), None);
    assert_eq!(refusal("update_document", &json!({"editMode": "patch", "findText": "| Jest | open |", "text": "| Jest | done |"})), None);
}

#[test]
fn patches_without_table_rows_and_other_edit_modes_go_through() {
    assert_eq!(refusal("update_document", &json!({"editMode": "patch", "findText": "Draft", "text": ""})), None);
    assert_eq!(refusal("update_document", &json!({"editMode": "replace", "text": "Fresh start"})), None);
    assert_eq!(refusal("search", &json!({"query": "| Jest | done |"})), None);
}
