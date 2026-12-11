use serde_json::Value;

const UPDATE_DOCUMENT: &str = "update_document";
const PATCH: &str = "patch";

fn table_rows(markdown: &str) -> Vec<&str> {
    markdown.lines().map(str::trim).filter(|line| line.starts_with('|')).collect()
}

pub fn refusal(tool: &str, arguments: &Value) -> Option<String> {
    if tool != UPDATE_DOCUMENT || arguments["editMode"].as_str() != Some(PATCH) {
        return None;
    }

    let found = table_rows(arguments["findText"].as_str()?);
    let kept = table_rows(arguments["text"].as_str().unwrap_or_default());
    let deleted = found.len().saturating_sub(kept.len());

    if deleted == 0 {
        return None;
    }

    let rows = if deleted == 1 { "1 table row".to_string() } else { format!("{deleted} table rows") };
    let missing: Vec<&str> = found.into_iter().filter(|row| !kept.contains(row)).collect();

    Some(format!(
        "Nothing was changed. This patch would delete {rows}. These rows are in findText but not in text:\n{}\nOutline removes the whole table body when a patch deletes a row, so the other rows in the table would be lost too. To delete a row, patch the whole table: set findText to the entire table and text to the table with every row you want to keep.",
        missing.join("\n")
    ))
}
