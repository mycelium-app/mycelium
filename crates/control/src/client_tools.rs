use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::find_owned;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

pub const PREFIX: &str = "client__";
const MAX_NAME: usize = 56;
const EXPIRED_TEXT: &str = "The Chats tool did not answer within 5 minutes, so there is no result. Carry on without it.";
const STOPPED_TEXT: &str = "The reply was stopped before the Chats tool answered.";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "object_schema")]
    pub input_schema: Value,
}

fn object_schema() -> Value {
    json!({"type": "object"})
}

#[derive(Debug, Clone)]
pub struct Notice {
    pub conversation_id: Uuid,
    pub event: &'static str,
    pub data: Value,
}

#[derive(Debug, Clone)]
pub struct Answer {
    pub content: Value,
    pub is_error: bool,
}

impl Answer {
    pub fn text(&self) -> String {
        match &self.content {
            Value::String(text) => text.clone(),
            blocks => blocks.as_array().into_iter().flatten().filter_map(|block| block["text"].as_str()).collect::<Vec<_>>().join("\n"),
        }
    }

    fn failed(text: &str) -> Answer {
        Answer { content: json!([{"type": "text", "text": text}]), is_error: true }
    }
}

pub fn checked(tools: Vec<ClientTool>) -> ApiResult<Vec<ClientTool>> {
    let mut kept: Vec<ClientTool> = Vec::new();

    for tool in tools {
        let name = tool.name.trim().to_string();
        let well_named = !name.is_empty() && name.chars().count() <= MAX_NAME && name.chars().all(|character| character.is_ascii_alphanumeric() || character == '_' || character == '-');

        if !well_named {
            return Err(ApiError::bad_request("client_tool_invalid", format!("Name each client tool with up to {MAX_NAME} letters, digits, underscores or hyphens. \"{name}\" is not one.")));
        }

        if kept.iter().any(|known| known.name == name) {
            return Err(ApiError::bad_request("client_tool_invalid", format!("Two client tools are called {name}. Give each tool its own name.")));
        }

        if !(tool.input_schema.is_object() && tool.input_schema["type"] == "object") {
            return Err(ApiError::bad_request("client_tool_invalid", format!("The input_schema of {name} must be a JSON schema object with \"type\": \"object\".")));
        }

        kept.push(ClientTool { name, ..tool });
    }

    Ok(kept)
}

pub async fn declare(state: &AppState, owner: Uuid, conversation_id: Uuid, tools: &[ClientTool]) -> ApiResult<()> {
    let changed = sqlx::query("update conversations set client_tools = $3 where id = $1 and owner = $2 and client_tools <> $3")
        .bind(conversation_id)
        .bind(owner)
        .bind(sqlx::types::Json(tools))
        .execute(&state.pool)
        .await?;

    if changed.rows_affected() > 0 {
        state.hub.tools_changed(owner);
    }

    Ok(())
}

pub async fn declared(state: &AppState, conversation_id: Uuid) -> ApiResult<Vec<ClientTool>> {
    let stored = sqlx::query_scalar::<_, sqlx::types::Json<Vec<ClientTool>>>("select client_tools from conversations where id = $1").bind(conversation_id).fetch_optional(&state.pool).await?;

    Ok(stored.map(|stored| stored.0).unwrap_or_default())
}

pub fn definitions(tools: &[ClientTool]) -> Vec<Value> {
    tools.iter().map(|tool| json!({"name": format!("{PREFIX}{}", tool.name), "description": tool.description, "inputSchema": tool.input_schema})).collect()
}

struct Waiting<'a> {
    state: &'a AppState,
    conversation_id: Uuid,
    call_id: String,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.state.hub.forget_client_tool(self.conversation_id, &self.call_id);
    }
}

pub async fn call(state: &AppState, conversation_id: Uuid, name: &str, arguments: &Value) -> ApiResult<Answer> {
    let call_id = Uuid::new_v4().to_string();
    let answered = state.hub.await_client_tool(conversation_id, &call_id);
    let _waiting = Waiting { state, conversation_id, call_id: call_id.clone() };

    sqlx::query("insert into client_tool_calls (conversation_id, call_id, name, arguments) values ($1, $2, $3, $4)").bind(conversation_id).bind(&call_id).bind(name).bind(arguments).execute(&state.pool).await?;
    state.hub.tell_client_tools(Notice { conversation_id, event: "tool_call", data: json!({"call_id": call_id, "name": name, "arguments": arguments}) });

    let mut answered = answered;

    if let Ok(answer) = tokio::time::timeout(state.config.client_tool_timeout, &mut answered).await {
        return Ok(answer.unwrap_or_else(|_| Answer::failed(STOPPED_TEXT)));
    }

    let expired = sqlx::query("update client_tool_calls set state = 'expired' where conversation_id = $1 and call_id = $2 and state = 'waiting'").bind(conversation_id).bind(&call_id).execute(&state.pool).await?;

    if expired.rows_affected() == 0 {
        return Ok(answered.await.unwrap_or_else(|_| Answer::failed(STOPPED_TEXT)));
    }

    state.hub.tell_client_tools(Notice { conversation_id, event: "tool_call_expired", data: json!({"call_id": call_id}) });

    Ok(Answer::failed(EXPIRED_TEXT))
}

pub async fn waiting(state: &AppState, conversation_id: Uuid) -> ApiResult<Vec<Notice>> {
    let rows = sqlx::query_as::<_, (String, String, Value)>("select call_id, name, arguments from client_tool_calls where conversation_id = $1 and state = 'waiting' order by created_at").bind(conversation_id).fetch_all(&state.pool).await?;

    Ok(rows
        .into_iter()
        .filter(|(call_id, _, _)| state.hub.is_awaiting_client_tool(conversation_id, call_id))
        .map(|(call_id, name, arguments)| Notice { conversation_id, event: "tool_call", data: json!({"call_id": call_id, "name": name, "arguments": arguments}) })
        .collect())
}

#[derive(Deserialize)]
pub struct ToolResultRequest {
    pub call_id: String,
    #[serde(default)]
    pub content: Value,
    #[serde(default)]
    pub is_error: bool,
}

pub async fn answer(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<ToolResultRequest>) -> ApiResult<StatusCode> {
    find_owned(&state.pool, id, user.id).await?;

    if !(request.content.is_string() || request.content.is_array()) {
        return Err(ApiError::bad_request("content_invalid", "Give content as a list of content blocks, such as [{\"type\": \"text\", \"text\": \"…\"}]."));
    }

    if !state.hub.is_awaiting_client_tool(id, &request.call_id) {
        return Err(refusal(&state, id, &request.call_id).await?);
    }

    let claimed = sqlx::query("update client_tool_calls set state = 'answered' where conversation_id = $1 and call_id = $2 and state = 'waiting'").bind(id).bind(&request.call_id).execute(&state.pool).await?;

    if claimed.rows_affected() == 0 {
        return Err(refusal(&state, id, &request.call_id).await?);
    }

    state.hub.answer_client_tool(id, &request.call_id, Answer { content: request.content, is_error: request.is_error });

    Ok(StatusCode::NO_CONTENT)
}

async fn refusal(state: &AppState, id: Uuid, call_id: &str) -> ApiResult<ApiError> {
    let expired = sqlx::query_scalar::<_, bool>("select exists (select 1 from client_tool_calls where conversation_id = $1 and call_id = $2 and state = 'expired')").bind(id).bind(call_id).fetch_one(&state.pool).await?;

    Ok(match expired {
        true => ApiError::conflict("tool_call_expired", "This tool call timed out, and the model carried on without its result."),
        false => ApiError::not_found("That tool call"),
    })
}
