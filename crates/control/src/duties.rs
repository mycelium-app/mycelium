use crate::account_usage;
use crate::artefacts_tools::Signer;
use crate::assistants::{self, StartOverrides};
use crate::auth::AuthUser;
use crate::boot::run_while_ready;
use crate::chat_tool_servers::ServerRow;
use crate::chats::CHAT_AGENT;
use crate::conversations;
use crate::error::{ApiError, ApiResult};
use crate::forges::{self, ForgeApi, RunQuery};
use crate::goals::{FIVE_HOUR_WINDOW, WEEKLY_WINDOW};
use crate::knowledge_access::Reader;
use crate::mcp::approval;
use crate::mcp::call::Caller;
use crate::mcp::knowledge::round_pages;
use crate::projects;
use crate::state::AppState;
use crate::store::parse_enum;
use crate::team_roles::{self, RolePage};
use crate::worktrees;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use mycelium_proto::api::{CreateConversationRequest, PromptRequest, StartWorkspaceRequest, ToolKind};
use mycelium_proto::conversation::{AgentId, Conversation, UsageWindow};
use mycelium_proto::stream::StreamMessage;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub const DUTY_ORIGIN: &str = "duty";
const DEFAULT_WAKE_SECONDS: i32 = 7200;
const SHORTEST_WAKE_SECONDS: i32 = 60;
const DUE_BATCH: i64 = 20;
const QUOTA_RECHECK_SECONDS: i64 = 60;
const JOURNAL_LISTED: i64 = 50;
const WAKE_KINDS: [&str; 4] = ["issue", "push", "ci_failure", "dependency_release"];
const DUTY_COLUMNS: &str = "text, coalesce(case when exists (select 1 from artefacts_connections a where a.owner = duties.owner and a.in_use_since is not null) then (select page ->> 'title' from artefacts_copies k cross join jsonb_array_elements(k.swarm) page where k.owner = duties.owner and page ->> 'id' = duties.role_page_id::text) else (select p.title from knowledge_pages p where p.id = duties.role_page_id) end, role) as role, role_page_id, state, paused, sleep_until, wake_reason, reason, wake_every_seconds, five_hour_limit, weekly_limit, daily_token_cap, wake_on, project_ids, branch_prefix, wake_detail, comment_write_up, post_digest, swarm_overseer, last_failed_at, last_failure, docker_approved_at is not null as docker";
const HOLDERS: &str = "(select a.id, a.id as assistant_id, a.owner, a.conversation_id, a.name, a.archived_at from assistants a
     union all select c.id, null::uuid, c.owner, c.id, c.title, c.archived_at from conversations c where c.assistant_id is null and c.side_kind is distinct from 'subagent')";

#[derive(sqlx::FromRow)]
struct Duty {
    text: String,
    role: Option<String>,
    role_page_id: Option<Uuid>,
    state: String,
    paused: bool,
    sleep_until: Option<DateTime<Utc>>,
    wake_reason: Option<String>,
    reason: Option<String>,
    wake_every_seconds: i32,
    five_hour_limit: f64,
    weekly_limit: f64,
    daily_token_cap: i64,
    wake_on: Vec<String>,
    project_ids: Vec<Uuid>,
    branch_prefix: String,
    wake_detail: Option<String>,
    comment_write_up: bool,
    post_digest: bool,
    swarm_overseer: bool,
    last_failed_at: Option<DateTime<Utc>>,
    last_failure: Option<String>,
    docker: bool,
}

#[derive(sqlx::FromRow)]
struct Holder {
    id: Uuid,
    assistant_id: Option<Uuid>,
    owner: Uuid,
    name: String,
}

#[derive(Deserialize)]
pub struct PutDutyRequest {
    pub(crate) text: String,
    role: Option<String>,
    role_page_id: Option<Uuid>,
    wake_every_seconds: Option<i32>,
    five_hour_limit: Option<f64>,
    weekly_limit: Option<f64>,
    daily_token_cap: Option<i64>,
    wake_on: Option<Vec<String>>,
    project_ids: Option<Vec<Uuid>>,
    branch_prefix: Option<String>,
    comment_write_up: Option<bool>,
    post_digest: Option<bool>,
    swarm_overseer: Option<bool>,
}

async fn find_holder(state: &AppState, id: Uuid, owner: Uuid) -> ApiResult<Holder> {
    let holder = sqlx::query_as::<_, Holder>(sqlx::AssertSqlSafe(format!("select h.id, h.assistant_id, h.owner, h.name from {HOLDERS} h where h.id = $1 and h.owner = $2"))).bind(id).bind(owner).fetch_optional(&state.pool).await?;

    holder.ok_or_else(|| ApiError::not_found("That agent"))
}

async fn docker_of(state: &AppState, conversation_id: Uuid) -> ApiResult<Option<bool>> {
    let approved = sqlx::query_scalar::<_, bool>("select d.docker_approved_at is not null from conversations c join duties d on d.holder_id = coalesce(c.assistant_id, c.id) where c.id = $1").bind(conversation_id).fetch_optional(&state.pool).await?;

    Ok(approved)
}

pub async fn holds_duty(state: &AppState, conversation_id: Uuid) -> ApiResult<bool> {
    Ok(docker_of(state, conversation_id).await?.is_some())
}

async fn load(state: &AppState, holder_id: Uuid) -> ApiResult<Option<Duty>> {
    let duty = sqlx::query_as::<_, Duty>(sqlx::AssertSqlSafe(format!("select {DUTY_COLUMNS} from duties where holder_id = $1"))).bind(holder_id).fetch_optional(&state.pool).await?;

    Ok(duty)
}

async fn tokens_today(state: &AppState, holder_id: Uuid) -> ApiResult<i64> {
    let tokens = sqlx::query_scalar::<_, i64>(
        "select coalesce(sum(u.input_tokens + u.output_tokens + u.cache_read_tokens + u.cache_write_tokens), 0)::bigint
         from usage_turns u join conversations c on c.id = u.conversation_id
         where (c.assistant_id = $1 or c.id = $1) and u.day = (now() at time zone 'utc')::date",
    )
    .bind(holder_id)
    .fetch_one(&state.pool)
    .await?;

    Ok(tokens)
}

async fn shown(state: &AppState, holder_id: Uuid) -> ApiResult<Value> {
    let Some(duty) = load(state, holder_id).await? else {
        return Ok(Value::Null);
    };

    Ok(json!({
        "text": duty.text,
        "role": duty.role,
        "role_page_id": duty.role_page_id,
        "state": duty.state,
        "paused": duty.paused,
        "sleep_until": duty.sleep_until,
        "wake_reason": duty.wake_reason,
        "reason": duty.reason,
        "wake_every_seconds": duty.wake_every_seconds,
        "five_hour_limit": duty.five_hour_limit,
        "weekly_limit": duty.weekly_limit,
        "daily_token_cap": duty.daily_token_cap,
        "wake_on": duty.wake_on,
        "project_ids": duty.project_ids,
        "branch_prefix": duty.branch_prefix,
        "comment_write_up": duty.comment_write_up,
        "post_digest": duty.post_digest,
        "swarm_overseer": duty.swarm_overseer,
        "last_failed_at": duty.last_failed_at,
        "last_failure": duty.last_failure,
        "docker": duty.docker,
        "tokens_today": tokens_today(state, holder_id).await?,
    }))
}

pub async fn get(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    find_holder(&state, id, user.id).await?;

    Ok(Json(shown(&state, id).await?))
}

async fn release_overseer(tx: &mut sqlx::PgConnection, owner: Uuid, successor: Uuid) -> ApiResult<Vec<Uuid>> {
    let released = sqlx::query_scalar::<_, Uuid>("update duties set swarm_overseer = false, updated_at = now() where owner = $1 and assistant_id <> $2 and swarm_overseer returning assistant_id").bind(owner).bind(successor).fetch_all(tx).await?;

    Ok(released)
}

pub async fn create_for(state: &AppState, owner: Uuid, id: Uuid, text: &str, swarm_overseer: bool) -> ApiResult<()> {
    let mut tx = state.pool.begin().await?;
    let mut affected = match swarm_overseer {
        true => release_overseer(&mut tx, owner, id).await?,
        false => Vec::new(),
    };
    sqlx::query("insert into duties (assistant_id, owner, text, sleep_until, wake_reason, branch_prefix, swarm_overseer) values ($1, $2, $3, now(), 'started', 'team/', $4)").bind(id).bind(owner).bind(text).bind(swarm_overseer).execute(&mut *tx).await?;
    crate::swarm::settle_overseer(&mut tx, owner).await?;
    tx.commit().await?;
    affected.push(id);
    assistants::push_secrets(state, id).await?;
    changed(state, &affected).await
}

async fn role_page_for(state: &AppState, owner: Uuid, holder_id: Uuid, request: &PutDutyRequest) -> ApiResult<Option<RolePage>> {
    let current = team_roles::page_of_duty(state, holder_id).await?;
    let mut offered = current.into_iter().chain(team_roles::pages_of(state, owner).await?);

    match (request.role_page_id, request.role.as_deref()) {
        (Some(page_id), _) => match offered.find(|page| page.id == page_id) {
            Some(page) => Ok(Some(page)),
            None => {
                let held = load(state, holder_id).await?.filter(|duty| duty.role_page_id == Some(page_id)).and_then(|duty| duty.role);
                let gone = held.map(|title| RolePage { id: page_id, title, path: String::new(), body: String::new() });

                gone.map(Some).ok_or_else(|| ApiError::not_found("That role"))
            }
        },
        (None, Some(name)) => Ok(offered.find(|page| page.title.eq_ignore_ascii_case(name.trim()))),
        (None, None) => Ok(None),
    }
}

pub async fn put(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<PutDutyRequest>) -> ApiResult<Json<Value>> {
    give(&state, user.id, id, request).await?;

    Ok(Json(shown(&state, id).await?))
}

pub async fn check(state: &AppState, owner: Uuid, id: Uuid, request: &PutDutyRequest) -> ApiResult<String> {
    let holder = find_holder(state, id, owner).await?;

    if holder.assistant_id.is_none() && !holds_duty(state, id).await? && !crate::swarm::is_swarm_agent(state, id).await? {
        return Err(ApiError::conflict("not_a_swarm_agent", format!("{} is not an agent of the Swarm, so it cannot hold a duty.", crate::message_proposals::label(id, &holder.name))));
    }

    if holder.assistant_id.is_none() && request.swarm_overseer == Some(true) {
        return Err(ApiError::conflict("overseer_needs_an_assistant", "Only an assistant can be the overseer."));
    }

    if request.text.trim().is_empty() {
        return Err(ApiError::bad_request("duty_text_required", "Enter the duty this agent works on."));
    }

    if let Some(kind) = request.wake_on.iter().flatten().find(|kind| !WAKE_KINDS.contains(&kind.as_str())) {
        return Err(ApiError::bad_request("wake_on_invalid", format!("A duty cannot wake on \"{kind}\". Choose from issue, push, ci_failure and dependency_release.")));
    }

    if request.wake_every_seconds.is_some_and(|seconds| seconds < SHORTEST_WAKE_SECONDS) {
        return Err(ApiError::bad_request("wake_interval_invalid", "Enter a wake interval of 60 seconds or more."));
    }

    if let Some(project_ids) = &request.project_ids {
        let owned = sqlx::query_scalar::<_, i64>("select count(*) from projects where owner = $1 and id = any($2)").bind(owner).bind(project_ids).fetch_one(&state.pool).await?;

        if owned != project_ids.len() as i64 {
            return Err(ApiError::bad_request("project_invalid", "Choose projects of your own for this duty."));
        }
    }

    Ok(holder.name)
}

pub async fn give(state: &AppState, owner: Uuid, id: Uuid, request: PutDutyRequest) -> ApiResult<()> {
    let name = check(state, owner, id, &request).await?;
    let text = request.text.trim();
    let role_page = role_page_for(state, owner, id, &request).await?;
    let role = role_page.as_ref().map(|page| page.title.clone()).or(request.role);
    let named = role.as_deref().unwrap_or(&name);
    let branch_prefix = match request.branch_prefix.as_deref().map(str::trim) {
        Some(chosen) => {
            let chosen = format!("{}/", chosen.trim_end_matches('/'));

            if !is_branch_prefix(&chosen) {
                return Err(ApiError::bad_request("branch_prefix_invalid", "Enter a branch prefix of lower-case letters, digits, dots, dashes and underscores, such as scout/."));
            }

            Some(chosen)
        }
        None => None,
    };
    let default_prefix = format!("{}/", named.split_whitespace().last().map(slug).filter(|word| !word.is_empty()).unwrap_or_else(|| "team".to_string()));

    let mut tx = state.pool.begin().await?;
    let mut affected = match request.swarm_overseer {
        Some(true) => release_overseer(&mut tx, owner, id).await?,
        _ => Vec::new(),
    };

    sqlx::query(
        "insert into duties (assistant_id, conversation_id, text, role, sleep_until, wake_reason, wake_every_seconds, five_hour_limit, weekly_limit, daily_token_cap, wake_on, project_ids, branch_prefix, comment_write_up, post_digest, owner, swarm_overseer, role_page_id)
         values ((select id from assistants where id = $1), (select id from conversations where id = $1), $2, $3, now(), 'started', coalesce($4, $17), coalesce($5, 50), coalesce($6, 70), coalesce($7, 3000000), coalesce($8, '{}'), coalesce($9, '{}'), coalesce($10, $11), coalesce($12, true), coalesce($13, true), $14, coalesce($15, false), $16)
         on conflict (holder_id) do update set text = excluded.text, role = excluded.role, role_page_id = excluded.role_page_id,
             wake_every_seconds = coalesce($4, duties.wake_every_seconds), five_hour_limit = coalesce($5, duties.five_hour_limit),
             weekly_limit = coalesce($6, duties.weekly_limit), daily_token_cap = coalesce($7, duties.daily_token_cap),
             wake_on = coalesce($8, duties.wake_on), project_ids = coalesce($9, duties.project_ids), branch_prefix = coalesce($10, duties.branch_prefix),
             comment_write_up = coalesce($12, duties.comment_write_up), post_digest = coalesce($13, duties.post_digest), owner = excluded.owner, swarm_overseer = coalesce($15, duties.swarm_overseer), updated_at = now()",
    )
    .bind(id)
    .bind(text)
    .bind(&role)
    .bind(request.wake_every_seconds)
    .bind(request.five_hour_limit)
    .bind(request.weekly_limit)
    .bind(request.daily_token_cap)
    .bind(request.wake_on)
    .bind(request.project_ids)
    .bind(branch_prefix)
    .bind(default_prefix)
    .bind(request.comment_write_up)
    .bind(request.post_digest)
    .bind(owner)
    .bind(request.swarm_overseer)
    .bind(role_page.map(|page| page.id))
    .bind(DEFAULT_WAKE_SECONDS)
    .execute(&mut *tx)
    .await?;
    crate::swarm::settle_overseer(&mut tx, owner).await?;
    tx.commit().await?;
    affected.push(id);
    assistants::push_secrets(state, id).await?;
    changed(state, &affected).await
}

pub async fn wake_summary(state: &AppState, id: Uuid, request: &PutDutyRequest) -> ApiResult<String> {
    let current = load(state, id).await?;
    let every = request.wake_every_seconds.or(current.as_ref().map(|duty| duty.wake_every_seconds)).unwrap_or(DEFAULT_WAKE_SECONDS);
    let kinds = request.wake_on.clone().or(current.map(|duty| duty.wake_on)).unwrap_or_default();
    let timer = if every % 3600 == 0 { format!("every {} h", every / 3600) } else { format!("every {} min", every / 60) };
    let named = kinds.iter().filter_map(|kind| match kind.as_str() {
        "issue" => Some("a new issue or a comment on an issue"),
        "push" => Some("a push to main"),
        "ci_failure" => Some("a failed CI run on main"),
        "dependency_release" => Some("a new release of a dependency"),
        _ => None,
    });

    Ok(format!("Wakes {}", std::iter::once(timer).chain(named.map(|event| format!("on {event}"))).collect::<Vec<_>>().join(", ")))
}

pub async fn delete(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    find_holder(&state, id, user.id).await?;
    let mut tx = state.pool.begin().await?;
    sqlx::query("delete from duties where holder_id = $1").bind(id).execute(&mut *tx).await?;
    crate::swarm::settle_overseer(&mut tx, user.id).await?;
    tx.commit().await?;
    assistants::push_secrets(&state, id).await?;
    changed(&state, &[id]).await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn run(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    find_holder(&state, id, user.id).await?;
    let Some(duty) = load(&state, id).await? else {
        return Err(ApiError::not_found("duty"));
    };

    if duty.state == "working" {
        return Err(ApiError::conflict("round_running", "A round is running. Wait for it to end, or interrupt it, then run the duty again."));
    }

    sqlx::query("update duties set state = 'sleeping', sleep_until = now(), wake_reason = 'run_now', reason = null, updated_at = now() where holder_id = $1").bind(id).execute(&state.pool).await?;
    changed(&state, &[id]).await?;

    Ok(Json(shown(&state, id).await?))
}

pub async fn pause(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    find_holder(&state, id, user.id).await?;
    pause_for(&state, id).await?;
    crate::swarm_usage::stays_paused(&state, id).await?;

    Ok(Json(shown(&state, id).await?))
}

pub async fn pause_for(state: &AppState, id: Uuid) -> ApiResult<()> {
    let paused = sqlx::query_scalar::<_, Uuid>(
        "update duties set paused = true, state = case when state = 'working' then state else 'paused' end,
             sleep_until = case when state = 'working' then sleep_until else null end, updated_at = now()
         where holder_id = $1 returning holder_id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    changed(state, &paused).await
}

pub async fn resume(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    find_holder(&state, id, user.id).await?;
    resume_for(&state, id).await?;

    Ok(Json(shown(&state, id).await?))
}

pub async fn resume_for(state: &AppState, id: Uuid) -> ApiResult<()> {
    let resumed = sqlx::query_scalar::<_, Uuid>(
        "update duties set paused = false, state = case when state = 'paused' then 'sleeping' else state end,
             sleep_until = case when state = 'paused' then now() else sleep_until end,
             wake_reason = case when state = 'paused' then 'resumed' else wake_reason end, updated_at = now()
         where holder_id = $1 returning holder_id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    changed(state, &resumed).await
}

pub async fn request_docker(caller: &Caller<'_>, conversation_id: Uuid, reason: &str) -> ApiResult<Result<String, String>> {
    let state = caller.state;
    let found = sqlx::query_as::<_, (Uuid, String, bool, String, String)>(
        "select d.holder_id, d.text, d.docker_approved_at is not null, n.name, n.version from conversations c join duties d on d.holder_id = coalesce(c.assistant_id, c.id) join nodes n on n.id = c.node_id where c.id = $1",
    )
    .bind(conversation_id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((holder_id, text, approved, node, version)) = found else {
        return Ok(Err("Only an agent on duty asks for Docker. This conversation holds no duty.".to_string()));
    };

    if approved {
        return Ok(Ok("The person already allowed Docker for this duty.".to_string()));
    }

    if !crate::nodes::node_has(&version, crate::nodes::DUTY_DOCKER_SINCE) {
        let (major, minor, patch) = crate::nodes::DUTY_DOCKER_SINCE;

        return Ok(Err(format!("{node} needs Mycelium v{major}.{minor}.{patch} or newer to give a duty Docker.")));
    }

    let shown = json!({"duty": text, "node": node, "reason": reason, "allows": format!("This duty may use Docker on {node}, in every round until you remove the duty. An agent with Docker can read and change everything on {node}.")});

    if let Err(refusal) = approval::approved(caller, "request_duty_docker", &shown).await? {
        return Ok(Err(refusal));
    }

    let allowed = sqlx::query("update duties set docker_approved_at = now() where holder_id = $1 and text = $2").bind(holder_id).bind(&text).execute(&state.pool).await?;

    if allowed.rows_affected() == 0 {
        return Ok(Err("The duty changed while the person was deciding, so Docker was not allowed. Ask again if the new duty needs it.".to_string()));
    }

    assistants::push_secrets(state, holder_id).await?;
    changed(state, &[holder_id]).await?;

    Ok(Ok("The person allowed Docker for this duty. It works from the next round.".to_string()))
}

pub async fn withdraw_docker(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    find_holder(&state, id, user.id).await?;
    sqlx::query("update duties set docker_approved_at = null, updated_at = now() where holder_id = $1").bind(id).execute(&state.pool).await?;
    assistants::push_secrets(&state, id).await?;
    changed(&state, &[id]).await?;

    Ok(Json(shown(&state, id).await?))
}

pub async fn change_from_agent(state: &AppState, owner: Uuid, holder_id: Uuid, mut request: PutDutyRequest) -> ApiResult<()> {
    if let Some(current) = load(state, holder_id).await? {
        request.role = request.role.or(current.role);
        request.role_page_id = request.role_page_id.or(current.role_page_id);
    }

    sqlx::query("update duties set docker_approved_at = null where holder_id = $1").bind(holder_id).execute(&state.pool).await?;

    give(state, owner, holder_id, request).await
}

pub async fn locked_down_env(state: &AppState, conversation_id: Uuid) -> ApiResult<Vec<(String, String)>> {
    let docker = docker_of(state, conversation_id).await?;
    let Some(docker) = docker else {
        return Ok(Vec::new());
    };
    let without_docker = Some(("DOCKER_HOST", "unix:///nonexistent/mycelium-team-agent")).filter(|_| !docker);

    Ok(locked_down_vars().into_iter().chain(without_docker).map(|(name, value)| (name.to_string(), value.to_string())).collect())
}

#[derive(Default)]
pub struct Sandbox {
    pub on: bool,
    pub docker: bool,
}

pub async fn sandbox_for(state: &AppState, conversation_id: Uuid, node_id: Uuid) -> ApiResult<Sandbox> {
    let docker = docker_of(state, conversation_id).await?;
    let Some(docker) = docker else {
        return Ok(Sandbox::default());
    };

    let (name, version, os) = sqlx::query_as::<_, (String, String, String)>("select name, version, os from nodes where id = $1").bind(node_id).fetch_one(&state.pool).await?;

    if os == "windows" {
        return Err(ApiError::conflict("sandbox_unavailable", format!("{name} runs Windows, where Mycelium cannot yet sandbox a team agent, so its session was not started. Run this team agent on a Linux node.")));
    }

    if os == "macos" {
        return Err(ApiError::conflict("sandbox_unavailable", format!("{name} runs macOS, where Mycelium cannot yet sandbox a team agent, so its session was not started. Run this team agent on a Linux node.")));
    }

    if !crate::nodes::node_has(&version, crate::nodes::TEAM_SANDBOX_SINCE) {
        let (major, minor, patch) = crate::nodes::TEAM_SANDBOX_SINCE;

        return Err(ApiError::conflict("node_outdated", format!("{name} needs Mycelium v{major}.{minor}.{patch} or newer to sandbox a team agent, so its session was not started. Update the node, then try again.")));
    }

    Ok(Sandbox { on: true, docker: docker && crate::nodes::node_has(&version, crate::nodes::DUTY_DOCKER_SINCE) })
}

pub async fn record_result(state: &AppState, conversation_id: Uuid, issue_id: Uuid, branch: Option<&str>, stale: bool, summary: &str, write_up: &str, write_up_entry_id: Option<Uuid>) -> ApiResult<()> {
    let recorded = sqlx::query_scalar::<_, Uuid>(
        "insert into duty_results (assistant_id, conversation_id, issue_id, branch, state, summary, write_up, write_up_entry_id)
         select d.assistant_id, d.conversation_id, $2, $3, case when $3::text is null then 'write_up' when $6 then 'stale' else 'ready' end, $4, $7, $5 from conversations c join duties d on d.holder_id = coalesce(c.assistant_id, c.id) where c.id = $1
         on conflict (holder_id, issue_id) do update set branch = excluded.branch, state = excluded.state, summary = excluded.summary, write_up = excluded.write_up, write_up_entry_id = excluded.write_up_entry_id, updated_at = now()
         returning holder_id",
    )
    .bind(conversation_id)
    .bind(issue_id)
    .bind(branch)
    .bind(summary)
    .bind(write_up_entry_id)
    .bind(stale)
    .bind(write_up)
    .fetch_all(&state.pool)
    .await?;
    changed(state, &recorded).await?;

    Ok(())
}

pub async fn results(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    find_holder(&state, id, user.id).await?;
    let rows = sqlx::query_as::<_, (Uuid, i32, String, Option<String>, Option<String>, String, String, String, Option<Uuid>, DateTime<Utc>)>(
        "select i.id, i.number, i.title, p.name, r.branch, r.state, r.summary, r.write_up, r.write_up_entry_id, r.updated_at from duty_results r join group_issues i on i.id = r.issue_id left join projects p on p.id = i.project_id where r.holder_id = $1 and i.closed_at is null order by r.updated_at desc, i.number desc",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;

    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|(issue_id, number, title, project, branch, state, summary, write_up, write_up_entry_id, updated_at)| json!({"issue_id": issue_id, "number": number, "title": title, "project": project, "branch": branch, "state": state, "summary": summary, "write_up": write_up, "write_up_entry_id": write_up_entry_id, "updated_at": updated_at}))
            .collect(),
    )))
}

pub async fn pick_up(State(state): State<AppState>, user: AuthUser, Path((id, issue_id)): Path<(Uuid, Uuid)>, Json(request): Json<StartWorkspaceRequest>) -> ApiResult<(StatusCode, Json<Conversation>)> {
    let holder = find_holder(&state, id, user.id).await?;
    let found = sqlx::query_as::<_, (i32, String, Option<Uuid>, Option<String>, String)>(
        "select i.number, i.title, i.project_id, r.branch, r.write_up from duty_results r join group_issues i on i.id = r.issue_id where r.holder_id = $1 and r.issue_id = $2",
    )
    .bind(id)
    .bind(issue_id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((number, title, project_id, branch, write_up)) = found else {
        return Err(ApiError::not_found("That result"));
    };
    let Some(branch) = branch else {
        return Err(ApiError::conflict("result_without_branch", "This result is a write-up without a change, so there is no branch to pick up. Read the write-up on the issue."));
    };
    let Some(project_id) = project_id else {
        return Err(ApiError::conflict("issue_without_project", "This issue has no project, so there is no checkout to open the branch in. Set the issue's project, then pick it up again."));
    };

    let project = projects::find_owned(&state, project_id, user.id).await?;
    let checkout = project.oldest_checkout()?;
    let cwd = worktrees::for_remote_branch(&state, checkout, &branch).await?;
    let prompt = format!("Pick up #{number} {title}: {} prepared {branch}.\n\n{}", holder.name, write_up.trim());
    let start = CreateConversationRequest { mode: None, config: None, account: None, node_id: checkout.node_id, agent: request.agent, cwd, project_id: None, branch: None, worktree_path: None, title: Some(format!("#{number} {title}")), prompt: Some(prompt), parent_id: None, side_kind: None, model: None, routing: None, client_id: None };
    let conversation = conversations::start(&state, user.id, start).await?;

    Ok((StatusCode::CREATED, Json(conversation)))
}

pub async fn submission_settings(state: &AppState, conversation_id: Uuid) -> ApiResult<Option<(String, bool)>> {
    let settings = sqlx::query_as::<_, (String, bool)>("select d.branch_prefix, d.comment_write_up from conversations c join duties d on d.holder_id = coalesce(c.assistant_id, c.id) where c.id = $1").bind(conversation_id).fetch_optional(&state.pool).await?;

    Ok(settings)
}

pub async fn branch_prefix(state: &AppState, conversation_id: Uuid) -> ApiResult<Option<String>> {
    let prefix = sqlx::query_scalar::<_, String>("select d.branch_prefix from conversations c join duties d on d.holder_id = coalesce(c.assistant_id, c.id) where c.id = $1").bind(conversation_id).fetch_optional(&state.pool).await?;

    Ok(prefix)
}

fn is_branch_prefix(prefix: &str) -> bool {
    let Some(name) = prefix.strip_suffix('/') else {
        return false;
    };

    name.starts_with(|first: char| first.is_ascii_lowercase() || first.is_ascii_digit()) && name.chars().all(|letter| letter.is_ascii_lowercase() || letter.is_ascii_digit() || matches!(letter, '.' | '_' | '-'))
}

fn slug(word: &str) -> String {
    let kept: String = word.to_lowercase().chars().filter(|letter| letter.is_ascii_lowercase() || letter.is_ascii_digit() || *letter == '-').collect();

    kept.trim_matches('-').to_string()
}

fn locked_down_vars() -> [(&'static str, &'static str); 14] {
    [
        ("SSH_AUTH_SOCK", ""),
        ("GIT_SSH_COMMAND", "echo \"Team agents cannot push or fetch over SSH. Mycelium pushes the branches a team agent prepares.\" >&2; exit 1; :"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_ASKPASS", "false"),
        ("SSH_ASKPASS", "false"),
        ("GIT_CONFIG_COUNT", "1"),
        ("GIT_CONFIG_KEY_0", "credential.helper"),
        ("GIT_CONFIG_VALUE_0", ""),
        ("GH_TOKEN", ""),
        ("GITHUB_TOKEN", ""),
        ("GITLAB_TOKEN", ""),
        ("GLAB_TOKEN", ""),
        ("GH_CONFIG_DIR", "/nonexistent/mycelium-team-agent"),
        ("GLAB_CONFIG_DIR", "/nonexistent/mycelium-team-agent"),
    ]
}

pub async fn forge_write_refusal(state: &AppState, conversation_id: Option<Uuid>, server: &ServerRow, tool: &str) -> ApiResult<Option<String>> {
    let Some(conversation_id) = conversation_id else {
        return Ok(None);
    };

    if server.forge_id.is_none() || server.tool_kind(tool) == ToolKind::Read {
        return Ok(None);
    }

    let team_agent = holds_duty(state, conversation_id).await?;

    Ok(team_agent.then(|| format!("Team agents only prepare work, so {} refused {tool}: they never comment on a forge, open pull or merge requests, or change a repository through it. Push your branch through Mycelium and put the write-up on the Mycelium issue instead.", server.name)))
}

pub async fn plan_changed(state: &AppState, conversation_id: Uuid) -> ApiResult<()> {
    let holders = sqlx::query_scalar::<_, Uuid>(sqlx::AssertSqlSafe(format!("select d.holder_id from duties d join {HOLDERS} h on h.id = d.holder_id where h.conversation_id = $1"))).bind(conversation_id).fetch_all(&state.pool).await?;

    changed(state, &holders).await
}

pub async fn changed(state: &AppState, holder_ids: &[Uuid]) -> ApiResult<()> {
    let holders = sqlx::query_as::<_, Holder>(sqlx::AssertSqlSafe(format!("select h.id, h.assistant_id, h.owner, h.name from {HOLDERS} h where h.id = any($1)"))).bind(holder_ids).fetch_all(&state.pool).await?;

    for holder in holders {
        state.publish(Some(holder.owner), StreamMessage::DutyChanged { assistant_id: holder.id });
        crate::swarm::changed(state, holder.owner);

        if let Some(assistant_id) = holder.assistant_id {
            assistants::publish(state, holder.owner, assistant_id).await?;
        }
    }

    Ok(())
}

pub async fn round_ended(state: &AppState, conversation_id: Uuid) -> ApiResult<()> {
    finish_round(state, conversation_id, None).await
}

pub async fn round_failed(state: &AppState, conversation_id: Uuid, failure: &str) -> ApiResult<()> {
    finish_round(state, conversation_id, Some(failure)).await
}

async fn finish_round(state: &AppState, conversation_id: Uuid, failure: Option<&str>) -> ApiResult<()> {
    let mut tx = state.pool.begin().await?;
    let finished = sqlx::query_as::<_, (Uuid, Uuid)>(sqlx::AssertSqlSafe(format!(
        "update duties d set state = case when d.paused then 'paused' else 'sleeping' end,
             sleep_until = case when d.paused then null when d.pending_wake is not null then now() else now() + make_interval(secs => d.wake_every_seconds) end,
             wake_reason = case when d.paused then null when d.pending_wake is not null then 'event' else 'timer' end,
             wake_detail = case when d.paused then null else d.pending_wake end, pending_wake = null, round_started_at = null,
             last_failure = $2, last_failed_at = case when $2 is not null then now() end, updated_at = now()
         from {HOLDERS} h
         where h.id = d.holder_id and h.conversation_id = $1 and d.state = 'working'
           and ($2 is not null or not exists (select 1 from queued_prompts q where q.conversation_id = $1 and q.origin = $3))
         returning d.holder_id, h.owner"
    )))
    .bind(conversation_id)
    .bind(failure)
    .bind(DUTY_ORIGIN)
    .fetch_all(&mut *tx)
    .await?;
    let dropped = match failure.filter(|_| !finished.is_empty()) {
        Some(_) => sqlx::query("delete from queued_prompts where conversation_id = $1 and origin = $2").bind(conversation_id).bind(DUTY_ORIGIN).execute(&mut *tx).await?.rows_affected(),
        None => 0,
    };
    tx.commit().await?;

    if dropped > 0 {
        for (_, owner) in &finished {
            crate::store::publish_queue(state, *owner, conversation_id).await?;
        }
    }

    let holders: Vec<Uuid> = finished.into_iter().map(|(holder_id, _)| holder_id).collect();

    changed(state, &holders).await
}

pub async fn wake_for(state: &AppState, owner: Uuid, project_ids: &[Uuid], kind: &str, detail: &str) -> ApiResult<()> {
    let watching = sqlx::query_scalar::<_, Uuid>("select d.holder_id from duties d where d.owner = $1 and d.project_ids && $2 and $3 = any(d.wake_on)")
        .bind(owner)
        .bind(project_ids)
        .bind(kind)
        .fetch_all(&state.pool)
        .await?;

    wake_duties(state, &watching, detail).await
}

async fn wake_duties(state: &AppState, holder_ids: &[Uuid], detail: &str) -> ApiResult<()> {
    let woken = sqlx::query_scalar::<_, Uuid>(sqlx::AssertSqlSafe(format!(
        "update duties d set
             sleep_until = case when d.state in ('sleeping', 'waiting_for_quota') then now() else d.sleep_until end,
             wake_detail = case when d.state not in ('sleeping', 'waiting_for_quota') then d.wake_detail
                 when d.wake_reason = 'event' and d.wake_detail is not null then d.wake_detail || E'\\n' || $2 else $2 end,
             wake_reason = case when d.state in ('sleeping', 'waiting_for_quota') then 'event' else d.wake_reason end,
             pending_wake = case when d.state = 'working' then coalesce(d.pending_wake || E'\\n', '') || $2 else d.pending_wake end,
             updated_at = now()
         from {HOLDERS} h
         where h.id = d.holder_id and h.archived_at is null and d.holder_id = any($1) and not d.paused
         returning d.holder_id"
    )))
    .bind(holder_ids)
    .bind(detail)
    .fetch_all(&state.pool)
    .await?;
    changed(state, &woken).await?;

    Ok(())
}

async fn retest_after_push(state: &AppState, owner: Uuid, project_ids: &[Uuid], moved: &str) -> ApiResult<()> {
    let retesting = sqlx::query_as::<_, (Uuid, String)>(sqlx::AssertSqlSafe(format!(
        "update duty_results r set state = 'retesting', updated_at = now()
         from group_issues i, {HOLDERS} h
         where i.id = r.issue_id and h.id = r.holder_id and h.owner = $1 and i.project_id = any($2) and r.branch is not null and r.state in ('ready', 'stale')
         returning r.holder_id, r.branch"
    )))
    .bind(owner)
    .bind(project_ids)
    .fetch_all(&state.pool)
    .await?;
    let mut by_agent: std::collections::BTreeMap<Uuid, Vec<String>> = std::collections::BTreeMap::new();

    for (holder_id, branch) in retesting {
        by_agent.entry(holder_id).or_default().push(branch);
    }

    for (holder_id, branches) in by_agent {
        let detail = format!("{moved} Rebase these prepared branches on it and test them again: {}. Then submit each result again with submit_result, with stale set to true when the rebase conflicts or the tests fail.", branches.join(", "));
        wake_duties(state, &[holder_id], &detail).await?;
    }

    Ok(())
}

pub async fn run_regularly(state: AppState) {
    run_while_ready(&state, "start the due duty rounds", state.config.scheduler_tick, || start_due(&state)).await;
}

pub async fn watch_forges_regularly(state: AppState) {
    run_while_ready(&state, "check the forges that wake duties", state.config.forge_watch_interval, || check_forges(&state)).await;
}

pub async fn watch_dependencies_regularly(state: AppState) {
    run_while_ready(&state, "check the dependency releases that wake duties", state.config.dependency_check_interval, || check_dependencies(&state)).await;
}

pub async fn post_digests_regularly(state: AppState) {
    run_while_ready(&state, "post the daily digests of team agents", state.config.scheduler_tick, || post_digests(&state)).await;
}

async fn post_digests(state: &AppState) -> ApiResult<()> {
    let due = sqlx::query_as::<_, (Uuid, Uuid, Uuid, String, DateTime<Utc>)>(sqlx::AssertSqlSafe(format!(
        "select d.holder_id, h.owner, h.conversation_id, h.name, coalesce(d.digest_posted_at, d.created_at) from duties d join {HOLDERS} h on h.id = d.holder_id
         where h.archived_at is null and h.conversation_id is not null and d.post_digest and (d.digest_posted_at is null or d.digest_posted_at <= now() - make_interval(secs => $1))"
    )))
    .bind(state.config.duty_digest_interval.as_secs_f64())
    .fetch_all(&state.pool)
    .await?;

    for (holder_id, owner, conversation_id, name, since) in due {
        let counts = sqlx::query_as::<_, (String, i64)>("select state, count(*) from duty_results where holder_id = $1 and updated_at > $2 group by state").bind(holder_id).bind(since).fetch_all(&state.pool).await?;
        let count_of = |wanted: &str| counts.iter().find(|(found, _)| found == wanted).map_or(0, |(_, count)| *count);
        let parts: Vec<String> = [("ready", "ready for you", "ready for you"), ("retesting", "retesting", "retesting"), ("stale", "stale", "stale"), ("write_up", "write-up", "write-ups")]
            .into_iter()
            .filter_map(|(wanted, one, many)| match count_of(wanted) {
                0 => None,
                1 => Some(format!("1 {one}")),
                count => Some(format!("{count} {many}")),
            })
            .collect();

        if parts.is_empty() {
            continue;
        }

        let message = format!("{name} since its last digest: {}.", parts.join(", "));
        crate::inbox_feed::post_from_agent(state, owner, conversation_id, &json!({"message": message})).await?.map_err(ApiError::internal)?;
        sqlx::query("update duties set digest_posted_at = now() where holder_id = $1").bind(holder_id).execute(&state.pool).await?;
    }

    Ok(())
}

async fn check_dependencies(state: &AppState) -> ApiResult<()> {
    let repositories = sqlx::query_as::<_, (Uuid, Uuid, String)>(
        "select distinct p.owner, p.forge_id, p.repository from duties d join projects p on p.id = any(d.project_ids)
         where not d.paused and p.forge_id is not null and p.repository is not null and 'dependency_release' = any(d.wake_on)",
    )
    .fetch_all(&state.pool)
    .await?;

    for (owner, forge_id, repository) in repositories {
        if let Err(error) = check_repository_dependencies(state, owner, forge_id, &repository).await {
            let cause = error.into_cause();
            tracing::debug!("could not check the dependencies of {repository} for duties: {cause}");
        }
    }

    Ok(())
}

async fn check_repository_dependencies(state: &AppState, owner: Uuid, forge_id: Uuid, repository: &str) -> ApiResult<()> {
    let forge = forges::find_owned(state, forge_id, owner).await?;
    let api = ForgeApi::from_row(&forge)?;
    let failed = |error: forges::ForgeError| error.into_api(api.kind, &api.base_url);
    let branch = api.default_branch(&state.http, repository).await.map_err(failed)?;
    let paths: Vec<String> = api.tree(&state.http, repository, &branch).await.map_err(failed)?.into_iter().map(|entry| entry.path).collect();
    let mut dependencies = std::collections::BTreeSet::new();

    if let Some(root) = api.file(&state.http, repository, "Cargo.toml").await.map_err(failed)? {
        dependencies.extend(crate_dependencies(&root.text).into_iter().map(|name| ("crates", name)));

        for path in manifests_in(&paths, &cargo_members(&root.text), "Cargo.toml") {
            if let Some(member) = api.file(&state.http, repository, &path).await.map_err(failed)? {
                dependencies.extend(crate_dependencies(&member.text).into_iter().map(|name| ("crates", name)));
            }
        }
    }

    let mut npm_patterns = Vec::new();

    if let Some(root) = api.file(&state.http, repository, "package.json").await.map_err(failed)? {
        dependencies.extend(npm_dependencies(&root.text).into_iter().map(|name| ("npm", name)));
        npm_patterns.extend(npm_workspaces(&root.text));
    }

    if let Some(pnpm) = api.file(&state.http, repository, "pnpm-workspace.yaml").await.map_err(failed)? {
        let (patterns, catalog) = pnpm_workspace(&pnpm.text);
        npm_patterns.extend(patterns);
        dependencies.extend(catalog.into_iter().map(|name| ("npm", name)));
    }

    for path in manifests_in(&paths, &npm_patterns, "package.json") {
        if let Some(member) = api.file(&state.http, repository, &path).await.map_err(failed)? {
            dependencies.extend(npm_dependencies(&member.text).into_iter().map(|name| ("npm", name)));
        }
    }

    let mut released = Vec::new();

    for (ecosystem, name) in dependencies {
        let Some(version) = latest_version(state, ecosystem, &name).await else {
            continue;
        };
        let previous = sqlx::query_scalar::<_, Option<String>>(
            "insert into duty_dependency_versions (forge_id, repository, ecosystem, name, version) values ($1, $2, $3, $4, $5)
             on conflict (forge_id, repository, ecosystem, name) do update set version = excluded.version, checked_at = now()
             returning (select version from duty_dependency_versions where forge_id = $1 and repository = $2 and ecosystem = $3 and name = $4)",
        )
        .bind(forge_id)
        .bind(repository)
        .bind(ecosystem)
        .bind(&name)
        .bind(&version)
        .fetch_one(&state.pool)
        .await?;

        if previous.is_some_and(|previous| previous != version) {
            let registry = if ecosystem == "npm" { "npm" } else { "crates.io" };
            released.push(format!("{name} {version} was released on {registry}, and {repository} depends on {name}."));
        }
    }

    if released.is_empty() {
        return Ok(());
    }

    let projects = sqlx::query_scalar::<_, Uuid>("select id from projects where owner = $1 and forge_id = $2 and repository = $3").bind(owner).bind(forge_id).bind(repository).fetch_all(&state.pool).await?;

    wake_for(state, owner, &projects, "dependency_release", &released.join("\n")).await
}

fn npm_dependencies(text: &str) -> Vec<String> {
    let Ok(manifest) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let local = |spec: &Value| spec.as_str().is_some_and(|spec| ["workspace:", "file:", "link:"].iter().any(|prefix| spec.starts_with(prefix)));
    let mut names: Vec<String> = ["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"]
        .iter()
        .filter_map(|section| manifest[*section].as_object())
        .flat_map(|section| section.iter().filter(|(_, spec)| !local(spec)).map(|(name, _)| name.clone()))
        .collect();

    names.sort();
    names.dedup();

    names
}

fn crate_dependencies(text: &str) -> Vec<String> {
    let Ok(manifest) = text.parse::<toml::Table>() else {
        return Vec::new();
    };
    let workspace = manifest.get("workspace").and_then(toml::Value::as_table);
    let sections = ["dependencies", "dev-dependencies", "build-dependencies"].iter().filter_map(|section| manifest.get(*section)).chain(workspace.and_then(|workspace| workspace.get("dependencies")));
    let mut names: Vec<String> = sections
        .filter_map(toml::Value::as_table)
        .flat_map(|table| table.iter().filter(|(_, spec)| spec.get("path").is_none() && spec.get("git").is_none()).map(|(name, spec)| spec.get("package").and_then(toml::Value::as_str).unwrap_or(name).to_string()))
        .collect();

    names.sort();
    names.dedup();

    names
}

fn cargo_members(text: &str) -> Vec<String> {
    let Ok(manifest) = text.parse::<toml::Table>() else {
        return Vec::new();
    };
    let workspace = manifest.get("workspace");
    let listed = |key: &str| workspace.and_then(|workspace| workspace.get(key)).and_then(toml::Value::as_array).into_iter().flatten().filter_map(toml::Value::as_str);

    listed("members").map(str::to_string).chain(listed("exclude").map(|path| format!("!{path}"))).collect()
}

fn npm_workspaces(text: &str) -> Vec<String> {
    let Ok(manifest) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let listed = manifest["workspaces"].as_array().or_else(|| manifest["workspaces"]["packages"].as_array());

    listed.into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

#[derive(Deserialize, Default)]
struct PnpmWorkspace {
    #[serde(default)]
    packages: Vec<String>,
    #[serde(default)]
    catalog: std::collections::BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    catalogs: std::collections::BTreeMap<String, std::collections::BTreeMap<String, serde_json::Value>>,
}

fn pnpm_workspace(text: &str) -> (Vec<String>, Vec<String>) {
    let workspace: PnpmWorkspace = serde_saphyr::from_str(text).unwrap_or_default();
    let catalog = workspace.catalog.into_keys().chain(workspace.catalogs.into_values().flat_map(|catalog| catalog.into_keys())).collect();

    (workspace.packages, catalog)
}

fn manifests_in(paths: &[String], patterns: &[String], file_name: &str) -> Vec<String> {
    let set = |excluded: bool| {
        let mut builder = globset::GlobSetBuilder::new();

        for pattern in patterns.iter().filter(|pattern| pattern.starts_with('!') == excluded) {
            let pattern = pattern.trim_start_matches('!').trim_start_matches("./").trim_end_matches('/');

            if let Ok(glob) = globset::GlobBuilder::new(pattern).literal_separator(true).build() {
                builder.add(glob);
            }
        }

        builder.build().unwrap_or_else(|_| globset::GlobSet::empty())
    };
    let (included, excluded) = (set(false), set(true));
    let suffix = format!("/{file_name}");

    paths
        .iter()
        .filter(|path| !path.split('/').any(|segment| segment == "node_modules"))
        .filter_map(|path| path.strip_suffix(&suffix).map(|folder| (path, folder)))
        .filter(|(_, folder)| included.is_match(folder) && !excluded.is_match(folder))
        .map(|(path, _)| path.clone())
        .collect()
}

async fn latest_version(state: &AppState, ecosystem: &str, name: &str) -> Option<String> {
    let url = match ecosystem {
        "npm" => format!("{}/{name}/latest", state.config.npm_registry_url.trim_end_matches('/')),
        _ => format!("{}/api/v1/crates/{name}", state.config.crates_io_url.trim_end_matches('/')),
    };
    let response = crate::traces::send(state.http.get(&url).header("user-agent", "mycelium")).await.ok()?;

    if !response.status().is_success() {
        return None;
    }

    let document: Value = response.json().await.ok()?;
    let version = if ecosystem == "npm" { &document["version"] } else { &document["crate"]["max_stable_version"] };

    version.as_str().map(str::to_string)
}

async fn check_forges(state: &AppState) -> ApiResult<()> {
    let repositories = sqlx::query_as::<_, (Uuid, Uuid, String)>(
        "select distinct p.owner, p.forge_id, p.repository from duties d join projects p on p.id = any(d.project_ids)
         where not d.paused and p.forge_id is not null and p.repository is not null and (d.wake_on && array['issue', 'push', 'ci_failure'] or exists (select 1 from duty_results r where r.holder_id = d.holder_id and r.branch is not null))",
    )
    .fetch_all(&state.pool)
    .await?;

    for (owner, forge_id, repository) in repositories {
        if let Err(error) = check_forge(state, owner, forge_id, &repository).await {
            let cause = error.into_cause();
            tracing::debug!("could not check {repository} for duties: {cause}");
        }
    }

    Ok(())
}

async fn check_forge(state: &AppState, owner: Uuid, forge_id: Uuid, repository: &str) -> ApiResult<()> {
    let forge = forges::find_owned(state, forge_id, owner).await?;
    let api = ForgeApi::from_row(&forge)?;
    let failed = |error: forges::ForgeError| error.into_api(api.kind, &api.base_url);
    let branch = api.default_branch(&state.http, repository).await.map_err(failed)?;
    let head = api.branch_head(&state.http, repository, &branch).await.map_err(failed)?;
    let runs = api.runs(&state.http, repository, RunQuery::Reference { reference: &branch, sha: None }).await.unwrap_or_default();
    let failed_run = runs.iter().find(|run| run.finished).filter(|run| run.conclusion == "failure");
    let issues = api.issues(&state.http, repository, "").await.unwrap_or_default();
    let newest_issue = issues.iter().filter_map(|issue| issue.updated_at).max();
    let marked = sqlx::query_as::<_, (Option<String>, Option<String>, Option<DateTime<Utc>>)>("select head, failed_run, issues_seen_at from duty_forge_marks where forge_id = $1 and repository = $2").bind(forge_id).bind(repository).fetch_optional(&state.pool).await?;

    sqlx::query(
        "insert into duty_forge_marks (forge_id, repository, head, failed_run, issues_seen_at) values ($1, $2, $3, $4, $5)
         on conflict (forge_id, repository) do update set head = excluded.head, failed_run = coalesce(excluded.failed_run, duty_forge_marks.failed_run),
             issues_seen_at = greatest(excluded.issues_seen_at, duty_forge_marks.issues_seen_at), checked_at = now()",
    )
    .bind(forge_id)
    .bind(repository)
    .bind(&head)
    .bind(failed_run.map(|run| run.id.clone()))
    .bind(newest_issue)
    .execute(&state.pool)
    .await?;

    let Some((marked_head, marked_failure, issues_seen_at)) = marked else {
        return Ok(());
    };
    let projects = sqlx::query_scalar::<_, Uuid>("select id from projects where owner = $1 and forge_id = $2 and repository = $3").bind(owner).bind(forge_id).bind(repository).fetch_all(&state.pool).await?;

    if marked_head.as_deref() != Some(head.as_str()) {
        let short: String = head.chars().take(7).collect();
        let moved = format!("{branch} of {repository} moved to {short}.");
        wake_for(state, owner, &projects, "push", &moved).await?;
        retest_after_push(state, owner, &projects, &moved).await?;
    }

    if let Some(run) = failed_run.filter(|run| marked_failure.as_deref() != Some(run.id.as_str())) {
        wake_for(state, owner, &projects, "ci_failure", &format!("The {} run on {branch} of {repository} failed: {}", run.title, run.url)).await?;
    }

    let changed: Vec<String> = issues.iter().filter(|issue| issue.updated_at.is_some_and(|updated| issues_seen_at.is_none_or(|seen| updated > seen))).map(|issue| format!("Issue #{} \"{}\" in {repository} was opened or updated: {}", issue.number, issue.title, issue.url)).collect();

    if !changed.is_empty() {
        wake_for(state, owner, &projects, "issue", &changed.join("\n")).await?;
    }

    Ok(())
}

async fn start_due(state: &AppState) -> ApiResult<()> {
    let due = sqlx::query_as::<_, (Uuid, Option<String>)>(sqlx::AssertSqlSafe(format!(
        "update duties set state = 'working', round_started_at = now(), updated_at = now()
         where holder_id in (
             select d.holder_id from duties d join {HOLDERS} h on h.id = d.holder_id
             where h.archived_at is null and d.state in ('sleeping', 'waiting_for_quota') and (not d.paused or d.wake_reason = 'run_now') and d.sleep_until <= now()
             order by d.sleep_until limit {DUE_BATCH} for update of d skip locked)
         returning holder_id, wake_reason",
    )))
    .fetch_all(&state.pool)
    .await?;

    let started: Vec<Uuid> = due.iter().map(|(holder_id, _)| *holder_id).collect();

    for (holder_id, wake_reason) in due {
        if let Err(error) = start_round(state, holder_id, wake_reason.as_deref()).await {
            let cause = error.into_cause();
            tracing::warn!("could not start a round of the duty of {holder_id}: {cause}");
            sqlx::query("update duties set state = 'sleeping', reason = $2, last_failure = $2, last_failed_at = now(), sleep_until = now() + make_interval(secs => wake_every_seconds), round_started_at = null where holder_id = $1")
                .bind(holder_id)
                .bind(cause.to_string())
                .execute(&state.pool)
                .await?;
        }
    }

    changed(state, &started).await?;

    Ok(())
}

async fn start_round(state: &AppState, holder_id: Uuid, wake_reason: Option<&str>) -> ApiResult<()> {
    let Some(duty) = load(state, holder_id).await? else {
        return Ok(());
    };

    if let Some(reason) = quota_shut(state, holder_id, &duty).await? {
        sqlx::query("update duties set state = 'waiting_for_quota', reason = $2, sleep_until = now() + make_interval(secs => $3), round_started_at = null, updated_at = now() where holder_id = $1")
            .bind(holder_id)
            .bind(reason)
            .bind(QUOTA_RECHECK_SECONDS as f64)
            .execute(&state.pool)
            .await?;

        return Ok(());
    }

    let session = sqlx::query_as::<_, (Uuid, Uuid)>(sqlx::AssertSqlSafe(format!("select c.id, c.node_id from {HOLDERS} h join conversations c on c.id = h.conversation_id where h.id = $1 and c.agent <> $2"))).bind(holder_id).bind(CHAT_AGENT).fetch_optional(&state.pool).await?;

    if let Some((conversation_id, node_id)) = session {
        sandbox_for(state, conversation_id, node_id).await?;
    }

    sqlx::query("update duties set reason = null, wake_detail = null where holder_id = $1").bind(holder_id).execute(&state.pool).await?;
    let why = match wake_reason {
        Some("started") => "Duty started.".to_string(),
        Some("run_now") => "Run now.".to_string(),
        Some("resumed") => "Duty resumed.".to_string(),
        Some("event") => format!("Woken by:\n{}", duty.wake_detail.as_deref().unwrap_or_default()),
        _ => "Woken by its timer.".to_string(),
    };
    let role = match (team_roles::page_of_duty(state, holder_id).await?, &duty.role) {
        (Some(page), _) => format!("\n\nYour role, read from the knowledge base at {} for this round:\n\n{}", page.path, page.body.trim()),
        (None, Some(name)) => format!("\n\nYour role {name} has no page in the knowledge base, so work from the duty alone this round."),
        (None, None) => String::new(),
    };
    let duty_text = format!("A round of your duty. {why}\n\nDuty: {}{role}", duty.text);
    let closing = "Work on it for this round, then end your turn. The next round starts on its own.";
    let prompt = |text: String| PromptRequest { text, origin: Some(DUTY_ORIGIN.to_string()), ..Default::default() };
    let assistant = sqlx::query_as::<_, (Uuid, Option<Uuid>, Option<Uuid>, String)>("select owner, group_id, conversation_id, name from assistants where id = $1").bind(holder_id).fetch_optional(&state.pool).await?;
    let Some((owner, group_id, chat, agent)) = assistant else {
        let owner = sqlx::query_scalar::<_, Uuid>("select owner from conversations where id = $1").bind(holder_id).fetch_one(&state.pool).await?;
        crate::prompts::send(state, owner, holder_id, prompt(format!("{duty_text}\n\n{closing}"))).await?;

        return Ok(());
    };
    let journal = sqlx::query_as::<_, (String, chrono::DateTime<chrono::Utc>)>("select path, updated_at from assistant_files where assistant_id = $1 and starts_with(path, 'journal/') order by updated_at desc limit $2")
        .bind(holder_id)
        .bind(JOURNAL_LISTED)
        .fetch_all(&state.pool)
        .await?;
    let listed: String = journal.iter().map(|(path, updated_at)| format!("\n- {path}, updated {}", updated_at.format("%-d %b %H:%M UTC"))).collect();
    let journal = match listed.is_empty() {
        true => String::new(),
        false => format!("\n\nJournal files, newest first:{listed}"),
    };
    let board = crate::swarm::round_board(state, owner, holder_id, duty.swarm_overseer).await?;
    let pages = match &board {
        Some(_) => round_pages(state, owner, Reader { sees_all: false, group_id }, Signer { chat: chat.unwrap_or(holder_id), group: group_id, agent }, &duty.text).await?,
        None => String::new(),
    };
    let board = board.unwrap_or_default();
    let usage = match duty.swarm_overseer {
        true => crate::swarm_usage::overseer_summary(state, owner).await?,
        false => String::new(),
    };
    let text = format!(
        "{pages}{duty_text}\n\nYour journal keeps one file per issue in your storage, at journal/<project>/<issue>.md. Before working on an issue, read its journal file with assistant_read_file. After, add what you tried and how it ended with assistant_write_file, so no later round repeats a dead end.{journal}{board}{usage}\n\n{closing}"
    );

    assistants::wake(state, owner, holder_id, prompt(text), &StartOverrides::default()).await?;

    Ok(())
}

async fn quota_shut(state: &AppState, holder_id: Uuid, duty: &Duty) -> ApiResult<Option<String>> {
    let used_today = tokens_today(state, holder_id).await?;

    if used_today >= duty.daily_token_cap {
        return Ok(Some(format!("{} tokens used today, over this duty's daily cap of {}.", grouped(used_today), grouped(duty.daily_token_cap))));
    }

    let session = sqlx::query_as::<_, (Uuid, String, Option<String>)>(sqlx::AssertSqlSafe(format!("select c.node_id, c.agent, c.account from {HOLDERS} h join conversations c on c.id = h.conversation_id where h.id = $1")))
        .bind(holder_id)
        .fetch_optional(&state.pool)
        .await?;
    let Some((node_id, agent, account)) = session.filter(|(_, agent, _)| agent != CHAT_AGENT) else {
        return Ok(None);
    };

    window_shut(state, node_id, parse_enum(&agent)?, account.as_deref(), duty.five_hour_limit, duty.weekly_limit, "this duty's").await
}

pub async fn window_shut(state: &AppState, node_id: Uuid, agent: AgentId, account: Option<&str>, five_hour_limit: f64, weekly_limit: f64, whose: &str) -> ApiResult<Option<String>> {
    let windows = account_usage::windows_of(state, node_id, agent, account).await?;

    Ok(windows_over(&windows, five_hour_limit, weekly_limit, whose).first().map(|(_, over)| format!("{over}.")))
}

pub fn windows_over<'a>(windows: &'a [UsageWindow], five_hour_limit: f64, weekly_limit: f64, whose: &str) -> Vec<(&'a UsageWindow, String)> {
    let limits = [("5-hour", FIVE_HOUR_WINDOW, five_hour_limit), ("Weekly", WEEKLY_WINDOW, weekly_limit)];

    limits
        .into_iter()
        .filter_map(|(label, name, limit)| {
            let window = windows.iter().find(|window| window.name == name && window.used_percent >= limit)?;

            Some((window, format!("{label} window at {}%, over {whose} limit of {}%", window.used_percent.round(), limit.round())))
        })
        .collect()
}

pub fn grouped(number: i64) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();

    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }

        grouped.push(digit);
    }

    grouped
}

#[cfg(test)]
mod tests {
    use super::{cargo_members, crate_dependencies, locked_down_vars, manifests_in, npm_dependencies, npm_workspaces, pnpm_workspace};

    fn git(dir: &std::path::Path, args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
        std::process::Command::new("git").args(args).current_dir(dir).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").envs(env.iter().copied()).output().unwrap()
    }

    #[test]
    fn a_team_agent_cannot_push_over_ssh_even_when_the_repository_names_an_ssh_command() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ssh-ran");
        let repository = dir.path().join("harbour");
        std::fs::create_dir(&repository).unwrap();
        git(&repository, &["init", "-q", "-b", "fix/focus-ring"], &[]);
        git(&repository, &["-c", "user.name=Sam", "-c", "user.email=sam@example.com", "commit", "-q", "--allow-empty", "-m", "Fix the focus ring"], &[]);
        git(&repository, &["remote", "add", "origin", "ssh://git@git.example.com/acme/harbour.git"], &[]);
        git(&repository, &["config", "core.sshCommand", &format!("touch {}; false", marker.display())], &[]);

        let pushed = git(&repository, &["push", "origin", "fix/focus-ring"], &locked_down_vars());
        let said = String::from_utf8_lossy(&pushed.stderr);

        assert!(!pushed.status.success(), "{said}");
        assert!(said.contains("Team agents cannot push or fetch over SSH"), "{said}");
        assert!(!marker.exists());
    }

    #[test]
    fn crate_dependencies_name_registry_crates_by_their_package_and_leave_out_path_and_git_ones() {
        let manifest = "[dependencies]\nserde = \"1\"\nlocal = { path = \"../local\" }\nforked = { git = \"https://git.example.com/forked\" }\nrenamed = { package = \"tokio\", version = \"1\" }\n\n[dev-dependencies]\nserde = \"1\"\n\n[workspace.dependencies]\nanyhow = \"1\"\n";

        assert_eq!(crate_dependencies(manifest), vec!["anyhow", "serde", "tokio"]);
    }

    #[test]
    fn npm_dependencies_cover_every_section_once_and_nothing_for_a_broken_manifest() {
        let manifest = r#"{"dependencies": {"left-pad": "^1"}, "devDependencies": {"vitest": "^3", "left-pad": "^1"}, "peerDependencies": {"svelte": "^5"}}"#;

        assert_eq!(npm_dependencies(manifest), vec!["left-pad", "svelte", "vitest"]);
        assert!(npm_dependencies("{ not json").is_empty());
    }

    #[test]
    fn npm_dependencies_leave_out_workspace_and_local_packages() {
        let manifest = r#"{"dependencies": {"@acme/ui": "workspace:*", "local-thing": "file:../thing", "linked": "link:../linked", "zod": "catalog:"}}"#;

        assert_eq!(npm_dependencies(manifest), vec!["zod"]);
    }

    #[test]
    fn manifests_in_matches_member_folders_one_level_for_a_star_and_any_depth_for_two_and_honours_exclusions() {
        let paths: Vec<String> = ["apps/web/package.json", "apps/web/nested/package.json", "packages/ui/kit/package.json", "packages/old/package.json", "apps/web/node_modules/x/package.json", "tools/package.json"].iter().map(|path| path.to_string()).collect();
        let patterns = vec!["apps/*".to_string(), "packages/**".to_string(), "!packages/old".to_string()];

        assert_eq!(manifests_in(&paths, &patterns, "package.json"), vec!["apps/web/package.json", "packages/ui/kit/package.json"]);
    }

    #[test]
    fn workspace_files_give_their_member_patterns_and_the_pnpm_catalogs_give_package_names() {
        let cargo = "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/scratch\"]\n";
        let pnpm = "packages:\n  - apps/*\ncatalog:\n  zod: ^4.0.0\ncatalogs:\n  web:\n    svelte: ^5.0.0\n";

        assert_eq!(cargo_members(cargo), vec!["crates/*", "!crates/scratch"]);
        assert_eq!(npm_workspaces(r#"{"workspaces": {"packages": ["apps/*"]}}"#), vec!["apps/*"]);
        assert_eq!(pnpm_workspace(pnpm), (vec!["apps/*".to_string()], vec!["zod".to_string(), "svelte".to_string()]));
    }
}
