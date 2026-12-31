mod api_access;
pub(crate) mod approval;
pub mod arguments;
mod artifacts;
mod assistants;
mod browser_task;
mod client_tools;
pub(crate) mod call;
mod client_events;
mod conversations;
mod decide;
pub(crate) mod earlier_turns;
mod environment;
mod feed;
mod goal_and_usage;
pub(crate) mod instructions;
mod issues;
mod integration_tools;
pub(crate) mod knowledge;
mod learning;
pub(crate) mod memory;
mod outline;
mod project_icon;
mod projects;
mod schedules;
mod screens;
mod server_tools;
mod ssh_access;
mod swarm;
mod swarm_usage;
pub(crate) mod terminals;
mod todos;
pub mod tool_changes;
mod traces;
mod workflows;

use tracing::Instrument;
use crate::error::{ApiError, ApiResult};
use crate::auth::AuthUser;
use crate::mcp_tokens::SESSION_TOKEN_PREFIX;
use crate::firewall::ToolGuard;
use crate::learned;
use crate::state::{AppState, hash_token};
use axum::Json;
use axum::extract::{FromRequestParts, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use call::{Caller, ToolCall, ToolReply};
use futures_util::StreamExt;
use mycelium_proto::firewall::Way;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::convert::Infallible;
use std::sync::{LazyLock, Mutex};
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

const DEFAULT_PROTOCOL_VERSION: &str = "2025-06-18";
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
const TOOLS_CHANGED: &str = r#"{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}"#;
pub const INTEGRATIONS_SERVER_PATH: &str = "/api/v1/mcp/integrations";

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Surface {
    Own,
    Integrations,
}

impl Surface {
    fn server_name(self) -> &'static str {
        match self {
            Surface::Own => "mycelium",
            Surface::Integrations => "mycelium-integrations",
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Surface {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Surface, Self::Rejection> {
        match parts.uri.path().trim_end_matches('/') {
            INTEGRATIONS_SERVER_PATH => Ok(Surface::Integrations),
            _ => Ok(Surface::Own),
        }
    }
}

pub const WORKSPACE_ONLY_TOOLS: [&str; 2] = ["find_integration_tools", "call_integration_tool"];

#[derive(Clone, Copy)]
pub enum Area {
    IntegrationTools,
    ServerTools,
    Workflows,
    Memory,
    Knowledge,
    Schedules,
    EarlierTurns,
    Assistants,
    Learning,
    Instructions,
    GoalAndUsage,
    ClientEvents,
    Traces,
    Todos,
    ProjectIcon,
    Projects,
    Outline,
    Screens,
    Conversations,
    ApiAccess,
    Decide,
    SshAccess,
    Artifacts,
    Environment,
    BrowserTask,
    ClientTools,
    Terminals,
    Feed,
    Issues,
    Swarm,
    SwarmUsage,
}

pub fn area_of(tool: &str) -> Option<Area> {
    match tool {
        "find_integration_tools" => Some(Area::IntegrationTools),
        "start_workflow" | "start_subagent" | "list_places" | "get_workflow" => Some(Area::Workflows),
        "recall" | "remember" => Some(Area::Memory),
        "knowledge_search" | "knowledge_read" | "knowledge_write" => Some(Area::Knowledge),
        "propose_schedule" => Some(Area::Schedules),
        "read_earlier_turns" => Some(Area::EarlierTurns),
        "assistant_list_files" | "assistant_read_file" | "assistant_write_file" | "assistant_delete_file" | "assistant_set_secret" | "assistant_request_secret" | "assistant_withdraw_secret_request" | "assistant_propose_action" | "assistant_list" | "assistant_create" | "assistant_update" | "assistant_use_workspace" => Some(Area::Assistants),
        "walkthrough" | "save_reflection" | "propose_exercise" | "note_learned" | "save_exercise_review" => Some(Area::Learning),
        "get_instructions" | "propose_instructions_edit" => Some(Area::Instructions),
        "get_goal" | "report_goal" | "get_account_usage" => Some(Area::GoalAndUsage),
        "read_client_events" => Some(Area::ClientEvents),
        "read_traces" => Some(Area::Traces),
        "set_todos" => Some(Area::Todos),
        "set_project_icon" => Some(Area::ProjectIcon),
        "create_project" | "update_project" => Some(Area::Projects),
        "open_outline" => Some(Area::Outline),
        "open_screen" => Some(Area::Screens),
        "find_conversations" | "start_conversation" | "manage_conversation" | "switch_conversation_runner" | "flag_for_person" | "add_action_item" | "resolve_action_item" | "archive_conversation" | "read_conversation" | "read_usage" | "show_conversation" | "send_to_conversation" | "withdraw_message" | "watch_conversation" | "watch_pipeline" | "watch_release" | "wake_at" | "list_watches" | "unwatch" => Some(Area::Conversations),
        "request_api_access" => Some(Area::ApiAccess),
        "decide" => Some(Area::Decide),
        "request_ssh_access" => Some(Area::SshAccess),
        "find_artifacts" | "request_artifact_access" | "create_artifact" | "update_artifact" | "design_set_artboard" | "design_remove_item" | "read_artifact" | "read_artifact_feedback" => Some(Area::Artifacts),
        "environment_start" | "environment_screenshot" | "environment_click" | "environment_type" | "environment_scroll" | "environment_key" | "environment_launch" => Some(Area::Environment),
        "browser_task" => Some(Area::BrowserTask),
        "terminal_list" | "terminal_read" | "terminal_type" => Some(Area::Terminals),
        "post_to_feed" => Some(Area::Feed),
        "list_issues" | "read_issue" | "read_issue_image" | "comment_on_issue" | "create_issue" | "update_issue" | "submit_result" => Some(Area::Issues),
        "swarm_read" | "swarm_post" | "swarm_start_agent" | "swarm_set_duty" | "request_duty_docker" | "swarm_stop_agent" | "messenger_pass" | "messenger_hold" => Some(Area::Swarm),
        "swarm_usage" | "swarm_move_agent" | "swarm_pause_agent" | "swarm_resume_agent" => Some(Area::SwarmUsage),
        name if name.starts_with(crate::client_tools::PREFIX) => Some(Area::ClientTools),
        name if name.contains("__") => Some(Area::ServerTools),
        _ => None,
    }
}

async fn call_area(area: Area, call: ToolCall<'_>) -> ApiResult<ToolReply> {
    match area {
        Area::IntegrationTools => integration_tools::call(call).await,
        Area::ServerTools => server_tools::call(call).await,
        Area::Workflows => workflows::call(call).await,
        Area::Memory => memory::call(call).await,
        Area::Knowledge => Box::pin(knowledge::call(call)).await,
        Area::Schedules => schedules::call(call).await,
        Area::EarlierTurns => earlier_turns::call(call).await,
        Area::Assistants => assistants::call(call).await,
        Area::Learning => learning::call(call).await,
        Area::Instructions => instructions::call(call).await,
        Area::GoalAndUsage => goal_and_usage::call(call).await,
        Area::ClientEvents => client_events::call(call).await,
        Area::Traces => traces::call(call).await,
        Area::Todos => todos::call(call).await,
        Area::ProjectIcon => project_icon::call(call).await,
        Area::Projects => projects::call(call).await,
        Area::Outline => outline::call(call).await,
        Area::Screens => screens::call(call).await,
        Area::Conversations => conversations::call(call).await,
        Area::ApiAccess => api_access::call(call).await,
        Area::Decide => decide::call(call).await,
        Area::SshAccess => ssh_access::call(call).await,
        Area::Artifacts => artifacts::call(call).await,
        Area::Environment => environment::call(call).await,
        Area::BrowserTask => browser_task::call(call).await,
        Area::ClientTools => client_tools::call(call).await,
        Area::Terminals => terminals::call(call).await,
        Area::Feed => feed::call(call).await,
        Area::Issues => issues::call(call).await,
        Area::Swarm => Box::pin(swarm::call(call)).await,
        Area::SwarmUsage => Box::pin(swarm_usage::call(call)).await,
    }
}

fn reply(id: &Value, result: Value) -> Response {
    Json(json!({"jsonrpc": "2.0", "id": id, "result": result})).into_response()
}

fn failure(id: &Value, code: i64, message: &str) -> Response {
    Json(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})).into_response()
}

fn servable(tools: Vec<Value>) -> Vec<Value> {
    static REPORTED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

    tools
        .into_iter()
        .filter(|tool| {
            let schema = &tool["inputSchema"];
            let valid = schema.is_object() && schema["type"] == "object";

            if !valid {
                let name = tool["name"].as_str().unwrap_or_default().to_string();
                let first_time = REPORTED.lock().is_ok_and(|mut reported| reported.insert(name.clone()));

                if first_time {
                    tracing::error!("leaving {name} out of the MCP tool list: its inputSchema must be an object with type \"object\", and a client rejects the whole list over one that is not");
                }
            }

            valid
        })
        .collect()
}

fn tool_text(text: &str, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

async fn with_changes(caller: &Caller<'_>, surface: Surface, mut result: Value) -> Value {
    let Some(conversation_id) = caller.conversation_id.filter(|_| surface == Surface::Own) else {
        return result;
    };

    match tool_changes::untold(caller.state, conversation_id).instrument(tracing::info_span!("tool_changes")).await {
        Ok(Some(note)) => {
            if let Some(content) = result["content"].as_array_mut() {
                content.push(json!({"type": "text", "text": note}));
            }
        }
        Ok(None) => {}
        Err(error) => {
            let cause = error.into_cause();
            tracing::warn!("could not look up the tool changes {conversation_id} has not been told: {cause}");
        }
    }

    result
}

const READ_ONLY_TOOLS: [&str; 30] = [
    "find_integration_tools",
    "list_places",
    "get_workflow",
    "recall",
    "knowledge_search",
    "knowledge_read",
    "read_earlier_turns",
    "assistant_list_files",
    "assistant_read_file",
    "assistant_list",
    "get_instructions",
    "get_goal",
    "get_account_usage",
    "read_client_events",
    "read_traces",
    "find_conversations",
    "read_conversation",
    "read_usage",
    "list_watches",
    "find_artifacts",
    "read_artifact",
    "read_artifact_feedback",
    "environment_screenshot",
    "terminal_list",
    "terminal_read",
    "list_issues",
    "read_issue",
    "read_issue_image",
    "swarm_read",
    "swarm_usage",
];

pub fn tool_definitions() -> Value {
    let areas = [
        integration_tools::definitions(),
        workflows::definitions(),
        memory::definitions(),
        knowledge::definitions(),
        schedules::definitions(),
        earlier_turns::definitions(),
        assistants::definitions(),
        learning::definitions(),
        instructions::definitions(),
        goal_and_usage::definitions(),
        client_events::definitions(),
        traces::definitions(),
        todos::definitions(),
        project_icon::definitions(),
        projects::definitions(),
        outline::definitions(),
        screens::definitions(),
        conversations::definitions(),
        api_access::definitions(),
        decide::definitions(),
        ssh_access::definitions(),
        artifacts::definitions(),
        environment::definitions(),
        browser_task::definitions(),
        terminals::definitions(),
        feed::definitions(),
        issues::definitions(),
        swarm::definitions(),
        swarm_usage::definitions(),
    ];

    Value::Array(areas.into_iter().flat_map(|definitions| definitions.as_array().cloned().unwrap_or_default()).map(annotated).collect())
}

fn annotated(mut definition: Value) -> Value {
    if definition["name"].as_str().is_some_and(|name| READ_ONLY_TOOLS.contains(&name)) {
        definition["annotations"] = json!({"readOnlyHint": true});
    }

    definition
}

pub const COWORK_INSTRUCTIONS: &str = "Cowork: when the person asks for something done in a browser or another app, do it in this conversation's environment. If none is running, start one with environment_start. For a goal on a web page, hand it to browser_task first; it runs each step quickly and tells you when it is done or blocked, and you carry on with screenshots and clicks only then. Click by describing the target (environment_click with target) rather than by coordinates when you can. Open other apps with environment_launch. When the person takes over, wait until they hand back, then take a screenshot before relying on what you saw earlier.";

pub fn tools_instructions() -> String {
    let lines: Vec<String> = tool_definitions()
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| Some(format!("- mcp__mycelium__{}: {}", tool["name"].as_str()?, tool["description"].as_str()?.replace('\n', " "))))
        .collect();

    format!(
        "You are running inside Mycelium, and its MCP server, mycelium, gives you these tools. They are MCP tools named mcp__mycelium__<name>, not skills. Your own memory features are off on purpose: use remember and recall instead.\n{}\n\nThe person's integrations come from a second MCP server, mycelium-integrations, as tools named mcp__mycelium-integrations__<integration>__<tool>. They come and go as the person changes integrations; the mycelium tools above stay. A notice that mycelium-integrations tools are no longer available says nothing about the mycelium tools. The first time a session resumes after Mycelium v0.34.118, a notice can list a broad mcp__mycelium__* removal, because the integrations moved from the mycelium server to mycelium-integrations. Before concluding the mycelium tools are missing, load a specific one such as mcp__mycelium__set_todos with ToolSearch, or call it.\n\n{COWORK_INSTRUCTIONS}",
        lines.join("\n")
    )
}

pub struct AuthSession {
    node_id: Uuid,
    conversation_id: Uuid,
    token_hash: Vec<u8>,
}

impl FromRequestParts<AppState> for AuthSession {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<AuthSession, ApiError> {
        let header = parts.headers.get(axum::http::header::AUTHORIZATION).and_then(|value| value.to_str().ok());
        let secret = header.and_then(|value| value.strip_prefix("Bearer ")).and_then(|value| value.strip_prefix(SESSION_TOKEN_PREFIX)).ok_or_else(ApiError::unauthorised)?;
        let found = sqlx::query_as::<_, (Uuid, Uuid)>(
            "select t.node_id, t.conversation_id from mcp_session_tokens t
             join conversations c on c.id = t.conversation_id and c.node_id = t.node_id
             join nodes n on n.id = t.node_id and n.revoked_at is null
             where t.token_hash = $1",
        )
        .bind(hash_token(secret))
        .fetch_optional(&state.pool)
        .await?;

        found.map(|(node_id, conversation_id)| AuthSession { node_id, conversation_id, token_hash: hash_token(secret) }).ok_or_else(ApiError::unauthorised)
    }
}

pub enum McpAuth {
    Session(AuthSession),
    User(AuthUser),
}

impl FromRequestParts<AppState> for McpAuth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<McpAuth, ApiError> {
        if crate::auth::client_token(&parts.headers).is_some() {
            return AuthUser::from_request_parts(parts, state).await.map(McpAuth::User);
        }

        AuthSession::from_request_parts(parts, state).await.map(McpAuth::Session)
    }
}

#[derive(serde::Deserialize)]
pub struct McpQuery {
    #[serde(default)]
    group_id: Option<Uuid>,
}

pub async fn handle(State(state): State<AppState>, auth: McpAuth, surface: Surface, Query(query): Query<McpQuery>, headers: HeaderMap, Json(request): Json<Value>) -> ApiResult<Response> {
    let method = request.get("method").and_then(Value::as_str);
    let streams = headers.get(axum::http::header::ACCEPT).and_then(|accept| accept.to_str().ok()).is_some_and(|accept| accept.contains("text/event-stream"));
    let mut tools_outdated = false;
    let (node_id, conversation_id, user, group, surface) = match auth {
        McpAuth::Session(session) => {
            let reads_tools = method == Some("tools/list");

            if (reads_tools || (streams && method == Some("tools/call"))) && !state.hub.has_current_tools(surface, &session.token_hash) {
                let caller = Caller { state: &state, node_id: session.node_id, conversation_id: Some(session.conversation_id), user: None, group: None, headers: &headers };
                state.hub.tools_current(caller.owner().await?, surface, session.token_hash.clone());
                tools_outdated = !reads_tools;
            }

            if method == Some("tools/list") && surface == Surface::Own {
                crate::mcp_tokens::mark_tools_listed(&state, &session.token_hash).await?;
                tool_changes::listed(&state, session.conversation_id).await?;
            }

            (session.node_id, Some(session.conversation_id), None, None, surface)
        }
        McpAuth::User(user) => {
            let may_call = user.scopes.as_deref().is_none_or(|scopes| crate::api_access::includes_full_scope(scopes) || scopes.iter().any(|scope| scope == "tools:call"));

            if method == Some("tools/call") && !may_call {
                return Err(ApiError::new(StatusCode::FORBIDDEN, "scope_not_granted", "This token does not include tools:call. Ask the person for access that includes it."));
            }

            if let Some(group_id) = query.group_id {
                crate::integration_access::Audience::of_group(&state, user.id, group_id, mycelium_proto::api::ModelClass::Cloud).await?;
            }

            (Uuid::nil(), None, Some(user.id), query.group_id, Surface::Integrations)
        }
    };

    if !streams || method != Some("tools/call") {
        return respond(Caller { state: &state, node_id, conversation_id, user, group, headers: &headers }, surface, request).await;
    }

    let keep_alive = state.config.mcp_keep_alive;
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let answer = futures_util::stream::once(async move {
        let response = match respond(Caller { state: &state, node_id, conversation_id, user, group, headers: &headers }, surface, request).await {
            Ok(response) => response,
            Err(error) => error.into_response(),
        };
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap_or_default();
        let data = match status.is_success() {
            true => String::from_utf8_lossy(&body).into_owned(),
            false => {
                let message = serde_json::from_slice::<Value>(&body).ok().and_then(|body| body["message"].as_str().map(str::to_string)).unwrap_or_else(|| format!("The call failed with status {}.", status.as_u16()));

                json!({"jsonrpc": "2.0", "id": id, "error": {"code": INTERNAL_ERROR, "message": message}}).to_string()
            }
        };

        Ok::<Event, Infallible>(Event::default().event("message").data(data))
    });

    let notice = futures_util::stream::iter(tools_outdated.then(|| Ok::<Event, Infallible>(Event::default().event("message").data(TOOLS_CHANGED))));

    Ok(Sse::new(notice.chain(answer)).keep_alive(KeepAlive::new().interval(keep_alive)).into_response())
}

pub async fn tools_given(caller: &Caller<'_>, surface: Surface) -> ApiResult<Vec<Value>> {
    if surface == Surface::Integrations {
        return Ok(servable(integration_tools::listed(caller).await?));
    }

    let mut tools = tool_definitions().as_array().cloned().unwrap_or_default();
    let conversation = caller.conversation().await?;
    let learning = match conversation {
        Some((conversation_id, _)) => learned::active_source(caller.state, conversation_id).await?.is_some(),
        None => false,
    };

    if !learning {
        tools.retain(|tool| tool["name"].as_str() != Some("note_learned"));
    }

    if let Some((conversation_id, _)) = conversation {
        let declared = crate::client_tools::declared(caller.state, conversation_id).await?;

        tools.extend(crate::client_tools::definitions(&declared));
    }

    Ok(servable(tools))
}

pub async fn respond(caller: Caller<'_>, surface: Surface, request: Value) -> ApiResult<Response> {
    let Some(id) = request.get("id").cloned() else {
        return Ok(StatusCode::ACCEPTED.into_response());
    };
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let state = caller.state;

    let response = match request.get("method").and_then(Value::as_str).unwrap_or_default() {
        "initialize" => {
            let version = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(DEFAULT_PROTOCOL_VERSION);

            let mut response = reply(&id, json!({"protocolVersion": version, "capabilities": {"tools": {"listChanged": true}}, "serverInfo": {"name": surface.server_name(), "version": env!("CARGO_PKG_VERSION")}}));
            response.headers_mut().insert("mcp-session-id", Uuid::new_v4().to_string().parse().map_err(crate::error::ApiError::internal)?);

            response
        }
        "ping" => reply(&id, json!({})),
        "tools/list" => reply(&id, json!({"tools": tools_given(&caller, surface).await?})),
        "tools/call" => {
            let mut arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
            let mut called = params.get("name").and_then(Value::as_str).map(String::from);

            if let Some(tool) = called.as_deref() {
                arguments = match arguments::typed_arguments(tool, arguments) {
                    Ok(arguments) => arguments,
                    Err(refusal) => return Ok(reply(&id, with_changes(&caller, surface, tool_text(&refusal, true)).await)),
                };
            }

            if called.as_deref() == Some("call_integration_tool") {
                let inner = arguments.get("name").and_then(Value::as_str).filter(|name| name.contains("__") && !WORKSPACE_ONLY_TOOLS.contains(name)).map(String::from);
                let Some(inner) = inner else {
                    return Ok(reply(&id, tool_text("Give the name of an integration tool as find_integration_tools returned it, such as server__tool.", true)));
                };
                let inner_arguments = arguments.get("arguments").cloned().unwrap_or_else(|| json!({}));
                called = Some(inner);
                arguments = inner_arguments;
            }

            let area = called.as_deref().and_then(area_of).filter(|area| surface == Surface::Own || matches!(area, Area::ServerTools));

            match (called.as_deref(), area) {
                (Some(tool), Some(area)) => {
                    let guard = match caller.conversation_id.filter(|_| !matches!(area, Area::ServerTools) && tool != "assistant_set_secret") {
                        Some(conversation_id) => Some(ToolGuard::of(state, conversation_id, None, tool).await?),
                        None => None,
                    };

                    if let Some(guard) = &guard {
                        arguments = match guard.check(Way::Outgoing, &arguments).await? {
                            Ok(arguments) => arguments,
                            Err(refusal) => return Ok(reply(&id, tool_text(&refusal, true))),
                        };
                    }

                    let span = tracing::info_span!("mcp_tool", tool = tool, error = tracing::field::Empty, owner = tracing::field::Empty);

                    if let Ok(owner) = caller.owner().await {
                        span.record("owner", tracing::field::display(owner));
                    }

                    let answered = async {
                        let outcome = call_area(area, ToolCall { caller, tool, params: &params, arguments }).await;
                        span.record("error", outcome.as_ref().map_or(true, |reply| matches!(reply, ToolReply::Text { is_error: true, .. } | ToolReply::Invalid(_))));

                        let response = match outcome? {
                            ToolReply::Text { text, is_error } => {
                                let checked = match &guard {
                                    Some(guard) => guard.check_text(Way::Incoming, text).await?,
                                    None => Ok(text),
                                };
                                let (text, is_error) = match checked {
                                    Ok(text) => (text, is_error),
                                    Err(refusal) => (refusal, true),
                                };

                                reply(&id, with_changes(&caller, surface, tool_text(&text, is_error)).await)
                            }
                            ToolReply::Image { data, media_type } => reply(&id, with_changes(&caller, surface, json!({"content": [{"type": "image", "data": data, "mimeType": media_type}], "isError": false})).await),
                            ToolReply::Invalid(message) => failure(&id, INVALID_PARAMS, &message),
                        };

                        Ok::<_, ApiError>(response)
                    };

                    answered.instrument(span.clone()).await?
                }
                _ => failure(&id, INVALID_PARAMS, "Unknown tool. Use list_places, assistant_list, assistant_create, assistant_update, assistant_propose_action, recall, remember, propose_schedule, walkthrough, save_reflection, propose_exercise, note_learned, save_exercise_review, read_earlier_turns, get_instructions, propose_instructions_edit, find_conversations, read_conversation, read_usage, show_conversation, send_to_conversation, request_api_access, decide, request_ssh_access, create_artifact, update_artifact, design_set_artboard, design_remove_item, read_artifact or read_artifact_feedback."),
            }
        }
        _ => failure(&id, METHOD_NOT_FOUND, "Method not found."),
    };

    Ok(response)
}

pub async fn stream(State(state): State<AppState>, session: AuthSession) -> ApiResult<Response> {
    let caller = Caller { state: &state, node_id: session.node_id, conversation_id: Some(session.conversation_id), user: None, group: None, headers: &HeaderMap::new() };
    let owner = caller.owner().await?;
    let receiver = state.hub.subscribe_tools(owner);
    let changes = futures_util::stream::unfold(receiver, |mut receiver| async move {
        match receiver.recv().await {
            Err(RecvError::Closed) => None,
            _ => Some((Ok::<Event, Infallible>(Event::default().data(TOOLS_CHANGED)), receiver)),
        }
    });
    let on_connect = futures_util::stream::once(async { Ok::<Event, Infallible>(Event::default().data(TOOLS_CHANGED)) });
    let notifications = on_connect.chain(changes);

    Ok(Sse::new(notifications).keep_alive(KeepAlive::default()).into_response())
}

pub async fn call_in_process(state: &AppState, node_id: Uuid, conversation_id: Uuid, tool_call: Option<&str>, name: &str, arguments: &Value) -> ApiResult<(String, bool)> {
    let mut headers = HeaderMap::new();

    if let Some(tool_call) = tool_call.and_then(|tool_call| tool_call.parse().ok()) {
        headers.insert("x-mycelium-tool-call", tool_call);
    }

    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
    let caller = Caller { state, node_id, conversation_id: Some(conversation_id), user: None, group: None, headers: &headers };
    let response = respond(caller, Surface::Own, request).await?;
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.map_err(crate::error::ApiError::internal)?;
    let answer: Value = serde_json::from_slice(&bytes).map_err(crate::error::ApiError::internal)?;

    if let Some(message) = answer["error"]["message"].as_str() {
        return Ok((message.to_string(), true));
    }

    let text: Vec<&str> = answer["result"]["content"].as_array().into_iter().flatten().filter_map(|part| part["text"].as_str()).collect();

    Ok((text.join("\n"), answer["result"]["isError"].as_bool().unwrap_or(false)))
}
