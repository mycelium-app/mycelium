use crate::chat_tool_servers::{OWN_SERVER, ServerRow, bearer, list_owned, refreshable_after_rejection, renew};
use crate::chats::{chat_node, record};
use crate::client_tools;
use crate::error::ApiResult;
use crate::firewall::ToolGuard;
use crate::integrations::FoundImage;
use crate::mcp;
use crate::mcp_client::{McpConnection, McpError};
use crate::response_editor;
use crate::model_providers::{ToolCall, ToolDefinition, ToolResult};
use crate::state::AppState;
use crate::integration_access::Audience;
use crate::store::{append_event, set_status};
use mycelium_proto::api::{IntegrationStatus, ToolKind};
use mycelium_proto::conversation::{ConversationStatus, EventKind};
use mycelium_proto::firewall::Way;
use mycelium_proto::stream::StreamMessage;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use tokio::sync::broadcast::{self, error::TryRecvError};
use uuid::Uuid;

pub const TOOL_SEARCH: &str = "tool_search";
pub const TOOLS_INSTRUCTIONS: &str = "You can use tools. Only tool_search and the tools it has returned are loaded: call tool_search with a few keywords for what you need, then call the tool it returns by its name. Each tool call waits for the person to approve it, so call a tool only when it helps.";
const CLIENT_SERVER: &str = "Chats";
const SEARCH_RESULTS: usize = 5;
const LISTED_TOOLS_PER_SERVER: usize = 40;
const MAX_TOOL_NAME: usize = 64;
const MAX_RESULT_CHARS: usize = 50_000;
pub const APPROVE: &str = "approve";
pub const APPROVE_EDIT: &str = "approve_edit";
pub const ALWAYS: &str = "always";
pub const DENY: &str = "deny";
pub const REVOKED: &str = "revoked";
pub const DECLINED_TEXT: &str = "The person declined this tool call.";

#[derive(Clone)]
enum Source {
    Own,
    Remote { server: Box<ServerRow> },
    BuiltIn { server: Box<ServerRow> },
    Client,
}

#[derive(Clone)]
pub struct Tool {
    pub name: String,
    pub server: String,
    original: String,
    description: String,
    schema: Value,
    source: Source,
}

impl Tool {
    fn server_row(&self) -> Option<&ServerRow> {
        match &self.source {
            Source::Own | Source::Client => None,
            Source::Remote { server } | Source::BuiltIn { server } => Some(server),
        }
    }
}

pub struct Toolbox {
    tools: Vec<Tool>,
    loaded: BTreeSet<String>,
    always_allowed: BTreeSet<String>,
    connections: HashMap<Uuid, McpConnection>,
    chat_node: Uuid,
    provider: Option<String>,
    audience: Audience,
    changes: broadcast::Receiver<()>,
}

fn model_name(prefix: &str, tool: &str) -> String {
    let safe: String = tool.chars().map(|character| if character.is_ascii_alphanumeric() || character == '_' || character == '-' { character } else { '_' }).collect();

    format!("mcp__{prefix}__{safe}").chars().take(MAX_TOOL_NAME).collect()
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase().split(|character: char| !character.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_string).collect()
}

pub struct Candidate<T> {
    pub value: T,
    pub sort_key: String,
    pub server: String,
    pub tool: String,
    pub description: String,
}

pub fn best_matches<T>(query: &str, candidates: Vec<Candidate<T>>) -> Vec<T> {
    let wanted = words(query);
    let mut scored: Vec<(usize, Candidate<T>)> = candidates
        .into_iter()
        .filter_map(|candidate| {
            let name = words(&format!("{} {}", candidate.server, candidate.tool));
            let description = words(&candidate.description);
            let score: usize = wanted.iter().map(|word| if name.iter().any(|candidate| candidate.contains(word.as_str())) { 3 } else if description.iter().any(|candidate| candidate.contains(word.as_str())) { 1 } else { 0 }).sum();

            (score > 0).then_some((score, candidate))
        })
        .collect();
    scored.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.sort_key.cmp(&right.1.sort_key)));
    scored.truncate(SEARCH_RESULTS);

    scored.into_iter().map(|(_, candidate)| candidate.value).collect()
}

fn event_text(update: Value) -> Value {
    json!({"update": update})
}

fn text_content(text: &str) -> Value {
    json!([{"type": "content", "content": {"type": "text", "text": text}}])
}

pub fn listed_tools(names: &[&str]) -> String {
    let listed = names.iter().take(LISTED_TOOLS_PER_SERVER).copied().collect::<Vec<_>>().join(", ");
    let hidden = names.len().saturating_sub(LISTED_TOOLS_PER_SERVER);

    match hidden {
        0 => listed,
        _ => format!("{listed}, and {hidden} more"),
    }
}

impl Toolbox {
    pub async fn open(state: &AppState, owner: Uuid, conversation_id: Uuid) -> ApiResult<Toolbox> {
        let changes = state.hub.subscribe_tools(owner);
        let mut tools: Vec<Tool> = mcp::tool_definitions()
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|definition| {
                let original = definition["name"].as_str()?;

                if mcp::WORKSPACE_ONLY_TOOLS.contains(&original) {
                    return None;
                }

                Some(Tool { name: model_name(OWN_SERVER, original), server: OWN_SERVER.to_string(), original: original.to_string(), description: definition["description"].as_str()?.to_string(), schema: definition["inputSchema"].clone(), source: Source::Own })
            })
            .collect();
        let mut loaded: BTreeSet<String> = tools.iter().map(|tool| tool.name.clone()).collect();

        let audience = Audience::of_conversation(state, conversation_id).await?;
        let provider = sqlx::query_scalar::<_, String>("select p.name from conversations c join model_providers p on p.id = c.provider_id where c.id = $1").bind(conversation_id).fetch_optional(&state.pool).await?;

        for server in list_owned(state, owner).await?.into_iter().filter(|server| server.enabled && server.allows(&audience)) {
            for stored in server.tool_list() {
                let Some(schema) = server.limit_schema(&audience, &stored.name, stored.input_schema) else {
                    continue;
                };
                let source = match server.integration() {
                    Some(_) => Source::BuiltIn { server: Box::new(server.clone()) },
                    None => Source::Remote { server: Box::new(server.clone()) },
                };

                tools.push(Tool { name: model_name(&server.tool_prefix, &stored.name), server: server.name.clone(), original: stored.name, description: stored.description, schema: response_editor::with_filter_property(schema), source });
            }
        }

        for declared in client_tools::declared(state, conversation_id).await? {
            let name = format!("{}{}", client_tools::PREFIX, declared.name);

            loaded.insert(name.clone());
            tools.push(Tool { name, server: CLIENT_SERVER.to_string(), original: declared.name, description: declared.description, schema: declared.input_schema, source: Source::Client });
        }

        let searched = sqlx::query_scalar::<_, String>(
            "select distinct jsonb_array_elements_text(payload->'update'->'rawOutput'->'loaded') from events
             where conversation_id = $1 and kind = 'acp_update' and jsonb_typeof(payload->'update'->'rawOutput'->'loaded') = 'array'",
        )
        .bind(conversation_id)
        .fetch_all(&state.pool)
        .await?;
        loaded.extend(searched.into_iter().filter(|name| tools.iter().any(|tool| &tool.name == name)));

        let granted = granted_titles(state, conversation_id).await?;
        let always_allowed = granted
            .into_iter()
            .filter_map(|(title, _, input)| match tools.iter().find(|tool| tool.name == title).and_then(|tool| tool.server_row().map(|server| (tool, server))) {
                Some((tool, server)) => server.grant(&tool.original, &input.0).key(&tool.name),
                None => Some(title),
            })
            .collect();

        Ok(Toolbox { tools, loaded, always_allowed, connections: HashMap::new(), chat_node: chat_node(state, owner).await?, provider, audience, changes })
    }

    pub async fn reload_if_changed(&mut self, state: &AppState, owner: Uuid, conversation_id: Uuid) -> ApiResult<()> {
        let mut changed = false;

        loop {
            match self.changes.try_recv() {
                Ok(()) | Err(TryRecvError::Lagged(_)) => changed = true,
                Err(TryRecvError::Empty | TryRecvError::Closed) => break,
            }
        }

        if !changed {
            return Ok(());
        }

        let mut fresh = Toolbox::open(state, owner, conversation_id).await?;
        let kept: Vec<String> = self.loaded.iter().filter(|name| fresh.tools.iter().any(|tool| &tool.name == *name)).cloned().collect();

        fresh.loaded.extend(kept);
        fresh.connections = std::mem::take(&mut self.connections);
        *self = fresh;

        Ok(())
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        let search = ToolDefinition {
            name: TOOL_SEARCH.to_string(),
            description: "Find tools by keyword. Returns the names, descriptions and input schemas of the best matching tools from every enabled tool source, and loads them so you can call them by name.".to_string(),
            schema: json!({"type": "object", "properties": {"query": {"type": "string", "description": "A few keywords for what the tool should do."}}, "required": ["query"]}),
        };
        let loaded = self.tools.iter().filter(|tool| self.loaded.contains(&tool.name)).map(|tool| ToolDefinition { name: tool.name.clone(), description: tool.description.clone(), schema: tool.schema.clone() });

        std::iter::once(search).chain(loaded).collect()
    }

    pub fn instructions(&self) -> String {
        let mut servers: Vec<(&str, Vec<&str>)> = Vec::new();

        for tool in self.tools.iter().filter(|tool| matches!(tool.source, Source::Remote { .. } | Source::BuiltIn { .. })) {
            match servers.iter_mut().find(|(name, _)| *name == tool.server) {
                Some((_, names)) => names.push(&tool.original),
                None => servers.push((&tool.server, vec![&tool.original])),
            }
        }

        let cowork = if self.tools.iter().any(|tool| tool.original.starts_with("environment_")) { format!("\n\n{}", crate::mcp::COWORK_INSTRUCTIONS) } else { String::new() };

        if servers.is_empty() {
            return format!("{TOOLS_INSTRUCTIONS}{cowork}");
        }

        let lines: Vec<String> = servers
            .iter()
            .map(|(server, names)| format!("- {server}: {}", listed_tools(names)))
            .collect();

        format!("{TOOLS_INSTRUCTIONS}\n\nConnected tool servers, loaded with tool_search when needed:\n{}{cowork}", lines.join("\n"))
    }

    fn search(&mut self, query: &str) -> (String, Vec<String>) {
        let wanted = words(query);

        if wanted.is_empty() {
            return ("Nothing was searched. Give a few keywords for what the tool should do.".to_string(), Vec::new());
        }

        let candidates = self.tools.iter().map(|tool| Candidate { value: tool, sort_key: tool.name.clone(), server: tool.server.clone(), tool: tool.original.clone(), description: tool.description.clone() }).collect();
        let scored = best_matches(query, candidates);

        if scored.is_empty() {
            return ("No tools match those keywords. Try other words, for example a verb and a noun.".to_string(), Vec::new());
        }

        let names: Vec<String> = scored.iter().map(|tool| tool.name.clone()).collect();
        let entries: Vec<String> = scored.iter().map(|tool| format!("{} (server: {})\n{}\nInput schema: {}", tool.name, tool.server, tool.description, tool.schema)).collect();
        self.loaded.extend(names.iter().cloned());

        (format!("These tools are now loaded. Call them by name.\n\n{}", entries.join("\n\n")), names)
    }

    fn find(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|tool| tool.name == name)
    }

    fn needs_approval(&self, tool: &Tool, input: &Value) -> bool {
        if matches!(tool.source, Source::Client) {
            return false;
        }

        let Some(server) = tool.server_row() else {
            return !self.always_allowed.contains(&tool.name);
        };
        let granted = server.grant(&tool.original, input).key(&tool.name).is_some_and(|key| self.always_allowed.contains(&key));

        server.effective(&tool.original, input).ask && !granted
    }

    #[allow(clippy::too_many_arguments)]
    async fn record(&self, state: &AppState, owner: Uuid, conversation_id: Uuid, tool: &Tool, decision: &str, is_error: bool, review: Option<&str>, found: &Found<'_>) {
        if let Some(server) = tool.server_row() {
            record_call(state, owner, server, &tool.original, Some(conversation_id), "chat", self.provider.as_deref(), decision, is_error, review, found).await;
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn call(&mut self, state: &AppState, owner: Uuid, conversation_id: Uuid, tool_call: &str, tool: &Tool, input: &Value, images: &mut Vec<FoundImage>) -> ApiResult<(String, bool)> {
        if matches!(tool.source, Source::Own) {
            return self.run(state, owner, conversation_id, tool_call, tool, input, images).await;
        }

        let guard = ToolGuard::of(state, conversation_id, Some(&tool.server), &tool.original).await?;
        let input = match guard.check(Way::Outgoing, input).await? {
            Ok(input) => input,
            Err(refusal) => return Ok((refusal, true)),
        };
        let (text, is_error) = self.run(state, owner, conversation_id, tool_call, tool, &input, images).await?;

        match guard.check_text(Way::Incoming, text).await? {
            Ok(text) => Ok((text, is_error)),
            Err(refusal) => {
                images.clear();

                Ok((refusal, true))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run(&mut self, state: &AppState, owner: Uuid, conversation_id: Uuid, tool_call: &str, tool: &Tool, input: &Value, images: &mut Vec<FoundImage>) -> ApiResult<(String, bool)> {
        if let Some(server) = tool.server_row().filter(|server| server.status() == IntegrationStatus::Expired) {
            return Ok((expired_text(&server.name), true));
        }

        if !matches!(tool.source, Source::Client) && (crate::file_arguments::any_in(input) || input.get(crate::file_arguments::SAVE_PROPERTY).is_some()) {
            return Ok(("A chat has no folder to read files from, so a file argument cannot be used here. Give the text itself.".to_string(), true));
        }

        match &tool.source {
            Source::Own if tool.original == "walkthrough" => Ok(("A walkthrough is about the changes in a workspace, and this chat has no workspace. Open a conversation on a node to write one.".to_string(), true)),
            Source::Own => mcp::call_in_process(state, self.chat_node, conversation_id, Some(tool_call), &tool.original, input).await,
            Source::Client => {
                let answer = client_tools::call(state, conversation_id, &tool.original, input).await?;

                Ok((answer.text(), answer.is_error))
            }
            Source::BuiltIn { server } => {
                if let Some(refusal) = crate::duties::forge_write_refusal(state, Some(conversation_id), server, &tool.original).await? {
                    return Ok((refusal, true));
                }

                let Some(integration) = server.integration() else {
                    return Ok((format!("{} is not a built-in integration Mycelium knows. Remove it and add it again.", tool.server), true));
                };
                let mut output = integration.call(state, owner, server, Some(conversation_id), &self.audience, &tool.original, input, false).await;
                *images = std::mem::take(&mut output.images);

                Ok(output.text_only())
            }
            Source::Remote { server } => {
                if let Some(refusal) = crate::duties::forge_write_refusal(state, Some(conversation_id), server, &tool.original).await? {
                    return Ok((refusal, true));
                }

                if let Some(refusal) = server.refusal(&tool.original, input) {
                    return Ok((refusal, true));
                }

                let token = match bearer(state, server).await {
                    Ok(token) => token,
                    Err(error) => return Ok((error.message().to_string(), true)),
                };
                let connection = self.connections.entry(server.id).or_insert_with(|| McpConnection::new(&state.http, &server.url, token.as_deref(), server.key_header()).remembering(&state.hub.mcp_sessions, server.id));
                connection.set_token(token.as_deref());

                let mut called = connection.call_tool(&tool.original, input).await;

                if matches!(called, Err(McpError::Rejected)) && refreshable_after_rejection(server) {
                    match renew(state, server).await {
                        Ok(token) => {
                            connection.set_token(token.as_deref());
                            called = connection.call_tool(&tool.original, input).await;
                        }
                        Err(error) => return Ok((error.message().to_string(), true)),
                    }
                }

                Ok(match called {
                    Ok(output) => (output.text, output.is_error),
                    Err(error) => (error.describe(&tool.server), true),
                })
            }
        }
    }
}

pub fn expired_text(name: &str) -> String {
    format!("{name}'s token has expired. Ask the person to re-authenticate {name} in Settings, Integrations, then try again.")
}

pub async fn run_calls(state: &AppState, owner: Uuid, id: Uuid, toolbox: &mut Toolbox, calls: &[ToolCall]) -> ApiResult<Vec<ToolResult>> {
    for call in calls {
        let update = json!({"sessionUpdate": "tool_call", "toolCallId": call.id, "title": call.name, "kind": "other", "status": "pending", "rawInput": call.input});

        record(state, owner, id, EventKind::AcpUpdate, &event_text(update)).await?;
    }

    let mut results = Vec::new();

    for call in calls {
        let (content, is_error, loaded) = outcome_of(state, owner, id, toolbox, call).await?;
        let content = match content.chars().count() > MAX_RESULT_CHARS {
            true => format!("{}\n[Cut: the result was longer than {MAX_RESULT_CHARS} characters.]", content.chars().take(MAX_RESULT_CHARS).collect::<String>()),
            false => content,
        };
        let mut update = json!({"sessionUpdate": "tool_call_update", "toolCallId": call.id, "status": if is_error { "failed" } else { "completed" }, "content": text_content(&content)});

        if let Some(loaded) = loaded {
            update["rawOutput"] = json!({"loaded": loaded});
        }

        record(state, owner, id, EventKind::AcpUpdate, &event_text(update)).await?;
        results.push(ToolResult { call_id: call.id.clone(), content, is_error });
    }

    Ok(results)
}

async fn outcome_of(state: &AppState, owner: Uuid, id: Uuid, toolbox: &mut Toolbox, call: &ToolCall) -> ApiResult<(String, bool, Option<Vec<String>>)> {
    if call.name == TOOL_SEARCH {
        let (text, names) = toolbox.search(call.input["query"].as_str().unwrap_or_default());

        return Ok((text, false, Some(names)));
    }

    let Some(tool) = toolbox.find(&call.name).cloned() else {
        return Ok((format!("There is no tool called {}. Use {TOOL_SEARCH} to find the tools you can call.", call.name), true, None));
    };

    let mut arguments = call.input.clone();
    let filter = tool.server_row().and_then(|_| response_editor::take_filter(&mut arguments));

    if let Some(server) = tool.server_row()
        && let Err(refusal) = server.limit_arguments(&toolbox.audience, &tool.original, &mut arguments)
    {
        return Ok((refusal, true, None));
    }

    if matches!(tool.source, Source::Own) {
        arguments = match mcp::arguments::typed_arguments(&tool.original, arguments) {
            Ok(arguments) => arguments,
            Err(refusal) => return Ok((refusal, true, None)),
        };
    }

    let edits_by_setting = tool.server_row().is_some_and(|server| server.effective(&tool.original, &arguments).edit);
    let mut decision = "auto";
    let mut answer = None;

    if toolbox.needs_approval(&tool, &arguments) {
        let approval = Approval { title: &call.name, input: &arguments, server: &tool.server, account: tool.server_row().and_then(|server| server.account.as_deref()), filter: filter.as_deref(), edits_by_setting, once_only: false };
        let answered = request_approval(state, owner, id, &call.id, &approval).await?;

        if answered == ALWAYS {
            let key = match tool.server_row() {
                Some(server) => server.grant(&tool.original, &arguments).key(&tool.name),
                None => Some(tool.name.clone()),
            };

            toolbox.always_allowed.extend(key);
        }

        if !is_approved(&answered) {
            toolbox.record(state, owner, id, &tool, "declined", false, None, &Found::NONE).await;

            return Ok((DECLINED_TEXT.to_string(), true, None));
        }

        decision = "approved";
        answer = Some(answered);
    }

    let mut images = Vec::new();
    let (mut text, is_error) = match toolbox.call(state, owner, id, &call.id, &tool, &arguments, &mut images).await {
        Ok(result) => result,
        Err(error) => (format!("The {} tool failed: {} The person did not decline this call. Do not report the action as completed or declined; check whether it was recorded before retrying.", tool.original, error.message()), true),
    };

    let mut review = None;

    if !is_error && edits_response(answer.as_deref(), edits_by_setting) {
        let account = tool.server_row().and_then(|server| server.account.as_deref());
        let held = response_editor::held_from(&tool.original, &tool.server, account, filter, &text);
        let sent = response_editor::hold(state, owner, id, &call.id, held, text).await?;
        text = sent.text;
        review = Some(sent.outcome);
    }

    let received: String = text.chars().take(MAX_RESULT_CHARS).collect();

    toolbox.record(state, owner, id, &tool, decision, is_error, review, &Found { images: &images, received: &received }).await;

    Ok((text, is_error, None))
}

pub fn is_approved(answer: &str) -> bool {
    matches!(answer, APPROVE | APPROVE_EDIT | ALWAYS)
}

pub fn edits_response(answer: Option<&str>, edits_by_setting: bool) -> bool {
    match answer {
        Some(APPROVE_EDIT) => true,
        Some(APPROVE) => false,
        _ => edits_by_setting,
    }
}

pub async fn stop_asking(state: &AppState, owner: Uuid, server: &ServerRow, tool: &str) -> ApiResult<()> {
    let mut policy = server.policy.0.clone();
    policy.ask.tools.insert(tool.to_string(), false);
    sqlx::query("update chat_tool_servers set policy = $3 where id = $1 and owner = $2").bind(server.id).bind(owner).bind(sqlx::types::Json(policy)).execute(&state.pool).await?;
    state.publish(Some(owner), StreamMessage::IntegrationsChanged);

    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn record_call(state: &AppState, owner: Uuid, server: &ServerRow, tool: &str, conversation_id: Option<Uuid>, surface: &str, provider: Option<&str>, decision: &str, is_error: bool, review: Option<&str>, found: &Found<'_>) {
    let kind = match server.tool_kind(tool) {
        ToolKind::Read => "read",
        ToolKind::Write => "write",
    };
    let recorded = sqlx::query_scalar::<_, Uuid>("insert into integration_calls (owner, server_id, server_name, tool, kind, conversation_id, surface, provider, decision, is_error, review) values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) returning id")
        .bind(owner)
        .bind(server.id)
        .bind(&server.name)
        .bind(tool)
        .bind(kind)
        .bind(conversation_id)
        .bind(surface)
        .bind(provider)
        .bind(decision)
        .bind(is_error)
        .bind(review)
        .fetch_one(&state.pool)
        .await;

    if let (Ok(call_id), Some(_), false, false) = (&recorded, conversation_id, is_error, decision == "declined") {
        let shown: Vec<&FoundImage> = found.images.iter().filter(|image| found.received.contains(&image.url)).collect();

        if !shown.is_empty() {
            let urls: Vec<&str> = shown.iter().map(|image| image.url.as_str()).collect();
            let pages: Vec<Option<&str>> = shown.iter().map(|image| image.page_url.as_deref()).collect();
            let kept = sqlx::query("insert into integration_call_images (call_id, url, page_url) select $1, url, page_url from unnest($2::text[], $3::text[]) as found(url, page_url) on conflict do nothing").bind(call_id).bind(urls).bind(pages).execute(&state.pool).await;

            if let Err(cause) = kept {
                tracing::warn!("could not record the images {} returned: {cause}", server.name);
            }
        }
    }

    if decision != "declined" {
        let error = is_error.then_some("The last call failed.");
        let touched = sqlx::query("update chat_tool_servers set last_used_at = now(), last_error = $2 where id = $1").bind(server.id).bind(error).execute(&state.pool).await;

        if let Err(cause) = touched {
            tracing::warn!("could not note the use of {}: {cause}", server.name);
        }
    }

    if let Err(cause) = recorded {
        tracing::warn!("could not record a call to {}: {cause}", server.name);
    }
}

pub struct Found<'a> {
    pub images: &'a [FoundImage],
    pub received: &'a str,
}

impl Found<'_> {
    pub const NONE: Found<'static> = Found { images: &[], received: "" };
}

const GRANTED_SQL: &str = "select r.payload->'toolCall'->>'title', r.payload->>'request_id', coalesce(r.payload->'toolCall'->'rawInput', 'null'::jsonb) from events r join events s on s.conversation_id = r.conversation_id and s.kind = 'permission_resolved' and s.payload->>'request_id' = r.payload->>'request_id'
     where r.conversation_id = $1 and r.kind = 'permission_request' and s.payload->>'option_id' = any($2)
     and not exists (select 1 from events x where x.conversation_id = r.conversation_id and x.kind = 'permission_resolved' and x.payload->>'request_id' = r.payload->>'request_id' and x.payload->>'option_id' = $3)";

async fn granted_titles(state: &AppState, conversation_id: Uuid) -> ApiResult<Vec<(String, String, sqlx::types::Json<Value>)>> {
    let granted = sqlx::query_as::<_, (String, String, sqlx::types::Json<Value>)>(GRANTED_SQL).bind(conversation_id).bind(vec![ALWAYS.to_string(), "allow_always".to_string()]).bind(REVOKED).fetch_all(&state.pool).await?;

    Ok(granted)
}

pub async fn granting_requests(state: &AppState, conversation_id: Uuid, tool: &str) -> ApiResult<Vec<String>> {
    let granted = granted_titles(state, conversation_id).await?;

    Ok(granted.into_iter().filter(|(title, _, _)| title == tool).map(|(_, request_id, _)| request_id).collect())
}

pub struct Approval<'a> {
    pub title: &'a str,
    pub input: &'a Value,
    pub server: &'a str,
    pub account: Option<&'a str>,
    pub filter: Option<&'a str>,
    pub edits_by_setting: bool,
    pub once_only: bool,
}

pub async fn request_approval(state: &AppState, owner: Uuid, id: Uuid, request_id: &str, approval: &Approval<'_>) -> ApiResult<String> {
    let answer = state.hub.await_chat_approval(id, request_id);
    let options = if approval.once_only {
        json!([
            {"optionId": APPROVE, "name": "Approve", "kind": "allow_once"},
            {"optionId": DENY, "name": "Deny", "kind": "reject_once"},
        ])
    } else {
        json!([
            {"optionId": APPROVE, "name": "Approve", "kind": "allow_once"},
            {"optionId": APPROVE_EDIT, "name": "Approve and edit response", "kind": "allow_once"},
            {"optionId": ALWAYS, "name": "Approve for this session", "kind": "allow_always"},
            {"optionId": DENY, "name": "Deny", "kind": "reject_once"},
        ])
    };
    let request = json!({
        "request_id": request_id,
        "toolCall": {"toolCallId": request_id, "title": approval.title, "rawInput": crate::coolify::approval_input(approval.title, approval.input), "server": approval.server, "account": approval.account, "filter": approval.filter, "edit": approval.edits_by_setting},
        "options": options,
    });
    let mut tx = state.pool.begin().await?;
    let event = append_event(&mut tx, id, EventKind::PermissionRequest, &request, None).await?;
    let waiting = set_status(&mut tx, id, ConversationStatus::Input).await?;
    tx.commit().await?;

    if let Some(event) = event {
        state.publish(Some(owner), StreamMessage::Event(event));
    }

    state.publish(Some(owner), StreamMessage::Conversation(waiting.to_proto()?));

    let option_id = answer.await.unwrap_or_else(|_| DENY.to_string());
    let mut tx = state.pool.begin().await?;
    let event = append_event(&mut tx, id, EventKind::PermissionResolved, &json!({"request_id": request_id, "option_id": option_id}), None).await?;
    let working = set_status(&mut tx, id, ConversationStatus::Working).await?;
    tx.commit().await?;

    if let Some(event) = event {
        state.publish(Some(owner), StreamMessage::Event(event));
    }

    state.publish(Some(owner), StreamMessage::Conversation(working.to_proto()?));

    Ok(option_id)
}

pub async fn close_open_calls(state: &AppState, owner: Uuid, id: Uuid, reason: &str) -> ApiResult<()> {
    let requests = sqlx::query_scalar::<_, String>(
        "select r.payload->>'request_id' from events r where r.conversation_id = $1 and r.kind = 'permission_request'
           and not exists (select 1 from events s where s.conversation_id = $1 and s.kind = 'permission_resolved' and s.payload->>'request_id' = r.payload->>'request_id')",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;

    for request_id in requests {
        record(state, owner, id, EventKind::PermissionResolved, &json!({"request_id": request_id, "option_id": "cancelled"})).await?;
    }

    let reviews = sqlx::query_scalar::<_, String>(
        "select r.payload->>'request_id' from events r where r.conversation_id = $1 and r.kind = 'review_request'
           and not exists (select 1 from events s where s.conversation_id = $1 and s.kind = 'review_resolved' and s.payload->>'request_id' = r.payload->>'request_id')",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;

    for request_id in reviews {
        record(state, owner, id, EventKind::ReviewResolved, &json!({"request_id": request_id, "outcome": "nothing"})).await?;
    }

    let calls = sqlx::query_scalar::<_, String>(
        "select c.payload->'update'->>'toolCallId' from events c where c.conversation_id = $1 and c.kind = 'acp_update' and c.payload->'update'->>'sessionUpdate' = 'tool_call'
           and not exists (select 1 from events u where u.conversation_id = $1 and u.kind = 'acp_update' and u.payload->'update'->>'sessionUpdate' = 'tool_call_update' and u.payload->'update'->>'toolCallId' = c.payload->'update'->>'toolCallId')
         order by c.seq",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;

    for call_id in calls {
        let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": call_id, "status": "failed", "content": text_content(reason)});

        record(state, owner, id, EventKind::AcpUpdate, &event_text(update)).await?;
    }

    Ok(())
}
