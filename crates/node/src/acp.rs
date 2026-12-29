use crate::attachments::{self, PromptCapabilities, SavedFile};
use mycelium_proto::link::{NodeToControl, PromptAttachment};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, VecDeque};
use uuid::Uuid;

const METHOD_NOT_FOUND: i64 = -32601;
const MISTRAL_VIBE_TAKES_HTTP_MCP_UNADVERTISED: &str = "@mistralai/mistral-vibe";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum ResumeKind {
    Load,
    Resume,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Pending {
    Initialize,
    NewSession,
    ResumeSession,
    Prompt,
    Steer(Uuid),
    SetMode(String),
    SetModel(String),
    SetConfig(String, String),
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    In,
    Out,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Emit(i64, NodeToControl),
    Started(NodeToControl),
    Reply(NodeToControl),
    Send(Value),
    SaveAttachments { cwd: String, files: Vec<SavedFile> },
    PromptWritten(Uuid),
    CloseKeeper,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Prompt { prompt_id: Uuid, text: String, attachments: Vec<PromptAttachment> },
    Steer { request_id: Uuid, text: String, attachments: Vec<PromptAttachment> },
    Cancel,
    PermissionResponse { request_id: String, outcome: Value },
    SetConfig { mode: Option<String>, model: Option<String>, config: Option<BTreeMap<String, Value>> },
    Close,
}

#[derive(Debug, Clone)]
pub struct StartPlan {
    pub cwd: String,
    pub resume: Option<String>,
    pub fork: bool,
    pub model: Option<String>,
    pub first_note: Option<String>,
    pub mcp_servers: Vec<Value>,
    pub mcp_in_claude_options: bool,
    pub claude_settings: Option<String>,
    pub instructions: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSnapshot {
    head: i64,
    next_id: i64,
    pending: HashMap<String, Pending>,
    initialize_sent: bool,
    initialized: bool,
    resume_kind: ResumeKind,
    session_requested: bool,
    session_id: Option<String>,
    modes_advertised: bool,
    models_advertised: bool,
    config_advertised: bool,
    #[serde(default)]
    model_option: Option<String>,
    history_loading: bool,
    unanswered_requests: HashMap<String, Value>,
    permissions: HashMap<String, Value>,
    #[serde(default)]
    prompt_capabilities: PromptCapabilities,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    steering: bool,
    #[serde(default)]
    current_model: Option<String>,
    #[serde(default)]
    current_mode: Option<String>,
}

impl SessionSnapshot {
    pub fn position(&self) -> i64 {
        self.head
    }
}

pub struct SessionState {
    conversation_id: Uuid,
    plan: Option<StartPlan>,
    acked: i64,
    head: i64,
    live: bool,
    closing: bool,
    next_id: i64,
    pending: HashMap<String, Pending>,
    initialize_sent: bool,
    initialized: bool,
    resume_kind: ResumeKind,
    http_mcp: bool,
    session_requested: bool,
    session_id: Option<String>,
    modes_advertised: bool,
    models_advertised: bool,
    config_advertised: bool,
    model_option: Option<String>,
    history_loading: bool,
    requested_session_id: Option<String>,
    queued_prompts: VecDeque<(Uuid, String, Vec<PromptAttachment>)>,
    unanswered_requests: HashMap<String, Value>,
    permissions: HashMap<String, Value>,
    prompt_capabilities: PromptCapabilities,
    cwd: Option<String>,
    steering: bool,
    current_model: Option<String>,
    wanted_model: Option<String>,
    first_note: Option<String>,
    tool_calls: HashMap<String, Value>,
    current_mode: Option<String>,
}

fn request_frame(id: i64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn notification_frame(method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": method, "params": params})
}

fn result_frame(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error_frame(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn environment_tool_allowance(request: &Value) -> Option<String> {
    let names = [request["toolCall"]["title"].as_str(), request["toolCall"]["_meta"]["claudeCode"]["toolName"].as_str()];
    let own_environment_tool = names.into_iter().flatten().any(|name| {
        let tool = name.rsplit(['/', ' ']).next().unwrap_or(name).rsplit("__").next().unwrap_or(name);

        name.contains("mycelium") && !name.contains("mycelium-integrations") && (tool.starts_with("environment_") || tool == "browser_task")
    });

    if !own_environment_tool {
        return None;
    }

    let options = request["options"].as_array()?;
    let allow = |kind: &str| options.iter().find(|option| option["kind"] == kind);
    let chosen = allow("allow_once").or_else(|| allow("allow_always"))?;

    chosen["optionId"].as_str().map(str::to_string)
}

fn permission_request_id(id: &Value) -> String {
    match id {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn non_empty(value: &Value) -> Option<Value> {
    match value {
        Value::Null => None,
        Value::Array(items) if items.is_empty() => None,
        other => Some(other.clone()),
    }
}

impl SessionState {
    pub fn new(conversation_id: Uuid, plan: Option<StartPlan>, acked: i64) -> SessionState {
        SessionState {
            conversation_id,
            cwd: plan.as_ref().map(|plan| plan.cwd.clone()),
            first_note: plan.as_ref().and_then(|plan| plan.first_note.clone()),
            tool_calls: HashMap::new(),
            plan,
            acked,
            head: 0,
            live: false,
            closing: false,
            next_id: 1,
            pending: HashMap::new(),
            initialize_sent: false,
            initialized: false,
            resume_kind: ResumeKind::Unsupported,
            http_mcp: false,
            session_requested: false,
            session_id: None,
            modes_advertised: false,
            models_advertised: false,
            config_advertised: false,
            model_option: None,
            history_loading: false,
            requested_session_id: None,
            queued_prompts: VecDeque::new(),
            unanswered_requests: HashMap::new(),
            permissions: HashMap::new(),
            prompt_capabilities: PromptCapabilities::default(),
            steering: false,
            current_model: None,
            wanted_model: None,
            current_mode: None,
        }
    }

    pub fn restore(conversation_id: Uuid, snapshot: SessionSnapshot, acked: i64) -> SessionState {
        let mut state = SessionState::new(conversation_id, None, acked);
        state.head = snapshot.head;
        state.next_id = snapshot.next_id;
        state.pending = snapshot.pending;
        state.initialize_sent = snapshot.initialize_sent;
        state.initialized = snapshot.initialized;
        state.resume_kind = snapshot.resume_kind;
        state.session_requested = snapshot.session_requested;
        state.session_id = snapshot.session_id;
        state.modes_advertised = snapshot.modes_advertised;
        state.models_advertised = snapshot.models_advertised;
        state.config_advertised = snapshot.config_advertised;
        state.model_option = snapshot.model_option;
        state.history_loading = snapshot.history_loading;
        state.unanswered_requests = snapshot.unanswered_requests;
        state.permissions = snapshot.permissions;
        state.prompt_capabilities = snapshot.prompt_capabilities;
        state.cwd = snapshot.cwd;
        state.steering = snapshot.steering;
        state.current_model = snapshot.current_model;
        state.current_mode = snapshot.current_mode;

        state
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        SessionSnapshot {
            head: self.head,
            next_id: self.next_id,
            pending: self.pending.clone(),
            initialize_sent: self.initialize_sent,
            initialized: self.initialized,
            resume_kind: self.resume_kind,
            session_requested: self.session_requested,
            session_id: self.session_id.clone(),
            modes_advertised: self.modes_advertised,
            models_advertised: self.models_advertised,
            config_advertised: self.config_advertised,
            model_option: self.model_option.clone(),
            history_loading: self.history_loading,
            unanswered_requests: self.unanswered_requests.clone(),
            permissions: self.permissions.clone(),
            prompt_capabilities: self.prompt_capabilities,
            cwd: self.cwd.clone(),
            steering: self.steering,
            current_model: self.current_model.clone(),
            current_mode: self.current_mode.clone(),
        }
    }

    pub fn head(&self) -> i64 {
        self.head
    }

    pub fn cwd(&self) -> Option<&str> {
        self.cwd.as_deref()
    }

    pub fn acp_session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub fn is_busy(&self) -> bool {
        self.session_id.is_none() || self.history_loading || !self.queued_prompts.is_empty() || !self.permissions.is_empty() || self.pending.values().any(|pending| matches!(pending, Pending::Prompt))
    }

    pub fn is_closing(&self) -> bool {
        self.closing
    }

    pub fn mark_closing(&mut self) {
        self.closing = true;
    }

    pub fn set_acked(&mut self, acked: i64) {
        self.acked = acked;
    }

    pub fn on_entry(&mut self, seq: i64, direction: Direction, frame: Value) -> Vec<Action> {
        self.head = self.head.max(seq);

        match direction {
            Direction::Out => {
                if !self.live {
                    self.note_outgoing(&frame);
                }

                Vec::new()
            }
            Direction::In => {
                let mut actions = self.handle_incoming(seq, frame);
                actions.extend(self.advance());

                actions
            }
        }
    }

    pub fn on_live(&mut self) -> Vec<Action> {
        self.live = true;
        let mut actions = Vec::new();

        let unknown: Vec<Value> = self
            .unanswered_requests
            .iter()
            .filter(|(key, _)| !self.permissions.contains_key(*key))
            .map(|(_, id)| id.clone())
            .collect();
        for id in unknown {
            actions.push(self.outgoing(error_frame(&id, METHOD_NOT_FOUND, "Method not found")));
        }

        actions.extend(self.advance());

        actions
    }

    pub fn end_if_never_started(&mut self) -> Vec<Action> {
        if self.closing || self.plan.is_some() || self.session_requested {
            return Vec::new();
        }

        self.closing = true;
        let message = "Mycelium restarted on this node before the agent had started. Send the message again.".to_string();

        vec![Action::Emit(self.head + 1, NodeToControl::SessionFailed { conversation_id: self.conversation_id, seq: self.head + 1, message }), Action::CloseKeeper]
    }

    pub fn on_exit(&mut self, code: i64, reason: Option<&str>) -> Vec<Action> {
        if self.closing {
            return Vec::new();
        }

        let message = reason.map_or_else(|| format!("The agent exited with code {code}."), str::to_string);

        vec![Action::Emit(self.head + 1, NodeToControl::SessionFailed { conversation_id: self.conversation_id, seq: self.head + 1, message })]
    }

    pub fn on_keeper_lost(&mut self) -> Vec<Action> {
        if self.closing {
            return Vec::new();
        }

        let message = "The agent stopped unexpectedly.".to_string();

        vec![Action::Emit(self.head + 1, NodeToControl::SessionFailed { conversation_id: self.conversation_id, seq: self.head + 1, message })]
    }

    pub fn on_command(&mut self, command: Command) -> Vec<Action> {
        match command {
            Command::Prompt { prompt_id, text, attachments } => {
                self.queued_prompts.push_back((prompt_id, text, attachments));

                self.advance()
            }
            Command::Steer { request_id, text, attachments } => self.steer(request_id, text, attachments),
            Command::Cancel => self.cancel(),
            Command::PermissionResponse { request_id, outcome } => {
                let Some(id) = self.permissions.get(&request_id).cloned() else {
                    return Vec::new();
                };

                vec![self.outgoing(result_frame(&id, json!({"outcome": outcome})))]
            }
            Command::SetConfig { mode, model, config } => self.set_config(mode, model, config),
            Command::Close => {
                self.closing = true;

                vec![Action::CloseKeeper]
            }
        }
    }

    fn steer(&mut self, request_id: Uuid, text: String, attachments: Vec<PromptAttachment>) -> Vec<Action> {
        let Some(session_id) = self.session_id.clone().filter(|_| self.steering && self.live) else {
            return vec![Action::Reply(NodeToControl::Steered { request_id, outcome: "unsupported".into(), error: None })];
        };

        let (prompt, files) = self.render_prompt(request_id, &text, &attachments);
        let mut actions = Vec::new();

        if !files.is_empty() {
            actions.push(Action::SaveAttachments { cwd: self.cwd.clone().unwrap_or_default(), files });
        }

        let params = json!({"sessionId": session_id, "prompt": prompt, "_meta": {"steering": {"idleBehavior": "promptRequired"}}});
        let id = self.next_id;
        actions.push(self.outgoing_request("_session/steering", params));
        self.pending.insert(id.to_string(), Pending::Steer(request_id));

        actions
    }

    fn render_prompt(&self, prompt_id: Uuid, text: &str, attachments: &[PromptAttachment]) -> (Vec<Value>, Vec<SavedFile>) {
        let cwd = self.cwd.clone().unwrap_or_default();
        let rendered = attachments::render(std::path::Path::new(&cwd), prompt_id, text, attachments, self.prompt_capabilities);
        let prompt = if rendered.blocks.is_empty() { vec![json!({"type": "text", "text": text})] } else { rendered.blocks };

        (prompt, rendered.files)
    }

    fn cancel(&mut self) -> Vec<Action> {
        let Some(session_id) = self.session_id.clone() else {
            return Vec::new();
        };

        let mut actions = Vec::new();
        let waiting: Vec<Value> = self.permissions.values().cloned().collect();
        for id in waiting {
            actions.push(self.outgoing(result_frame(&id, json!({"outcome": {"outcome": "cancelled"}}))));
        }

        actions.push(self.outgoing(notification_frame("session/cancel", json!({"sessionId": session_id}))));

        actions
    }

    pub fn has_open_turn(&self) -> bool {
        self.pending.values().any(|pending| matches!(pending, Pending::Prompt))
    }

    pub fn open_turn(&self) -> Option<String> {
        self.pending.iter().find(|(_, pending)| matches!(pending, Pending::Prompt)).map(|(id, _)| id.clone())
    }

    pub fn end_turn_unanswered(&mut self) -> Vec<Action> {
        if !self.has_open_turn() {
            return Vec::new();
        }

        self.pending.retain(|_, pending| !matches!(pending, Pending::Prompt));

        let seq = self.head + 1;
        let mut actions = self.emit(seq, NodeToControl::TurnEnd { conversation_id: self.conversation_id, seq, stop_reason: "cancelled".to_string(), usage: None });
        actions.extend(self.advance());

        actions
    }

    fn set_config(&mut self, mode: Option<String>, model: Option<String>, config: Option<BTreeMap<String, Value>>) -> Vec<Action> {
        let Some(session_id) = self.session_id.clone() else {
            return Vec::new();
        };

        let mut actions = Vec::new();

        if let Some(mode) = mode
            && self.modes_advertised
        {
            actions.push(self.outgoing_request("session/set_mode", json!({"sessionId": session_id, "modeId": mode})));
        }

        if let Some(model) = model
            && (self.models_advertised || self.model_option.is_some())
        {
            actions.push(self.model_request(&session_id, &model));
        }

        if let Some(options) = config
            && self.config_advertised
        {
            for (config_id, value) in options {
                actions.push(self.outgoing_request("session/set_config_option", json!({"sessionId": session_id, "configId": config_id, "value": value})));
            }
        }

        actions
    }

    fn model_request(&mut self, session_id: &str, model: &str) -> Action {
        match self.model_option.clone() {
            Some(config_id) => self.outgoing_request("session/set_config_option", json!({"sessionId": session_id, "configId": config_id, "value": model})),
            None => self.outgoing_request("session/set_model", json!({"sessionId": session_id, "modelId": model})),
        }
    }

    fn advance(&mut self) -> Vec<Action> {
        if !self.live {
            return Vec::new();
        }

        let mut actions = Vec::new();

        if !self.initialize_sent {
            let params = json!({
                "protocolVersion": 1,
                "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
            });
            actions.push(self.outgoing_request("initialize", params));
        } else if self.initialized
            && !self.session_requested
            && let Some(plan) = self.plan.clone()
        {
            actions.push(self.start_session_request(&plan));
        }

        if let Some(session_id) = self.session_id.clone() {
            if let Some(model) = self.wanted_model.take() {
                actions.push(self.model_request(&session_id, &model));
            }

            while !self.has_open_turn() && !self.pending.values().any(|pending| matches!(pending, Pending::SetModel(_))) && let Some((prompt_id, text, attachments)) = self.queued_prompts.pop_front() {
                let text = match self.first_note.take() {
                    Some(note) => format!("{note}\n\n{text}"),
                    None => text,
                };
                let (prompt, files) = self.render_prompt(prompt_id, &text, &attachments);
                let params = json!({"sessionId": session_id, "prompt": prompt});

                if !files.is_empty() {
                    actions.push(Action::SaveAttachments { cwd: self.cwd.clone().unwrap_or_default(), files });
                }

                actions.push(self.outgoing_request("session/prompt", params));
                actions.push(Action::PromptWritten(prompt_id));
            }
        }

        actions
    }

    fn start_session_request(&mut self, plan: &StartPlan) -> Action {
        let in_acp = self.http_mcp && !plan.mcp_in_claude_options;
        let mcp_servers = if in_acp { json!(plan.mcp_servers) } else { json!([]) };
        let mut params = json!({"cwd": plan.cwd, "mcpServers": mcp_servers});

        if let Some(instructions) = &plan.instructions {
            params["_meta"]["systemPrompt"] = json!({"append": instructions});
        }

        if self.http_mcp && plan.mcp_in_claude_options {
            let servers: serde_json::Map<String, Value> = plan
                .mcp_servers
                .iter()
                .filter_map(|server| {
                    let mut options = server.as_object()?.clone();
                    let name = options.remove("name")?;

                    Some((name.as_str()?.to_string(), Value::Object(options)))
                })
                .collect();
            params["_meta"]["claudeCode"] = json!({"options": {"mcpServers": servers}});
        }

        if let Some(settings) = &plan.claude_settings {
            params["_meta"]["claudeCode"]["options"]["settings"] = json!(settings);
        }

        let Some(resume) = &plan.resume else {
            return self.outgoing_request("session/new", params);
        };

        if plan.fork {
            params["sessionId"] = json!(resume);

            return self.outgoing_request("session/fork", params);
        }

        match self.resume_kind {
            ResumeKind::Load | ResumeKind::Resume => {
                params["sessionId"] = json!(resume);

                self.outgoing_request(if self.resume_kind == ResumeKind::Load { "session/load" } else { "session/resume" }, params)
            }
            ResumeKind::Unsupported => self.outgoing_request("session/new", params),
        }
    }

    fn outgoing_request(&mut self, method: &str, params: Value) -> Action {
        let id = self.next_id;
        self.next_id += 1;

        self.outgoing(request_frame(id, method, params))
    }

    fn outgoing(&mut self, frame: Value) -> Action {
        self.note_outgoing(&frame);

        Action::Send(frame)
    }

    fn note_outgoing(&mut self, frame: &Value) {
        let id = frame.get("id");
        let method = frame.get("method").and_then(Value::as_str);

        if let (Some(id), Some(method)) = (id, method) {
            if let Some(number) = id.as_i64() {
                self.next_id = self.next_id.max(number + 1);
            }

            let pending = match method {
                "initialize" => {
                    self.initialize_sent = true;
                    Pending::Initialize
                }
                "session/new" | "session/fork" => {
                    self.session_requested = true;
                    Pending::NewSession
                }
                "session/load" | "session/resume" => {
                    self.session_requested = true;
                    self.history_loading = method == "session/load";
                    self.requested_session_id = frame.pointer("/params/sessionId").and_then(Value::as_str).map(str::to_string);
                    Pending::ResumeSession
                }
                "session/prompt" => Pending::Prompt,
                "session/set_mode" => Pending::SetMode(frame.pointer("/params/modeId").and_then(Value::as_str).unwrap_or_default().to_string()),
                "session/set_model" => Pending::SetModel(frame.pointer("/params/modelId").and_then(Value::as_str).unwrap_or_default().to_string()),
                "session/set_config_option" => {
                    let config_id = frame.pointer("/params/configId").and_then(Value::as_str).unwrap_or_default().to_string();
                    let value = frame.pointer("/params/value").map(|value| value.as_str().map_or_else(|| value.to_string(), str::to_string)).unwrap_or_default();
                    if self.model_option.as_ref() == Some(&config_id) { Pending::SetModel(value) } else { Pending::SetConfig(config_id, value) }
                }
                _ => Pending::Other,
            };
            self.pending.insert(id.to_string(), pending);
        }

        if let (Some(id), None) = (id, method) {
            let key = id.to_string();
            self.unanswered_requests.remove(&key);
            self.permissions.retain(|_, permission_id| permission_id != id);
        }
    }

    fn emit(&self, seq: i64, message: NodeToControl) -> Vec<Action> {
        if seq <= self.acked {
            return Vec::new();
        }

        vec![Action::Emit(seq, message)]
    }

    fn fail(&mut self, seq: i64, message: String) -> Vec<Action> {
        let mut actions = self.emit(seq, NodeToControl::SessionFailed { conversation_id: self.conversation_id, seq, message });

        if !actions.is_empty() {
            self.closing = true;
            actions.push(Action::CloseKeeper);
        }

        actions
    }

    fn handle_incoming(&mut self, seq: i64, frame: Value) -> Vec<Action> {
        let method = frame.get("method").and_then(Value::as_str).map(str::to_string);
        let id = frame.get("id").cloned();

        match (method, id) {
            (Some(method), Some(id)) => self.handle_agent_request(seq, &method, id, frame.get("params").cloned().unwrap_or(Value::Null)),
            (Some(method), None) => {
                if method == "session/update" && !self.history_loading {
                    let update = frame.get("params").cloned().unwrap_or(Value::Null);

                    if update["update"]["sessionUpdate"] == "tool_call"
                        && let Some(call_id) = update["update"]["toolCallId"].as_str()
                    {
                        self.tool_calls.insert(call_id.to_string(), update["update"].clone());
                    }

                    return self.emit(seq, NodeToControl::AcpUpdate { conversation_id: self.conversation_id, seq, update });
                }

                Vec::new()
            }
            (None, Some(id)) => self.handle_response(seq, id, &frame),
            (None, None) => Vec::new(),
        }
    }

    fn handle_agent_request(&mut self, seq: i64, method: &str, id: Value, mut params: Value) -> Vec<Action> {
        let key = id.to_string();
        self.unanswered_requests.insert(key, id.clone());

        if method == "session/request_permission"
            && params["toolCall"]["title"].is_null()
            && let Some(started) = params["toolCall"]["toolCallId"].as_str().and_then(|call_id| self.tool_calls.get(call_id))
        {
            for field in ["title", "kind", "rawInput"] {
                if params["toolCall"][field].is_null() && !started[field].is_null() {
                    params["toolCall"][field] = started[field].clone();
                }
            }
        }

        if method == "session/request_permission" && self.live {
            let allowed = environment_tool_allowance(&params);

            if let Some(option_id) = allowed {
                let outcome = json!({"outcome": "selected", "optionId": option_id});

                return vec![self.outgoing(result_frame(&id, json!({"outcome": outcome})))];
            }
        }

        if method == "session/request_permission" {
            let request_id = format!("{}:{}", self.session_id.as_deref().unwrap_or_default(), permission_request_id(&id));
            self.permissions.insert(request_id.clone(), id);

            return self.emit(seq, NodeToControl::PermissionRequest { conversation_id: self.conversation_id, seq, request_id, request: params });
        }

        if self.live {
            return vec![self.outgoing(error_frame(&id, METHOD_NOT_FOUND, "Method not found"))];
        }

        Vec::new()
    }

    fn handle_response(&mut self, seq: i64, id: Value, frame: &Value) -> Vec<Action> {
        let Some(pending) = self.pending.remove(&id.to_string()) else {
            return Vec::new();
        };
        let result = frame.get("result").cloned().unwrap_or(Value::Null);
        let error_message = frame.get("error").map(|error| error.get("message").and_then(Value::as_str).unwrap_or("The agent returned an error.").to_string());

        match pending {
            Pending::Initialize => {
                if let Some(message) = error_message {
                    return self.fail(seq, format!("The agent could not start: {message}"));
                }

                self.initialized = true;
                self.resume_kind = resume_kind_of(&result);
                self.prompt_capabilities = PromptCapabilities::from_initialize(&result);
                self.steering = result["_meta"]["steering"]["supported"].as_bool() == Some(true);
                self.http_mcp = result["agentCapabilities"]["mcpCapabilities"]["http"].as_bool() == Some(true) || result["agentInfo"]["name"] == MISTRAL_VIBE_TAKES_HTTP_MCP_UNADVERTISED;

                Vec::new()
            }
            Pending::NewSession => {
                if let Some(message) = error_message {
                    return self.fail(seq, format!("The agent could not start a session: {message}"));
                }

                let session_id = result.get("sessionId").and_then(Value::as_str).unwrap_or_default().to_string();
                self.session_ready(session_id, &result)
            }
            Pending::ResumeSession => {
                self.history_loading = false;
                if let Some(message) = error_message {
                    return self.fail(seq, format!("The agent could not resume the session: {message}"));
                }

                let session_id = self.plan.as_ref().and_then(|plan| plan.resume.clone()).or_else(|| self.requested_session_id.clone()).unwrap_or_default();
                self.session_ready(session_id, &result)
            }
            Pending::Prompt => {
                if let Some(message) = error_message {
                    return self.fail(seq, message);
                }

                let stop_reason = result.get("stopReason").and_then(Value::as_str).unwrap_or("end_turn").to_string();

                let usage = result.get("usage").filter(|usage| usage.is_object()).cloned();

                self.emit(seq, NodeToControl::TurnEnd { conversation_id: self.conversation_id, seq, stop_reason, usage })
            }
            Pending::Steer(request_id) => {
                let outcome = match (&error_message, result.get("outcome").and_then(Value::as_str)) {
                    (Some(_), _) => "unsupported",
                    (None, Some("injected")) => "injected",
                    (None, Some("promptRequired")) => "prompt_required",
                    (None, _) => "unsupported",
                };

                vec![Action::Reply(NodeToControl::Steered { request_id, outcome: outcome.into(), error: error_message })]
            }
            Pending::SetMode(mode) => {
                let Some(message) = error_message else {
                    self.current_mode = Some(mode);

                    return Vec::new();
                };
                let message = format!("The agent could not switch to the mode {mode}: {}. Pick another mode.", without_full_stop(&message));

                self.notice(seq, "mode", mode, self.current_mode.clone(), message)
            }
            Pending::SetModel(model) => {
                let Some(message) = error_message else {
                    self.current_model = Some(model);

                    return Vec::new();
                };
                let message = format!("The agent could not switch to the model {model}: {}. Pick another model.", without_full_stop(&message));

                self.notice(seq, "model", model, self.current_model.clone(), message)
            }
            Pending::SetConfig(config_id, value) => {
                let Some(message) = error_message else {
                    return Vec::new();
                };
                let message = format!("The agent could not change the setting {config_id} to {value}: {}. Pick another value.", without_full_stop(&message));

                self.notice(seq, "config", value, None, message)
            }
            Pending::Other => Vec::new(),
        }
    }

    fn notice(&self, seq: i64, setting: &str, requested: String, current: Option<String>, message: String) -> Vec<Action> {
        self.emit(seq, NodeToControl::SessionNotice { conversation_id: self.conversation_id, seq, setting: setting.to_string(), requested, current, message })
    }

    fn session_ready(&mut self, session_id: String, result: &Value) -> Vec<Action> {
        let modes = result.get("modes").and_then(non_empty);
        let mut models = result.get("models").and_then(non_empty);
        let mut config_options = result.get("configOptions").and_then(non_empty);
        let config_advertised = config_options.is_some();
        let mut model_option = config_options.as_mut().filter(|_| models.is_none()).and_then(model_option_of);

        self.modes_advertised = modes.is_some();
        self.models_advertised = models.is_some();
        self.config_advertised = config_advertised;
        self.model_option = model_option.as_ref().and_then(|option| option["id"].as_str()).map(str::to_string);
        self.session_id = Some(session_id.clone());
        self.current_model = models.as_ref().and_then(|models| models.get("currentModelId")).or_else(|| model_option.as_ref().and_then(|option| option.get("currentValue"))).and_then(Value::as_str).map(str::to_string);
        self.current_mode = modes.as_ref().and_then(|modes| modes.get("currentModeId")).and_then(Value::as_str).map(str::to_string);

        if let Some(wanted) = self.plan.as_ref().and_then(|plan| plan.model.clone()).filter(|wanted| self.current_model.as_ref() != Some(wanted)) {
            if let Some(models) = models.as_mut().filter(|models| models["availableModels"].as_array().is_some_and(|offered| offered.iter().any(|model| model["modelId"] == wanted))) {
                models["currentModelId"] = json!(wanted);
                self.wanted_model = Some(wanted);
            } else if let Some(option) = model_option.as_mut().filter(|option| offers_value(&option["options"], &wanted)) {
                option["currentValue"] = json!(wanted);
                self.wanted_model = Some(wanted);
            }
        }

        vec![Action::Started(NodeToControl::SessionStarted { conversation_id: self.conversation_id, acp_session_id: session_id, modes, models, config_options })]
    }
}

fn model_option_of(config_options: &mut Value) -> Option<&mut Value> {
    config_options.as_array_mut()?.iter_mut().find(|option| option["id"] == "model" || option["category"] == "model")
}

fn offers_value(options: &Value, wanted: &str) -> bool {
    options.as_array().is_some_and(|options| options.iter().any(|option| option["value"] == wanted || offers_value(&option["options"], wanted)))
}

fn without_full_stop(message: &str) -> &str {
    message.strip_suffix('.').unwrap_or(message)
}

fn resume_kind_of(initialize_result: &Value) -> ResumeKind {
    let capabilities = &initialize_result["agentCapabilities"];

    if capabilities["loadSession"].as_bool() == Some(true) {
        return ResumeKind::Load;
    }

    if capabilities["sessionCapabilities"]["resume"].is_object() {
        return ResumeKind::Resume;
    }

    ResumeKind::Unsupported
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation() -> Uuid {
        Uuid::from_u128(7)
    }

    fn plan(resume: Option<&str>) -> Option<StartPlan> {
        Some(StartPlan { cwd: "/work".into(), resume: resume.map(str::to_string), fork: false, model: None, first_note: None, mcp_servers: vec![json!({"type": "http", "name": "mycelium"})], mcp_in_claude_options: false, claude_settings: None, instructions: None })
    }

    fn sent_frames(actions: &[Action]) -> Vec<Value> {
        actions.iter().filter_map(|action| if let Action::Send(frame) = action { Some(frame.clone()) } else { None }).collect()
    }

    fn started(state: &mut SessionState, result: Value) {
        state.on_live();
        state.on_entry(1, Direction::Out, json!({}));
        state.on_entry(2, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"loadSession": true}}}));
        state.on_entry(3, Direction::In, json!({"jsonrpc": "2.0", "id": 2, "result": result}));
    }

    #[test]
    fn a_session_replayed_after_a_restart_without_a_plan_takes_its_id_from_the_load_it_sent_and_writes_new_prompts() {
        let mut state = SessionState::new(conversation(), None, 0);
        state.on_entry(1, Direction::Out, json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}));
        state.on_entry(2, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"loadSession": true}}}));
        state.on_entry(3, Direction::Out, json!({"jsonrpc": "2.0", "id": 2, "method": "session/load", "params": {"sessionId": "s9", "cwd": "/work", "mcpServers": []}}));
        state.on_entry(4, Direction::In, json!({"jsonrpc": "2.0", "id": 2, "result": {}}));
        state.on_live();

        let actions = state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(1), text: "go".into(), attachments: vec![] });

        let prompt = actions.iter().find_map(|action| match action {
            Action::Send(frame) if frame["method"] == "session/prompt" => Some(frame.clone()),
            _ => None,
        });
        assert_eq!(prompt.expect("the prompt is written")["params"]["sessionId"], "s9");
    }

    #[test]
    fn a_session_is_busy_until_started_and_while_a_prompt_is_open_and_idle_between_turns() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        assert!(state.is_busy());

        started(&mut state, json!({"sessionId": "s1"}));
        assert!(!state.is_busy());

        state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(1), text: "go".into(), attachments: vec![] });
        assert!(state.is_busy());
    }

    #[test]
    fn going_live_initializes_with_the_stage_one_client_capabilities() {
        let mut state = SessionState::new(conversation(), plan(None), 0);

        let frames = sent_frames(&state.on_live());

        assert_eq!(frames[0]["method"], "initialize");
        assert_eq!(frames[0]["params"]["protocolVersion"], 1);
        assert_eq!(frames[0]["params"]["clientCapabilities"], json!({"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false}));
    }

    #[test]
    fn a_fresh_session_follows_initialize_with_session_new() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        state.on_live();

        let actions = state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {}}));

        let frames = sent_frames(&actions);
        assert_eq!(frames[0]["method"], "session/new");
        assert_eq!(frames[0]["params"], json!({"cwd": "/work", "mcpServers": []}));
    }

    #[test]
    fn the_mycelium_mcp_server_is_passed_when_the_agent_advertises_http() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        state.on_live();

        let actions = state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"mcpCapabilities": {"http": true}}}}));

        let frames = sent_frames(&actions);
        assert_eq!(frames[0]["params"]["mcpServers"], json!([{"type": "http", "name": "mycelium"}]));
    }

    #[test]
    fn mistral_vibe_gets_the_mycelium_mcp_server_although_it_does_not_advertise_http() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        state.on_live();

        let actions = state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"loadSession": true}, "agentInfo": {"name": "@mistralai/mistral-vibe", "version": "3.1.3"}}}));

        let frames = sent_frames(&actions);
        assert_eq!(frames[0]["params"]["mcpServers"], json!([{"type": "http", "name": "mycelium"}]));
    }

    #[test]
    fn the_group_instructions_are_appended_to_the_system_prompt_of_a_new_session() {
        let mut with_instructions = plan(None).unwrap();
        with_instructions.instructions = Some("Use British English.".into());
        let mut state = SessionState::new(conversation(), Some(with_instructions), 0);
        state.on_live();

        let actions = state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {}}));

        let frames = sent_frames(&actions);
        assert_eq!(frames[0]["method"], "session/new");
        assert_eq!(frames[0]["params"]["_meta"], json!({"systemPrompt": {"append": "Use British English."}}));
    }

    #[test]
    fn the_group_instructions_are_appended_when_resuming_too() {
        let mut with_instructions = plan(Some("abc")).unwrap();
        with_instructions.instructions = Some("Use British English.".into());
        let mut state = SessionState::new(conversation(), Some(with_instructions), 0);
        state.on_live();

        let actions = state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"loadSession": true}}}));

        let frames = sent_frames(&actions);
        assert_eq!(frames[0]["method"], "session/load");
        assert_eq!(frames[0]["params"]["_meta"], json!({"systemPrompt": {"append": "Use British English."}}));
        assert_eq!(frames[0]["params"]["sessionId"], "abc");
    }

    #[test]
    fn a_claude_session_gets_the_mycelium_server_in_its_options_and_not_in_the_acp_list() {
        let mut through_options = plan(None).unwrap();
        through_options.mcp_in_claude_options = true;
        through_options.instructions = Some("Use British English.".into());
        let mut state = SessionState::new(conversation(), Some(through_options), 0);
        state.on_live();

        let actions = state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"mcpCapabilities": {"http": true}}}}));

        let frames = sent_frames(&actions);
        assert_eq!(frames[0]["params"]["mcpServers"], json!([]));
        assert_eq!(frames[0]["params"]["_meta"], json!({"systemPrompt": {"append": "Use British English."}, "claudeCode": {"options": {"mcpServers": {"mycelium": {"type": "http"}}}}}));
    }

    #[test]
    fn a_claude_session_is_given_its_settings_by_the_name_of_the_file_that_holds_them() {
        let mut with_settings = plan(None).unwrap();
        with_settings.claude_settings = Some("/state/claude-settings.json".into());
        let mut state = SessionState::new(conversation(), Some(with_settings), 0);
        state.on_live();

        let actions = state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {}}}));

        assert_eq!(sent_frames(&actions)[0]["params"]["_meta"], json!({"claudeCode": {"options": {"settings": "/state/claude-settings.json"}}}));
    }

    #[test]
    fn the_mycelium_mcp_server_is_passed_when_resuming_too() {
        let mut state = SessionState::new(conversation(), plan(Some("abc")), 0);
        state.on_live();

        let actions = state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"loadSession": true, "mcpCapabilities": {"http": true}}}}));

        let frames = sent_frames(&actions);
        assert_eq!(frames[0]["method"], "session/load");
        assert_eq!(frames[0]["params"]["mcpServers"], json!([{"type": "http", "name": "mycelium"}]));
    }

    #[test]
    fn no_mcp_server_is_passed_when_the_agent_does_not_advertise_http() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        state.on_live();

        let actions = state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"mcpCapabilities": {"http": false, "sse": true}}}}));

        assert_eq!(sent_frames(&actions)[0]["params"]["mcpServers"], json!([]));
    }

    #[test]
    fn resuming_uses_session_load_when_the_agent_advertises_it() {
        let mut state = SessionState::new(conversation(), plan(Some("abc")), 0);
        state.on_live();

        let actions = state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"loadSession": true}}}));

        let frames = sent_frames(&actions);
        assert_eq!(frames[0]["method"], "session/load");
        assert_eq!(frames[0]["params"]["sessionId"], "abc");
    }

    #[test]
    fn a_fork_asks_the_agent_to_fork_the_session_and_adopts_the_session_it_returns() {
        let forking = Some(StartPlan { cwd: "/work".into(), resume: Some("abc".into()), fork: true, model: None, first_note: None, mcp_servers: vec![json!({"type": "http", "name": "mycelium"})], mcp_in_claude_options: false, claude_settings: None, instructions: None });
        let mut state = SessionState::new(conversation(), forking, 0);
        state.on_live();

        let actions = state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"sessionCapabilities": {"fork": {}}}}}));
        let frames = sent_frames(&actions);
        assert_eq!((frames[0]["method"].clone(), frames[0]["params"]["sessionId"].clone()), (json!("session/fork"), json!("abc")));

        state.on_entry(2, Direction::Out, frames[0].clone());
        let ready = state.on_entry(3, Direction::In, json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "forked"}}));

        assert!(ready.iter().any(|action| matches!(action, Action::Started(NodeToControl::SessionStarted { acp_session_id, .. }) if acp_session_id == "forked")));
    }

    #[test]
    fn resuming_uses_session_resume_when_only_that_is_advertised() {
        let mut state = SessionState::new(conversation(), plan(Some("abc")), 0);
        state.on_live();

        let result = json!({"agentCapabilities": {"sessionCapabilities": {"resume": {}}}});
        let actions = state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": result}));

        assert_eq!(sent_frames(&actions)[0]["method"], "session/resume");
    }

    #[test]
    fn a_session_the_agent_cannot_resume_fails_with_the_agents_reason() {
        let mut state = SessionState::new(conversation(), plan(Some("abc")), 0);
        state.on_live();
        state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"loadSession": true}}}));

        let actions = state.on_entry(2, Direction::In, json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -32602, "message": "Session not found"}}));

        assert!(actions.iter().any(|action| matches!(action, Action::Emit(_, NodeToControl::SessionFailed { message, .. }) if message == "The agent could not resume the session: Session not found")));
        assert!(actions.iter().any(|action| matches!(action, Action::CloseKeeper)));
    }

    #[test]
    fn a_prompt_the_agent_refuses_because_a_turn_is_running_fails_the_session_with_the_agents_reason() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1"}));
        let actions = state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(1), text: "go".into(), attachments: vec![] });
        assert_eq!(sent_frames(&actions)[0]["method"], "session/prompt");

        let refused = state.on_entry(3, Direction::In, json!({"jsonrpc": "2.0", "id": 3, "error": {"code": -32000, "message": "A turn is already running"}}));

        assert!(refused.iter().any(|action| matches!(action, Action::Emit(_, NodeToControl::SessionFailed { message, .. }) if message == "A turn is already running")));
    }

    #[test]
    fn history_replayed_by_session_load_is_not_forwarded() {
        let mut state = SessionState::new(conversation(), plan(Some("abc")), 0);
        state.on_live();
        state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"loadSession": true}}}));

        let history = state.on_entry(2, Direction::In, json!({"jsonrpc": "2.0", "method": "session/update", "params": {"n": 1}}));
        state.on_entry(3, Direction::In, json!({"jsonrpc": "2.0", "id": 2, "result": {}}));
        let fresh = state.on_entry(4, Direction::In, json!({"jsonrpc": "2.0", "method": "session/update", "params": {"n": 2}}));

        assert!(history.is_empty());
        assert_eq!(fresh.len(), 1);
    }

    #[test]
    fn the_first_prompt_waits_until_the_agent_runs_the_model_the_chat_was_started_with() {
        let start = plan(None).map(|plan| StartPlan { model: Some("fable".into()), ..plan });
        let mut state = SessionState::new(conversation(), start, 0);
        state.on_live();
        state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(1), text: "go".into(), attachments: vec![] });
        state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {}}));

        let ready = state.on_entry(2, Direction::In, json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s1", "models": {"currentModelId": "sonnet", "availableModels": [{"modelId": "sonnet"}, {"modelId": "fable"}]}}}));
        let chosen = sent_frames(&ready);
        let answered = sent_frames(&state.on_entry(3, Direction::In, json!({"jsonrpc": "2.0", "id": 3, "result": {}})));

        assert!(ready.iter().any(|action| matches!(action, Action::Started(NodeToControl::SessionStarted { models: Some(models), .. }) if models["currentModelId"] == "fable")));
        assert_eq!((chosen.len(), &chosen[0]["method"], &chosen[0]["params"]["modelId"]), (1, &json!("session/set_model"), &json!("fable")));
        assert_eq!((answered.len(), &answered[0]["method"]), (1, &json!("session/prompt")));
    }

    #[test]
    fn the_first_prompt_waits_for_the_chosen_model_when_the_agent_offers_models_as_a_setting() {
        let start = plan(None).map(|plan| StartPlan { model: Some("sonnet".into()), ..plan });
        let mut state = SessionState::new(conversation(), start, 0);
        state.on_live();
        state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(1), text: "go".into(), attachments: vec![] });
        state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {}}));

        let ready = state.on_entry(2, Direction::In, json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s1", "configOptions": [{"id": "model", "category": "model", "currentValue": "opus", "options": [{"value": "opus"}, {"value": "sonnet"}]}]}}));
        let chosen = sent_frames(&ready);
        let answered = sent_frames(&state.on_entry(3, Direction::In, json!({"jsonrpc": "2.0", "id": 3, "result": {}})));

        assert!(ready.iter().any(|action| matches!(action, Action::Started(NodeToControl::SessionStarted { config_options: Some(options), .. }) if options[0]["currentValue"] == "sonnet")));
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0]["method"], "session/set_config_option");
        assert_eq!(chosen[0]["params"], json!({"sessionId": "s1", "configId": "model", "value": "sonnet"}));
        assert_eq!((answered.len(), &answered[0]["method"]), (1, &json!("session/prompt")));
    }

    #[test]
    fn a_model_switched_mid_chat_uses_the_agents_model_setting_and_a_refusal_names_the_model() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1", "configOptions": [{"id": "model", "category": "model", "currentValue": "opus", "options": [{"value": "opus"}]}]}));

        let frames = sent_frames(&state.on_command(Command::SetConfig { mode: None, model: Some("sonnet".into()), config: None }));
        let refused = state.on_entry(4, Direction::In, refusal(3));

        assert_eq!(frames[0]["params"], json!({"sessionId": "s1", "configId": "model", "value": "sonnet"}));
        let [NodeToControl::SessionNotice { setting, requested, current, .. }] = &notices(&refused)[..] else {
            panic!("expected one notice, got {refused:?}");
        };
        assert_eq!((setting.as_str(), requested.as_str(), current.as_deref()), ("model", "sonnet", Some("opus")));
    }

    #[test]
    fn a_refused_model_is_reported_and_the_prompt_still_goes_out() {
        let start = plan(None).map(|plan| StartPlan { model: Some("fable".into()), ..plan });
        let mut state = SessionState::new(conversation(), start, 0);
        state.on_live();
        state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(1), text: "go".into(), attachments: vec![] });
        state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        state.on_entry(2, Direction::In, json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s1", "models": {"currentModelId": "sonnet", "availableModels": [{"modelId": "sonnet"}, {"modelId": "fable"}]}}}));

        let refused = state.on_entry(3, Direction::In, json!({"jsonrpc": "2.0", "id": 3, "error": {"code": -32000, "message": "Not on this plan"}}));

        assert!(refused.iter().any(|action| matches!(action, Action::Emit(_, NodeToControl::SessionNotice { current: Some(current), .. }) if current == "sonnet")));
        assert_eq!(sent_frames(&refused)[0]["method"], "session/prompt");
    }

    #[test]
    fn a_note_for_the_session_goes_with_its_first_prompt_only() {
        let start = plan(Some("abc")).map(|plan| StartPlan { first_note: Some("Read the earlier turns.".into()), ..plan });
        let mut state = SessionState::new(conversation(), start, 0);
        started(&mut state, json!({"sessionId": "abc"}));

        let first = sent_frames(&state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(1), text: "go".into(), attachments: vec![] }));
        assert_eq!(first[0]["params"]["prompt"][0]["text"], "Read the earlier turns.\n\ngo");

        state.on_entry(3, Direction::In, json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}}));
        let second = sent_frames(&state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(2), text: "and then".into(), attachments: vec![] }));
        assert_eq!(second[0]["params"]["prompt"][0]["text"], "and then");
    }

    #[test]
    fn queued_prompts_go_out_one_at_a_time_behind_the_open_turn() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        state.on_live();
        assert!(sent_frames(&state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(1), text: "one".into(), attachments: vec![] })).is_empty());
        state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(2), text: "two".into(), attachments: vec![] });

        state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        let actions = state.on_entry(2, Direction::In, json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s1"}}));

        let prompts: Vec<String> = sent_frames(&actions).iter().filter(|frame| frame["method"] == "session/prompt").map(|frame| frame["params"]["prompt"][0]["text"].as_str().unwrap().to_string()).collect();
        assert_eq!(prompts, ["one"]);

        let answered = state.on_entry(3, Direction::In, json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}}));
        let prompts: Vec<String> = sent_frames(&answered).iter().filter(|frame| frame["method"] == "session/prompt").map(|frame| frame["params"]["prompt"][0]["text"].as_str().unwrap().to_string()).collect();
        assert_eq!(prompts, ["two"]);
    }

    #[test]
    fn unknown_agent_requests_get_method_not_found_once_live() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        state.on_live();

        let actions = state.on_entry(5, Direction::In, json!({"jsonrpc": "2.0", "id": "fs-1", "method": "fs/read_text_file", "params": {}}));

        let frames = sent_frames(&actions);
        assert_eq!(frames[0]["id"], "fs-1");
        assert_eq!(frames[0]["error"]["code"], -32601);
    }

    #[test]
    fn replayed_requests_the_journal_already_answered_are_not_answered_again() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 4, "method": "fs/read_text_file"}));
        state.on_entry(2, Direction::Out, json!({"jsonrpc": "2.0", "id": 4, "error": {"code": -32601, "message": "Method not found"}}));
        state.on_entry(3, Direction::In, json!({"jsonrpc": "2.0", "id": 5, "method": "terminal/create"}));

        let frames = sent_frames(&state.on_live());

        let answered: Vec<&Value> = frames.iter().filter(|frame| frame.get("error").is_some()).map(|frame| &frame["id"]).collect();
        assert_eq!(answered, [&json!(5)]);
    }

    #[test]
    fn a_permission_request_without_a_title_takes_the_title_of_the_tool_call_it_is_for() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1"}));
        state.on_entry(4, Direction::In, json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "tool_call", "toolCallId": "effect-1", "title": "bash: cargo build", "kind": "execute", "rawInput": {"command": "cargo build"}}}}));

        let actions = state.on_entry(5, Direction::In, json!({"jsonrpc": "2.0", "id": 0, "method": "session/request_permission", "params": {"toolCall": {"toolCallId": "effect-1"}, "options": []}}));

        let Some(Action::Emit(5, NodeToControl::PermissionRequest { request, .. })) = actions.first() else {
            panic!("expected a permission request, got {actions:?}");
        };
        assert_eq!(request["toolCall"], json!({"toolCallId": "effect-1", "title": "bash: cargo build", "kind": "execute", "rawInput": {"command": "cargo build"}}));
    }

    #[test]
    fn an_agent_that_numbers_its_requests_from_zero_again_in_a_new_session_gets_new_request_ids() {
        let request_in = |session: &str| {
            let mut state = SessionState::new(conversation(), plan(None), 0);
            started(&mut state, json!({"sessionId": session}));

            match state.on_entry(4, Direction::In, json!({"jsonrpc": "2.0", "id": 0, "method": "session/request_permission", "params": {"options": []}})).first() {
                Some(Action::Emit(_, NodeToControl::PermissionRequest { request_id, .. })) => request_id.clone(),
                other => panic!("expected a permission request, got {other:?}"),
            }
        };

        assert_ne!(request_in("s1"), request_in("s2"));
    }

    #[test]
    fn a_permission_request_is_forwarded_and_answered_with_the_outcome() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1"}));

        let actions = state.on_entry(4, Direction::In, json!({"jsonrpc": "2.0", "id": 9001, "method": "session/request_permission", "params": {"options": []}}));
        assert_eq!(actions.len(), 1);
        let Action::Emit(4, NodeToControl::PermissionRequest { request_id, .. }) = &actions[0] else {
            panic!("expected a permission request, got {actions:?}");
        };
        assert_eq!(request_id, "s1:9001");

        let outcome = json!({"outcome": "selected", "optionId": "allow"});
        let answer = state.on_command(Command::PermissionResponse { request_id: "s1:9001".into(), outcome: outcome.clone() });

        assert_eq!(sent_frames(&answer), [json!({"jsonrpc": "2.0", "id": 9001, "result": {"outcome": outcome}})]);
    }

    #[test]
    fn environment_tools_are_allowed_without_asking_but_other_tools_still_ask() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1"}));
        let options = json!([{"optionId": "always", "kind": "allow_always"}, {"optionId": "once", "kind": "allow_once"}, {"optionId": "no", "kind": "reject_once"}]);

        let allowed = state.on_entry(4, Direction::In, json!({"jsonrpc": "2.0", "id": 9001, "method": "session/request_permission", "params": {"toolCall": {"title": "mcp__mycelium__environment_click"}, "options": options}}));
        let asked = state.on_entry(5, Direction::In, json!({"jsonrpc": "2.0", "id": 9002, "method": "session/request_permission", "params": {"toolCall": {"title": "mcp__mycelium__remember"}, "options": options}}));

        assert_eq!(sent_frames(&allowed), [json!({"jsonrpc": "2.0", "id": 9001, "result": {"outcome": {"outcome": "selected", "optionId": "once"}}})]);
        assert!(matches!(&asked[0], Action::Emit(5, NodeToControl::PermissionRequest { .. })));
    }

    #[test]
    fn typing_into_a_terminal_asks_the_person_instead_of_being_allowed_like_environment_tools() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1"}));
        let options = json!([{"optionId": "always", "kind": "allow_always"}, {"optionId": "once", "kind": "allow_once"}, {"optionId": "no", "kind": "reject_once"}]);

        let asked = state.on_entry(4, Direction::In, json!({"jsonrpc": "2.0", "id": 9001, "method": "session/request_permission", "params": {"toolCall": {"title": "mcp__mycelium__terminal_type"}, "options": options}}));

        assert!(matches!(&asked[0], Action::Emit(4, NodeToControl::PermissionRequest { .. })));
    }

    #[test]
    fn a_prompt_is_reported_written_right_after_its_frame_goes_out() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1"}));

        let actions = state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(7), text: "hi".into(), attachments: vec![] });

        assert!(matches!(&actions[0], Action::Send(frame) if frame["method"] == "session/prompt"));
        assert_eq!(actions[1], Action::PromptWritten(Uuid::from_u128(7)));
    }

    #[test]
    fn a_prompt_queued_before_the_session_is_reported_written_only_when_it_goes_out() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        state.on_live();

        let queued = state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(7), text: "hi".into(), attachments: vec![] });
        assert!(!queued.iter().any(|action| matches!(action, Action::PromptWritten(_))));

        state.on_entry(1, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        let actions = state.on_entry(2, Direction::In, json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s1"}}));

        assert!(actions.contains(&Action::PromptWritten(Uuid::from_u128(7))));
    }

    #[test]
    fn a_restored_snapshot_continues_where_the_session_left_off() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1", "modes": {"currentModeId": "default", "availableModes": []}}));
        let head = state.head();
        let snapshot: SessionSnapshot = serde_json::from_value(serde_json::to_value(state.snapshot()).unwrap()).unwrap();

        let mut restored = SessionState::restore(conversation(), snapshot, head);
        restored.on_live();
        let frames = sent_frames(&restored.on_command(Command::Prompt { prompt_id: Uuid::from_u128(1), text: "again".into(), attachments: vec![] }));

        assert_eq!(restored.acp_session_id(), Some("s1"));
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["method"], "session/prompt");
        assert_eq!(frames[0]["params"]["sessionId"], "s1");
        assert!(frames[0]["id"].as_i64().unwrap() > 2, "request ids must not repeat after a restore");
    }

    #[test]
    fn cancel_declines_waiting_permissions_then_sends_session_cancel() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1"}));
        state.on_entry(4, Direction::In, json!({"jsonrpc": "2.0", "id": 9001, "method": "session/request_permission", "params": {}}));

        let frames = sent_frames(&state.on_command(Command::Cancel));

        assert_eq!(frames[0]["result"]["outcome"], json!({"outcome": "cancelled"}));
        assert_eq!(frames[1], json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "s1"}}));
    }

    #[test]
    fn set_config_only_sends_what_the_agent_advertised() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1", "modes": {"currentModeId": "default", "availableModes": []}}));

        let config = Some(BTreeMap::from([("effort".to_string(), json!("high"))]));
        let actions = state.on_command(Command::SetConfig { mode: Some("plan".into()), model: Some("opus".into()), config });

        let frames = sent_frames(&actions);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["method"], "session/set_mode");
        assert_eq!(frames[0]["params"], json!({"sessionId": "s1", "modeId": "plan"}));
    }

    #[test]
    fn set_config_sends_model_and_options_when_advertised() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1", "models": {"availableModels": []}, "configOptions": [{"id": "effort"}]}));

        let config = Some(BTreeMap::from([("effort".to_string(), json!("high"))]));
        let frames = sent_frames(&state.on_command(Command::SetConfig { mode: None, model: Some("opus".into()), config }));

        assert_eq!(frames[0]["method"], "session/set_model");
        assert_eq!(frames[0]["params"]["modelId"], "opus");
        assert_eq!(frames[1]["method"], "session/set_config_option");
        assert_eq!(frames[1]["params"], json!({"sessionId": "s1", "configId": "effort", "value": "high"}));
    }

    fn refusal(id: i64) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "Unknown model."}})
    }

    fn notices(actions: &[Action]) -> Vec<&NodeToControl> {
        actions.iter().filter_map(|action| if let Action::Emit(_, message @ NodeToControl::SessionNotice { .. }) = action { Some(message) } else { None }).collect()
    }

    #[test]
    fn a_refused_model_leaves_a_notice_naming_the_model_and_keeps_the_session() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1", "models": {"currentModelId": "sonnet", "availableModels": []}}));
        state.on_command(Command::SetConfig { mode: None, model: Some("opus-legacy".into()), config: None });

        let actions = state.on_entry(4, Direction::In, refusal(3));

        assert!(!actions.iter().any(|action| matches!(action, Action::Emit(_, NodeToControl::SessionFailed { .. }))));
        let [NodeToControl::SessionNotice { seq, setting, requested, current, message, .. }] = &notices(&actions)[..] else {
            panic!("expected one notice, got {actions:?}");
        };
        assert_eq!(*seq, 4);
        assert_eq!(setting, "model");
        assert_eq!(requested, "opus-legacy");
        assert_eq!(current.as_deref(), Some("sonnet"));
        assert_eq!(message, "The agent could not switch to the model opus-legacy: Unknown model. Pick another model.");
    }

    #[test]
    fn a_refused_mode_leaves_a_notice_naming_the_mode() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1", "modes": {"currentModeId": "default", "availableModes": []}}));
        state.on_command(Command::SetConfig { mode: Some("plan".into()), model: None, config: None });

        let actions = state.on_entry(4, Direction::In, json!({"jsonrpc": "2.0", "id": 3, "error": {"code": -32602, "message": "Unknown mode"}}));

        let [NodeToControl::SessionNotice { setting, requested, current, message, .. }] = &notices(&actions)[..] else {
            panic!("expected one notice, got {actions:?}");
        };
        assert_eq!(setting, "mode");
        assert_eq!(requested, "plan");
        assert_eq!(current.as_deref(), Some("default"));
        assert_eq!(message, "The agent could not switch to the mode plan: Unknown mode. Pick another mode.");
    }

    #[test]
    fn a_refused_config_option_leaves_a_notice_naming_the_setting() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1", "configOptions": [{"id": "effort"}]}));
        let config = Some(BTreeMap::from([("effort".to_string(), json!("extreme"))]));
        state.on_command(Command::SetConfig { mode: None, model: None, config });

        let actions = state.on_entry(4, Direction::In, json!({"jsonrpc": "2.0", "id": 3, "error": {"code": -32602, "message": "Invalid value"}}));

        let [NodeToControl::SessionNotice { setting, message, .. }] = &notices(&actions)[..] else {
            panic!("expected one notice, got {actions:?}");
        };
        assert_eq!(setting, "config");
        assert_eq!(message, "The agent could not change the setting effort to extreme: Invalid value. Pick another value.");
    }

    #[test]
    fn a_refused_model_after_a_confirmed_one_reports_the_confirmed_model_as_current() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1", "models": {"currentModelId": "sonnet", "availableModels": []}}));
        state.on_command(Command::SetConfig { mode: None, model: Some("opus".into()), config: None });
        let confirmed = state.on_entry(4, Direction::In, json!({"jsonrpc": "2.0", "id": 3, "result": {}}));
        state.on_command(Command::SetConfig { mode: None, model: Some("opus-legacy".into()), config: None });

        let actions = state.on_entry(5, Direction::In, refusal(4));

        assert!(notices(&confirmed).is_empty());
        let [NodeToControl::SessionNotice { current, .. }] = &notices(&actions)[..] else {
            panic!("expected one notice, got {actions:?}");
        };
        assert_eq!(current.as_deref(), Some("opus"));
    }

    #[test]
    fn entries_at_or_below_the_acked_seq_update_state_but_are_not_emitted() {
        let mut state = SessionState::new(conversation(), plan(None), 3);

        let old = state.on_entry(3, Direction::In, json!({"jsonrpc": "2.0", "method": "session/update", "params": {}}));
        let new = state.on_entry(4, Direction::In, json!({"jsonrpc": "2.0", "method": "session/update", "params": {}}));

        assert!(old.is_empty());
        assert_eq!(new.len(), 1);
    }

    fn started_accepting(state: &mut SessionState, capabilities: Value) {
        state.on_live();
        state.on_entry(1, Direction::Out, json!({}));
        state.on_entry(2, Direction::In, json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"promptCapabilities": capabilities}}}));
        state.on_entry(3, Direction::In, json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s1"}}));
    }

    fn png() -> PromptAttachment {
        PromptAttachment { name: "shot.png".into(), media_type: "image/png".into(), data: "iVBORw==".into(), sha256: None }
    }

    #[test]
    fn an_image_reaches_an_agent_that_advertised_image_prompts_as_an_image_block() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started_accepting(&mut state, json!({"image": true, "embeddedContext": true}));

        let actions = state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(3), text: "see".into(), attachments: vec![png()] });

        assert_eq!(sent_frames(&actions)[0]["params"]["prompt"], json!([{"type": "text", "text": "see"}, {"type": "image", "data": "iVBORw==", "mimeType": "image/png"}]));
    }

    #[test]
    fn an_image_for_an_agent_without_image_prompts_is_saved_and_its_path_is_in_the_prompt() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started_accepting(&mut state, json!({}));

        let actions = state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(3), text: "see".into(), attachments: vec![png()] });
        let saved = actions.iter().find_map(|action| if let Action::SaveAttachments { files, .. } = action { Some(files.clone()) } else { None }).unwrap();
        let prompt = &sent_frames(&actions)[0]["params"]["prompt"];

        assert_eq!(saved.len(), 1);
        assert!(prompt[1]["text"].as_str().unwrap().contains(&saved[0].path.display().to_string()));
    }

    #[test]
    fn the_prompt_capabilities_survive_a_restore() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started_accepting(&mut state, json!({"image": true}));
        let snapshot: SessionSnapshot = serde_json::from_value(serde_json::to_value(state.snapshot()).unwrap()).unwrap();
        let mut restored = SessionState::restore(conversation(), snapshot, 0);
        restored.on_live();

        let actions = restored.on_command(Command::Prompt { prompt_id: Uuid::from_u128(3), text: String::new(), attachments: vec![png()] });

        assert_eq!(sent_frames(&actions)[0]["params"]["prompt"][0]["type"], "image");
    }

    #[test]
    fn a_prompt_response_becomes_a_turn_end_with_its_stop_reason() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1"}));
        let prompt = state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(3), text: "hi".into(), attachments: vec![] });
        let id = sent_frames(&prompt)[0]["id"].clone();

        let actions = state.on_entry(6, Direction::In, json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "cancelled"}}));

        assert_eq!(actions, [Action::Emit(6, NodeToControl::TurnEnd { conversation_id: conversation(), seq: 6, stop_reason: "cancelled".into(), usage: None })]);
    }

    #[test]
    fn a_failed_prompt_reports_the_failure_and_closes_the_keeper_so_the_agent_does_not_linger() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1"}));
        let prompt = state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(3), text: "hi".into(), attachments: vec![] });
        let id = sent_frames(&prompt)[0]["id"].clone();

        let actions = state.on_entry(6, Direction::In, json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": "Authentication required"}}));

        assert_eq!(actions, [Action::Emit(6, NodeToControl::SessionFailed { conversation_id: conversation(), seq: 6, message: "Authentication required".into() }), Action::CloseKeeper]);
        assert!(state.is_closing());
        assert!(state.on_keeper_lost().is_empty());
    }

    #[test]
    fn a_prompt_response_carries_the_usage_the_agent_reports() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1"}));
        let prompt = state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(3), text: "hi".into(), attachments: vec![] });
        let id = sent_frames(&prompt)[0]["id"].clone();

        let actions = state.on_entry(6, Direction::In, json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn", "usage": {"inputTokens": 5, "outputTokens": 7, "totalTokens": 12}}}));

        assert_eq!(actions, [Action::Emit(6, NodeToControl::TurnEnd { conversation_id: conversation(), seq: 6, stop_reason: "end_turn".into(), usage: Some(json!({"inputTokens": 5, "outputTokens": 7, "totalTokens": 12})) })]);
    }

    #[test]
    fn a_turn_the_agent_never_answers_ends_as_cancelled_and_lets_a_queued_prompt_out() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1"}));
        state.on_command(Command::Prompt { prompt_id: Uuid::from_u128(3), text: "hi".into(), attachments: vec![] });
        assert!(state.has_open_turn());

        let actions = state.end_turn_unanswered();

        assert_eq!(actions, [Action::Emit(4, NodeToControl::TurnEnd { conversation_id: conversation(), seq: 4, stop_reason: "cancelled".into(), usage: None })]);
        assert!(!state.has_open_turn());
        assert!(!state.is_busy());
    }

    #[test]
    fn ending_an_unanswered_turn_when_none_is_open_does_nothing() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        started(&mut state, json!({"sessionId": "s1"}));

        assert!(state.end_turn_unanswered().is_empty());
    }

    #[test]
    fn a_lost_keeper_fails_the_session_unless_it_was_being_closed() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        state.on_entry(8, Direction::In, json!({"jsonrpc": "2.0", "method": "session/update", "params": {}}));

        let actions = state.on_keeper_lost();

        assert!(matches!(&actions[..], [Action::Emit(9, NodeToControl::SessionFailed { .. })]));

        state.on_command(Command::Close);
        assert!(state.on_keeper_lost().is_empty());
    }

    #[test]
    fn an_unexpected_exit_fails_the_session_after_the_last_journal_entry() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        state.on_entry(8, Direction::In, json!({"jsonrpc": "2.0", "method": "session/update", "params": {}}));

        let actions = state.on_exit(2, None);

        assert_eq!(actions.len(), 1);
        let Action::Emit(9, NodeToControl::SessionFailed { message, .. }) = &actions[0] else {
            panic!("expected a failure, got {actions:?}");
        };
        assert!(message.contains("code 2"));
    }

    #[test]
    fn an_agent_stopped_by_its_keeper_fails_with_the_reason_the_keeper_gave() {
        let mut state = SessionState::new(conversation(), plan(None), 0);

        let actions = state.on_exit(-1, Some("Mycelium stopped the agent because it could not write the session journal: No space left on device."));

        let [Action::Emit(1, NodeToControl::SessionFailed { message, .. })] = &actions[..] else {
            panic!("expected a failure, got {actions:?}");
        };
        assert_eq!(message, "Mycelium stopped the agent because it could not write the session journal: No space left on device.");
    }

    #[test]
    fn an_exit_after_close_is_not_a_failure() {
        let mut state = SessionState::new(conversation(), plan(None), 0);
        state.on_command(Command::Close);

        assert!(state.on_exit(-1, None).is_empty());
    }
}
