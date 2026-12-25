use super::call::{ToolCall, ToolReply};
use crate::chat_tool_servers::{bearer, list_owned, refreshable_after_rejection, renew};
use crate::chat_tools;
use crate::error::ApiResult;
use crate::firewall::ToolGuard;
use crate::mcp_client::{McpConnection, McpError};
use crate::response_editor;
use mycelium_proto::api::IntegrationStatus;
use mycelium_proto::firewall::Way;
use uuid::Uuid;

pub async fn call(call: ToolCall<'_>) -> ApiResult<ToolReply> {
    let ToolCall { caller, tool: name, mut arguments, .. } = call;
    let state = caller.state;
    let owner = caller.owner().await?;
    let servers = list_owned(state, owner).await?;
    let found = servers.iter().find_map(|server| name.strip_prefix(&format!("{}__", server.tool_prefix)).map(|tool| (server, tool)));
    let Some((server, tool)) = found else {
        return Ok(ToolReply::invalid("Unknown tool. Use a tool from tools/list."));
    };

    let audience = caller.audience().await?;

    if !server.allows(&audience) {
        return Ok(ToolReply::text(&format!("{} is not available to this conversation. Change its access in Settings, Integrations, Access.", server.name), true));
    }

    if !server.enabled {
        return Ok(ToolReply::text(&format!("{} is switched off in Mycelium. Switch it on in the tool server settings, then try again.", server.name), true));
    }

    if server.status() == IntegrationStatus::Expired {
        return Ok(ToolReply::text(&chat_tools::expired_text(&server.name), true));
    }

    if let Some(refusal) = server.refusal(tool, &arguments) {
        return Ok(ToolReply::text(&refusal, true));
    }

    let conversation = caller.conversation_id().await?;
    let guard = match conversation {
        Some(conversation_id) => Some(ToolGuard::of(state, conversation_id, Some(&server.name), tool).await?),
        None => None,
    };
    let reads_files = crate::file_arguments::any_in(&arguments);

    if let Some(guard) = guard.as_ref().filter(|_| !reads_files) {
        arguments = match guard.check(Way::Outgoing, &arguments).await? {
            Ok(arguments) => arguments,
            Err(refusal) => return Ok(ToolReply::text(&refusal, true)),
        };
    }

    if let Some(refusal) = crate::duties::forge_write_refusal(state, conversation, server, tool).await? {
        return Ok(ToolReply::text(&refusal, true));
    }

    if let Err(refusal) = server.limit_arguments(&audience, tool, &mut arguments) {
        return Ok(ToolReply::text(&refusal, true));
    }

    let mut decision = "auto";
    let mut answer = None;
    let filter = response_editor::take_filter(&mut arguments);
    let save_to = crate::file_arguments::take_save_to(&mut arguments);

    if save_to.is_some() && conversation.is_none() {
        return Ok(ToolReply::text("save_to needs a conversation with a folder on a node, and this call did not come from one. Nothing was done.", true));
    }
    let effective = server.effective(tool, &arguments);
    let asks = effective.ask && (server.integration().is_some() || effective.ask_source != crate::integration_policy::Source::Preset);

    if asks || effective.edit {
        let Some(conversation_id) = conversation else {
            let refusal = if asks { "This tool needs a person's approval, and this call did not come from a conversation. Nothing was done." } else { response_editor::NO_CONVERSATION_TEXT };

            return Ok(ToolReply::text(refusal, true));
        };

        if asks {
            let request_id = Uuid::new_v4().to_string();
            let approval = chat_tools::Approval { title: name, input: &arguments, server: &server.name, account: server.account.as_deref(), filter: filter.as_deref(), edits_by_setting: effective.edit, once_only: false };
            let answered = chat_tools::request_approval(state, owner, conversation_id, &request_id, &approval).await?;

            if answered == chat_tools::ALWAYS && let Some(key) = server.grant(tool, &arguments).key(tool) {
                chat_tools::stop_asking(state, owner, server, &key).await?;
            }

            if !chat_tools::is_approved(&answered) {
                chat_tools::record_call(state, owner, server, tool, conversation, "workspace", None, "declined", false, None, &chat_tools::Found::NONE).await;

                return Ok(ToolReply::text(chat_tools::DECLINED_TEXT, true));
            }

            decision = "approved";
            answer = Some(answered);
        }
    }

    let mut arguments = match crate::file_arguments::substitute(state, owner, conversation, tool, arguments).await {
        Ok(arguments) => arguments,
        Err(message) => return Ok(ToolReply::text(&message, true)),
    };

    if let Some(guard) = guard.as_ref().filter(|_| reads_files) {
        arguments = match guard.check(Way::Outgoing, &arguments).await? {
            Ok(arguments) => arguments,
            Err(refusal) => return Ok(ToolReply::text(&refusal, true)),
        };
    }

    let edits = conversation.is_some() && chat_tools::edits_response(answer.as_deref(), effective.edit);
    let mut binary = None;
    let mut images = Vec::new();
    let (mut text, mut is_error) = if let Some(integration) = server.integration() {
        let mut output = integration.call(state, owner, server, conversation, &audience, tool, &arguments, save_to.is_some()).await;

        images = std::mem::take(&mut output.images);

        match save_to {
            Some(_) => {
                binary = output.binary;

                (output.text, output.is_error)
            }
            None => output.text_only(),
        }
    } else {
        let token = match bearer(state, server).await {
            Ok(token) => token,
            Err(error) => return Ok(ToolReply::text(error.message(), true)),
        };
        let mut connection = McpConnection::new(&state.http, &server.url, token.as_deref(), server.key_header()).remembering(&state.hub.mcp_sessions, server.id);

        let mut called = connection.call_tool(tool, &arguments).await;

        if matches!(called, Err(McpError::Rejected)) && refreshable_after_rejection(server) {
            match renew(state, server).await {
                Ok(token) => {
                    connection.set_token(token.as_deref());
                    called = connection.call_tool(tool, &arguments).await;
                }
                Err(error) => return Ok(ToolReply::text(error.message(), true)),
            }
        }

        match called {
            Ok(output) => (output.text, output.is_error),
            Err(error) => (error.describe(&server.name), true),
        }
    };

    if let Some(guard) = &guard {
        match guard.check_text(Way::Incoming, text).await? {
            Ok(checked) => text = checked,
            Err(refusal) => {
                text = refusal;
                is_error = true;
                images.clear();
            }
        }
    }

    let mut review = None;

    if let (true, false, Some(conversation_id), None) = (edits, is_error, conversation, &binary) {
        let held = response_editor::held_from(tool, &server.name, server.account.as_deref(), filter, &text);
        let sent = response_editor::hold(state, owner, conversation_id, &Uuid::new_v4().to_string(), held, text).await?;
        text = sent.text;
        review = Some(sent.outcome);
    }

    chat_tools::record_call(state, owner, server, tool, conversation, "workspace", None, decision, is_error, review, &chat_tools::Found { images: &images, received: &text }).await;

    if let (Some(path), Some(conversation_id), false) = (save_to, conversation, is_error) {
        return Ok(match crate::file_arguments::save(state, owner, conversation_id, &path, binary.as_deref().unwrap_or(text.as_bytes())).await {
            Ok(saved) => ToolReply::text(&saved, false),
            Err(reason) => ToolReply::text(&format!("The call worked, but the answer could not be saved: {reason}"), true),
        });
    }

    Ok(ToolReply::text(&text, is_error))
}
