use crate::assistants::{self, INSTRUCTIONS_PATH};
use crate::auth::AuthUser;
use crate::chat_tool_servers::{self, ServerRow};
use crate::error::ApiResult;
use crate::state::AppState;
use crate::store::CONVERSATION_GROUP_SQL;
use crate::team_roles;
use axum::Json;
use axum::extract::State;
use chrono::{DateTime, Utc};
use mycelium_proto::api::{ActionInput, ApprovalPreset, FieldLimit, ModelChoice, PolicyLevel, ToolKind};
use serde::Serialize;
use serde_json::Value;
use sqlx::types::Json as Jsonb;
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

const KEY_LENGTH: usize = 16;
const LONGEST_WORD: usize = 32;

#[derive(Serialize)]
pub struct SetupExport {
    groups: Vec<ExportedGroup>,
    machines: Vec<ExportedMachine>,
    assistants: Vec<ExportedAssistant>,
    schedules: Vec<ExportedSchedule>,
    duties: Vec<ExportedDuty>,
    projects: Vec<ExportedProject>,
    integrations: Vec<ExportedIntegration>,
}

#[derive(Serialize, sqlx::FromRow)]
struct ExportedGroup {
    id: Uuid,
    name: String,
    builtin: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct ExportedMachine {
    id: Uuid,
    name: String,
    hostname: String,
    os: String,
    removed: bool,
}

#[derive(sqlx::FromRow)]
struct AssistantRow {
    id: Uuid,
    name: String,
    description: Option<String>,
    group_id: Option<Uuid>,
    builtin_key: Option<String>,
    icon: Option<String>,
    colour: Option<String>,
    avatar_sha256: Option<String>,
    pinned: bool,
    archived_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    enforce_todos: bool,
}

#[derive(Serialize)]
struct ExportedAssistant {
    id: Uuid,
    name: String,
    description: Option<String>,
    group_id: Option<Uuid>,
    builtin: Option<String>,
    icon: Option<String>,
    colour: Option<String>,
    picture: Option<String>,
    pinned: bool,
    archived_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    keeps_todos: bool,
    instructions: String,
    secrets: Vec<String>,
    files: Vec<ExportedFile>,
    actions: Vec<ExportedAction>,
}

#[derive(Serialize, sqlx::FromRow)]
struct ExportedFile {
    path: String,
    size: i64,
    sha256: String,
    updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct ActionRow {
    id: Uuid,
    name: String,
    prompt: String,
    pinned: bool,
    position: i32,
    builtin_key: Option<String>,
    node_id: Option<Uuid>,
    inputs: Jsonb<Vec<ActionInput>>,
    model: Option<Jsonb<ModelChoice>>,
}

#[derive(Serialize)]
struct ExportedAction {
    id: Uuid,
    name: String,
    prompt: String,
    pinned: bool,
    position: i32,
    builtin: Option<String>,
    machine_id: Option<Uuid>,
    inputs: Vec<ExportedInput>,
    model: Option<ExportedModel>,
}

#[derive(Serialize)]
struct ExportedInput {
    name: String,
    kind: mycelium_proto::api::ActionInputKind,
    options: Vec<String>,
    required: bool,
    default: Option<String>,
}

#[derive(Serialize)]
struct ExportedModel {
    agent: Option<mycelium_proto::conversation::AgentId>,
    model: Option<String>,
    provider: Option<String>,
    any_model: bool,
}

#[derive(Serialize, sqlx::FromRow)]
struct ExportedSchedule {
    id: Uuid,
    prompt: String,
    cron: String,
    time_zone: String,
    each_run: String,
    paused: bool,
    created_at: DateTime<Utc>,
    next_run_at: DateTime<Utc>,
    last_run_at: Option<DateTime<Utc>>,
    assistant_id: Option<Uuid>,
    action_id: Option<Uuid>,
    action_inputs: Jsonb<BTreeMap<String, String>>,
    agent_id: Option<Uuid>,
    chat_id: Option<Uuid>,
    project_id: Option<Uuid>,
    machine_id: Option<Uuid>,
    folder: String,
    agent: Option<String>,
    model: Option<String>,
    any_model: Option<String>,
}

#[derive(sqlx::FromRow)]
struct DutyRow {
    kind: String,
    id: Uuid,
    name: String,
    group_id: Option<Uuid>,
    project_id: Option<Uuid>,
    node_id: Option<Uuid>,
    cwd: Option<String>,
    agent: Option<String>,
    model: Option<String>,
    text: String,
    role: Option<String>,
    paused: bool,
    swarm_overseer: bool,
    wake_every_seconds: i32,
    wake_on: Vec<String>,
    five_hour_limit: f64,
    weekly_limit: f64,
    daily_token_cap: i64,
    project_ids: Vec<Uuid>,
    branch_prefix: String,
    comment_write_up: bool,
    post_digest: bool,
    docker: bool,
    created_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct ExportedDuty {
    holder: ExportedHolder,
    text: String,
    role: Option<ExportedRole>,
    paused: bool,
    overseer: bool,
    wake_every_seconds: i32,
    wake_on: Vec<String>,
    five_hour_limit: f64,
    weekly_limit: f64,
    daily_token_cap: i64,
    project_ids: Vec<Uuid>,
    branch_prefix: String,
    comment_write_up: bool,
    post_digest: bool,
    docker: bool,
    created_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct ExportedHolder {
    kind: String,
    id: Uuid,
    name: String,
    group_id: Option<Uuid>,
    project_id: Option<Uuid>,
    machine_id: Option<Uuid>,
    folder: Option<String>,
    agent: Option<String>,
    model: Option<String>,
}

#[derive(Serialize)]
struct ExportedRole {
    id: Option<Uuid>,
    name: String,
    text: String,
}

#[derive(sqlx::FromRow)]
struct ProjectRow {
    id: Uuid,
    name: String,
    group_id: Option<Uuid>,
    icon: Option<String>,
    avatar_sha256: Option<String>,
    repository: Option<String>,
    base_url: Option<String>,
    test_command: Option<String>,
    archived_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct ExportedProject {
    id: Uuid,
    name: String,
    group_id: Option<Uuid>,
    icon: Option<String>,
    picture: Option<String>,
    repository: Option<String>,
    forge: Option<String>,
    test_command: Option<String>,
    archived_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    checkouts: Vec<ExportedCheckout>,
}

#[derive(Serialize)]
struct ExportedCheckout {
    machine_id: Uuid,
    path: String,
}

#[derive(Serialize)]
struct ExportedIntegration {
    id: Uuid,
    name: String,
    kind: String,
    app: Option<&'static str>,
    address: String,
    address_shortened: bool,
    enabled: bool,
    tool_prefix: String,
    sign_in: &'static str,
    preset: ApprovalPreset,
    ask: ExportedLevel,
    edit: ExportedLevel,
    tools: Vec<ExportedTool>,
    blocks: ExportedBlocks,
}

#[derive(Serialize)]
struct ExportedLevel {
    read: Option<bool>,
    write: Option<bool>,
    tools: BTreeMap<String, bool>,
}

#[derive(Serialize)]
struct ExportedTool {
    name: String,
    kind: ToolKind,
    asks: bool,
    edits: bool,
    fields: Vec<String>,
}

#[derive(Serialize)]
struct ExportedBlocks {
    cloud: bool,
    zero_retention: bool,
    eu: bool,
    local: bool,
    blocked_groups: Vec<Uuid>,
    only_groups: Option<Vec<Uuid>>,
    limits: Vec<ExportedLimits>,
}

#[derive(Serialize)]
struct ExportedLimits {
    group_id: Uuid,
    blocked_tools: Vec<String>,
    fields: Vec<FieldLimit>,
}

impl From<PolicyLevel> for ExportedLevel {
    fn from(level: PolicyLevel) -> ExportedLevel {
        ExportedLevel { read: level.read, write: level.write, tools: level.tools }
    }
}

impl From<ServerRow> for ExportedIntegration {
    fn from(row: ServerRow) -> ExportedIntegration {
        let (address, address_shortened) = address_without_keys(&row.url);
        let sign_in = match (row.oauth.is_some(), row.bearer_token.is_some() || row.session_key.is_some()) {
            (true, _) => "oauth",
            (_, true) => "key",
            _ => "none",
        };
        let tools = row
            .tool_list()
            .into_iter()
            .map(|tool| {
                let effective = row.effective(&tool.name, &Value::Null);

                ExportedTool { kind: row.tool_kind(&tool.name), fields: tool.fields(), name: tool.name, asks: effective.ask, edits: effective.edit }
            })
            .collect();
        let app = row.known_app().map(|app| app.id);
        let policy = row.policy.0;
        let blocked = row.blocked;

        ExportedIntegration {
            id: row.id,
            name: row.name,
            kind: row.kind,
            app,
            address,
            address_shortened,
            enabled: row.enabled,
            tool_prefix: row.tool_prefix,
            sign_in,
            preset: policy.preset,
            ask: policy.ask.into(),
            edit: policy.edit.into(),
            tools,
            blocks: ExportedBlocks {
                cloud: blocked.cloud,
                zero_retention: blocked.zdr,
                eu: blocked.eu,
                local: blocked.local,
                blocked_groups: blocked.groups,
                only_groups: blocked.chosen_groups,
                limits: blocked.limits.into_iter().map(|limits| ExportedLimits { group_id: limits.group_id, blocked_tools: limits.blocked_tools, fields: limits.limits }).collect(),
            },
        }
    }
}

fn looks_like_key(part: &str) -> bool {
    let has_digit = part.chars().any(|character| character.is_ascii_digit());
    let has_letter = part.chars().any(|character| character.is_ascii_alphabetic());

    part.len() >= LONGEST_WORD || (part.len() >= KEY_LENGTH && has_digit && has_letter)
}

fn address_without_keys(address: &str) -> (String, bool) {
    let address = address.trim();

    if address.is_empty() {
        return (String::new(), false);
    }

    let has_scheme = address.contains("://");
    let parsed = match has_scheme {
        true => url::Url::parse(address),
        false => url::Url::parse(&format!("https://{address}")),
    };
    let Ok(mut parsed) = parsed else {
        return (String::new(), true);
    };

    if parsed.host_str().is_none_or(|host| host.split('.').any(looks_like_key)) {
        return (String::new(), true);
    }

    let parts: Vec<&str> = parsed.path().split('/').collect();
    let kept: Vec<&str> = parts.iter().copied().take_while(|part| !looks_like_key(part)).collect();
    let path = kept.join("/");
    let shortened = kept.len() < parts.len() || parsed.query().is_some() || parsed.fragment().is_some() || !parsed.username().is_empty() || parsed.password().is_some();

    if !shortened {
        return (address.to_string(), false);
    }

    let cleared = parsed.set_username("").is_ok() && parsed.set_password(None).is_ok();

    if !cleared {
        return (String::new(), true);
    }

    parsed.set_path(&path);
    parsed.set_query(None);
    parsed.set_fragment(None);

    let shown = match has_scheme {
        true => parsed.as_str(),
        false => parsed.as_str().trim_start_matches("https://").trim_end_matches('/'),
    };

    (shown.to_string(), true)
}

async fn assistants_of(state: &AppState, owner: Uuid) -> ApiResult<Vec<ExportedAssistant>> {
    let rows = sqlx::query_as::<_, AssistantRow>(
        "select id, name, nullif(trim(description), '') as description, coalesce(group_before_swarm, group_id) as group_id, builtin_key, icon, colour, avatar_sha256, pinned_at is not null as pinned, archived_at, created_at, enforce_todos
         from assistants where owner = $1 order by created_at, id",
    )
    .bind(owner)
    .fetch_all(&state.pool)
    .await?;
    let providers: HashMap<Uuid, String> = sqlx::query_as::<_, (Uuid, String)>("select id, name from model_providers where owner = $1").bind(owner).fetch_all(&state.pool).await?.into_iter().collect();
    let mut exported = Vec::new();

    for row in rows {
        let secrets = sqlx::query_scalar::<_, String>("select name from assistant_secrets where assistant_id = $1 order by name").bind(row.id).fetch_all(&state.pool).await?;
        let files = sqlx::query_as::<_, ExportedFile>("select path, length(content)::bigint as size, sha256, updated_at from assistant_files where assistant_id = $1 and path <> $2 order by path").bind(row.id).bind(INSTRUCTIONS_PATH).fetch_all(&state.pool).await?;
        let actions = sqlx::query_as::<_, ActionRow>("select id, name, prompt, pinned, position, builtin_key, node_id, inputs, model from assistant_actions where assistant_id = $1 order by position, created_at, id").bind(row.id).fetch_all(&state.pool).await?;
        let actions = actions
            .into_iter()
            .map(|action| ExportedAction {
                id: action.id,
                name: action.name,
                prompt: action.prompt,
                pinned: action.pinned,
                position: action.position,
                builtin: action.builtin_key,
                machine_id: action.node_id,
                inputs: action.inputs.0.into_iter().map(|input| ExportedInput { name: input.name, kind: input.kind, options: input.options, required: input.required, default: input.default }).collect(),
                model: action.model.map(|model| ExportedModel { provider: model.provider_id.and_then(|id| providers.get(&id).cloned()), agent: model.0.agent, model: model.0.model, any_model: model.0.any_model }),
            })
            .collect();

        exported.push(ExportedAssistant {
            instructions: assistants::instructions_of(state, row.id).await?,
            id: row.id,
            name: row.name,
            description: row.description,
            group_id: row.group_id,
            builtin: row.builtin_key,
            icon: row.icon,
            colour: row.colour,
            picture: row.avatar_sha256,
            pinned: row.pinned,
            archived_at: row.archived_at,
            created_at: row.created_at,
            keeps_todos: row.enforce_todos,
            secrets,
            files,
            actions,
        });
    }

    Ok(exported)
}

async fn duties_of(state: &AppState, owner: Uuid) -> ApiResult<Vec<ExportedDuty>> {
    let rows = sqlx::query_as::<_, DutyRow>(sqlx::AssertSqlSafe(format!(
        "select case when a.id is null then 'agent' else 'assistant' end as kind, d.holder_id as id, coalesce(a.name, c.title) as name, coalesce(a.group_before_swarm, a.group_id, c.group_id) as group_id,
                c.project_id, c.node_id, nullif(c.cwd, '') as cwd, c.agent, c.model, d.text, d.role, d.paused, d.swarm_overseer, d.wake_every_seconds, d.wake_on, d.five_hour_limit, d.weekly_limit,
                d.daily_token_cap, d.project_ids, d.branch_prefix, d.comment_write_up, d.post_digest, d.docker_approved_at is not null as docker, d.created_at
         from duties d
         left join assistants a on a.id = d.assistant_id
         left join (select id, owner, title, project_id, node_id, cwd, agent, model, archived_at, {CONVERSATION_GROUP_SQL} as group_id from conversations) c on c.id = d.conversation_id and a.id is null
         where coalesce(a.owner, c.owner) = $1 and coalesce(a.archived_at, c.archived_at) is null
         order by d.created_at, d.holder_id",
    )))
    .bind(owner)
    .fetch_all(&state.pool)
    .await?;
    let mut exported = Vec::new();

    for row in rows {
        let role = match team_roles::page_of_duty(state, row.id).await? {
            Some(page) => Some(ExportedRole { id: Some(page.id), name: page.title, text: page.body }),
            None => row.role.map(|name| ExportedRole { id: None, name, text: String::new() }),
        };

        exported.push(ExportedDuty {
            holder: ExportedHolder { kind: row.kind, id: row.id, name: row.name, group_id: row.group_id, project_id: row.project_id, machine_id: row.node_id, folder: row.cwd, agent: row.agent, model: row.model },
            text: row.text,
            role,
            paused: row.paused,
            overseer: row.swarm_overseer,
            wake_every_seconds: row.wake_every_seconds,
            wake_on: row.wake_on,
            five_hour_limit: row.five_hour_limit,
            weekly_limit: row.weekly_limit,
            daily_token_cap: row.daily_token_cap,
            project_ids: row.project_ids,
            branch_prefix: row.branch_prefix,
            comment_write_up: row.comment_write_up,
            post_digest: row.post_digest,
            docker: row.docker,
            created_at: row.created_at,
        });
    }

    Ok(exported)
}

async fn projects_of(state: &AppState, owner: Uuid) -> ApiResult<Vec<ExportedProject>> {
    let rows = sqlx::query_as::<_, ProjectRow>(
        "select p.id, p.name, p.group_id, p.icon, p.avatar_sha256, p.repository, f.base_url, p.test_command, p.archived_at, p.created_at
         from projects p left join forges f on f.id = p.forge_id where p.owner = $1 order by p.created_at, p.id",
    )
    .bind(owner)
    .fetch_all(&state.pool)
    .await?;
    let checkouts = sqlx::query_as::<_, (Uuid, Uuid, String)>("select c.project_id, c.node_id, c.path from project_checkouts c join projects p on p.id = c.project_id where p.owner = $1 order by c.created_at, c.id").bind(owner).fetch_all(&state.pool).await?;

    Ok(rows
        .into_iter()
        .map(|row| ExportedProject {
            checkouts: checkouts.iter().filter(|(project_id, ..)| *project_id == row.id).map(|(_, machine_id, path)| ExportedCheckout { machine_id: *machine_id, path: path.clone() }).collect(),
            id: row.id,
            name: row.name,
            group_id: row.group_id,
            icon: row.icon,
            picture: row.avatar_sha256,
            repository: row.repository,
            forge: row.base_url.map(|address| address_without_keys(&address).0),
            test_command: row.test_command,
            archived_at: row.archived_at,
            created_at: row.created_at,
        })
        .collect())
}

pub async fn export(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<SetupExport>> {
    let groups = sqlx::query_as::<_, ExportedGroup>("select id, name, builtin_key as builtin from groups where owner = $1 order by lower(name), id").bind(user.id).fetch_all(&state.pool).await?;
    let machines = sqlx::query_as::<_, ExportedMachine>("select id, name, hostname, os, revoked_at is not null as removed from nodes order by created_at, id").fetch_all(&state.pool).await?;
    let schedules = sqlx::query_as::<_, ExportedSchedule>(
        "select id, prompt, cron, time_zone, each_run, paused, created_at, next_run_at, last_run_at, assistant_id, action_id, action_inputs, agent_conversation_id as agent_id, conversation_id as chat_id, project_id,
                node_id as machine_id, cwd as folder, agent, model, routing as any_model
         from schedules where owner = $1 and not proposed order by created_at, id",
    )
    .bind(user.id)
    .fetch_all(&state.pool)
    .await?;
    let integrations = chat_tool_servers::list_owned(&state, user.id).await?;

    Ok(Json(SetupExport {
        groups,
        machines,
        assistants: assistants_of(&state, user.id).await?,
        schedules,
        duties: duties_of(&state, user.id).await?,
        projects: projects_of(&state, user.id).await?,
        integrations: integrations.into_iter().map(ExportedIntegration::from).collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_without_a_key_stays_as_it_is() {
        for address in ["https://mcp.example.com/mcp", "http://127.0.0.1:8080", "https://example.org/api/v4/projects/", "imap.example.com:993", "https://example.com/release-notes"] {
            assert_eq!(address_without_keys(address), (address.to_string(), false));
        }

        assert_eq!(address_without_keys(""), (String::new(), false));
    }

    #[test]
    fn an_address_loses_everything_that_can_hold_a_key() {
        for (address, shown) in [
            ("https://sam:hunter2@mcp.example.com/mcp", "https://mcp.example.com/mcp"),
            ("https://mcp.example.com/mcp?api_key=hunter2", "https://mcp.example.com/mcp"),
            ("https://mcp.example.com/mcp#hunter2", "https://mcp.example.com/mcp"),
            ("https://mcp.example.com/s/a1b2c3d4e5f6a7b8c9/mcp", "https://mcp.example.com/s"),
            ("https://mcp.example.com/3f0c5a52-7f0e-4a53-9d0c-0d1f5c1b7a11/sse", "https://mcp.example.com/"),
            ("https://mcp.example.com/abcdefghijklmnopqrstuvwxyzabcdefghijkl", "https://mcp.example.com/"),
            ("sam:hunter2@imap.example.com:993", "imap.example.com:993"),
            ("https://a1b2c3d4e5f6a7b8c9.example.com/mcp", ""),
            ("https://exa mple.com/hunter2", ""),
        ] {
            assert_eq!(address_without_keys(address), (shown.to_string(), true), "{address}");
        }
    }
}
