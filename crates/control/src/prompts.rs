use crate::attachments;
use crate::auth::AuthUser;
use crate::chat_tools;
use crate::chats;
use crate::client_tools::{self, ClientTool};
use crate::continuation::{self, Target};
use crate::error::{ApiError, ApiResult};
use crate::conversations::derived_title;
use crate::idempotency;
use crate::instructions;
use crate::nodes::{STEERING_SINCE, node_has, node_offline};
use crate::state::{AppState, RunningCommandAnswer, SteerAnswer, UnacknowledgedPrompt};
use crate::store::{CONVERSATION_COLUMNS, ConversationRow, TURN_HAS_ENDED, append_event, enqueue, merge_queue, parse_enum, find_owned, lock_owned, publish_queue, queue_of, set_status};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use mycelium_proto::api::{ConfigRequest, ModelChoice, MoveQueuedRequest, PatchQueueRequest, PermissionAnswer, PromptRequest, RevokePermissionRequest};
use mycelium_proto::conversation::{AgentId, Attachment, Conversation, ConversationStatus, EventKind, QueuedPrompt};
use mycelium_proto::link::ControlToNode;
use mycelium_proto::routing::Routing;
use mycelium_proto::stream::StreamMessage;
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

const NODE_NOT_CONNECTED: &str = "The node is not connected. Your message is queued and goes as soon as it reconnects.";
const LATE_STEER_WINDOW: Duration = Duration::from_secs(120);
const RUNNING_COMMAND_WAIT: Duration = Duration::from_secs(3);
const INTERRUPT_WAIT: Duration = Duration::from_secs(10);
const LOADS_TOOLS_AT_START: [AgentId; 2] = [AgentId::Codex, AgentId::Vibe];
const RETRY_TEXT: &str = "Continue from where you stopped.";

#[derive(PartialEq, sqlx::FromRow)]
struct LockedTurn {
    owner: Uuid,
    node_id: Uuid,
    archived: bool,
    held: bool,
    idle: bool,
    agent: String,
    cwd: String,
    acp_session_id: Option<String>,
    account: Option<String>,
    model: Option<String>,
    continuation: Option<i64>,
}

enum Pumped {
    Done,
    RestartDue { node_id: Uuid },
    TranscriptDue { node_id: Uuid, cwd: String, session_id: String },
}

#[derive(Default)]
struct Checked {
    runs_command: Option<bool>,
    transcript: bool,
}

pub async fn pump(state: &AppState, conversation_id: Uuid, first_start: bool) -> ApiResult<()> {
    let mut checked = Checked::default();
    let mut pumped = deliver_next(state, conversation_id, first_start, &checked).await?;

    if matches!(pumped, Pumped::Done) {
        return Ok(());
    }

    let state = state.clone();

    tokio::spawn(async move {
        loop {
            match pumped {
                Pumped::Done => return,
                Pumped::RestartDue { node_id } => {
                    let answer = state.ask_node::<RunningCommandAnswer>(node_id, RUNNING_COMMAND_WAIT, |request_id| ControlToNode::FindRunningCommand { request_id, conversation_id }).await;
                    checked.runs_command = Some(answer.is_some_and(|answer| answer.running));
                }
                Pumped::TranscriptDue { node_id, cwd, session_id } => {
                    crate::transcripts::restore_if_missing(&state, node_id, &cwd, &session_id).await;
                    checked.transcript = true;
                }
            }

            pumped = match deliver_next(&state, conversation_id, first_start, &checked).await {
                Ok(pumped) => pumped,
                Err(error) => {
                    tracing::warn!("could not send the next message of {conversation_id}: {}", error.into_cause());

                    return;
                }
            };
        }
    });

    Ok(())
}

async fn deliver_next(state: &AppState, conversation_id: Uuid, first_start: bool, checked: &Checked) -> ApiResult<Pumped> {
    if state.hub.is_moving(conversation_id) {
        return Ok(Pumped::Done);
    }

    if !first_start {
        crate::routing::before_turn(state, conversation_id).await;
    }

    let lock_turn = format!(
        "select owner, node_id, archived_at is not null as archived, exists (select 1 from swarm_holds h where h.conversation_id = conversations.id and h.holds_queue) as held,
                (acp_session_id is not null or exists (select 1 from events where conversation_id = conversations.id and ((kind = 'continued' and payload->>'kind' not in ('any_node', 'scratch')) or (kind = 'error' and payload ? 'from')))) and (status in ('review', 'done') or (status in ('working', 'input') and {TURN_HAS_ENDED})) as idle,
                agent, cwd, acp_session_id, account, model, (select max(seq) from events where conversation_id = $1 and kind = 'continued') as continuation
         from conversations where id = $1 for update",
    );
    let mut tx = state.pool.begin().await?;
    let locked = sqlx::query_as::<_, LockedTurn>(sqlx::AssertSqlSafe(lock_turn.as_str()))
    .bind(conversation_id)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(locked) = locked else {
        return Ok(Pumped::Done);
    };
    let LockedTurn { owner, node_id, archived, held, idle, agent, .. } = &locked;
    let (owner, node_id) = (*owner, *node_id);

    if *archived || *held || !(*idle || first_start) || agent == chats::CHAT_AGENT {
        return Ok(Pumped::Done);
    }

    if !state.hub.is_online(node_id) {
        let waiting = sqlx::query_scalar::<_, bool>("select exists (select 1 from queued_prompts where conversation_id = $1)").bind(conversation_id).fetch_one(&mut *tx).await?;

        if waiting {
            tracing::warn!("node {node_id} is not connected, so the queued messages of {conversation_id} wait for it to greet the control plane");
        }

        return Ok(Pumped::Done);
    }

    let next = sqlx::query_as::<_, (Uuid, String, sqlx::types::Json<Vec<Attachment>>, Option<String>, Option<i64>)>("select id, text, attachments, origin, returned_event from queued_prompts where conversation_id = $1 and not editing order by position limit 1 for update")
        .bind(conversation_id)
        .fetch_optional(&mut *tx)
        .await?;
    tx.rollback().await?;

    let Some((prompt_id, text, sqlx::types::Json(attachments), origin, returned_event)) = next else {
        return Ok(Pumped::Done);
    };

    if !first_start {
        let row = find_owned(&state.pool, conversation_id, owner).await?;

        if let Some(until) = crate::usage_limits::held_until(state, &row, origin.as_deref()).await? {
            crate::usage_limits::resume_once_free(state, &row, until).await?;

            return Ok(Pumped::Done);
        }
    }

    let handoff_marker = continuation::pending_handoff(state, conversation_id).await?;
    let carried = match handoff_marker {
        Some(_) => None,
        None if crate::todos::carried_and_unsent(state, conversation_id).await? => continuation::todo_section(state, conversation_id).await?,
        None => None,
    };
    let board = match text.starts_with('/') {
        true => None,
        false => Box::pin(crate::swarm::managed_round_board(state, owner, conversation_id, &text)).await?,
    };
    let round_text = match board {
        Some(board) => format!("{}\n\n{text}", board.trim_start()),
        None => text.clone(),
    };
    let sent_text = match (handoff_marker, carried) {
        (Some(marker), _) => format!("{}\n\n{round_text}", continuation::handoff(state, conversation_id, marker).await?),
        (None, Some(todos)) => format!("{todos}\n\n{round_text}"),
        (None, None) => round_text,
    };
    let loaded = attachments::for_node(state, &attachments).await?;
    let loads_tools_at_start = LOADS_TOOLS_AT_START.iter().any(|loads| loads.as_str() == agent);
    let has_session = state.hub.has_session(node_id, conversation_id);
    let runs_outdated = has_session && (instructions::on_older_revision(state, conversation_id).await? || (loads_tools_at_start && crate::mcp::tool_changes::gained_a_tool(state, conversation_id).await?));
    let restarts_at_once = !has_session || state.hub.secrets_stale(conversation_id) || state.hub.provider_stale(conversation_id);

    let agents_work = runs_outdated && !restarts_at_once && crate::link::has_agents_out(state, conversation_id).await?;

    if runs_outdated && !restarts_at_once && !agents_work && checked.runs_command.is_none() {
        return Ok(Pumped::RestartDue { node_id });
    }

    let starts_session = restarts_at_once || (runs_outdated && !agents_work && checked.runs_command != Some(true));

    if starts_session
        && !checked.transcript
        && let Some(session_id) = &locked.acp_session_id
        && crate::transcripts::is_stored(state, node_id, session_id).await?
    {
        return Ok(Pumped::TranscriptDue { node_id, cwd: locked.cwd.clone(), session_id: session_id.clone() });
    }

    let reloads = starts_session && has_session && (runs_outdated || state.hub.provider_stale(conversation_id));
    let session = match starts_session {
        true => Some((instructions::session_layer(state, conversation_id).await?, crate::assistants::secret_env(state, conversation_id).await?, parse_enum(agent)?, crate::duties::sandbox_for(state, conversation_id, node_id).await?)),
        false => None,
    };

    let mut tx = state.pool.begin().await?;
    let current = sqlx::query_as::<_, LockedTurn>(sqlx::AssertSqlSafe(lock_turn.as_str())).bind(conversation_id).fetch_optional(&mut *tx).await?;

    if current.as_ref() != Some(&locked) || state.hub.is_moving(conversation_id) {
        return Ok(Pumped::Done);
    }

    let taken = sqlx::query("delete from queued_prompts where id = $1").bind(prompt_id).execute(&mut *tx).await?;

    if taken.rows_affected() == 0 {
        return Ok(Pumped::Done);
    }

    let from_goal = origin.as_deref() == Some(crate::goals::GOAL_ORIGIN);
    let mut message = json!({"text": text, "prompt_id": prompt_id, "attachments": attachments});

    if let Some(shown) = returned_event {
        message["redelivery_of"] = json!(shown);
    }

    if let Some(marked) = origin.as_deref() {
        message["origin"] = json!(marked);
    }

    if from_goal {
        message["origin"] = json!(crate::goals::GOAL_ORIGIN);
        message["sent_at"] = json!(chrono::Utc::now());
        let (nudge, why) = crate::goals::sending(&mut *tx, conversation_id).await?;
        message["nudge"] = json!(nudge);
        message["why"] = json!(why);
    }

    let event = append_event(&mut tx, conversation_id, EventKind::UserMessage, &message, None).await?;

    sqlx::query("update conversations set predicted_title = coalesce(predicted_title, $2), title = case when title_user_set then title else coalesce(predicted_title, $2) end where id = $1")
        .bind(conversation_id)
        .bind(derived_title(&text, &attachments))
        .execute(&mut *tx)
        .await?;

    let row = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!("update conversations set status = 'working', agent_active = true, last_activity_at = now(), updated_at = now(), resume_at = null, snoozed_until = null where id = $1 returning {CONVERSATION_COLUMNS}")))
        .bind(conversation_id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;

    if let Some((instructions, env, agent, sandbox)) = session {
        let LockedTurn { cwd, acp_session_id, account, model, .. } = locked;

        if let Err(error) = state.add_session(node_id, conversation_id).await {
            let cause = error.into_cause();
            tracing::warn!("could not publish the new session of {conversation_id}: {}", cause);
        }

        state.hub.secrets_fresh(conversation_id);
        let (mcp_token, tool_fingerprints) = crate::mcp_tokens::mint(state, node_id, conversation_id).await?;
        let provider = crate::opencode::provider_for(state, conversation_id, agent, account.as_deref()).await?;
        state.hub.provider_fresh(conversation_id);
        state.hub.start_session(node_id, ControlToNode::StartSession { conversation_id, agent, cwd, resume: acp_session_id, fork: false, account, instructions, reload: reloads, env, model, mcp_token, tool_fingerprints, provider, sandboxed: sandbox.on, docker: sandbox.docker, assistant: row.assistant_id.is_some() });
    } else {
        crate::firewall::introduce(state, node_id, conversation_id).await?;
    }

    let environment_notes = state.hub.take_notes_for_agent(conversation_id);
    let sent_text = match environment_notes.is_empty() {
        true => sent_text,
        false => format!("{}\n\n{sent_text}", environment_notes.join("\n")),
    };

    state.hub.await_prompt_acknowledgement(UnacknowledgedPrompt { node_id, conversation_id, prompt_id, text: sent_text.clone(), attachments });
    state.hub.send(node_id, ControlToNode::Prompt { conversation_id, prompt_id, text: sent_text, attachments: loaded });

    if let Some(event) = event {
        state.publish(Some(owner), StreamMessage::Event(event));
    }

    state.publish(Some(owner), StreamMessage::Conversation(row.to_proto()?));
    crate::swarm::changed(state, owner);
    publish_queue(state, owner, conversation_id).await?;

    if from_goal {
        crate::goals::delivered(state, conversation_id).await?;
    }

    Ok(Pumped::Done)
}

pub enum Sent {
    Delivered,
    QueuedWhileBusy,
    QueuedForOfflineNode,
}

#[derive(serde::Deserialize)]
pub struct PromptWithTools {
    #[serde(flatten)]
    request: PromptRequest,
    #[serde(default)]
    client_tools: Vec<ClientTool>,
}

pub async fn prompt(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(body): Json<PromptWithTools>) -> ApiResult<Response> {
    let PromptWithTools { request, client_tools: declared } = body;
    let entry = idempotency::enter(&state, id, request.client_id).await?;
    let claim = match entry {
        idempotency::Entry::Repeat(_) => return Ok(StatusCode::NO_CONTENT.into_response()),
        idempotency::Entry::InFlight => return Err(idempotency::in_flight()),
        idempotency::Entry::Fresh(claim) => claim,
    };
    let outcome = async {
        let declared = client_tools::checked(declared)?;

        client_tools::declare(&state, user.id, id, &declared).await?;
        crate::swarm_usage::release(&state, user.id, id).await?;

        send(&state, user.id, id, request).await
    }
    .await;
    let sent = idempotency::settle(claim, outcome, |_| None).await?;

    let attended = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!("update conversations set managed_by = null, flagged_at = null, flag_reason = null, left_swarm_at = now() where id = $1 and owner = $2 and (managed_by is not null or flagged_at is not null) returning {CONVERSATION_COLUMNS}"))).bind(id).bind(user.id).fetch_optional(&state.pool).await?;

    if let Some(attended) = attended {
        state.publish(Some(user.id), StreamMessage::Conversation(attended.to_proto()?));
        crate::swarm::changed(&state, user.id);
    }

    match sent {
        Sent::Delivered | Sent::QueuedWhileBusy => Ok(StatusCode::NO_CONTENT.into_response()),
        Sent::QueuedForOfflineNode => Ok((StatusCode::ACCEPTED, Json(json!({"queued": true, "message": NODE_NOT_CONNECTED}))).into_response()),
    }
}

pub async fn send(state: &AppState, owner: Uuid, id: Uuid, request: PromptRequest) -> ApiResult<Sent> {
    send_from(state, owner, id, request, None).await
}

pub async fn send_from(state: &AppState, owner: Uuid, id: Uuid, request: PromptRequest, origin: Option<&str>) -> ApiResult<Sent> {
    send_reopening(state, owner, id, request, origin, None).await
}

pub async fn send_reopening(state: &AppState, owner: Uuid, id: Uuid, request: PromptRequest, origin: Option<&str>, manager: Option<Uuid>) -> ApiResult<Sent> {
    let origin = origin.map(str::to_string).or_else(|| request.origin.clone());
    let origin = origin.as_deref();
    let text = request.text.trim();

    if text.is_empty() && request.attachments.is_empty() {
        return Err(ApiError::bad_request("text_required", "Enter a message to send."));
    }

    let attachments = attachments::confirm(state, owner, &request.attachments).await?;
    let mut tx = state.pool.begin().await?;
    let mut row = lock_owned(&mut tx, id, owner).await?;

    if row.side_kind.as_deref() == Some("subagent") {
        return Err(ApiError::bad_request("read_only", "A subagent chat is read-only. Message the conversation it belongs to instead."));
    }

    let mut held = None;

    if row.status == "failed" && !chats::is_chat(&row) {
        tx.commit().await?;
        held = crate::usage_limits::held_until(state, &row, origin).await?;

        if held.is_none()
            && let Err(error) = retry_failed(state, owner, id).await
            && error.code() != node_offline().code()
        {
            return Err(error);
        }

        tx = state.pool.begin().await?;
        row = lock_owned(&mut tx, id, owner).await?;
    }

    if chats::is_chat(&row) {
        drop(tx);
        chats::send_reopening(state, owner, id, text, attachments, manager).await?;

        return Ok(Sent::Delivered);
    }

    let reopened = match row.archived_at {
        Some(_) => Some(reopen(&mut tx, owner, id, manager).await?),
        None => None,
    };

    enqueue(&mut tx, id, text, &attachments, origin).await?;
    tx.commit().await?;

    if let Some(reopened) = reopened {
        publish_reopened(state, owner, reopened, manager);
    }

    if let Some(until) = held {
        crate::usage_limits::resume_once_free(state, &row, until).await?;
        publish_queue(state, owner, id).await?;

        return Ok(Sent::QueuedWhileBusy);
    }

    if let Err(error) = pump(state, id, false).await {
        let cause = error.into_cause();
        tracing::warn!("the message for {id} is queued but could not be delivered yet: {}", cause);
    }

    if let Err(error) = publish_queue(state, owner, id).await {
        let cause = error.into_cause();
        tracing::warn!("could not publish the queue of {id}: {}", cause);
    }

    if !state.hub.is_online(row.node_id) {
        return Ok(Sent::QueuedForOfflineNode);
    }

    let held = sqlx::query_scalar::<_, bool>("select exists (select 1 from queued_prompts where conversation_id = $1 and not editing)").bind(id).fetch_one(&state.pool).await?;

    if held {
        let waiting_on = sqlx::query_scalar::<_, String>(
            "select r.payload->>'request_id' from events r where r.conversation_id = $1 and r.kind = 'permission_request'
               and not exists (select 1 from events s where s.conversation_id = $1 and s.kind = 'permission_resolved' and s.payload->>'request_id' = r.payload->>'request_id' and s.seq > r.seq)
               and not exists (select 1 from events n where n.conversation_id = $1 and n.kind = 'session_notice' and n.payload->>'request_id' = r.payload->>'request_id' and n.seq > r.seq)
             order by r.seq desc limit 1",
        )
        .bind(id)
        .fetch_optional(&state.pool)
        .await?;

        if let Some(request_id) = waiting_on {
            let notice = json!({"setting": "permission", "request_id": request_id, "message": "The agent is waiting for an answer to its permission request above. Messages sent now wait in the queue until it is answered."});
            crate::link::record(state, row.node_id, id, None, EventKind::SessionNotice, notice, None).await?;
        }

        return Ok(Sent::QueuedWhileBusy);
    }

    Ok(Sent::Delivered)
}

pub async fn reopen(tx: &mut sqlx::PgConnection, owner: Uuid, id: Uuid, manager: Option<Uuid>) -> ApiResult<Conversation> {
    let restored = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!("update conversations set archived_at = null where id = $1 returning {CONVERSATION_COLUMNS}")))
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;

    if let Some(manager) = manager {
        crate::watches::record_conversation_watch(&mut *tx, owner, manager, id, false).await?;
    }

    restored.to_proto()
}

pub fn publish_reopened(state: &AppState, owner: Uuid, reopened: Conversation, manager: Option<Uuid>) {
    state.publish(Some(owner), StreamMessage::Conversation(reopened));

    if let Some(manager) = manager {
        state.publish(Some(owner), StreamMessage::WatchesChanged { conversation_id: manager });
    }
}

pub async fn tell_agent(state: &AppState, owner: Uuid, conversation_id: Uuid, text: String) {
    let told = send(state, owner, conversation_id, PromptRequest { text, ..Default::default() }).await;

    if let Err(error) = told {
        let cause = error.into_cause();
        tracing::warn!("could not tell conversation {conversation_id}: {}", cause);
    }
}

#[derive(serde::Deserialize)]
pub struct RetryRequest {
    #[serde(default)]
    model: Option<ModelChoice>,
    #[serde(default)]
    client_tools: Vec<ClientTool>,
}

const UNANSWERED_SQL: &str = "select e.id, e.payload from events e
     where e.conversation_id = $1 and e.kind = 'user_message'
       and e.seq = (select max(seq) from events where conversation_id = $1 and kind = 'user_message')
       and not exists (select 1 from events r where r.conversation_id = $1 and r.seq > e.seq and r.kind = 'acp_update' and r.payload->'update'->>'sessionUpdate' in ('agent_message_chunk', 'tool_call'))
       and (exists (select 1 from events f where f.conversation_id = $1 and f.seq > e.seq and f.kind = 'error') or (select status from conversations where id = $1) = 'failed')";

pub async fn retry(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, body: Option<Json<RetryRequest>>) -> ApiResult<StatusCode> {
    if let Some(Json(request)) = body {
        answer_again(&state, user.id, id, request).await?;

        return Ok(StatusCode::NO_CONTENT);
    }

    let row = find_owned(&state.pool, id, user.id).await?;
    let messages_waiting = retry_failed(&state, user.id, id).await?;

    if row.acp_session_id.is_some() && !messages_waiting {
        continue_unless_queued(&state, user.id, id, RETRY_TEXT).await?;
    }

    Ok(StatusCode::NO_CONTENT)
}

async fn answer_again(state: &AppState, owner: Uuid, id: Uuid, request: RetryRequest) -> ApiResult<()> {
    let declared = client_tools::checked(request.client_tools)?;
    let row = find_owned(&state.pool, id, owner).await?;
    let unanswered = sqlx::query_as::<_, (i64, Value)>(UNANSWERED_SQL).bind(id).fetch_optional(&state.pool).await?;
    let idle = !matches!(row.status.as_str(), "working" | "input");
    let Some((event, message)) = unanswered.filter(|_| idle) else {
        return Err(ApiError::conflict("nothing_to_retry", "The last message has a reply or is still being answered, so there is nothing to retry."));
    };

    client_tools::declare(state, owner, id, &declared).await?;

    if request.model.as_ref().is_some_and(|choice| choice.any_model) {
        let current = Target { agent: row.agent.clone(), account: None, provider_id: None, model: None, node_id: None, cwd: None };

        crate::routing::choose(state, owner, id, Routing::AnyModel, current).await?;
    } else if let Some(choice) = request.model {
        let target = match (choice.provider_id, choice.agent) {
            (Some(provider_id), _) => Target { agent: chats::CHAT_AGENT.to_string(), account: None, provider_id: Some(provider_id), model: choice.model, node_id: None, cwd: None },
            (None, Some(agent)) => Target { agent: agent.as_str().to_string(), account: choice.account, provider_id: None, model: choice.model, node_id: None, cwd: None },
            (None, None) => return Err(ApiError::bad_request("model_required", "Choose a model from /api/v1/models with an agent or a provider to retry on.")),
        };
        let unchanged = target.agent == row.agent && target.provider_id == row.provider_id && target.account.as_ref().is_none_or(|account| row.account.as_ref() == Some(account)) && target.model.as_ref().is_none_or(|model| row.model.as_ref() == Some(model));

        if !unchanged {
            continuation::continue_on(state, owner, id, target, Some("chosen")).await?;
        }
    }

    let row = find_owned(&state.pool, id, owner).await?;

    if chats::is_chat(&row) {
        return chats::answer_again(state, owner, id).await;
    }

    let shown = message["redelivery_of"].as_i64().unwrap_or(event);
    let mut tx = state.pool.begin().await?;

    sqlx::query(
        "insert into queued_prompts (conversation_id, position, text, attachments, origin, returned_event)
         select $1, coalesce((select min(position) from queued_prompts where conversation_id = $1), 1) - 1, $2, $3, $4, $5
         where not exists (select 1 from queued_prompts where conversation_id = $1 and returned_event = $5)",
    )
    .bind(id)
    .bind(message["text"].as_str().unwrap_or_default())
    .bind(message.get("attachments").cloned().unwrap_or_else(|| json!([])))
    .bind(message["origin"].as_str())
    .bind(shown)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    if row.status == "failed" {
        retry_failed(state, owner, id).await?;
    } else {
        pump(state, id, false).await?;
    }

    publish_queue(state, owner, id).await
}

pub async fn dismiss(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let mut tx = state.pool.begin().await?;
    let row = lock_owned(&mut tx, id, user.id).await?;

    if row.status != "failed" {
        return Ok(StatusCode::NO_CONTENT);
    }

    sqlx::query("update conversations set resume_at = null where id = $1").bind(id).execute(&mut *tx).await?;
    let updated = set_status(&mut tx, id, ConversationStatus::Done).await?;
    tx.commit().await?;

    state.publish(Some(user.id), StreamMessage::Conversation(updated.to_proto()?));
    crate::duties::round_failed(&state, id, "The round was dismissed before it could resume.").await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn continue_unless_queued(state: &AppState, owner: Uuid, id: Uuid, text: &str) -> ApiResult<()> {
    let waiting = has_queued(&state.pool, id).await?;

    if waiting {
        return pump(state, id, false).await;
    }

    let mut connection = state.pool.acquire().await?;
    enqueue(&mut connection, id, text, &[], None).await?;
    drop(connection);
    pump(state, id, false).await?;
    publish_queue(state, owner, id).await
}

pub async fn retry_failed(state: &AppState, owner: Uuid, id: Uuid) -> ApiResult<bool> {
    let mut tx = state.pool.begin().await?;
    let row = lock_owned(&mut tx, id, owner).await?;

    if row.status != "failed" {
        return Ok(false);
    }

    let node_usable = sqlx::query_scalar::<_, bool>("select exists (select 1 from nodes where id = $1 and revoked_at is null)").bind(row.node_id).fetch_one(&mut *tx).await?;

    if !node_usable {
        return Err(ApiError::conflict("node_removed", "This conversation's node was removed, so its session cannot start again. Start a new conversation on another node."));
    }

    if !state.hub.is_online(row.node_id) {
        return Err(node_offline());
    }

    let (updated, messages_waiting) = prepare_retry(&mut tx, id, false).await?;
    tx.commit().await?;

    state.remove_session(row.node_id, id).await?;
    let starts_with_its_message = match &row.acp_session_id {
        Some(session_id) => crate::transcripts::is_stored(state, row.node_id, session_id).await?,
        None => false,
    };

    if !starts_with_its_message {
        state.add_session(row.node_id, id).await?;
        let instructions = instructions::session_layer(state, id).await?;
        let env = crate::assistants::secret_env(state, id).await?;
        let sandbox = crate::duties::sandbox_for(state, id, row.node_id).await?;
        let (mcp_token, tool_fingerprints) = crate::mcp_tokens::mint(state, row.node_id, id).await?;
        let agent: AgentId = parse_enum(&row.agent)?;
        let provider = crate::opencode::provider_for(state, id, agent, row.account.as_deref()).await?;
        state.hub.start_session(row.node_id, ControlToNode::StartSession { conversation_id: id, agent, cwd: row.cwd.clone(), resume: row.acp_session_id.clone(), fork: false, account: row.account.clone(), instructions, reload: false, env, model: row.model.clone(), mcp_token, tool_fingerprints, provider, sandboxed: sandbox.on, docker: sandbox.docker, assistant: row.assistant_id.is_some() });
    }

    state.publish(Some(owner), StreamMessage::Conversation(updated.to_proto()?));
    pump(state, id, true).await?;

    Ok(messages_waiting)
}

pub async fn has_queued(executor: impl sqlx::PgExecutor<'_>, id: Uuid) -> ApiResult<bool> {
    Ok(sqlx::query_scalar("select exists (select 1 from queued_prompts where conversation_id = $1)").bind(id).fetch_one(executor).await?)
}

pub async fn prepare_retry(tx: &mut crate::store::Tx<'_>, id: Uuid, continue_if_empty: bool) -> ApiResult<(ConversationRow, bool)> {
    let messages_waiting = has_queued(&mut **tx, id).await?;

    if continue_if_empty && !messages_waiting {
        enqueue(tx, id, RETRY_TEXT, &[], None).await?;
    }

    sqlx::query("update conversations set resume_at = null where id = $1").bind(id).execute(&mut **tx).await?;

    Ok((set_status(tx, id, ConversationStatus::Done).await?, messages_waiting))
}

pub async fn queue(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Vec<QueuedPrompt>>> {
    find_owned(&state.pool, id, user.id).await?;

    Ok(Json(queue_of(&state.pool, id).await?))
}

pub async fn edit_queued(State(state): State<AppState>, user: AuthUser, Path((id, queue_id)): Path<(Uuid, Uuid)>, Json(request): Json<PatchQueueRequest>) -> ApiResult<StatusCode> {
    find_owned(&state.pool, id, user.id).await?;

    let replaced = match &request.attachments {
        Some(requested) => Some(attachments::confirm(&state, user.id, requested).await?),
        None => None,
    };
    let mut tx = state.pool.begin().await?;
    let held = sqlx::query_as::<_, (String, sqlx::types::Json<Vec<Attachment>>)>("select text, attachments from queued_prompts where id = $2 and conversation_id = $1 for update")
        .bind(id)
        .bind(queue_id)
        .fetch_optional(&mut *tx)
        .await?;

    let Some((held_text, sqlx::types::Json(held_attachments))) = held else {
        return Err(ApiError::not_found("That queued message"));
    };

    let text = request.text.as_deref().map(str::trim).unwrap_or(&held_text);
    let attachments = replaced.unwrap_or(held_attachments);

    if text.is_empty() && attachments.is_empty() {
        return Err(ApiError::bad_request("text_required", "Enter a message to send."));
    }

    sqlx::query("update queued_prompts set text = $3, attachments = $4, editing = $5 where id = $2 and conversation_id = $1")
        .bind(id)
        .bind(queue_id)
        .bind(text)
        .bind(sqlx::types::Json(&attachments))
        .bind(request.editing.unwrap_or(false))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    publish_queue(&state, user.id, id).await?;

    if request.editing != Some(true) {
        pump(&state, id, false).await?;
    }

    Ok(StatusCode::NO_CONTENT)
}

pub async fn move_queued(State(state): State<AppState>, user: AuthUser, Path((id, queue_id)): Path<(Uuid, Uuid)>, Json(request): Json<MoveQueuedRequest>) -> ApiResult<StatusCode> {
    let mut tx = state.pool.begin().await?;
    lock_owned(&mut tx, id, user.id).await?;

    let mut order = sqlx::query_scalar::<_, Uuid>("select id from queued_prompts where conversation_id = $1 order by position for update").bind(id).fetch_all(&mut *tx).await?;
    let Some(from) = order.iter().position(|held| *held == queue_id) else {
        return Err(ApiError::not_found("That queued message"));
    };

    order.remove(from);
    order.insert(request.index.min(order.len()), queue_id);

    for (index, held) in order.iter().enumerate() {
        sqlx::query("update queued_prompts set position = $2 where id = $1").bind(held).bind(index as i32 + 1).execute(&mut *tx).await?;
    }

    tx.commit().await?;
    publish_queue(&state, user.id, id).await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove_queued(State(state): State<AppState>, user: AuthUser, Path((id, queue_id)): Path<(Uuid, Uuid)>) -> ApiResult<StatusCode> {
    find_owned(&state.pool, id, user.id).await?;

    let deleted = sqlx::query("delete from queued_prompts where id = $2 and conversation_id = $1").bind(id).bind(queue_id).execute(&state.pool).await?;

    if deleted.rows_affected() == 0 {
        return Err(ApiError::not_found("That queued message"));
    }

    publish_queue(&state, user.id, id).await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn send_now(State(state): State<AppState>, user: AuthUser, Path((id, queue_id)): Path<(Uuid, Uuid)>) -> ApiResult<StatusCode> {
    crate::swarm_usage::release(&state, user.id, id).await?;
    send_queued_now(&state, user.id, id, queue_id).await?;

    Ok(StatusCode::NO_CONTENT)
}

async fn resumable(state: &AppState, owner: Uuid, row: &ConversationRow) -> ApiResult<bool> {
    let paused = row.status == "failed" && !chats::is_chat(row);
    let held = match paused {
        true => crate::usage_limits::held_until(state, row, None).await?.is_some(),
        false => false,
    };

    if held && !crate::routing::rebalance(state, owner, row.id, Some("usage")).await? {
        let why = crate::routing::exhausted(state, owner, row.id, row.resume_at).await?.unwrap_or_else(|| "This conversation's account is at its usage limit.".to_string());

        return Err(ApiError::conflict("usage_limit", format!("{why} Your messages stay in the queue and go when an account has usage again.")));
    }

    Ok(paused)
}

pub(crate) async fn send_queued_now(state: &AppState, owner: Uuid, id: Uuid, queue_id: Uuid) -> ApiResult<()> {
    let current = find_owned(&state.pool, id, owner).await?;
    let paused = resumable(state, owner, &current).await?;
    let mut tx = state.pool.begin().await?;
    let row = lock_owned(&mut tx, id, owner).await?;
    let moved = sqlx::query(
        "update queued_prompts set position = (select coalesce(min(position), 1) - 1 from queued_prompts where conversation_id = $1)
         where id = $2 and conversation_id = $1",
    )
    .bind(id)
    .bind(queue_id)
    .execute(&mut *tx)
    .await?;

    if moved.rows_affected() == 0 {
        return Err(ApiError::not_found("That queued message"));
    }

    tx.commit().await?;
    publish_queue(state, owner, id).await?;

    if paused {
        retry_failed(state, owner, id).await?;

        return Ok(());
    }

    if row.is_idle() {
        return pump(state, id, false).await;
    }

    if matches!(row.status.as_str(), "working" | "input") {
        let node_version = sqlx::query_scalar::<_, String>("select version from nodes where id = $1").bind(row.node_id).fetch_optional(&state.pool).await?;
        let steerable = node_version.is_some_and(|version| node_has(&version, STEERING_SINCE));
        let claim = match steerable {
            true => match state.hub.claim_steer(id) {
                Some(claim) => Some(claim),
                None => return Ok(()),
            },
            false => None,
        };
        let queued = sqlx::query_as::<_, (String, sqlx::types::Json<Vec<Attachment>>)>("select text, attachments from queued_prompts where id = $1 and conversation_id = $2").bind(queue_id).bind(id).fetch_optional(&state.pool).await?;

        if claim.is_some() && queued.is_none() {
            return Ok(());
        }

        if let (true, Some((text, sqlx::types::Json(attachments)))) = (steerable, queued) {
            let loaded = attachments::for_node(state, &attachments).await?;
            let requested = state.hub.begin_request::<SteerAnswer>(row.node_id, |request_id| ControlToNode::Steer { conversation_id: id, request_id, text: text.clone(), attachments: loaded });
            let answer = match requested {
                Some((request_id, mut answered)) => match tokio::time::timeout(state.config.steer_timeout, &mut answered).await {
                    Ok(answer) => {
                        state.hub.forget_request::<SteerAnswer>(request_id);

                        answer.ok()
                    }
                    Err(_) => {
                        let late_state = state.clone();
                        tokio::spawn(async move {
                            let _claim = claim;
                            let late = tokio::time::timeout(LATE_STEER_WINDOW, answered).await;
                            late_state.hub.forget_request::<SteerAnswer>(request_id);

                            if let Ok(Ok(answer)) = late
                                && answer.outcome == "injected"
                                && let Err(error) = record_injected(&late_state, owner, id, queue_id, &text, &attachments).await
                            {
                                tracing::warn!("could not record a late steered message for {id}: {error:?}");
                            }
                        });

                        return Ok(());
                    }
                },
                None => None,
            };

            match answer.as_ref().map(|answer| answer.outcome.as_str()) {
                Some("injected") => {
                    record_injected(state, owner, id, queue_id, &text, &attachments).await?;

                    return Ok(());
                }
                Some("prompt_required") => return pump(state, id, false).await,
                _ => {}
            }
        }

        state.hub.expect_send_now(id, row.node_id);

        if !state.hub.send(row.node_id, ControlToNode::Cancel { conversation_id: id }) {
            state.hub.take_send_now(id);

            return Err(node_offline());
        }

        end_the_turn_if_the_node_does_not(state, row.node_id, id);
    }

    Ok(())
}

async fn record_injected(state: &AppState, owner: Uuid, id: Uuid, queue_id: Uuid, text: &str, attachments: &[Attachment]) -> ApiResult<()> {
    let mut tx = state.pool.begin().await?;
    lock_owned(&mut tx, id, owner).await?;
    let taken = sqlx::query_as::<_, (Uuid, Option<String>)>("delete from queued_prompts where id = $1 and conversation_id = $2 returning id, origin").bind(queue_id).bind(id).fetch_optional(&mut *tx).await?;
    let prompt_id = taken.as_ref().map(|(prompt_id, _)| *prompt_id).unwrap_or_else(Uuid::new_v4);
    let origin = taken.and_then(|(_, origin)| origin);
    let mut message = json!({"text": text, "prompt_id": prompt_id, "attachments": attachments});

    if let Some(origin) = origin {
        message["origin"] = json!(origin);
    }

    let event = append_event(&mut tx, id, EventKind::UserMessage, &message, None).await?;
    tx.commit().await?;

    if let Some(event) = event {
        state.publish(Some(owner), StreamMessage::Event(event));
    }

    publish_queue(state, owner, id).await
}

pub async fn send_all_now(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let row = find_owned(&state.pool, id, user.id).await?;
    crate::swarm_usage::release(&state, user.id, id).await?;
    let paused = resumable(&state, user.id, &row).await?;

    let mut tx = state.pool.begin().await?;
    lock_owned(&mut tx, id, user.id).await?;
    let first = merge_queue(&mut tx, id).await?.ok_or_else(|| ApiError::not_found("A queued message"))?;
    tx.commit().await?;

    if paused {
        retry_failed(&state, user.id, id).await?;

        return Ok(StatusCode::NO_CONTENT);
    }

    send_queued_now(&state, user.id, id, first).await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn cancel(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    stop(&state, user.id, id).await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn stop(state: &AppState, owner: Uuid, id: Uuid) -> ApiResult<()> {
    let row = find_owned(&state.pool, id, owner).await?;

    if chats::is_chat(&row) {
        return chats::stop(state, owner, id).await;
    }

    let idle = sqlx::query_scalar::<_, bool>(sqlx::AssertSqlSafe(format!("select exists (select 1 from events where conversation_id = $1 and kind in ('turn_end', 'error')) and {TURN_HAS_ENDED} and not exists (select 1 from queued_prompts where conversation_id = $1 and returned_event is null)"))).bind(id).fetch_one(&state.pool).await?;

    if idle {
        let cleared = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!("update conversations set agent_active = false where id = $1 and agent_active returning {CONVERSATION_COLUMNS}")))
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;

        if let Some(cleared) = cleared {
            state.publish(Some(owner), StreamMessage::Conversation(cleared.to_proto()?));
        }

        return Ok(());
    }

    if !state.hub.send(row.node_id, ControlToNode::Cancel { conversation_id: id }) {
        return Err(node_offline());
    }

    end_the_turn_if_the_node_does_not(state, row.node_id, id);

    Ok(())
}

fn end_the_turn_if_the_node_does_not(state: &AppState, node_id: Uuid, id: Uuid) {
    let state = state.clone();

    tokio::spawn(async move {
        tokio::time::sleep(state.config.stop_deadline).await;
        let ended = sqlx::query_scalar::<_, bool>(sqlx::AssertSqlSafe(format!("select {TURN_HAS_ENDED}"))).bind(id).fetch_one(&state.pool).await;

        if !matches!(ended, Ok(false)) {
            return;
        }

        tracing::warn!(conversation = %id, "the node did not end the turn after it was stopped, so the control plane ends it");

        if let Err(error) = crate::link::turn_end(&state, node_id, id, None, "cancelled".to_string(), None).await {
            let cause = error.into_cause();
            tracing::warn!("could not end the stopped turn of {id}: {}", cause);
        }
    });
}

pub async fn interrupt(state: &AppState, owner: Uuid, id: Uuid) -> ApiResult<bool> {
    let row = find_owned(&state.pool, id, owner).await?;
    let ended = sqlx::query_scalar::<_, bool>(sqlx::AssertSqlSafe(format!("select {TURN_HAS_ENDED}"))).bind(id).fetch_one(&state.pool).await?;

    if !matches!(row.status.as_str(), "working" | "input") || ended {
        return Ok(false);
    }

    let mut stream = state.stream.subscribe();
    stop(state, owner, id).await?;
    let turn_ended = async {
        loop {
            match stream.recv().await {
                Ok(streamed) => {
                    if let StreamMessage::Event(event) = &streamed.message
                        && event.conversation_id == id
                        && event.kind == EventKind::TurnEnd
                    {
                        return;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    };

    if tokio::time::timeout(INTERRUPT_WAIT, turn_ended).await.is_err() {
        tracing::warn!("{id} did not end its turn within {INTERRUPT_WAIT:?} of being interrupted, so the change goes ahead anyway");
    }

    Ok(true)
}

pub async fn permission(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(answer): Json<PermissionAnswer>) -> ApiResult<StatusCode> {
    let mut tx = state.pool.begin().await?;
    let row = lock_owned(&mut tx, id, user.id).await?;

    let (request_seq, request) = sqlx::query_as::<_, (i64, Value)>(
        "select seq, payload from events where conversation_id = $1 and kind = 'permission_request' and payload->>'request_id' = $2 order by seq desc limit 1",
    )
    .bind(id)
    .bind(&answer.request_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ApiError::not_found("That permission request"))?;

    if row.status == "failed" {
        return Err(ApiError::conflict("session_failed", "This conversation's session failed, so it is not waiting for an answer. Retry the conversation to continue."));
    }

    let answered = sqlx::query_scalar::<_, bool>("select exists (select 1 from events where conversation_id = $1 and kind = 'permission_resolved' and payload->>'request_id' = $2 and seq > $3)")
        .bind(id)
        .bind(&answer.request_id)
        .bind(request_seq)
        .fetch_one(&mut *tx)
        .await?;

    if answered || row.status != "input" {
        return Err(ApiError::conflict("already_resolved", "This permission request has already been answered."));
    }

    let offered = request["options"].as_array().map(|options| options.iter().any(|option| option["optionId"].as_str() == Some(answer.option_id.as_str())));

    if offered == Some(false) {
        return Err(ApiError::bad_request("unknown_option", "Choose one of the options the agent offered."));
    }

    if chats::is_chat(&row) {
        if !state.hub.answer_chat_approval(id, &answer.request_id, answer.option_id.clone()) {
            return Err(ApiError::conflict("already_resolved", "This permission request has already been answered."));
        }

        return Ok(StatusCode::NO_CONTENT);
    }

    if state.hub.answer_chat_approval(id, &answer.request_id, answer.option_id.clone()) {
        return Ok(StatusCode::NO_CONTENT);
    }

    let outcome = json!({"outcome": "selected", "optionId": answer.option_id});

    if !state.hub.send(row.node_id, ControlToNode::PermissionResponse { conversation_id: id, request_id: answer.request_id.clone(), outcome }) {
        return Err(node_offline());
    }

    let event = append_event(&mut tx, id, EventKind::PermissionResolved, &json!({"request_id": answer.request_id, "option_id": answer.option_id}), None).await?;
    let updated = set_status(&mut tx, id, ConversationStatus::Working).await?;
    tx.commit().await?;

    if let Some(event) = event {
        state.publish(Some(user.id), StreamMessage::Event(event));
    }

    state.publish(Some(user.id), StreamMessage::Conversation(updated.to_proto()?));

    Ok(StatusCode::NO_CONTENT)
}

pub async fn revoke_permission(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<RevokePermissionRequest>) -> ApiResult<StatusCode> {
    let row = find_owned(&state.pool, id, user.id).await?;

    if !chats::is_chat(&row) {
        return Err(ApiError::bad_request("not_revocable", "A workspace agent keeps its own approvals, so they cannot be taken back here."));
    }

    let granted = chat_tools::granting_requests(&state, id, &request.tool).await?;

    let mut tx = state.pool.begin().await?;
    let mut events = Vec::new();

    for request_id in granted {
        events.extend(append_event(&mut tx, id, EventKind::PermissionResolved, &json!({"request_id": request_id, "option_id": chat_tools::REVOKED}), None).await?);
    }

    tx.commit().await?;

    for event in events {
        state.publish(Some(user.id), StreamMessage::Event(event));
    }

    Ok(StatusCode::NO_CONTENT)
}

pub async fn config(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<ConfigRequest>) -> ApiResult<StatusCode> {
    set_config(&state, user.id, id, request).await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn set_config(state: &AppState, owner: Uuid, id: Uuid, request: ConfigRequest) -> ApiResult<()> {
    let interrupted = request.model.is_some() && interrupt(state, owner, id).await?;
    configure(state, owner, id, request).await?;

    if interrupted {
        pump(state, id, false).await?;
    }

    Ok(())
}

async fn configure(state: &AppState, owner: Uuid, id: Uuid, request: ConfigRequest) -> ApiResult<()> {
    let mut row = find_owned(&state.pool, id, owner).await?;
    let provider = match &request.model {
        Some(model) if row.agent == AgentId::Opencode.as_str() => crate::opencode::account_serving(state, row.node_id, model).await?,
        _ => None,
    };

    if provider.is_some() && provider != row.account {
        let updated = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!("update conversations set account = $2, model = $3, mode = coalesce($4, mode) where id = $1 returning {CONVERSATION_COLUMNS}")))
            .bind(id)
            .bind(&provider)
            .bind(&request.model)
            .bind(&request.mode)
            .fetch_one(&state.pool)
            .await?;
        state.hub.mark_provider_stale(id);
        state.publish(Some(owner), StreamMessage::Conversation(updated.to_proto()?));

        return Ok(());
    }

    if row.acp_session_id.is_none() && request.model.is_none() && request.config.is_none() && let Some(mode) = &request.mode {
        let chosen = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!("update conversations set mode = $2 where id = $1 and acp_session_id is null returning {CONVERSATION_COLUMNS}")))
            .bind(id)
            .bind(mode)
            .fetch_optional(&state.pool)
            .await?;

        if let Some(chosen) = chosen {
            state.publish(Some(owner), StreamMessage::Conversation(chosen.to_proto()?));

            return Ok(());
        }

        row = find_owned(&state.pool, id, owner).await?;
    }

    if row.acp_session_id.is_none() && request.config.is_none() && let Some(model) = &request.model {
        let chosen = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!("update conversations set model = $2, mode = coalesce($3, mode) where id = $1 and acp_session_id is null returning {CONVERSATION_COLUMNS}")))
            .bind(id)
            .bind(model)
            .bind(request.mode.as_deref())
            .fetch_optional(&state.pool)
            .await?;

        if let Some(chosen) = chosen {
            state.publish(Some(owner), StreamMessage::Conversation(chosen.to_proto()?));

            return Ok(());
        }

        row = find_owned(&state.pool, id, owner).await?;
    }

    if row.acp_session_id.is_none() {
        return Err(ApiError::conflict("session_not_started", "The session is still starting. Try again in a moment."));
    }

    let message = ControlToNode::SetConfig { conversation_id: id, mode: request.mode.clone(), model: request.model.clone(), config: request.config.clone() };

    if !state.hub.send(row.node_id, message) {
        return Err(node_offline());
    }

    let updated = sqlx::query_as::<_, ConversationRow>(
        sqlx::AssertSqlSafe(format!(
        "update conversations set mode = coalesce($2, mode), model = coalesce($3, model) where id = $1
         returning {CONVERSATION_COLUMNS}",
    )),
    )
    .bind(id)
    .bind(&request.mode)
    .bind(&request.model)
    .fetch_one(&state.pool)
    .await?;

    state.publish(Some(owner), StreamMessage::Conversation(updated.to_proto()?));

    Ok(())
}

pub fn resolve_model(available: &[Value], requested: &str) -> Result<String, String> {
    let wanted = requested.trim().to_lowercase();
    let entries: Vec<(&str, String)> = available.iter().filter_map(|entry| Some((entry.get("modelId")?.as_str()?, entry.get("name").and_then(Value::as_str).unwrap_or_default().to_lowercase()))).collect();
    let exact = entries.iter().find(|(id, name)| id.to_lowercase() == wanted || *name == wanted);
    let partial: Vec<&(&str, String)> = entries.iter().filter(|(id, name)| id.to_lowercase().contains(&wanted) || name.contains(&wanted)).collect();

    match (exact, partial.as_slice()) {
        (Some((id, _)), _) => Ok(id.to_string()),
        (None, [(id, _)]) => Ok(id.to_string()),
        _ => Err(offered_list(available)),
    }
}

fn offered_list(available: &[Value]) -> String {
    let listed: Vec<String> = available
        .iter()
        .filter_map(|entry| {
            let id = entry.get("modelId")?.as_str()?;

            Some(match entry.get("name").and_then(Value::as_str) {
                Some(name) if name != id => format!("{id} ({name})"),
                _ => id.to_string(),
            })
        })
        .collect();

    if listed.is_empty() { "none reported yet".to_string() } else { listed.join(", ") }
}

pub async fn offered_models(state: &AppState, owner: Uuid, node_id: Uuid, agent: &str) -> ApiResult<Vec<Value>> {
    if agent == AgentId::Opencode.as_str() {
        return crate::opencode::offered_models(state, node_id).await;
    }

    let models: Option<Value> = sqlx::query_scalar(
        "select options->'models'->'availableModels' from conversations
         where owner = $1 and node_id = $2 and agent = $3 and jsonb_typeof(options->'models'->'availableModels') = 'array' and jsonb_array_length(options->'models'->'availableModels') > 0
         order by updated_at desc limit 1",
    )
    .bind(owner)
    .bind(node_id)
    .bind(agent)
    .fetch_optional(&state.pool)
    .await?;

    let offered = models.and_then(|models| models.as_array().cloned()).unwrap_or_default();

    if !offered.is_empty() {
        return Ok(offered);
    }

    let reported: Option<Value> = sqlx::query_scalar("select models from harness_models where node_id = $1 and agent = $2 and jsonb_array_length(models) > 0 order by reported_at desc limit 1")
        .bind(node_id)
        .bind(agent)
        .fetch_optional(&state.pool)
        .await?;

    Ok(reported.and_then(|models| models.as_array().cloned()).unwrap_or_default().iter().filter_map(|model| Some(json!({"modelId": model.get("id")?, "name": model.get("name")?}))).collect())
}

pub async fn apply_model(state: &AppState, owner: Uuid, conversation: Uuid, model: Option<&str>, difficulty: Option<&str>) -> ApiResult<()> {
    let (options, node_id, agent): (Option<Value>, Uuid, String) = sqlx::query_as("select options, node_id, agent from conversations where id=$1").bind(conversation).fetch_one(&state.pool).await?;
    let config_options = options.as_ref().and_then(|options| options.get("config_options")).and_then(Value::as_array);
    let effort = config_options
        .and_then(|options| {
            options.iter().find(|option| {
                option.get("category").and_then(Value::as_str) == Some("thought_level")
                    || option.get("id").and_then(Value::as_str).is_some_and(|id| id.contains("effort") || id.contains("reasoning"))
            })
        })
        .and_then(|option| option.get("id"))
        .and_then(Value::as_str);

    let model = match model {
        Some(requested) => Some(resolve_model(&offered_models(state, owner, node_id, &agent).await?, requested).map_err(|offered| {
            ApiError::bad_request("workflow_model_unavailable", format!("The requested model is not offered by this agent. Choose one of its available models: {offered}."))
        })?),
        None => None,
    };
    let model = model.as_deref();

    if let Some(difficulty) = difficulty {
        let option = config_options.and_then(|options| options.iter().find(|option| option.get("id").and_then(Value::as_str) == effort));
        let values = option.and_then(|option| option.get("options")).and_then(Value::as_array);
        let offered = values.is_some_and(|values| {
            values.iter().any(|value| {
                value.get("value").and_then(Value::as_str) == Some(difficulty)
                    || value.get("options").and_then(Value::as_array).is_some_and(|group| group.iter().any(|value| value.get("value").and_then(Value::as_str) == Some(difficulty)))
            })
        });

        if effort.is_none() || !offered {
            return Err(ApiError::bad_request("workflow_difficulty_unavailable", "The requested difficulty is not offered by this agent. Choose an available difficulty or use the agent default."));
        }
    }

    let config = difficulty.zip(effort).map(|(difficulty, key)| std::collections::BTreeMap::from([(key.to_string(), json!(difficulty))]));

    if model.is_some() || config.is_some() {
        configure(state, owner, conversation, ConfigRequest { model: model.map(str::to_string), config, mode: None }).await?;
    }

    Ok(())
}
