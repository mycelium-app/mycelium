use super::call::{ToolCall, ToolReply};
use crate::error::ApiResult;
use serde_json::{Value, json};

pub fn definitions() -> Value {
    json!([
        {
            "name": "post_virtual_message",
            "description": "Send the person a message they will read, shown in this conversation. Use it for answers, questions and hand-overs: the person may only read these messages and their own. For a topic followed over several turns, comment on its issue with comment_on_issue instead.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": {"type": "string", "description": "The message, in Markdown."},
                },
                "required": ["text"],
            },
        },
    ])
}

pub async fn call(call: ToolCall<'_>) -> ApiResult<ToolReply> {
    let has_text = call.arguments.get("text").and_then(Value::as_str).is_some_and(|text| !text.trim().is_empty());

    if !has_text {
        return Ok(ToolReply::invalid("post_virtual_message needs text, a string."));
    }

    Ok(ToolReply::text("Shown to the person in this conversation.", false))
}
