use crate::api_access::includes_full_scope;
use crate::auth::AuthUser;
use crate::assistants;
use crate::chats::{self, CHAT_AGENT};
use crate::conversations::{self, require_signed_in_account};
use crate::error::{ApiError, ApiResult};
use crate::model_providers;
use crate::nodes::{node_has, node_offline};
use crate::state::AppState;
use crate::store::{CONVERSATION_COLUMNS, ConversationRow, append_event, find_owned, lock_owned, parse_enum, publish_queue};
use axum::Json;
use axum::extract::{Path, State};
use mycelium_proto::api::ContinueRequest;
use mycelium_proto::conversation::{AgentId, Conversation, EventKind};
use mycelium_proto::link::ControlToNode;
use mycelium_proto::routing::Routing;
use mycelium_proto::stream::StreamMessage;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

pub const ADOPT_SINCE: (u64, u64, u64) = (0, 10, 0);
pub const SUMMARY_MESSAGES: i64 = 8;
pub const SUMMARY_MESSAGE_LIMIT: usize = 1500;
const FILES_LISTED: i64 = 30;

pub struct Target {
    pub agent: String,
    pub account: Option<String>,
    pub provider_id: Option<Uuid>,
    pub model: Option<String>,
    pub node_id: Option<Uuid>,
    pub cwd: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedSwitch {
    #[serde(rename = "conversation")]
    _conversation: String,
    agent: Option<AgentId>,
    account: Option<String>,
    provider_id: Option<Uuid>,
    model: Option<String>,
    #[serde(default)]
    resume: bool,
}

#[derive(Deserialize, Serialize)]
struct PendingRunner {
    manager: Option<Uuid>,
    request: ManagedSwitch,
    #[serde(default)]
    swarm_reason: Option<String>,
}

pub async fn request(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<ContinueRequest>) -> ApiResult<Json<Conversation>> {
    if !user.scopes.as_deref().is_some_and(includes_full_scope) {
        user.require_full_access()?;
    }

    let account = request.account.as_deref().map(str::trim).filter(|account| !account.is_empty()).map(str::to_string);
    let target = Target { agent: request.agent, account, provider_id: request.provider_id, model: request.model, node_id: request.node_id, cwd: request.cwd };

    let (row, interrupted) = match request.routing {
        Some(routing) => crate::routing::choose(&state, user.id, id, routing, target).await?,
        None => {
            let interrupted = crate::prompts::interrupt(&state, user.id, id).await?;
            let row = continue_on(&state, user.id, id, target, None).await?;

            (row, interrupted)
        }
    };

    if interrupted {
        crate::prompts::pump(&state, id, false).await?;
    }

    Ok(Json(row.to_proto()?))
}

async fn provider_name(state: &AppState, provider_id: Option<Uuid>) -> ApiResult<Option<String>> {
    let Some(provider_id) = provider_id else {
        return Ok(None);
    };

    Ok(sqlx::query_scalar::<_, String>("select name from model_providers where id = $1").bind(provider_id).fetch_optional(&state.pool).await?)
}

pub async fn continue_on(state: &AppState, owner: Uuid, id: Uuid, target: Target, reason: Option<&str>) -> ApiResult<ConversationRow> {
    continue_with(state, owner, id, target, reason, json!({}), None).await
}

pub async fn continue_with(state: &AppState, owner: Uuid, id: Uuid, target: Target, reason: Option<&str>, detail: Value, routing: Option<Routing>) -> ApiResult<ConversationRow> {
    let (row, _) = continue_target(state, owner, id, target, reason, detail, routing, None).await?;

    Ok(row)
}

pub async fn switch_managed(state: &AppState, owner: Uuid, manager: Uuid, id: Uuid, request: ManagedSwitch) -> ApiResult<Value> {
    switch_runner(state, owner, id, PendingRunner { manager: Some(manager), request, swarm_reason: None }).await
}

pub async fn switch_swarm_agent(state: &AppState, owner: Uuid, id: Uuid, runner: crate::swarm_usage::SwarmRunner, reason: &str) -> ApiResult<Value> {
    let manager = find_owned(&state.pool, id, owner).await?.managed_by;
    let request = ManagedSwitch { _conversation: id.to_string(), agent: runner.agent, account: runner.account, provider_id: None, model: None, resume: true };

    switch_runner(state, owner, id, PendingRunner { manager, request, swarm_reason: Some(reason.to_string()) }).await
}

async fn switch_runner(state: &AppState, owner: Uuid, id: Uuid, pending: PendingRunner) -> ApiResult<Value> {
    let PendingRunner { manager, request, swarm_reason } = pending;

    if request.provider_id.is_some() && (request.agent.is_some() || request.account.is_some()) {
        return Err(ApiError::bad_request("runner_required", "Choose either a model provider or an agent account."));
    }

    let mut current = find_owned(&state.pool, id, owner).await?;

    if current.managed_by == manager && matches!(current.status.as_str(), "working" | "input") && crate::usage_limits::held_until(state, &current, None).await?.is_some() {
        crate::prompts::interrupt(state, owner, id).await?;
        current = find_owned(&state.pool, id, owner).await?;
    }

    let busy = !matches!(current.status.as_str(), "review" | "done" | "failed") || current.agent_active || state.hub.is_moving(id);

    if current.managed_by == manager && current.archived_at.is_none() && current.side_kind.as_deref() != Some("subagent") && busy {
        sqlx::query("update conversations set pending_runner = $2 where id = $1").bind(id).bind(sqlx::types::Json(PendingRunner { manager, request, swarm_reason })).execute(&state.pool).await?;

        return Ok(json!({"conversation": id, "switched": false, "pending": true}));
    }

    sqlx::query("update conversations set pending_runner = null where id = $1 and pending_runner is not null").bind(id).execute(&state.pool).await?;

    let nonempty = |value: Option<String>| value.map(|text| text.trim().to_string()).filter(|text| !text.is_empty());
    let target = Target {
        agent: match (request.provider_id, request.agent) {
            (Some(_), _) => CHAT_AGENT.to_string(),
            (None, Some(agent)) => agent.as_str().to_string(),
            (None, None) => String::new(),
        },
        account: nonempty(request.account),
        provider_id: request.provider_id,
        model: nonempty(request.model),
        node_id: None,
        cwd: None,
    };
    let (row, switched) = continue_target(state, owner, id, target, Some("managed_switch"), json!({}), None, Some((manager, request.resume))).await?;

    if let Some(reason) = swarm_reason.filter(|_| switched)
        && let Err(error) = crate::swarm_usage::moved(state, owner, id, &reason).await
    {
        let cause = error.into_cause();
        tracing::warn!("could not post that {id} moved to the swarm board: {cause}");
    }

    let mut result = json!({
        "conversation": id, "node_id": row.node_id, "agent": row.agent, "account": row.account,
        "provider_id": row.provider_id, "model": row.model, "switched": switched, "resume": "not_requested",
    });

    if request.resume {
        let attempt: ApiResult<bool> = async {
            if chats::is_chat(&row) {
                return chats::pump_queue(state, owner, id).await;
            }

            if !crate::prompts::has_queued(&state.pool, id).await? {
                return Ok(false);
            }

            publish_queue(state, owner, id).await?;
            crate::prompts::pump(state, id, false).await?;

            Ok(true)
        }.await;

        result["resume"] = json!(match attempt {
            Ok(true) => "accepted",
            Ok(false) => "no_pending_work",
            Err(error) => {
                result["resume_error"] = json!(error.message());
                "failed"
            }
        });
    }

    Ok(result)
}

pub async fn apply_pending_runner(state: &AppState, owner: Uuid, id: Uuid) {
    let taken = sqlx::query_scalar::<_, sqlx::types::Json<PendingRunner>>(
        "with taken as (select pending_runner from conversations where id = $1 and pending_runner is not null for update)
         update conversations set pending_runner = null from taken where id = $1 returning taken.pending_runner",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await;

    let pending = match taken {
        Ok(Some(sqlx::types::Json(pending))) => pending,
        Ok(None) => return,
        Err(error) => {
            tracing::warn!("could not read the runner {id} should switch to: {error}");

            return;
        }
    };

    let manager = pending.manager;
    let Err(error) = switch_runner(state, owner, id, pending).await else {
        return;
    };
    let Some(manager) = manager else {
        tracing::warn!("could not switch {id} to the runner the swarm asked for: {}", error.message());

        return;
    };
    let title = sqlx::query_scalar::<_, String>("select title from conversations where id = $1").bind(id).fetch_one(&state.pool).await.unwrap_or_default();
    let text = format!("Mycelium could not switch {title} ({id}) to the runner this conversation asked for when its turn ended, so it stays on its current runner: {}", error.message());

    if let Err(told) = crate::watches::tell(state, owner, manager, text, crate::watches::EVENT_ORIGIN).await {
        let cause = told.into_cause();
        tracing::warn!("could not tell {} that {id} did not switch runner: {}", manager, cause);
    }
}

async fn continue_target(state: &AppState, owner: Uuid, id: Uuid, mut target: Target, reason: Option<&str>, detail: Value, routing: Option<Routing>, managed: Option<(Option<Uuid>, bool)>) -> ApiResult<(ConversationRow, bool)> {
    let before = crate::store::find_owned(&state.pool, id, owner).await?;
    let scratch_folder = before.scratch.then(|| before.cwd.clone());
    let from_chat = chats::is_chat(&before);
    let retry = managed.is_some_and(|(_, resume)| resume) && !from_chat && before.status == "failed";
    let mut switched = true;

    if let Some((manager, _)) = managed {
        if before.managed_by != manager || before.archived_at.is_some() || before.side_kind.as_deref() == Some("subagent") {
            return Err(ApiError::conflict("managed_required", "Only an active, writable conversation you manage can switch runners."));
        }

        if !matches!(before.status.as_str(), "review" | "done" | "failed") || before.agent_active || state.hub.is_moving(id) {
            return Err(ApiError::conflict("conversation_busy", "The conversation is busy. Wait for its turn, approval or move to finish."));
        }

        if from_chat != target.provider_id.is_some() {
            return Err(ApiError::bad_request("runner_kind", "Choose a provider for a model chat or an agent account for a workspace conversation."));
        }

        if let Some(provider_id) = target.provider_id {
            let provider = model_providers::find_owned(state, provider_id, owner).await?;
            let model = target.model.or(provider.default_model).ok_or_else(|| ApiError::bad_request("model_required", "Choose a model for this chat."))?;
            target.model = Some(model);
        } else {
            target = crate::routing::same_node_target(state, &before, target).await?;
        }

        switched = before.agent != target.agent || before.account != target.account || before.provider_id != target.provider_id
            || target.model.as_ref().is_some_and(|model| before.model.as_ref() != Some(model)) || before.routing.is_some();

        if !switched && !retry {
            return Ok((before, false));
        }
    }

    let to_chat = target.agent == CHAT_AGENT;

    if from_chat && to_chat && reason.is_none() {
        return Err(ApiError::bad_request("already_a_chat", "This is already a chat. Change its model in the message box."));
    }

    if target.agent == AgentId::Opencode.as_str() && target.model.is_none() && target.account != before.account && let Some(account) = &target.account {
        target.model = crate::opencode::first_model(state, target.node_id.unwrap_or(before.node_id), account).await?;
    }

    let by_account = !from_chat && before.agent == target.agent && target.node_id.is_none_or(|node_id| node_id == before.node_id);

    let changing_account = before.account != target.account;
    let changing_model = target.model.as_ref().is_some_and(|model| before.model.as_ref() != Some(model));

    if managed.is_none() && by_account && !changing_account && !changing_model && before.routing.is_none() {
        return Err(ApiError::conflict("same_target", "This conversation already runs there. Choose another account or model."));
    }

    let before_provider_name = provider_name(state, before.provider_id).await?;
    let before_node_name = sqlx::query_scalar::<_, String>("select name from nodes where id = $1").bind(before.node_id).fetch_one(&state.pool).await?;
    let from = json!({
        "agent": before.agent, "account": before.account, "provider_id": before.provider_id, "provider_name": before_provider_name, "model": before.model,
        "node_id": before.node_id, "node_name": before_node_name, "cwd": before.cwd, "project_id": before.project_id, "scratch": before.scratch,
    });

    let handoff = if by_account || to_chat {
        None
    } else {
        let agent: AgentId = parse_enum(&target.agent).map_err(|_| ApiError::bad_request("agent_unknown", "Choose Claude Code, Codex, Mistral Vibe, OpenCode or a chat model to continue on."))?;
        let earlier = if from_chat { earlier_workspace(&state.pool, id).await? } else { None };
        let node_id = target.node_id.or_else(|| earlier.as_ref().and_then(|earlier| earlier["node_id"].as_str()?.parse().ok())).unwrap_or(before.node_id);
        let own_folder = assistants::folder_of(id);
        let earlier_cwd = earlier.as_ref().and_then(|earlier| earlier["cwd"].as_str()).filter(|cwd| !cwd.is_empty()).map(str::to_string);
        let earlier_was_scratch = earlier.as_ref().is_some_and(|earlier| earlier["scratch"] == json!(true) || (earlier.get("scratch").is_none() && earlier_cwd.as_deref() == Some(own_folder.as_str())));
        let restores_scratch = from_chat && target.cwd.is_none() && (earlier_was_scratch || (earlier_cwd.is_none() && target.node_id.is_some()));
        let cwd = if restores_scratch { Some(own_folder) } else { target.cwd.clone().or(earlier_cwd).filter(|cwd| !cwd.is_empty()).or_else(|| (!from_chat).then(|| before.cwd.clone())) };

        let Some(cwd) = cwd else {
            return Err(ApiError::bad_request("folder_required", "Choose a node and folder to continue on."));
        };

        let node_name = sqlx::query_scalar::<_, String>("select name from nodes where id = $1 and created_by = $2 and revoked_at is null").bind(node_id).bind(owner).fetch_optional(&state.pool).await?;
        let Some(node_name) = node_name else {
            return Err(ApiError::not_found("That node"));
        };
        let available = crate::opencode::startable(state, node_id, &target.agent).await?;

        if available == Some(false) {
            return Err(ApiError::conflict("agent_unavailable", format!("{} is not installed on that node. Install it there or choose another node.", target.agent)));
        }

        if let Some(account) = &target.account {
            require_signed_in_account(state, node_id, agent, account).await?;
        }

        if node_id != before.node_id && !before.scratch && !from_chat && crate::git::relay(state, node_id, cwd.clone(), mycelium_proto::link::GitCommand::Register).await.is_err() {
            return Err(ApiError::conflict("folder_missing", format!("The folder {cwd} is not on {node_name}. Move the conversation to {node_name} first, then choose this account.")));
        }

        let earlier_project = earlier.as_ref().filter(|earlier| earlier["node_id"].as_str() == Some(node_id.to_string().as_str())).and_then(|earlier| earlier["project_id"].as_str()?.parse::<Uuid>().ok());
        let project_id = if node_id == before.node_id { before.project_id } else { earlier_project };
        let scratch = if from_chat { restores_scratch } else { before.scratch };

        Some((node_id, cwd, node_name, project_id, scratch, restores_scratch))
    };

    if by_account {
        let agent: AgentId = parse_enum(&before.agent)?;

        if let Some(account) = &target.account {
            require_signed_in_account(state, before.node_id, agent, account).await?;
        }

        if changing_account {
            let version = sqlx::query_scalar::<_, String>("select version from nodes where id = $1").bind(before.node_id).fetch_one(&state.pool).await?;

            if !node_has(&version, ADOPT_SINCE) {
                return Err(ApiError::conflict("node_outdated", format!("Update {before_node_name} to continue on another account.")));
            }
        }
    }

    let chat_setup = if to_chat {
        let Some(provider_id) = target.provider_id else {
            return Err(ApiError::bad_request("model_required", "Choose a model for this chat."));
        };
        let provider = model_providers::find_owned(state, provider_id, owner).await?;
        let Some(model) = target.model.clone().or(provider.default_model.clone()) else {
            return Err(ApiError::bad_request("model_required", "Choose a model for this chat."));
        };
        let chat_node = if managed.is_some() { before.node_id } else { chats::chat_node(state, owner).await? };

        Some((provider, model, chat_node))
    } else {
        None
    };

    let mut tx = state.pool.begin().await?;
    lock_owned(&mut tx, id, owner).await?;

    if managed.is_some() || reason.is_none() || routing.is_some() {
        sqlx::query("update conversations set routing = $2 where id = $1").bind(id).bind(routing.map(Routing::as_str)).execute(&mut *tx).await?;
    }

    let moved = handoff.as_ref().map(|(node_id, _, node_name, ..)| (*node_id != before.node_id).then_some((*node_id, node_name.clone()))).flatten();

    let mut row;
    let payload;

    if by_account {
        row = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!("update conversations set account = $2, model = coalesce($3, model) where id = $1 returning {CONVERSATION_COLUMNS}")))
            .bind(id)
            .bind(&target.account)
            .bind(&target.model)
            .fetch_one(&mut *tx)
            .await?;
        let kind = if changing_account { "account" } else { "model" };
        payload = json!({"kind": kind, "agent": target.agent, "account": target.account, "model": row.model, "from": from, "reason": reason});
    } else if to_chat {
        let Some((provider, model, chat_node)) = chat_setup else {
            return Err(ApiError::bad_request("model_required", "Choose a model for this chat."));
        };

        row = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!(
            "update conversations set agent = $2, account = null, provider_id = $3, model = $4, node_id = $5,
                 cwd = case when $6 then cwd else '' end, project_id = case when $6 then project_id end, scratch = $6 and scratch, options = null, mode = null,
                 previous_session_ids = case when acp_session_id is null then previous_session_ids else array_append(previous_session_ids, acp_session_id) end, acp_session_id = null
             where id = $1 returning {CONVERSATION_COLUMNS}"
        )))
        .bind(id)
        .bind(CHAT_AGENT)
        .bind(provider.id)
        .bind(&model)
        .bind(chat_node)
        .bind(managed.is_some())
        .fetch_one(&mut *tx)
        .await?;
        payload = json!({"kind": if from_chat { "model" } else { "handoff" }, "agent": CHAT_AGENT, "provider_id": provider.id, "provider_name": provider.name, "model": model, "from": from, "reason": reason});
    } else {
        let Some((node_id, cwd, _, project_id, scratch, restores_scratch)) = handoff else {
            return Err(ApiError::bad_request("folder_required", "Choose a node and folder to continue on."));
        };

        row = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!(
            "update conversations set agent = $2, account = $3, provider_id = null, model = $7, node_id = $4, cwd = $5, project_id = $6, scratch = $8,
                 options = case when agent = $2 then options else null end, mode = case when agent = $2 then mode else null end,
                 previous_session_ids = case when acp_session_id is null then previous_session_ids else array_append(previous_session_ids, acp_session_id) end, acp_session_id = null
             where id = $1 returning {CONVERSATION_COLUMNS}"
        )))
        .bind(id)
        .bind(&target.agent)
        .bind(&target.account)
        .bind(node_id)
        .bind(&cwd)
        .bind(project_id)
        .bind(&target.model)
        .bind(scratch)
        .fetch_one(&mut *tx)
        .await?;

        if restores_scratch && !state.hub.send(node_id, ControlToNode::WriteFolder { root: cwd.clone(), files: Vec::new(), replace: true }) {
            return Err(node_offline());
        }

        payload = json!({
            "kind": "handoff", "agent": target.agent, "account": target.account, "model": target.model, "cwd": cwd,
            "node_id": moved.as_ref().map(|(id, _)| id), "node_name": moved.as_ref().map(|(_, name)| name), "from": from, "reason": reason,
        });
    }

    let mut payload = payload;

    if let (Some(payload), Some(detail)) = (payload.as_object_mut(), detail.as_object()) {
        payload.extend(detail.clone());
    }

    let event = append_event(&mut tx, id, EventKind::Continued, &payload, None).await?;
    if retry {
        row = crate::prompts::prepare_retry(&mut tx, id, true).await?.0;
    }

    let closed_session = managed.is_some() && !from_chat && state.hub.has_session(before.node_id, id);

    if closed_session {
        state.hub.send(before.node_id, ControlToNode::CloseSession { conversation_id: id });
        state.hub.remove_session(before.node_id, id);
    }

    tx.commit().await?;

    if closed_session {
        crate::store::publish_node(state, before.node_id).await?;
    }

    if let Some(((node_id, _), folder)) = moved.zip(scratch_folder.clone()) {
        assistants::copy_between_nodes(state, before.node_id, node_id, &folder).await?;
    }

    if managed.is_none() && !from_chat {
        state.hub.send(before.node_id, ControlToNode::CloseSession { conversation_id: id });
        state.remove_session(before.node_id, id).await?;
    }

    if let Some(folder) = scratch_folder && (!from_chat && to_chat || row.node_id != before.node_id) && !conversations::scratch_folder_in_use(state, before.node_id, &folder).await? {
        state.hub.send(before.node_id, ControlToNode::DeleteFolder { root: folder });
    }

    if let Some(event) = event {
        state.publish(Some(owner), StreamMessage::Event(event));
    }

    state.publish(Some(owner), StreamMessage::Conversation(row.to_proto()?));

    Ok((row, switched))
}

async fn earlier_workspace(pool: &sqlx::PgPool, id: Uuid) -> ApiResult<Option<Value>> {
    let found = sqlx::query_scalar::<_, sqlx::types::Json<Value>>(
        "select payload->'from' from events where conversation_id = $1 and kind = 'continued' and payload->'from'->>'agent' in ('claude', 'codex', 'vibe', 'opencode') order by seq desc limit 1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;

    Ok(found.map(|found| found.0))
}

pub async fn last_handoff_marker(state: &AppState, id: Uuid) -> ApiResult<Option<i64>> {
    let seq = sqlx::query_scalar::<_, i64>("select seq from events where conversation_id = $1 and ((kind = 'continued' and payload->>'kind' = 'handoff') or (kind = 'error' and payload ? 'from')) order by seq desc limit 1").bind(id).fetch_optional(&state.pool).await?;

    Ok(seq)
}

pub async fn pending_handoff(state: &AppState, id: Uuid) -> ApiResult<Option<i64>> {
    let unstarted = sqlx::query_scalar::<_, bool>("select acp_session_id is null and agent <> $2 from conversations where id = $1").bind(id).bind(CHAT_AGENT).fetch_optional(&state.pool).await?;

    if unstarted != Some(true) {
        return Ok(None);
    }

    let Some(marker) = last_handoff_marker(state, id).await? else {
        return Ok(None);
    };
    let delivered = sqlx::query_scalar::<_, bool>("select exists (select 1 from events where conversation_id = $1 and kind = 'user_message' and seq > $2)").bind(id).bind(marker).fetch_one(&state.pool).await?;

    Ok(if delivered { None } else { Some(marker) })
}

pub async fn recent_turns(state: &AppState, id: Uuid, before_seq: i64, limit: i64) -> ApiResult<Vec<String>> {
    let said = sqlx::query_as::<_, (String, String)>(
        "select * from (
            select e.kind, s.text, s.seq from search_entries s join events e on e.conversation_id = s.conversation_id and e.seq = s.seq
            where s.conversation_id = $1 and s.seq < $2 order by s.seq desc limit $3
         ) recent order by seq",
    )
    .bind(id)
    .bind(before_seq)
    .bind(limit)
    .fetch_all(&state.pool)
    .await?;

    Ok(said.into_iter().map(|(kind, text)| format!("{}: {}", if kind == "user_message" { "User" } else { "Agent" }, text.chars().take(SUMMARY_MESSAGE_LIMIT).collect::<String>())).collect())
}

fn side_label(agent: &str, account: Option<&str>, provider_name: Option<&str>, model: Option<&str>) -> String {
    match parse_enum::<AgentId>(agent) {
        Ok(agent) => format!("{}{}", agent.display_name(), account.map(|account| format!(" ({account})")).unwrap_or_default()),
        Err(_) => [provider_name, model].into_iter().flatten().collect::<Vec<_>>().join(" "),
    }
}

pub async fn todo_section(state: &AppState, id: Uuid) -> ApiResult<Option<String>> {
    let todos = sqlx::query_scalar::<_, sqlx::types::Json<Value>>("select payload->'update'->'entries' from events where conversation_id = $1 and kind = 'acp_update' and payload->'update'->>'sessionUpdate' = 'plan' order by seq desc limit 1").bind(id).fetch_optional(&state.pool).await?;
    let todo_lines: Vec<String> = todos
        .iter()
        .filter_map(|todos| todos.0.as_array())
        .flatten()
        .filter_map(|entry| {
            let line = format!("- [{}] {}", entry["status"].as_str().unwrap_or("pending"), entry["content"].as_str()?);

            Some(match entry["description"].as_str() {
                Some(description) => format!("{line}\n  {description}"),
                None => line,
            })
        })
        .collect();

    Ok((!todo_lines.is_empty()).then(|| format!("The current to-do list. Keep it up to date with set_todos:\n{}", todo_lines.join("\n"))))
}

pub async fn handoff(state: &AppState, id: Uuid, before_seq: i64) -> ApiResult<String> {
    let marker = sqlx::query_scalar::<_, sqlx::types::Json<Value>>("select payload from events where conversation_id = $1 and seq = $2").bind(id).bind(before_seq).fetch_optional(&state.pool).await?.map(|found| found.0).unwrap_or(Value::Null);
    let from = &marker["from"];
    let text_of = |value: &Value| value.as_str().map(str::to_string);
    let from_label = side_label(from["agent"].as_str().unwrap_or_default(), text_of(&from["account"]).as_deref(), text_of(&from["provider_name"]).as_deref(), text_of(&from["model"]).as_deref());
    let title = sqlx::query_as::<_, (String, String, String)>("select c.title, c.cwd, n.name from conversations c join nodes n on n.id = c.node_id where c.id = $1").bind(id).fetch_one(&state.pool).await?;
    let goal = sqlx::query_scalar::<_, String>("select text from goals where conversation_id = $1").bind(id).fetch_optional(&state.pool).await?;
    let first = sqlx::query_scalar::<_, String>(
        "select s.text from search_entries s join events e on e.conversation_id = s.conversation_id and e.seq = s.seq
         where s.conversation_id = $1 and s.seq < $2 and e.kind = 'user_message' order by s.seq limit 1",
    )
    .bind(id)
    .bind(before_seq)
    .fetch_optional(&state.pool)
    .await?;
    let files = sqlx::query_scalar::<_, String>(
        "select path from (
            select location->>'path' as path, max(e.seq) as last
            from events e, jsonb_array_elements(case when jsonb_typeof(e.payload->'update'->'locations') = 'array' then e.payload->'update'->'locations' else '[]'::jsonb end) location
            where e.conversation_id = $1 and e.seq < $2 and e.kind = 'acp_update' and e.payload->'update'->>'sessionUpdate' = 'tool_call' and location->>'path' is not null
            group by 1 order by last desc limit $3
         ) touched order by path",
    )
    .bind(id)
    .bind(before_seq)
    .bind(FILES_LISTED)
    .fetch_all(&state.pool)
    .await?;
    let turns = recent_turns(state, id, before_seq, SUMMARY_MESSAGES).await?;
    let total = sqlx::query_scalar::<_, i64>("select count(*) from search_entries s join events e on e.conversation_id = s.conversation_id and e.seq = s.seq where s.conversation_id = $1 and s.seq < $2").bind(id).bind(before_seq).fetch_one(&state.pool).await?;
    let earlier = total - turns.len() as i64;
    let mut parts = vec![format!("This conversation continues from {from_label}. You are taking over the same conversation; the person sees one thread.")];
    let mut about = vec![format!("Title: {}", title.0)];

    if marker["agent"] != CHAT_AGENT {
        about.push(format!("Folder: {} on {}", title.1, title.2));
    }

    if let Some(goal) = goal {
        about.push(format!("Goal: {goal}"));
    }

    parts.push(about.join("\n"));

    if let Some(first) = first {
        parts.push(format!("The original request:\n{}", first.chars().take(SUMMARY_MESSAGE_LIMIT).collect::<String>()));
    }

    if let Some(todos) = todo_section(state, id).await? {
        parts.push(todos);
    }

    if !files.is_empty() {
        parts.push(format!("Files touched so far:\n{}", files.iter().map(|path| format!("- {path}")).collect::<Vec<_>>().join("\n")));
    }

    if !turns.is_empty() {
        parts.push(format!("The most recent messages, verbatim:\n\n{}", turns.join("\n\n")));
    }

    if earlier > 0 {
        parts.push(format!("There are {earlier} earlier messages. Call read_earlier_turns to read them."));
    }

    Ok(parts.join("\n\n"))
}
