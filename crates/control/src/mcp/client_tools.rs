use super::call::{ToolCall, ToolReply};
use crate::client_tools::{PREFIX, call as call_client, declared};
use crate::error::ApiResult;

pub async fn call(call: ToolCall<'_>) -> ApiResult<ToolReply> {
    let ToolCall { caller, tool, arguments, .. } = call;
    let Some(conversation_id) = caller.conversation_id().await? else {
        return Ok(ToolReply::text("Tools that Chats runs are offered only inside the conversation that declared them.", true));
    };
    let name = tool.strip_prefix(PREFIX).unwrap_or(tool);
    let offered = declared(caller.state, conversation_id).await?;

    if !offered.iter().any(|offered| offered.name == name) {
        return Ok(ToolReply::invalid("Unknown tool. Use a tool from tools/list."));
    }

    let answer = call_client(caller.state, conversation_id, name, &arguments).await?;

    Ok(ToolReply::Text { text: answer.text(), is_error: answer.is_error })
}
