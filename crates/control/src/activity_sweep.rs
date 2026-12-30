use crate::boot::run_while_ready;
use crate::chats::CHAT_AGENT;
use crate::error::ApiResult;
use crate::state::AppState;
use crate::store::{CONVERSATION_COLUMNS, ConversationRow, has_live_workflow_agent, turn_has_ended_of};
use mycelium_proto::link::ControlToNode;
use mycelium_proto::stream::StreamMessage;
use std::time::Duration;
use uuid::Uuid;

const SWEEP_INTERVAL: Duration = Duration::from_secs(10);
const AGENT_QUIET_SECONDS: i32 = 30;

pub async fn sweep_regularly(state: AppState) {
    run_while_ready(&state, "settle the conversations whose agent went quiet", state.config.scheduler_tick.min(SWEEP_INTERVAL), || sweep(&state)).await;
}

const CALL_RECORD_DAYS: i32 = 90;
const MANAGED_IDLE_DAYS: i32 = 3;

pub fn conversation_sweeps() -> [String; 4] {
    [quiet_agents(), settled_turns(), idle_managed(), quiet_working(crate::config::LOST_SESSION_GRACE)]
}

fn quiet_agents() -> String {
    format!(
        "update conversations set agent_active = false
         where id in (
             select candidate.id from (select id from conversations where agent_active and (last_activity_at is null or last_activity_at < now() - make_interval(secs => {AGENT_QUIET_SECONDS})) offset 0) candidate
             where {})
         returning {CONVERSATION_COLUMNS}",
        turn_has_ended_of("candidate.id"),
    )
}

fn settled_turns() -> String {
    format!(
        "update conversations set status = 'review', updated_at = now()
         where id in (
             select candidate.id from (select id from conversations where status = 'working' and not agent_active offset 0) candidate
             where (select max(seq) from events where conversation_id = candidate.id and kind = 'user_message') is not null
               and {} and not {})
         returning {CONVERSATION_COLUMNS}",
        turn_has_ended_of("candidate.id"),
        has_live_workflow_agent("candidate.id"),
    )
}

fn idle_managed() -> String {
    format!(
        "update conversations set archived_at = now(), agent_active = false where id in (
         select c.id from (
             select id, created_at, since.cutoff from conversations, lateral (select now() - make_interval(days => {MANAGED_IDLE_DAYS}) as cutoff) since
             where managed_by is not null and archived_at is null and flagged_at is null and pinned_at is null and snoozed_until is null and resume_at is null
               and status not in ('working', 'input') and not agent_active
               and updated_at < since.cutoff and coalesce(last_activity_at, created_at) < since.cutoff
             offset 0
         ) c
         where coalesce((select e.created_at from events e where e.conversation_id = c.id order by e.seq desc limit 1), c.created_at) < c.cutoff
           and not {}
           and not exists (
               select 1 from events request where request.conversation_id = c.id and request.kind in ('permission_request', 'review_request')
                 and not exists (select 1 from events resolved where resolved.conversation_id = c.id and resolved.kind = replace(request.kind, '_request', '_resolved') and resolved.payload->>'request_id' = request.payload->>'request_id'))
           and not exists (select 1 from queued_prompts where conversation_id = c.id)
           and not exists (select 1 from conversation_action_items where conversation_id = c.id and done_at is null)
           and not exists (select 1 from message_proposals where conversation_id = c.id and state = 'proposed')
           and not exists (select 1 from start_proposals where conversation_id = c.id and state = 'proposed')
           and not exists (select 1 from instruction_proposals where conversation_id = c.id and state = 'proposed')
           and not exists (select 1 from assistant_action_proposals where conversation_id = c.id and state = 'proposed')
           and not exists (select 1 from assistant_changes where conversation_id = c.id and state = 'proposed')
           and not exists (select 1 from api_access_requests where conversation_id = c.id and state = 'requested')
           and not exists (select 1 from ssh_access_requests where conversation_id = c.id and state = 'requested')
           and not exists (select 1 from artifact_access_requests where conversation_id = c.id and state = 'requested')
           and not exists (select 1 from memories_learned where conversation_id = c.id and state = 'asking')
           and not exists (select 1 from workflows where conversation_id = c.id and status not in ('done', 'failed', 'stopped'))
           and not exists (select 1 from conversations child where child.parent_id = c.id and child.archived_at is null and (child.status in ('working', 'input') or child.agent_active))
           and not exists (select 1 from duties d where d.conversation_id = c.id and not d.paused)
           and not exists (select 1 from schedules s where s.agent_conversation_id = c.id and not s.paused)
           and not exists (select 1 from watches own where own.watcher_id = c.id and own.kind <> 'conversation' and own.ended_at is null)
           and not exists (
               select 1 from watches w join conversations watcher on watcher.id = w.watcher_id
               where w.target_id = c.id and w.kind = 'conversation' and w.ended_at is null
                 and watcher.archived_at is null and (watcher.status in ('working', 'input') or watcher.agent_active))
         for update of c skip locked)
         returning {CONVERSATION_COLUMNS}",
        has_live_workflow_agent("c.id"),
    )
}

fn quiet_working(grace: Duration) -> String {
    format!(
        "select candidate.id, candidate.node_id, candidate.owner, {} as ended from (
             select id, node_id, owner from conversations
             where status = 'working' and agent <> '{CHAT_AGENT}' and archived_at is null and resume_at is null
               and (last_activity_at is null or last_activity_at < now() - make_interval(secs => {}))
             offset 0
         ) candidate",
        turn_has_ended_of("candidate.id"),
        grace.as_secs_f64(),
    )
}

async fn sweep(state: &AppState) -> ApiResult<()> {
    sqlx::query("delete from integration_calls where at < now() - make_interval(days => $1)").bind(CALL_RECORD_DAYS).execute(&state.pool).await?;
    sqlx::query("delete from client_events where received_at < now() - make_interval(days => $1)").bind(crate::client_events::RETENTION_DAYS).execute(&state.pool).await?;
    sqlx::query("delete from trace_spans where started_at < now() - make_interval(hours => $1)").bind(crate::traces::RETENTION_HOURS).execute(&state.pool).await?;
    sqlx::query("delete from trace_spans where id < (select id from trace_spans order by id desc offset $1 - 1 limit 1)").bind(crate::traces::LARGEST_STORE).execute(&state.pool).await?;

    let quiet = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(quiet_agents())).fetch_all(&state.pool).await?;
    let settled = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(settled_turns())).fetch_all(&state.pool).await?;

    for row in quiet.into_iter().chain(settled) {
        state.publish(Some(row.owner), StreamMessage::Conversation(row.to_proto()?));
    }

    let working = sqlx::query_as::<_, (Uuid, Uuid, Uuid, bool)>(sqlx::AssertSqlSafe(quiet_working(state.config.lost_session_grace))).fetch_all(&state.pool).await?;

    for (conversation_id, node_id, owner, turn_ended) in working {
        let session_gone = if state.hub.session_starting(conversation_id) { state.hub.session_start_overdue(conversation_id, state.config.lost_session_grace) } else { !turn_ended && !state.hub.has_session(node_id, conversation_id) };
        let lost = state.hub.is_online(node_id) && session_gone;

        if !lost {
            continue;
        }

        tracing::warn!(conversation = %conversation_id, "the working conversation has no running session on its node, so the control plane ends its turn");
        state.hub.send(node_id, ControlToNode::CloseSession { conversation_id });
        state.hub.forget_session_start(conversation_id);
        state.remove_session(node_id, conversation_id).await?;

        if let Err(error) = crate::link::stop_for_failure(state, node_id, conversation_id, Some(owner), None, "The agent's session ended before it finished this turn and did not start again. Your messages are back in the queue: send them to start it again.", None).await {
            let cause = error.into_cause();
            tracing::warn!("could not end the turn of {conversation_id}, whose session is gone: {}", cause);
        }
    }

    let idle = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(idle_managed())).fetch_all(&state.pool).await?;

    for row in idle {
        if let Err(error) = crate::conversations::put_away(state, &row).await {
            let cause = error.into_cause();
            tracing::warn!("closing the session of archived conversation {} failed: {}", row.id, cause);
        }

        state.publish(Some(row.owner), StreamMessage::Conversation(row.to_proto()?));
    }

    Ok(())
}
