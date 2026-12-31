use crate::action_items::{self, RunEnd};
use crate::activity::record_turn;
use crate::api_access;
use crate::auth::AuthNode;
use crate::device::client_address;
use crate::environments;
use crate::error::{ApiError, ApiResult};
use crate::imports;
use crate::memories_link;
use crate::prompts::pump;
use crate::ssh_access;
use crate::state::{AppState, BrowserActedAnswer, BrowserControlsAnswer, EnvironmentInputAnswer, EnvironmentLaunchAnswer, EnvironmentScreenshotAnswer, FolderAnswer, GitAnswer, ProcessAnswer, RunningCommandAnswer, ResetAnswer, SteerAnswer, TerminalBufferAnswer};
use crate::store::{CONVERSATION_COLUMNS, TURN_HAS_ENDED, ConversationRow, append_event, enum_text, has_live_workflow_agent, highest_node_seq, highest_node_seqs, lock_on_node, merge_queue, publish_node, set_status, without_nul};
use crate::transcripts::{WriteError, write_chunk};
use crate::working_copies::WorkingCopyQueue;
use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use std::net::SocketAddr;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use mycelium_proto::api::{HarnessModel, KubernetesNode};
use mycelium_proto::conversation::{AgentId, AgentInfo, ConversationStatus, EventKind, LoginInfo, SessionPosition};
use mycelium_proto::link::{ControlToNode, MAX_MESSAGE_BYTES, NodeToControl, REPLACED_CLOSE_CODE};
use mycelium_proto::stream::StreamMessage;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{Instant, interval_at, sleep_until};
use uuid::Uuid;

const PREDICTED_TITLE_LIMIT: usize = 100;
const SESSION_STATE_UPDATES: [&str; 3] = ["available_commands_update", "config_option_update", "current_mode_update"];

const UPDATE_BATCH_WINDOW: Duration = Duration::from_millis(200);
const UPDATE_BATCH_LIMIT: usize = 256;
const TOOL_UPDATE_CACHE_LIMIT: usize = 2048;
const FIRST_SAVE_RETRY: Duration = Duration::from_millis(100);
const LONGEST_SAVE_RETRY: Duration = Duration::from_secs(10);
const REFUSALS_BEFORE_SKIPPING: u32 = 5;
const UNSAVED_EVENTS_HELD: usize = 10_000;
const MERGEABLE_CHUNKS: [&str; 2] = ["agent_message_chunk", "agent_thought_chunk"];

const AGENT_ACTIVITY: [&str; 5] = ["agent_message_chunk", "agent_thought_chunk", "tool_call", "tool_call_update", "plan"];
const ACTIVITY_REFRESH_SECONDS: i32 = 5;
const TRAILING_OUTPUT_SECONDS: i32 = 3;

const FRAME_WINDOW: Duration = Duration::from_secs(10);
const FRAMES_PER_WINDOW: u32 = 20_000;

const PING_INTERVAL: Duration = Duration::from_secs(25);
const SILENCE_LIMIT: Duration = Duration::from_secs(90);
const MESSAGES_READ_AHEAD: usize = 64;

pub async fn connect(State(state): State<AppState>, node: AuthNode, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    let address = client_address(&state, &headers, peer).to_string();
    let _ = sqlx::query("update nodes set address = $2 where id = $1").bind(node.id).bind(address).execute(&state.pool).await;

    let (sender, outgoing) = mpsc::unbounded_channel::<ControlToNode>();
    state.finish_logins_of_node(node.id);
    let connection_id = state.hub.register(node.id, sender);

    upgrade.max_message_size(MAX_MESSAGE_BYTES).max_frame_size(MAX_MESSAGE_BYTES).on_upgrade(move |socket| run_link(state, node.id, connection_id, outgoing, socket))
}

async fn run_link(state: AppState, node_id: Uuid, connection_id: Uuid, mut outgoing: mpsc::UnboundedReceiver<ControlToNode>, socket: WebSocket) {
    let (mut sink, mut source) = socket.split();
    let (messages, mut received) = mpsc::channel::<NodeToControl>(MESSAGES_READ_AHEAD);

    let mut ping = interval_at(Instant::now() + PING_INTERVAL, PING_INTERVAL);
    let mut last_frame = Instant::now();
    let mut window_started = Instant::now();
    let mut frames_in_window = 0u32;

    let connected = Instant::now();
    let saving_state = state.clone();
    let saving = tokio::spawn(async move {
        let state = saving_state;
        let mut events = EventQueue::default();
        let mut icons_checked = false;
        let mut copies = WorkingCopyQueue::start(&state, node_id);
        let _ = publish_node(&state, node_id).await;

        let stopped = loop {
            let save_at = events.save_at;
            let save_due = async move {
                match save_at {
                    Some(at) => sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };

            tokio::select! {
                _ = save_due => {
                    events.save(&state, node_id).await;

                    if events.left_some_with_the_node && events.waiting.is_empty() {
                        break Some("more events waited for the database than the server holds, so the node connects again and sends the rest".to_string());
                    }
                }
                message = received.recv() => {
                    let Some(message) = message else {
                        break None;
                    };

                    match message {
                        message if Event::of(&message).is_some() => {
                            let batched = matches!(message, NodeToControl::AcpUpdate { .. });
                            events.push(message);

                            if !events.retrying() && (!batched || events.waiting.len() >= UPDATE_BATCH_LIMIT) {
                                events.save(&state, node_id).await;
                            }
                        }
                        NodeToControl::WorkingCopy { conversation_id, copy } => copies.push(conversation_id, copy),
                        NodeToControl::WorkingCopyPart { conversation_id, first, last, data } => copies.push_part(conversation_id, first, last, &data),
                        message => {
                            if !events.retrying() {
                                events.save(&state, node_id).await;
                            }

                            let first_hello = matches!(&message, NodeToControl::Hello { .. }) && !icons_checked;

                            if let Err(cause) = handle(&state, node_id, message).await {
                                tracing::warn!("node {node_id} message failed: {cause:?}");
                            } else if first_hello {
                                icons_checked = true;
                                let background = state.clone();

                                tokio::spawn(async move {
                                    crate::projects::join_known_repositories(&background, node_id).await;

                                    let projects = sqlx::query_as::<_, (Uuid, Uuid)>("select p.owner, p.id from projects p join project_checkouts c on c.project_id = p.id where c.node_id = $1 and p.icon is null and p.avatar_sha256 is null order by p.created_at")
                                        .bind(node_id)
                                        .fetch_all(&background.pool)
                                        .await;
                                    let Ok(projects) = projects else {
                                        return;
                                    };

                                    for (owner, project_id) in projects {
                                        if background.hub.is_replaced(node_id, connection_id) || !background.hub.is_online(node_id) {
                                            break;
                                        }

                                        crate::projects::find_automatic_icon(&background, owner, project_id).await;
                                    }
                                });
                            }
                        }
                    }
                }
            }
        };

        drop(received);

        if !events.retrying() {
            events.save(&state, node_id).await;
        }

        copies.finish().await;

        stopped
    });

    let link_ended = loop {
        let incoming = async {
            let room = messages.reserve().await.ok()?;

            Some((room, source.next().await))
        };

        tokio::select! {
            _ = messages.closed() => break "the control plane stopped saving what it sent".to_string(),
            message = outgoing.recv() => {
                let Some(message) = message else {
                    if state.hub.is_replaced(node_id, connection_id) {
                        let close = CloseFrame { code: REPLACED_CLOSE_CODE, reason: "replaced by a newer connection for this node".into() };
                        let _ = sink.send(Message::Close(Some(close))).await;
                    }

                    break "the control plane dropped its side of the link".to_string();
                };
                let Ok(text) = serde_json::to_string(&message) else {
                    continue;
                };

                if let Err(cause) = sink.send(Message::Text(text.into())).await {
                    break format!("sending to it failed: {cause}");
                }
            }
            Some((room, frame)) = incoming => match frame {
                Some(Ok(Message::Text(text))) => {
                    last_frame = Instant::now();

                    if window_started.elapsed() > FRAME_WINDOW {
                        window_started = last_frame;
                        frames_in_window = 0;
                    }

                    frames_in_window += 1;

                    if frames_in_window > FRAMES_PER_WINDOW {
                        tracing::warn!("node {node_id} sent more than {FRAMES_PER_WINDOW} messages in {} seconds, so its link is closed", FRAME_WINDOW.as_secs());

                        break "it sent too many messages".to_string();
                    }

                    match serde_json::from_str::<NodeToControl>(&text) {
                        Ok(message) => room.send(message),
                        Err(cause) => tracing::warn!("node {node_id} sent an unreadable frame: {cause}"),
                    }
                }
                Some(Ok(Message::Close(frame))) => break format!("it closed the link{}", frame.map(|frame| format!(" with code {}", frame.code)).unwrap_or_default()),
                Some(Err(cause)) => break format!("reading from it failed: {cause}"),
                None => break "the connection ended".to_string(),
                Some(Ok(_)) => last_frame = Instant::now(),
            },
            _ = ping.tick() => {
                if messages.capacity() == 0 {
                    last_frame = Instant::now();
                }

                if last_frame.elapsed() > SILENCE_LIMIT {
                    break format!("it sent nothing for {} seconds", SILENCE_LIMIT.as_secs());
                }

                let Ok(text) = serde_json::to_string(&ControlToNode::Ping) else {
                    continue;
                };

                if let Err(cause) = sink.send(Message::Text(text.into())).await {
                    break format!("sending a ping failed: {cause}");
                }
            }
        }
    };
    let lasted = connected.elapsed();
    let quiet = last_frame.elapsed();
    drop(messages);

    let ended = match saving.await {
        Ok(stopped) => stopped.unwrap_or(link_ended),
        Err(cause) => format!("saving what it sent failed: {cause}"),
    };

    tracing::warn!("the link to node {node_id} ended after {} seconds: {ended}. Its last frame came {} ms before.", lasted.as_secs(), quiet.as_millis());

    let had_memories = state.hub.has_memories(node_id);

    if state.hub.unregister(node_id, connection_id) {
        state.finish_logins_of_node(node_id);
        crate::moves::hand_over_from(&state, node_id, None).await;
        let _ = publish_node(&state, node_id).await;

        if had_memories {
            let published = memories_link::machines_changed(&state, node_id).await;

            if let Err(error) = published {
                tracing::warn!("could not tell the person that Memories on node {node_id} is out of reach: {}", error.into_cause());
            }
        }
    }
}

async fn handle(state: &AppState, node_id: Uuid, message: NodeToControl) -> ApiResult<()> {
    match message {
        NodeToControl::Hello { version, hostname, os, arch, agents, sessions, kubernetes, queues_agent_updates } => {
            crate::agent_updates::set_queueing(node_id, queues_agent_updates);
            crate::node_updates::note_version(node_id, &version);

            hello(state, node_id, version, hostname, os, arch, agents, sessions, kubernetes).await
        }
        NodeToControl::SessionStarted { conversation_id, acp_session_id, modes, models, config_options } => session_started(state, node_id, conversation_id, acp_session_id, modes, models, config_options).await,
        NodeToControl::SessionsStarting { conversation_ids } => {
            for conversation_id in conversation_ids {
                state.hub.session_still_starting(node_id, conversation_id);
            }

            Ok(())
        }
        NodeToControl::HarnessOffered { agent, modes, models, config_options } => harness_offered(state, node_id, agent, modes, models, config_options).await,
        NodeToControl::PromptReceived { conversation_id, prompt_id } => {
            state.hub.acknowledge_prompt(node_id, conversation_id, prompt_id);

            Ok(())
        }
        NodeToControl::AcpUpdate { conversation_id, seq, update } => EventQueue::default().write(state, node_id, conversation_id, vec![(seq, update)]).await,
        NodeToControl::PermissionRequest { conversation_id, seq, request_id, request } => {
            let mut payload = request.clone();

            match payload.as_object_mut() {
                Some(fields) => {
                    fields.insert("request_id".into(), Value::String(request_id));
                }
                None => payload = json!({"request_id": request_id, "request": request}),
            }

            let recorded = record(state, node_id, conversation_id, Some(seq), EventKind::PermissionRequest, payload, Some(ConversationStatus::Input)).await?;

            if recorded && let Err(error) = crate::watches::conversation_ended(state, conversation_id, crate::watches::Ending::Waiting).await {
                let cause = error.into_cause();
                tracing::warn!("could not tell the watchers of {conversation_id} that it waits on the person: {}", cause);
            }

            Ok(())
        }
        NodeToControl::TurnEnd { conversation_id, seq, stop_reason, usage } => turn_end(state, node_id, conversation_id, Some(seq), stop_reason, usage).await,
        NodeToControl::SessionClosed { conversation_id } => {
            let ended = sqlx::query_scalar::<_, bool>(sqlx::AssertSqlSafe(format!("select {TURN_HAS_ENDED}"))).bind(conversation_id).fetch_one(&state.pool).await?;

            if !ended && state.hub.has_session(node_id, conversation_id) {
                return Ok(());
            }

            if !ended {
                record(state, node_id, conversation_id, None, EventKind::TurnEnd, json!({"stop_reason": "cancelled"}), Some(ConversationStatus::Done)).await?;
            }

            sqlx::query("update conversations set agent_active = false where id = $1 and node_id = $2 and agent_active").bind(conversation_id).bind(node_id).execute(&state.pool).await?;

            state.remove_session(node_id, conversation_id).await
        }
        NodeToControl::SessionFailed { conversation_id, seq, mut message } => {
            let recorded = sqlx::query_scalar::<_, bool>("select exists (select 1 from events where conversation_id = $1 and node_seq = $2)").bind(conversation_id).bind(seq).fetch_one(&state.pool).await?;

            if recorded || !runs_on_node(state, node_id, conversation_id).await? {
                state.hub.send(node_id, ControlToNode::Ack { conversation_id, seq });

                return Ok(());
            }

            state.remove_session(node_id, conversation_id).await?;
            state.hub.forget_prompts_of(conversation_id);
            state.hub.take_send_now(conversation_id);
            let owner = sqlx::query_scalar::<_, Uuid>("select owner from conversations where id = $1").bind(conversation_id).fetch_optional(&state.pool).await?;

            if let Some(owner) = owner {
                crate::moves::session_failed(state, owner, conversation_id);
            }

            if message.starts_with(mycelium_proto::link::NODE_AT_SESSION_LIMIT) {
                return wait_for_a_free_session(state, node_id, conversation_id, owner, seq, &message).await;
            }

            let mut limit = crate::usage_limits::inspect(state, node_id, conversation_id, &message).await?;

            if limit.is_none() && message.eq_ignore_ascii_case("Internal error") {
                if let Some((reply, detected)) = crate::usage_limits::inspect_reply(state, node_id, conversation_id).await? {
                    message = reply;
                    limit = Some(detected);
                }
            }

            stop_for_failure(state, node_id, conversation_id, owner, Some(seq), &message, limit).await
        }
        NodeToControl::SessionEvicted { conversation_id } => {
            let outside_a_turn = sqlx::query_scalar::<_, bool>("select agent_active from conversations where id = $1 and node_id = $2").bind(conversation_id).bind(node_id).fetch_optional(&state.pool).await?;
            let working = match outside_a_turn {
                Some(active) => active || waiting_on_background_task(state, conversation_id).await? || has_agents_out(state, conversation_id).await?,
                None => false,
            };

            if working {
                let message = "The node closed this chat's session to make room for another, and its background work stopped with it. Send a message to carry on.";
                record(state, node_id, conversation_id, None, EventKind::SessionNotice, json!({"setting": "session", "message": message}), None).await?;
                state.hub.note_for_agent(conversation_id, "The node closed your session to make room for another, so any background command or agent you had running has stopped. Check what it finished and start it again if it is still needed.".to_string());
            }

            Ok(())
        }
        NodeToControl::TranscriptsDiverged { conversation_id } => {
            let message = "This chat has two copies of its session on this node, and each has turns the other lacks. It carries on from the copy with the latest turn. Both copies are kept. Check the turns before this one, because the agent may not remember all of them.";
            record(state, node_id, conversation_id, None, EventKind::SessionNotice, json!({"setting": "session", "message": message}), None).await?;

            Ok(())
        }
        NodeToControl::SessionNotice { conversation_id, seq, setting, requested, current, message } => {
            let payload = json!({"setting": setting, "requested": requested, "message": message});
            let recorded = record(state, node_id, conversation_id, Some(seq), EventKind::SessionNotice, payload, None).await?;

            if !recorded {
                return Ok(());
            }

            if setting == mycelium_proto::link::INSTALLING_NOTICE {
                state.hub.forget_session_start(conversation_id);
            }

            let Some(current) = current else {
                return Ok(());
            };
            let column = match setting.as_str() {
                "model" => "model",
                "mode" => "mode",
                _ => return Ok(()),
            };
            let reverted = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!("update conversations set {column} = $3 where id = $1 and {column} = $2 returning {CONVERSATION_COLUMNS}")))
                .bind(conversation_id)
                .bind(&requested)
                .bind(&current)
                .fetch_optional(&state.pool)
                .await?;

            if let Some(reverted) = reverted {
                state.publish(Some(reverted.owner), StreamMessage::Conversation(reverted.to_proto()?));
            }

            Ok(())
        }
        NodeToControl::Workflow { conversation_id, run_id, line } => {
            if !runs_on_node(state, node_id, conversation_id).await? {
                return Ok(());
            }

            let limit = crate::usage_limits::inspect_workflow_line(state, node_id, conversation_id, &line).await?;
            let mut payload = json!({"run_id": run_id, "line": line, "at": chrono::Utc::now()});

            if let Some(limit) = limit {
                payload["usage_limit"] = limit;
            }

            let usage_limited = payload.get("usage_limit").is_some();
            record(state, node_id, conversation_id, None, EventKind::Workflow, payload, None).await?;

            let indexed = crate::workflows::index_agent_run(state, conversation_id, &run_id, &line, usage_limited).await;

            if let Err(error) = indexed {
                let cause = error.into_cause();
                tracing::warn!(%conversation_id, error = %cause, "indexing a workflow run failed");
            }

            if !matches!(line["type"].as_str(), Some("result" | "failed" | "ended")) {
                return Ok(());
            }

            let idle = sqlx::query_scalar::<_, bool>(sqlx::AssertSqlSafe(format!("select {TURN_HAS_ENDED} and not coalesce((select agent_active from conversations where id = $1), false)")))
            .bind(conversation_id)
            .fetch_one(&state.pool)
            .await?;

            if idle && !has_agents_out(state, conversation_id).await? {
                settle_background_work(state, conversation_id, ConversationStatus::Working, ConversationStatus::Review).await?;
            }

            Ok(())
        }
        NodeToControl::Logins { logins } => store_logins(state, node_id, logins).await,
        NodeToControl::NodeStatus { kubernetes } => store_node_status(state, node_id, kubernetes).await,
        NodeToControl::AgentUpdateOutput { update_id, data } => {
            if let Some(owner) = state.hub.agent_update_owner(update_id).filter(|owner| owner.node_id == node_id) {
                state.publish(Some(owner.user_id), StreamMessage::AgentUpdateOutput { update_id, data });
            }

            Ok(())
        }
        NodeToControl::AgentUpdateFinished { update_id, ok } => {
            if let Some(owner) = state.hub.agent_update_owner(update_id).filter(|owner| owner.node_id == node_id) {
                state.hub.finish_agent_update(update_id);
                state.publish(Some(owner.user_id), StreamMessage::AgentUpdateFinished { update_id, ok });
            }

            Ok(())
        }
        NodeToControl::Agents { agents } => replace_agents(state, node_id, &agents).await,
        NodeToControl::LoginOutput { login_id, data } => {
            if let Some(owner) = state.hub.login_owner(login_id).filter(|owner| owner.node_id == node_id) {
                state.publish(Some(owner.user_id), StreamMessage::LoginOutput { login_id, data });
            }

            Ok(())
        }
        NodeToControl::LoginFinished { login_id, ok } => {
            if let Some(owner) = state.hub.login_owner(login_id).filter(|owner| owner.node_id == node_id) {
                state.hub.finish_login(login_id);
                state.publish(Some(owner.user_id), StreamMessage::LoginFinished { login_id, ok });
            }

            Ok(())
        }
        NodeToControl::TerminalOutput { terminal_id, data } => {
            if let Some(owner) = state.hub.terminal_owner(terminal_id).filter(|owner| owner.node_id == node_id) {
                let bytes = base64::engine::general_purpose::STANDARD.decode(&data).unwrap_or_default();
                let offset = state.hub.append_terminal_output(terminal_id, &bytes).unwrap_or_default();

                state.publish(Some(owner.user_id), StreamMessage::TerminalOutput { terminal_id, data, offset });
            }

            Ok(())
        }
        NodeToControl::TerminalList { terminals } => {
            let mut live = HashSet::new();

            for terminal in terminals {
                let owner = sqlx::query_scalar::<_, Uuid>("select owner from conversations c where c.id = $1 and (c.node_id = $2 or exists (select 1 from conversation_action_items i where i.conversation_id = c.id and i.node_id = $2))").bind(terminal.conversation_id).bind(node_id).fetch_optional(&state.pool).await?;

                match owner {
                    Some(user_id) => {
                        state.hub.track_terminal(terminal.terminal_id, node_id, user_id, terminal.conversation_id, terminal.total);
                        live.insert(terminal.terminal_id);
                    }
                    None => {
                        state.hub.send(node_id, ControlToNode::StopTerminal { terminal_id: terminal.terminal_id });
                    }
                }
            }

            state.finish_terminals_of_node(node_id, &live);

            Ok(())
        }
        NodeToControl::TerminalBuffer { request_id, found, data, total, .. } => {
            state.hub.answer(node_id, request_id, TerminalBufferAnswer { found, data, total });

            Ok(())
        }
        NodeToControl::TerminalExited { terminal_id, exit_code } => {
            if let Some(owner) = state.hub.terminal_owner(terminal_id).filter(|owner| owner.node_id == node_id) {
                let captured = state.hub.captured_terminal_output(terminal_id);

                state.hub.finish_terminal(terminal_id);
                state.publish(Some(owner.user_id), StreamMessage::TerminalExited { terminal_id, exit_code });
                action_items::run_ended_in_background(state, terminal_id, RunEnd::Exited(exit_code), captured);
            }

            Ok(())
        }
        NodeToControl::EnvironmentCapability { capability } => {
            for record in state.hub.record_environment_capability(node_id, capability) {
                environments::publish_environment(state, &record);
            }

            publish_node(state, node_id).await
        }
        NodeToControl::EnvironmentChanged { conversation_id, state: reported, failure, browser } => {
            if let Some(record) = state.hub.report_environment(node_id, conversation_id, reported, failure, browser) {
                environments::publish_environment(state, &record);
            }

            Ok(())
        }
        NodeToControl::EnvironmentWindows { conversation_id, windows } => {
            if let Some(record) = state.hub.report_environment_windows(node_id, conversation_id, windows) {
                environments::publish_environment(state, &record);
            }

            Ok(())
        }
        NodeToControl::EnvironmentLaunched { request_id, window, error } => {
            state.hub.answer(node_id, request_id, EnvironmentLaunchAnswer { window, error });

            Ok(())
        }
        NodeToControl::EnvironmentInputDone { request_id, error } => {
            state.hub.answer(node_id, request_id, EnvironmentInputAnswer { error });

            Ok(())
        }
        NodeToControl::EnvironmentScreenshotTaken { request_id, png, error } => {
            state.hub.answer(node_id, request_id, EnvironmentScreenshotAnswer { png, error });

            Ok(())
        }
        NodeToControl::EnvironmentBrowserControls { request_id, page, controls, error } => {
            state.hub.answer(node_id, request_id, BrowserControlsAnswer { page, controls, error });

            Ok(())
        }
        NodeToControl::EnvironmentBrowserActed { request_id, error } => {
            state.hub.answer(node_id, request_id, BrowserActedAnswer { error });

            Ok(())
        }
        NodeToControl::EnvironmentStreamData { stream_id, data } => {
            state.hub.environment_stream_data(node_id, stream_id, data);

            Ok(())
        }
        NodeToControl::EnvironmentStreamClosed { stream_id } => {
            state.hub.finish_environment_stream(node_id, stream_id);

            Ok(())
        }
        NodeToControl::Transcript { path, offset, data, size } => store_transcript(state, node_id, path, offset, data, size).await,
        NodeToControl::WorkingCopy { .. } | NodeToControl::WorkingCopyPart { .. } => Ok(()),
        NodeToControl::LeftBehind { conversation_id, branch, changed_files, base, patch } => crate::working_copies::leave_behind(state, node_id, conversation_id, branch, changed_files, base, patch).await,
        NodeToControl::Resources { sample } => {
            state.hub.record_resources(node_id, sample.clone());
            state.publish(None, StreamMessage::NodeResources { node_id, sample });

            Ok(())
        }
        NodeToControl::Files { request_id, paths } => {
            state.hub.answer(node_id, request_id, paths);

            Ok(())
        }
        NodeToControl::FolderFiles { request_id, files, truncated, error } => {
            state.hub.answer(node_id, request_id, FolderAnswer { files, truncated, error });

            Ok(())
        }
        NodeToControl::GitChunk { request_id, seq, data } => {
            state.hub.hold_git_chunk(node_id, request_id, seq, data);

            Ok(())
        }
        NodeToControl::GitResult { request_id, ok, mut output, mut error } => {
            let node_ms = output.as_object_mut().and_then(|fields| fields.remove("node_ms")).and_then(|value| value.as_u64());
            let expected = output.get("chunks").and_then(serde_json::Value::as_u64);
            let pieces = state.hub.take_git_chunks(node_id, request_id);

            if ok && let Some(expected) = expected {
                let in_order = pieces.len() as u64 == expected && pieces.iter().enumerate().all(|(index, (seq, _))| *seq as usize == index);

                if in_order {
                    output["data"] = pieces.into_iter().map(|(_, data)| data).collect::<String>().into();

                    if let Some(fields) = output.as_object_mut() {
                        fields.remove("chunks");
                    }
                } else {
                    error = Some("The file arrived from the node incomplete. Try again.".into());
                    output = serde_json::Value::Null;
                    state.hub.answer(node_id, request_id, GitAnswer { ok: false, output, error, node_ms });

                    return Ok(());
                }
            }

            state.hub.answer(node_id, request_id, GitAnswer { ok, output, error, node_ms });

            Ok(())
        }
        NodeToControl::Steered { request_id, outcome, error } => {
            if let Some(error) = error {
                tracing::warn!("node {node_id} could not steer the turn: {error}");
            }

            state.hub.answer(node_id, request_id, SteerAnswer { outcome });

            Ok(())
        }
        NodeToControl::UpdateResult { ok, message } => crate::node_updates::record_result(state, node_id, ok, message).await,
        NodeToControl::RunningCommand { request_id, running } => {
            state.hub.answer(node_id, request_id, RunningCommandAnswer { running });

            Ok(())
        }
        NodeToControl::ProcessStopped { request_id, ok, error } => {
            state.hub.answer(node_id, request_id, ProcessAnswer { ok, error });

            Ok(())
        }
        NodeToControl::ResetUsed { request_id, outcome, error } => {
            state.hub.answer(node_id, request_id, ResetAnswer { outcome, error });

            Ok(())
        }
        NodeToControl::InstructionsHeld { revision, unmanaged } => {
            sqlx::query("update nodes set instructions_revision = $2, instructions_unmanaged = $3 where id = $1").bind(node_id).bind(revision).bind(unmanaged).execute(&state.pool).await?;

            publish_node(state, node_id).await
        }
        NodeToControl::ApiTokenSaved { conversation_id, path } => api_access::token_saved(state, node_id, conversation_id, path).await,
        NodeToControl::SshTokenSaved { request_id, path } => ssh_access::token_saved(state, node_id, request_id, path).await,
        NodeToControl::SshData { session_id, data } => ssh_access::node_data(node_id, session_id, data),
        NodeToControl::SshClosed { session_id } => ssh_access::node_closed(node_id, session_id),
        NodeToControl::MemoriesFound { found } => memories_link::found(state, node_id, found).await,
        NodeToControl::MemoriesLine { session_id, line } => {
            state.hub.hear_memories(node_id, session_id, memories_link::Heard::Line(line));

            Ok(())
        }
        NodeToControl::MemoriesClosed { session_id, code } => {
            state.hub.hear_memories(node_id, session_id, memories_link::Heard::Closed(code));

            Ok(())
        }
        NodeToControl::FirewallEvent(event) => crate::firewall::ingest(state, node_id, event).await,
        NodeToControl::AllowanceUsed { id } => crate::firewall::allowance_used(state, node_id, id).await,
        NodeToControl::FirewallKnownSecrets { conversation_id, variables } => crate::firewall::known_secrets(state, node_id, conversation_id, variables).await,
        NodeToControl::Pong => {
            sqlx::query("update nodes set last_seen_at = now() where id = $1 and (last_seen_at is null or last_seen_at < now() - interval '30 seconds')").bind(node_id).execute(&state.pool).await?;

            Ok(())
        }
    }
}

async fn runs_on_node(state: &AppState, node_id: Uuid, conversation_id: Uuid) -> ApiResult<bool> {
    let found = sqlx::query_scalar::<_, bool>("select exists (select 1 from conversations where id = $1 and node_id = $2)").bind(conversation_id).bind(node_id).fetch_one(&state.pool).await?;

    Ok(found)
}

async fn stop_at_limit(state: &AppState, node_id: Uuid, conversation_id: Uuid, message: &str, limit: crate::usage_limits::Detected) -> ApiResult<()> {
    let owner = sqlx::query_scalar::<_, Uuid>("select owner from conversations where id = $1").bind(conversation_id).fetch_optional(&state.pool).await?;

    state.hub.forget_prompts_of(conversation_id);

    stop_for_failure(state, node_id, conversation_id, owner, None, message, Some(limit)).await
}

async fn reject_login(state: &AppState, node_id: Uuid, conversation_id: Uuid) -> ApiResult<()> {
    let ran_as = sqlx::query_as::<_, (String, Option<String>)>("select agent, account from conversations where id = $1").bind(conversation_id).fetch_optional(&state.pool).await?;

    if let Some((agent, account)) = ran_as
        && let Ok(agent) = crate::store::parse_enum::<AgentId>(&agent)
    {
        state.hub.send(node_id, ControlToNode::LoginRejected { agent, account });
    }

    Ok(())
}

async fn wait_for_a_free_session(state: &AppState, node_id: Uuid, conversation_id: Uuid, owner: Option<Uuid>, seq: i64, message: &str) -> ApiResult<()> {
    let notice = json!({"setting": "session", "message": format!("{message} This conversation starts on its own as soon as one finishes.")});
    let recorded = record_requeuing(state, node_id, conversation_id, Some(seq), EventKind::SessionNotice, notice, Some(ConversationStatus::Failed), owner.is_some()).await?;

    if owner.is_some() && recorded {
        crate::usage_limits::schedule_while_failed(state, conversation_id, chrono::Utc::now() + chrono::Duration::seconds(crate::usage_limits::RESUME_DELAY_SECONDS)).await?;
    }

    Ok(())
}

pub(crate) async fn stop_for_failure(state: &AppState, node_id: Uuid, conversation_id: Uuid, owner: Option<Uuid>, seq: Option<i64>, message: &str, limit: Option<crate::usage_limits::Detected>) -> ApiResult<()> {
    let resume_at = limit.as_ref().and_then(|limit| limit.resume_at);
    let resumes_on_another_account = limit.as_ref().is_some_and(|limit| limit.resumes_on_another_account);
    let limited_account = limit.as_ref().and_then(|limit| limit.account.clone());
    let account_has_room = limit.as_ref().is_some_and(|limit| limit.account_has_room);
    let limited_window = limit.as_ref().and_then(|limit| limit.payload["usage_limit"]["window"].as_str().map(str::to_string));

    let hit_limit = limit.is_some();
    let goal_handled = if hit_limit { crate::goals::hold(state, conversation_id).await } else { crate::goals::session_failed(state, conversation_id).await };

    if let Err(error) = goal_handled {
        let cause = error.into_cause();
        tracing::warn!("goal handling after a failed session failed for {conversation_id}: {}", cause);
    }

    let sign_in_required = limit.is_none() && message.to_lowercase().contains("authentication required");
    let session_unusable = !hit_limit && ["could not resume the session", "turn is already running", "session not found"].iter().any(|needle| message.to_lowercase().contains(needle));
    let mut payload = match limit {
        Some(limit) => limit.payload,
        None if sign_in_required => json!({"message": message, "sign_in_required": true}),
        None => json!({"message": message}),
    };

    if session_unusable && owner.is_some() {
        let retiring = sqlx::query_as::<_, (String, Option<String>, Option<String>)>("select agent, account, model from conversations where id = $1 and acp_session_id is not null").bind(conversation_id).fetch_optional(&state.pool).await?;

        if let Some((agent, account, model)) = retiring {
            payload["from"] = json!({"agent": agent, "account": account, "model": model});
        }
    }

    if sign_in_required {
        reject_login(state, node_id, conversation_id).await?;
    }

    let recorded = record_requeuing(state, node_id, conversation_id, seq, EventKind::Error, payload, Some(ConversationStatus::Failed), owner.is_some()).await?;

    if recorded && let Err(error) = crate::watches::conversation_ended(state, conversation_id, crate::watches::Ending::Failed).await {
        let cause = error.into_cause();
        tracing::warn!("could not tell the watchers of {conversation_id} that it failed: {}", cause);
    }

    if recorded && !hit_limit && let Err(error) = crate::message_proposals::withdraw_all_from(state, conversation_id).await {
        let cause = error.into_cause();
        tracing::warn!("could not withdraw the pending messages of {conversation_id} after it failed: {}", cause);
    }

    if let Some(owner) = owner.filter(|_| recorded && session_unusable) {
        let retired = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!(
            "update conversations set previous_session_ids = case when acp_session_id is null then previous_session_ids else array_append(coalesce(previous_session_ids, '{{}}'), acp_session_id) end, acp_session_id = null
             where id = $1 and acp_session_id is not null returning {CONVERSATION_COLUMNS}"
        )))
        .bind(conversation_id)
        .fetch_optional(&state.pool)
        .await?;

        if let Some(row) = retired {
            state.publish(Some(owner), StreamMessage::Conversation(row.to_proto()?));
        }
    }

    let mut switched = false;

    if let Some(owner) = owner.filter(|_| recorded && hit_limit) {
        let window = limited_window.as_deref().unwrap_or("usage");

        if !account_has_room && let Err(error) = crate::routing::record_limit(state, owner, conversation_id, window, resume_at).await {
            let cause = error.into_cause();
            tracing::warn!("could not record the usage limit of {conversation_id}: {}", cause);
        }

        if crate::routing::switch_after_limit(state, owner, conversation_id, window).await {
            let text = format!("The usage limit was reached on {}. Continue from where you stopped.", limited_account.as_deref().unwrap_or("the account in use"));

            match crate::routing::carry_on(state, owner, conversation_id, &text).await {
                Ok(()) => switched = true,
                Err(error) => {
                    let cause = error.into_cause();
                    tracing::warn!("carrying on {conversation_id} after it moved account failed: {}", cause);
                }
            }
        }
    }

    if let Some(owner) = owner.filter(|_| recorded && hit_limit && !switched) {
        match crate::routing::exhausted(state, owner, conversation_id, resume_at).await {
            Ok(Some(message)) => {
                record(state, node_id, conversation_id, None, EventKind::SessionNotice, json!({"setting": "usage_limit", "message": message}), None).await?;
            }
            Ok(None) => {}
            Err(error) => {
                let cause = error.into_cause();
                tracing::warn!("could not say why {conversation_id} stayed at its limit: {}", cause);
            }
        }
    }

    let freed_at = match owner.filter(|_| recorded && resumes_on_another_account && !switched) {
        Some(owner) => crate::routing::next_free_at(state, owner, conversation_id).await?.map(|at| at + chrono::Duration::seconds(crate::usage_limits::RESUME_DELAY_SECONDS)),
        None => None,
    };

    let resumes_at = resume_at.into_iter().chain(freed_at).min().filter(|_| recorded && !switched);

    if let Some(at) = resumes_at {
        crate::usage_limits::schedule_while_failed(state, conversation_id, at).await?;
    }

    if recorded && !switched && resumes_at.is_none() {
        crate::duties::round_failed(state, conversation_id, message).await?;
    }

    Ok(())
}

async fn store_agents(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, node_id: Uuid, agents: &[AgentInfo]) -> ApiResult<()> {
    sqlx::query("delete from agents where node_id = $1").bind(node_id).execute(&mut **tx).await?;

    for agent in agents {
        sqlx::query("insert into agents (node_id, agent, version, available, cli_version) values ($1, $2, $3, $4, $5)")
            .bind(node_id)
            .bind(enum_text(&agent.agent))
            .bind(&agent.version)
            .bind(agent.available)
            .bind(&agent.cli_version)
            .execute(&mut **tx)
            .await?;
    }

    Ok(())
}

async fn replace_agents(state: &AppState, node_id: Uuid, agents: &[AgentInfo]) -> ApiResult<()> {
    let mut tx = state.pool.begin().await?;
    store_agents(&mut tx, node_id, agents).await?;
    tx.commit().await?;
    crate::agent_updates::offer(state, node_id).await?;
    crate::opencode::offer_on(state, node_id).await?;

    publish_node(state, node_id).await
}

#[allow(clippy::too_many_arguments)]
async fn hello(state: &AppState, node_id: Uuid, version: String, hostname: String, os: String, arch: String, agents: Vec<AgentInfo>, sessions: Vec<SessionPosition>, kubernetes: Option<KubernetesNode>) -> ApiResult<()> {
    crate::instructions::push_to(state, node_id, false).await?;
    crate::error_reporting::push_to(state, node_id).await?;
    crate::firewall::push_to(state, node_id, &sessions.iter().filter(|session| session.live).map(|session| session.conversation_id).collect::<Vec<_>>()).await?;

    let offline_since = sqlx::query_scalar::<_, chrono::DateTime<chrono::Utc>>("select last_seen_at from nodes where id = $1 and last_seen_at < now() - interval '2 minutes'").bind(node_id).fetch_optional(&state.pool).await?;
    let mut tx = state.pool.begin().await?;
    sqlx::query("update nodes set version = $2, hostname = $3, os = $4, arch = $5, kubernetes = $6, last_seen_at = now() where id = $1")
        .bind(node_id)
        .bind(&version)
        .bind(hostname)
        .bind(os)
        .bind(arch)
        .bind(kubernetes.map(sqlx::types::Json))
        .execute(&mut *tx)
        .await?;
    store_agents(&mut tx, node_id, &agents).await?;
    tx.commit().await?;

    let live: HashSet<Uuid> = sessions.iter().filter(|session| session.live).map(|session| session.conversation_id).collect();
    let accounted_for: HashSet<Uuid> = sessions.iter().filter(|session| session.live || session.failure_follows).map(|session| session.conversation_id).collect();
    fail_conversations_without_a_session(state, node_id, &accounted_for).await?;
    state.hub.set_sessions(node_id, live.clone());

    let put_away = sqlx::query_as::<_, crate::store::ConversationRow>(sqlx::AssertSqlSafe(format!("select {CONVERSATION_COLUMNS} from conversations where id = any($1) and archived_at is not null")))
        .bind(live.iter().copied().collect::<Vec<_>>())
        .fetch_all(&state.pool)
        .await?;

    for row in put_away {
        crate::conversations::put_away(state, &row).await?;
    }

    let moved_away = sqlx::query_scalar::<_, Uuid>("select id from conversations where id = any($1) and node_id <> $2").bind(live.iter().copied().collect::<Vec<_>>()).bind(node_id).fetch_all(&state.pool).await?;
    let left_at = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");

    for conversation_id in moved_away {
        state.hub.send(node_id, ControlToNode::SetAside { conversation_id, branch: format!("mycelium/left/{conversation_id}-{left_at}") });
    }

    let conversations = sqlx::query_scalar::<_, Uuid>("select id from conversations where node_id = $1").bind(node_id).fetch_all(&state.pool).await?;

    let highest = highest_node_seqs(&state.pool, &conversations).await?;

    for conversation_id in conversations {
        let seq = highest.get(&conversation_id).copied().unwrap_or(0);

        if seq > 0 || live.contains(&conversation_id) {
            state.hub.send(node_id, ControlToNode::Ack { conversation_id, seq });
        }
    }

    for prompt in state.hub.unacknowledged_prompts_on(node_id, &live) {
        let attachments = crate::attachments::for_node(state, &prompt.attachments).await?;
        state.hub.send(node_id, ControlToNode::Prompt { conversation_id: prompt.conversation_id, prompt_id: prompt.prompt_id, text: prompt.text, attachments });
    }

    crate::node_updates::offer_to_an_older_node(state, node_id);
    crate::agent_updates::offer(state, node_id).await?;
    crate::opencode::offer_on(state, node_id).await?;
    publish_node(state, node_id).await?;

    let waiting = sqlx::query_as::<_, (Uuid, Uuid, bool)>(
        "select c.id, c.owner, c.status = 'failed' and c.resume_at is null and c.archived_at is null
                    and coalesce(bool_or(q.returned_event is null and q.created_at > (select max(e.created_at) from events e where e.conversation_id = c.id and e.kind = 'error')), false)
             from queued_prompts q join conversations c on c.id = q.conversation_id where c.node_id = $1 group by c.id",
    )
    .bind(node_id)
    .fetch_all(&state.pool)
    .await?;

    if let Some(offline_since) = offline_since {
        let agents: Vec<(Uuid, Uuid)> = waiting.iter().map(|(conversation_id, owner, _)| (*conversation_id, *owner)).collect();

        if let Err(error) = crate::swarm_usage::tell_overseer_node_is_back(state, node_id, offline_since, &agents).await {
            tracing::warn!("could not tell the Overseer that node {node_id} is online again: {}", error.into_cause());
        }
    }

    for (conversation_id, owner, sent_after_failing) in waiting {
        if !sent_after_failing {
            pump(state, conversation_id, false).await?;

            continue;
        }

        if let Err(error) = crate::prompts::retry_failed(state, owner, conversation_id).await {
            let cause = error.into_cause();
            tracing::warn!("could not start {conversation_id} again for the messages sent while its node was offline: {}", cause);
        }
    }

    Ok(())
}

async fn fail_conversations_without_a_session(state: &AppState, node_id: Uuid, accounted_for: &HashSet<Uuid>) -> ApiResult<()> {
    let running = sqlx::query_scalar::<_, Uuid>("select id from conversations where node_id = $1 and status in ('working', 'input')").bind(node_id).fetch_all(&state.pool).await?;

    for conversation_id in running.into_iter().filter(|id| !accounted_for.contains(id)) {
        let mut tx = state.pool.begin().await?;
        let Some(row) = lock_on_node(&mut tx, conversation_id, node_id).await? else {
            continue;
        };

        if !matches!(row.status.as_str(), "working" | "input") {
            continue;
        }

        let message = "The agent stopped while this conversation was running, so the last message may not have been handled. Send a message to carry on; it resumes from where it stopped.";
        let event = append_event(&mut tx, conversation_id, EventKind::Error, &json!({"message": message}), None).await?;
        let updated = set_status(&mut tx, conversation_id, ConversationStatus::Failed).await?;
        let requeued = crate::usage_limits::requeue_unanswered(&mut tx, conversation_id).await?;
        tx.commit().await?;

        if let Some(event) = event {
            state.publish(Some(row.owner), StreamMessage::Event(event));
        }

        if requeued > 0 {
            tracing::info!("{requeued} unanswered messages of {conversation_id} went back to its queue");
            crate::store::publish_queue(state, row.owner, conversation_id).await?;
        }

        state.publish(Some(row.owner), StreamMessage::Conversation(updated.to_proto()?));
        crate::duties::round_failed(state, conversation_id, message).await?;
    }

    Ok(())
}

fn model_option(config_options: Option<&Value>) -> Option<&Value> {
    config_options.and_then(Value::as_array).into_iter().flatten().find(|option| option["id"] == "model" || option["category"] == "model")
}

fn running_model<'a>(models: Option<&'a Value>, config_options: Option<&'a Value>) -> Option<&'a str> {
    match models {
        Some(models) => models["currentModelId"].as_str(),
        None => model_option(config_options).and_then(|option| option["currentValue"].as_str()),
    }
}

fn reported_models(models: Option<&Value>, config_options: Option<&Value>) -> Vec<HarnessModel> {
    let advertised = models.and_then(|models| models["availableModels"].as_array()).into_iter().flatten().filter_map(|model| Some(HarnessModel { id: model["modelId"].as_str()?.to_string(), name: model["name"].as_str().unwrap_or_else(|| model["modelId"].as_str().unwrap_or_default()).to_string() }));
    let mut found: Vec<HarnessModel> = advertised.collect();

    if found.is_empty() {
        let choices = model_option(config_options).and_then(|option| option["options"].as_array()).into_iter().flatten();
        found = choices.filter_map(|choice| Some(HarnessModel { id: choice["value"].as_str()?.to_string(), name: choice["name"].as_str().unwrap_or_else(|| choice["value"].as_str().unwrap_or_default()).to_string() })).collect();
    }

    found
}

fn reported_modes(modes: Option<&Value>) -> Vec<HarnessModel> {
    let advertised = modes.and_then(|modes| modes["availableModes"].as_array()).into_iter().flatten();

    advertised.filter_map(|mode| Some(HarnessModel { id: mode["id"].as_str()?.to_string(), name: mode["name"].as_str().unwrap_or_else(|| mode["id"].as_str().unwrap_or_default()).to_string() })).collect()
}

async fn record_harness(tx: &mut sqlx::PgConnection, node_id: Uuid, agent: &str, account: &str, modes: Option<&Value>, models: Option<&Value>, config_options: Option<&Value>) -> ApiResult<bool> {
    let mut reported = reported_models(models, config_options);

    if agent == AgentId::Opencode.as_str() {
        for model in &mut reported {
            model.name = crate::opencode::shown_name(&model.id);
        }
    }

    let offered_modes = reported_modes(modes);
    let models_reported = !reported.is_empty() || config_options.is_some();
    let reports = models_reported || !offered_modes.is_empty();

    if reports {
        sqlx::query(
            "insert into harness_models (node_id, agent, account, models, default_model, config_options, modes, reported_at) values ($1, $2, $3, $4, $5, $6, $7, now())
             on conflict (node_id, agent, account) do update set
                models = case when $8 then excluded.models else harness_models.models end,
                default_model = case when $8 then excluded.default_model else harness_models.default_model end,
                config_options = case when $8 then excluded.config_options else harness_models.config_options end,
                modes = coalesce(excluded.modes, harness_models.modes), reported_at = case when $8 then now() else harness_models.reported_at end",
        )
        .bind(node_id)
        .bind(agent)
        .bind(account)
        .bind(sqlx::types::Json(&reported))
        .bind(models.and_then(|models| models["currentModelId"].as_str()))
        .bind(config_options)
        .bind(Some(sqlx::types::Json(&offered_modes)).filter(|_| !offered_modes.is_empty()))
        .bind(models_reported)
        .execute(&mut *tx)
        .await?;
    }

    Ok(reports)
}

async fn harness_offered(state: &AppState, node_id: Uuid, agent: AgentId, modes: Option<Value>, models: Option<Value>, config_options: Option<Value>) -> ApiResult<()> {
    let mut connection = state.pool.acquire().await?;
    let reports = record_harness(&mut *connection, node_id, &enum_text(&agent), "", modes.as_ref(), models.as_ref(), config_options.as_ref()).await?;
    drop(connection);

    if reports {
        publish_node(state, node_id).await?;
    }

    Ok(())
}

async fn session_started(state: &AppState, node_id: Uuid, conversation_id: Uuid, acp_session_id: String, modes: Option<Value>, models: Option<Value>, config_options: Option<Value>) -> ApiResult<()> {
    let mut tx = state.pool.begin().await?;
    let Some(before) = lock_on_node(&mut tx, conversation_id, node_id).await? else {
        return Ok(());
    };

    let mode = modes.as_ref().and_then(|modes| modes["currentModeId"].as_str()).map(str::to_string);
    let model = running_model(models.as_ref(), config_options.as_ref()).map(str::to_string);
    let models_value = models.clone();
    let config_value = config_options.clone();
    let options = json!({"modes": modes, "models": models, "config_options": config_options});
    let updated = sqlx::query_as::<_, crate::store::ConversationRow>(sqlx::AssertSqlSafe(format!(
        "update conversations set
            mode = coalesce($3, mode),
            model = coalesce($4, model),
            acp_session_id = $2, options = $5, updated_at = now() where id = $1 returning {}",
        crate::store::CONVERSATION_COLUMNS
    )))
    .bind(conversation_id)
    .bind(acp_session_id)
    .bind(mode)
    .bind(model)
    .bind(options)
    .fetch_one(&mut *tx)
    .await?;
    let reports = record_harness(&mut *tx, node_id, &updated.agent, updated.account.as_deref().unwrap_or_default(), modes.as_ref(), models_value.as_ref(), config_value.as_ref()).await?;

    tx.commit().await?;

    if reports {
        publish_node(state, node_id).await?;
    }

    state.add_session(node_id, conversation_id).await?;
    state.hub.forget_session_start(conversation_id);
    state.publish(Some(updated.owner), StreamMessage::Conversation(updated.to_proto()?));
    crate::conversations::spawn_branch_refresh(state, conversation_id);
    crate::working_copies::send_sync_settings(state, node_id, conversation_id).await?;

    if let Some(chosen) = before.model.as_deref() && updated.model.as_deref() != Some(chosen) && let Err(error) = crate::prompts::apply_model(state, updated.owner, conversation_id, Some(chosen), None).await {
        let cause = error.into_cause();
        tracing::warn!("could not set the model {chosen} chosen for conversation {conversation_id}: {}", cause);
    }

    if before.acp_session_id.is_none() && let Some(config) = before.options.as_ref().and_then(|options| options.get("initial_config")) {
        let config = serde_json::from_value(config.clone()).map_err(|_| ApiError::bad_request("invalid_config", "Choose an available agent setting."))?;
        crate::prompts::set_config(state, updated.owner, conversation_id, mycelium_proto::api::ConfigRequest { mode: None, model: None, config: Some(config) }).await?;
    }

    if let Err(error) = crate::agent_settings::apply_session_mode(state, &updated, before.mode.as_deref()).await {
        let cause = error.into_cause();
        tracing::warn!("could not set the mode of conversation {conversation_id}: {}", cause);
    }

    pump(state, conversation_id, before.acp_session_id.is_none()).await
}

pub(crate) async fn record(state: &AppState, node_id: Uuid, conversation_id: Uuid, seq: Option<i64>, kind: EventKind, payload: Value, transition: Option<ConversationStatus>) -> ApiResult<bool> {
    record_requeuing(state, node_id, conversation_id, seq, kind, payload, transition, false).await
}

#[allow(clippy::too_many_arguments)]
async fn record_requeuing(state: &AppState, node_id: Uuid, conversation_id: Uuid, seq: Option<i64>, kind: EventKind, payload: Value, transition: Option<ConversationStatus>, requeue: bool) -> ApiResult<bool> {
    let mut tx = state.pool.begin().await?;
    let Some(row) = lock_on_node(&mut tx, conversation_id, node_id).await? else {
        return Ok(false);
    };

    let event = append_event(&mut tx, conversation_id, kind, &payload, seq).await?;
    let mut updated = None;
    let mut withdrawn = Vec::new();

    if let Some(ended) = event.as_ref().filter(|_| kind == EventKind::TurnEnd) {
        sqlx::query("update conversations set agent_active = false where id = $1").bind(conversation_id).execute(&mut *tx).await?;
        crate::store::note_agent_reply(&mut tx, conversation_id, ended.seq).await?;
    }

    if event.is_some() && matches!(kind, EventKind::TurnEnd | EventKind::Error) {
        let abandoned = sqlx::query_scalar::<_, String>(
            "select r.payload->>'request_id' from events r where r.conversation_id = $1 and r.kind = 'permission_request'
               and not exists (select 1 from events s where s.conversation_id = $1 and s.kind = 'permission_resolved' and s.payload->>'request_id' = r.payload->>'request_id' and s.seq > r.seq)
             order by r.seq",
        )
        .bind(conversation_id)
        .fetch_all(&mut *tx)
        .await?;

        for request_id in abandoned {
            withdrawn.extend(append_event(&mut tx, conversation_id, EventKind::PermissionResolved, &json!({"request_id": request_id, "option_id": "withdrawn"}), None).await?);
        }
    }

    let failed = row.status == enum_text(&ConversationStatus::Failed);
    let outlived_failure = match (failed, kind == EventKind::TurnEnd && event.is_some()) {
        (true, true) => sqlx::query_scalar::<_, bool>(
            "select exists (select 1 from events where conversation_id = $1 and kind = 'acp_update' and payload->'update'->>'sessionUpdate' in ('tool_call', 'agent_message_chunk')
               and seq > (select coalesce(max(seq), 0) from events where conversation_id = $1 and kind = 'error'))",
        )
        .bind(conversation_id)
        .fetch_one(&mut *tx)
        .await?,
        _ => false,
    };
    let answered_returns = match outlived_failure {
        true => sqlx::query("delete from queued_prompts where conversation_id = $1 and returned_event is not null").bind(conversation_id).execute(&mut *tx).await?.rows_affected(),
        false => 0,
    };

    if event.is_some()
        && let Some(status) = transition
        && (!failed || outlived_failure)
    {
        updated = Some(set_status(&mut tx, conversation_id, status).await?);
    }

    let requeued = match requeue && event.is_some() {
        true => crate::usage_limits::requeue_unanswered(&mut tx, conversation_id).await?,
        false => 0,
    };

    tx.commit().await?;

    if requeued > 0 {
        tracing::info!("{requeued} unanswered messages of {conversation_id} went back to its queue");
    }

    if answered_returns > 0 || requeued > 0 {
        crate::store::publish_queue(state, row.owner, conversation_id).await?;
    }

    let acknowledged = highest_node_seq(&state.pool, conversation_id).await?;
    state.hub.send(node_id, ControlToNode::Ack { conversation_id, seq: acknowledged });

    let inserted = event.is_some();

    if let Some(event) = event {
        state.publish(Some(row.owner), StreamMessage::Event(event));
    }

    for event in withdrawn {
        state.publish(Some(row.owner), StreamMessage::Event(event));
    }

    if let Some(updated) = updated {
        state.publish(Some(row.owner), StreamMessage::Conversation(updated.to_proto()?));
        crate::swarm::changed(state, row.owner);
    }

    Ok(inserted)
}

struct Event<'a> {
    conversation_id: Uuid,
    seq: Option<i64>,
    kind: &'a str,
}

impl Event<'_> {
    fn of(message: &NodeToControl) -> Option<Event<'_>> {
        let (conversation_id, seq, kind) = match message {
            NodeToControl::AcpUpdate { conversation_id, seq, update } => (conversation_id, Some(*seq), update["update"]["sessionUpdate"].as_str().unwrap_or("update")),
            NodeToControl::PermissionRequest { conversation_id, seq, .. } => (conversation_id, Some(*seq), "permission_request"),
            NodeToControl::TurnEnd { conversation_id, seq, .. } => (conversation_id, Some(*seq), "turn_end"),
            NodeToControl::SessionFailed { conversation_id, seq, .. } => (conversation_id, Some(*seq), "session_failed"),
            NodeToControl::SessionNotice { conversation_id, seq, .. } => (conversation_id, Some(*seq), "session_notice"),
            NodeToControl::SessionStarted { conversation_id, .. } => (conversation_id, None, "session_started"),
            NodeToControl::SessionClosed { conversation_id } => (conversation_id, None, "session_closed"),
            NodeToControl::SessionEvicted { conversation_id } => (conversation_id, None, "session_evicted"),
            _ => return None,
        };

        Some(Event { conversation_id: *conversation_id, seq, kind })
    }
}

#[derive(Default)]
struct EventQueue {
    waiting: VecDeque<NodeToControl>,
    last_tool_updates: HashMap<(Uuid, String), Value>,
    save_at: Option<Instant>,
    failures: u32,
    refusals: u32,
    left_some_with_the_node: bool,
}

impl EventQueue {
    fn push(&mut self, message: NodeToControl) {
        if self.left_some_with_the_node || self.waiting.len() >= UNSAVED_EVENTS_HELD {
            self.left_some_with_the_node = true;

            return;
        }

        self.waiting.push_back(message);
        self.save_at.get_or_insert_with(|| Instant::now() + UPDATE_BATCH_WINDOW);
    }

    fn retrying(&self) -> bool {
        self.failures > 0 || self.refusals > 0
    }

    fn updates_to_save_together(&self, conversation_id: Uuid) -> Vec<(i64, Value)> {
        let of_this_chat = self.waiting.iter().filter(|message| Event::of(message).is_some_and(|event| event.conversation_id == conversation_id));
        let updates = of_this_chat.map_while(|message| match message {
            NodeToControl::AcpUpdate { seq, update, .. } => Some((*seq, update.clone())),
            _ => None,
        });

        updates.take(if self.refusals > 0 { 1 } else { UPDATE_BATCH_LIMIT }).collect()
    }

    async fn save(&mut self, state: &AppState, node_id: Uuid) {
        self.save_at = None;

        while let Some(first) = self.waiting.front().cloned() {
            let Some(event) = Event::of(&first) else {
                self.waiting.pop_front();

                continue;
            };
            let updates = self.updates_to_save_together(event.conversation_id);
            let together = updates.len().max(1);
            let saved = match &first {
                NodeToControl::AcpUpdate { .. } => self.write(state, node_id, event.conversation_id, updates).await,
                message => handle(state, node_id, message.clone()).await,
            };
            let Err(error) = saved else {
                self.forget_first(event.conversation_id, together);

                continue;
            };

            if error.code() != "internal" {
                tracing::warn!("node {node_id} message failed: {error:?}");
                self.forget_first(event.conversation_id, together);

                continue;
            }

            let code = error.database_code().unwrap_or("none").to_string();

            if error.database_unavailable() || highest_node_seq(&state.pool, event.conversation_id).await.is_err() {
                let cause = error.into_cause();
                let delay = (FIRST_SAVE_RETRY * 2u32.saturating_pow(self.failures)).min(LONGEST_SAVE_RETRY);
                tracing::warn!("{} events from node {node_id} wait for the database and are tried again in {} ms: {cause}", self.waiting.len(), delay.as_millis());
                self.failures = (self.failures + 1).min(16);
                self.save_at = Some(Instant::now() + delay);

                return;
            }

            drop(error.into_cause());
            self.refusals += 1;

            if self.refusals < REFUSALS_BEFORE_SKIPPING {
                tracing::warn!("the database refused a {} event of {} from node {node_id} with code {code}, and it is tried again", event.kind, event.conversation_id);
                self.save_at = Some(Instant::now() + FIRST_SAVE_RETRY * self.refusals);

                return;
            }

            tracing::error!("the database refuses a {} event of {} with code {code}, so the event is skipped", event.kind, event.conversation_id);
            self.forget_first(event.conversation_id, 1);

            if let Some(seq) = event.seq {
                state.hub.send(node_id, ControlToNode::Ack { conversation_id: event.conversation_id, seq });
            }
        }
    }

    fn forget_first(&mut self, conversation_id: Uuid, count: usize) {
        let mut left = count;

        self.waiting.retain(|message| {
            let saved = left > 0 && Event::of(message).is_some_and(|event| event.conversation_id == conversation_id);
            left -= usize::from(saved);

            !saved
        });
        self.failures = 0;
        self.refusals = 0;
    }

    async fn write(&mut self, state: &AppState, node_id: Uuid, conversation_id: Uuid, items: Vec<(i64, Value)>) -> ApiResult<()> {
        let (updates, newest, tool_updates) = coalesce_updates(conversation_id, items, &self.last_tool_updates);
        let mut tx = state.pool.begin().await?;
        let Some(row) = lock_on_node(&mut tx, conversation_id, node_id).await? else {
            return Ok(());
        };

        let mut stored = Vec::with_capacity(updates.len());

        for (seq, update) in updates {
            let update = match update["update"]["sessionUpdate"] == "plan" {
                true => crate::todos::from_harness(&mut tx, conversation_id, update).await?,
                false => update,
            };
            let event = append_event(&mut tx, conversation_id, EventKind::AcpUpdate, &update, Some(seq)).await?;

            if let Some(event) = event {
                stored.push((event, update));
            }
        }

        let active = if stored.iter().any(|(_, update)| is_agent_activity(update)) { note_agent_activity(&mut tx, conversation_id).await? } else { None };
        tx.commit().await?;

        if stored.iter().any(|(_, update)| update["update"]["sessionUpdate"] == "plan") {
            crate::duties::plan_changed(state, conversation_id).await?;
        }

        for (_, update) in &stored {
            if let Err(cause) = crate::skills::count_agent(&state.pool, row.owner, conversation_id, &row.cwd, update, chrono::Utc::now().date_naive()).await {
                tracing::warn!("counting skill lines for {conversation_id} failed: {cause:?}");
            }
        }

        if self.last_tool_updates.len() > TOOL_UPDATE_CACHE_LIMIT {
            self.last_tool_updates.clear();
        }

        for (tool_call_id, update) in tool_updates {
            self.last_tool_updates.insert((conversation_id, tool_call_id), update);
        }

        let highest = highest_node_seq(&state.pool, conversation_id).await?;

        if let Some(active) = active.filter(|active| !row.agent_active || active.status != row.status) {
            state.publish(Some(row.owner), StreamMessage::Conversation(active.to_proto()?));
        }

        let text_finished = stored.last().is_some_and(|(_, update)| update["update"]["sessionUpdate"] != "agent_message_chunk");

        for (event, update) in stored {
            state.publish(Some(row.owner), StreamMessage::Event(event));

            if update["update"]["sessionUpdate"] == "tool_call_update" && update["update"]["status"] == "failed" {
                let (state, owner, failed) = (state.clone(), row.owner, update["update"].clone());
                tokio::spawn(async move {
                    if let Err(error) = crate::memories::after_failed_tool_call(&state, owner, node_id, conversation_id, &failed).await {
                        let cause = error.into_cause();
                        tracing::warn!("could not show {conversation_id} the memories about its failed tool call: {}", cause);
                    }
                });
            }

            after_update(state, node_id, conversation_id, update).await?;
        }

        if text_finished && let Some((message, limit)) = crate::usage_limits::inspect_reply_after_turn(state, node_id, conversation_id).await? {
            stop_at_limit(state, node_id, conversation_id, &message, limit).await?;
        }

        state.hub.send(node_id, ControlToNode::Ack { conversation_id, seq: highest.max(newest) });

        Ok(())
    }
}

fn is_agent_activity(update: &Value) -> bool {
    update["update"]["sessionUpdate"].as_str().is_some_and(|kind| AGENT_ACTIVITY.contains(&kind))
}

async fn note_agent_activity(tx: &mut crate::store::Tx<'_>, conversation_id: Uuid) -> ApiResult<Option<ConversationRow>> {
    let updated = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!(
        "update conversations set agent_active = true, last_activity_at = now(),
             updated_at = case when status in ('review', 'done') then now() else updated_at end,
             status = case when status in ('review', 'done') then 'working' else status end
         where id = $1 and (not agent_active or last_activity_at is null or last_activity_at < now() - make_interval(secs => {ACTIVITY_REFRESH_SECONDS}))
           and (agent_active or not exists (
               select 1 from events where conversation_id = $1 and kind = 'turn_end' and created_at > now() - make_interval(secs => {TRAILING_OUTPUT_SECONDS})
                 and seq = (select max(seq) from events where conversation_id = $1 and kind in ('turn_end', 'user_message'))))
         returning {CONVERSATION_COLUMNS}",
    )))
    .bind(conversation_id)
    .fetch_optional(&mut **tx)
    .await?;

    Ok(updated)
}

fn coalesce_updates(conversation_id: Uuid, items: Vec<(i64, Value)>, last_tool_updates: &HashMap<(Uuid, String), Value>) -> (Vec<(i64, Value)>, i64, HashMap<String, Value>) {
    let mut kept: Vec<(i64, Value)> = Vec::new();
    let mut seen = HashSet::new();
    let mut tool_updates: HashMap<String, Value> = HashMap::new();
    let mut newest = 0;

    for (seq, update) in items {
        newest = newest.max(seq);

        if !seen.insert(seq) {
            continue;
        }

        if update["update"]["sessionUpdate"] == "tool_call_update"
            && let Some(tool_call_id) = update["update"]["toolCallId"].as_str()
        {
            let previous = tool_updates.get(tool_call_id).or_else(|| last_tool_updates.get(&(conversation_id, tool_call_id.to_string())));

            if previous == Some(&update["update"]) {
                continue;
            }

            tool_updates.insert(tool_call_id.to_string(), update["update"].clone());
        }

        if let Some((last_seq, last)) = kept.last_mut()
            && seq > *last_seq
            && merge_chunk(last, &update)
        {
            *last_seq = seq;
            continue;
        }

        kept.push((seq, update));
    }

    (kept, newest, tool_updates)
}

fn merge_chunk(last: &mut Value, next: &Value) -> bool {
    let kind = &last["update"]["sessionUpdate"];

    if kind != &next["update"]["sessionUpdate"] || !kind.as_str().is_some_and(|kind| MERGEABLE_CHUNKS.contains(&kind)) {
        return false;
    }

    let (Some(head), Some(tail)) = (last.pointer("/update/content/text").and_then(Value::as_str), next.pointer("/update/content/text").and_then(Value::as_str)) else {
        return false;
    };

    let joined = format!("{head}{tail}");

    if without_text(last) != without_text(next) {
        return false;
    }

    if let Some(text) = last.pointer_mut("/update/content/text") {
        *text = Value::String(joined);
    }

    true
}

fn without_text(update: &Value) -> Value {
    let mut copy = update.clone();

    if let Some(text) = copy.pointer_mut("/update/content/text") {
        *text = Value::Null;
    }

    copy
}

async fn after_update(state: &AppState, node_id: Uuid, conversation_id: Uuid, update: Value) -> ApiResult<()> {
    if update["update"]["sessionUpdate"] == "usage_update" {
        crate::goals::refresh(state, conversation_id).await?;
    }

    let predicted = update["update"]["title"].as_str().filter(|_| update["update"]["sessionUpdate"] == "session_info_update").map(|title| title.trim().chars().take(PREDICTED_TITLE_LIMIT).collect::<String>()).filter(|title| !title.is_empty());
    let mut session_update = update["update"].clone();
    without_nul(&mut session_update);

    if let Some(mode) = session_update["currentModeId"].as_str().filter(|_| session_update["sessionUpdate"] == "current_mode_update") {
        let changed = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!("update conversations set mode = $3 where id = $1 and node_id = $2 and mode is distinct from $3 returning {CONVERSATION_COLUMNS}")))
            .bind(conversation_id)
            .bind(node_id)
            .bind(mode)
            .fetch_optional(&state.pool)
            .await?;

        if let Some(changed) = changed {
            state.publish(Some(changed.owner), StreamMessage::Conversation(changed.to_proto()?));
        }
    }

    if SESSION_STATE_UPDATES.contains(&session_update["sessionUpdate"].as_str().unwrap_or_default()) {
        sqlx::query("insert into conversation_session_state (conversation_id, update_kind, update) values ($1, $2, $3) on conflict (conversation_id, update_kind) do update set update = excluded.update")
            .bind(conversation_id)
            .bind(session_update["sessionUpdate"].as_str())
            .bind(&session_update)
            .execute(&state.pool)
            .await?;
    }

    let Some(title) = predicted else {
        return Ok(());
    };

    let renamed = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!(
        "update conversations set predicted_title = $3, title = case when title_user_set then title else $3 end where id = $1 and node_id = $2 returning {CONVERSATION_COLUMNS}"
    )))
    .bind(conversation_id)
    .bind(node_id)
    .bind(title)
    .fetch_optional(&state.pool)
    .await?;

    if let Some(renamed) = renamed {
        state.publish(Some(renamed.owner), StreamMessage::Conversation(renamed.to_proto()?));
    }

    Ok(())
}

pub(crate) async fn waiting_on_person(state: &AppState, conversation_id: Uuid) -> ApiResult<bool> {
    let text = sqlx::query_scalar::<_, String>(
        "select coalesce(string_agg(payload->'update'->'content'->>'text', '' order by seq), '') from events
         where conversation_id = $1 and kind = 'acp_update' and payload->'update'->>'sessionUpdate' = 'agent_message_chunk'
           and seq > coalesce((select max(seq) from events where conversation_id = $1 and (kind = 'user_message' or (kind = 'acp_update' and payload->'update'->>'sessionUpdate' in ('tool_call', 'tool_call_update')))), 0)",
    )
    .bind(conversation_id)
    .fetch_one(&state.pool)
    .await?;
    let ending = text.trim_end_matches(|character: char| character.is_whitespace() || matches!(character, '*' | '_' | '`' | '"' | '\'' | ')' | '\u{201d}' | '\u{2019}'));

    Ok(ending.ends_with('?'))
}

pub(crate) async fn waiting_on_background_task(state: &AppState, conversation_id: Uuid) -> ApiResult<bool> {
    let launched = sqlx::query_scalar::<_, bool>(
        "with latest as (select max(seq) as turn_end from events where conversation_id = $1 and kind = 'turn_end')
         select exists (
           select 1 from events e, latest
           where e.conversation_id = $1 and e.kind = 'acp_update' and e.payload->'update'->'rawInput'->>'run_in_background' = 'true'
             and e.seq < latest.turn_end
             and e.seq > coalesce((select max(p.seq) from events p where p.conversation_id = $1 and p.kind in ('user_message', 'turn_end') and p.seq < latest.turn_end), 0))",
    )
    .bind(conversation_id)
    .fetch_one(&state.pool)
    .await?;

    Ok(launched)
}

pub(crate) async fn has_agents_out(state: &AppState, conversation_id: Uuid) -> ApiResult<bool> {
    let out = sqlx::query_scalar::<_, bool>(sqlx::AssertSqlSafe(format!("select {}", has_live_workflow_agent("$1")))).bind(conversation_id).fetch_one(&state.pool).await?;

    Ok(out)
}

async fn settle_background_work(state: &AppState, conversation_id: Uuid, from: ConversationStatus, to: ConversationStatus) -> ApiResult<()> {
    let mut tx = state.pool.begin().await?;
    let current = sqlx::query_scalar::<_, String>("select status from conversations where id = $1 for update").bind(conversation_id).fetch_one(&mut *tx).await?;

    if current != enum_text(&from) {
        return Ok(());
    }

    let updated = set_status(&mut tx, conversation_id, to).await?;
    tx.commit().await?;
    state.publish(Some(updated.owner), StreamMessage::Conversation(updated.to_proto()?));

    Ok(())
}

pub(crate) async fn turn_end(state: &AppState, node_id: Uuid, conversation_id: Uuid, seq: Option<i64>, stop_reason: String, usage: Option<Value>) -> ApiResult<()> {
    let prompts_of_this_turn = state.hub.unacknowledged_prompts_of(conversation_id);
    let keeps_working = stop_reason != "cancelled" && has_agents_out(state, conversation_id).await?;
    let asked = !keeps_working && waiting_on_person(state, conversation_id).await?;
    let status = match (keeps_working, asked) {
        (true, _) => ConversationStatus::Working,
        (false, true) => ConversationStatus::Input,
        (false, false) => ConversationStatus::Review,
    };
    let inserted = record(state, node_id, conversation_id, seq, EventKind::TurnEnd, json!({"stop_reason": stop_reason}), Some(status)).await?;

    if !inserted {
        return Ok(());
    }

    let recorded = match state.pool.acquire().await {
        Ok(mut connection) => record_turn(&mut connection, conversation_id, usage.as_ref()).await,
        Err(error) => Err(error.into()),
    };

    if let Err(error) = recorded {
        let cause = error.into_cause();
        tracing::warn!("could not record the turn of {conversation_id}: {}", cause);
    }

    crate::swarm_usage::reported(state, conversation_id).await;

    crate::conversations::spawn_branch_refresh(state, conversation_id);

    let limited = match stop_reason.as_str() {
        "cancelled" => None,
        _ => match crate::usage_limits::inspect_reply(state, node_id, conversation_id).await? {
            Some(limited) => Some(limited),
            None => crate::usage_limits::inspect_refused_review(state, node_id, conversation_id).await?,
        },
    };

    if let Some((message, limit)) = limited {
        return stop_at_limit(state, node_id, conversation_id, &message, limit).await;
    }

    if let Err(error) = sqlx::query("update conversations set limit_resumes = 0 where id = $1 and limit_resumes > 0").bind(conversation_id).execute(&state.pool).await {
        tracing::warn!("could not reset the limit resumes of {conversation_id}: {error}");
    }

    for prompt in prompts_of_this_turn {
        state.hub.acknowledge_prompt(prompt.node_id, conversation_id, prompt.prompt_id);
    }

    match sqlx::query_scalar::<_, Uuid>("select owner from conversations where id = $1").bind(conversation_id).fetch_one(&state.pool).await {
        Ok(owner) => {
            crate::moves::turn_ended(state, owner, conversation_id).await;
            crate::continuation::apply_pending_runner(state, owner, conversation_id).await;
            crate::assistants::workspace_turn_ended(state, owner, node_id, conversation_id);
        }
        Err(error) => tracing::warn!("could not find the owner of {conversation_id} after its turn: {error}"),
    }

    if let Err(error) = crate::goals::turn_ended(state, conversation_id, &stop_reason).await {
        let cause = error.into_cause();
        tracing::warn!("goal handling after a turn failed for {conversation_id}: {}", cause);
    }

    if let Err(error) = crate::duties::round_ended(state, conversation_id).await {
        let cause = error.into_cause();
        tracing::warn!("ending the duty round after a turn failed for {conversation_id}: {}", cause);
    }

    if let Err(error) = crate::todos::turn_ended(state, conversation_id, &stop_reason).await {
        let cause = error.into_cause();
        tracing::warn!("could not ask {conversation_id} to update its to-do list: {}", cause);
    }

    if !keeps_working && stop_reason != "cancelled" {
        let ending = if asked { crate::watches::Ending::Waiting } else { crate::watches::Ending::Done };

        if let Err(error) = crate::watches::conversation_ended(state, conversation_id, ending).await {
            let cause = error.into_cause();
            tracing::warn!("could not tell the watchers of {conversation_id} that its turn ended: {}", cause);
        }
    }

    let send_now = state.hub.take_send_now(conversation_id);
    let archived = sqlx::query_scalar::<_, bool>("select archived_at is not null from conversations where id = $1").bind(conversation_id).fetch_one(&state.pool).await?;

    if archived {
        state.hub.send(node_id, ControlToNode::CloseSession { conversation_id });
        state.remove_session(node_id, conversation_id).await?;

        return Ok(());
    }

    if stop_reason == "cancelled" && !send_now {
        return Ok(());
    }

    if !send_now {
        let mut connection = state.pool.acquire().await?;

        if let Err(error) = merge_queue(&mut connection, conversation_id).await {
            tracing::warn!("could not combine the queued messages of {conversation_id}: {error:?}");
        }
    }

    pump(state, conversation_id, false).await
}

async fn store_node_status(state: &AppState, node_id: Uuid, kubernetes: Option<KubernetesNode>) -> ApiResult<()> {
    sqlx::query("update nodes set kubernetes = $2 where id = $1").bind(node_id).bind(kubernetes.map(sqlx::types::Json)).execute(&state.pool).await?;

    publish_node(state, node_id).await
}

async fn store_logins(state: &AppState, node_id: Uuid, logins: Vec<LoginInfo>) -> ApiResult<()> {
    let mut claude_profiles = HashMap::new();
    let mut selected: Vec<LoginInfo> = Vec::with_capacity(logins.len());

    for login in logins {
        if login.agent == AgentId::Claude {
            let key = login.account.clone().unwrap_or_default();
            let index = *claude_profiles.entry(key).or_insert(selected.len());

            if let Some(existing) = selected.get_mut(index) {
                if login.state.credential_priority() > existing.state.credential_priority() {
                    *existing = login;
                }

                continue;
            }
        }

        selected.push(login);
    }

    let mut tx = state.pool.begin().await?;
    sqlx::query("delete from logins where node_id = $1 and agent <> 'opencode'").bind(node_id).execute(&mut *tx).await?;

    for mut login in selected {
        crate::account_usage::cache(&mut tx, node_id, &mut login).await?;
        sqlx::query(
            "insert into logins (node_id, agent, account, method, state, usage_left, usage_windows, usage_read_at, reset_credits, managed, plan, usage_note, out_of_credits) values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
             on conflict (node_id, agent, coalesce(account, '')) do update set method = excluded.method, state = excluded.state, usage_left = excluded.usage_left, usage_windows = excluded.usage_windows, usage_read_at = excluded.usage_read_at, reset_credits = excluded.reset_credits, managed = excluded.managed, plan = excluded.plan, usage_note = excluded.usage_note, out_of_credits = excluded.out_of_credits, updated_at = now()",
        )
        .bind(node_id)
        .bind(enum_text(&login.agent))
        .bind(&login.account)
        .bind(&login.method)
        .bind(enum_text(&login.state))
        .bind(login.usage_left.map(i16::from))
        .bind(sqlx::types::Json(&login.windows))
        .bind(login.usage_read_at)
        .bind(login.reset_credits.as_ref().map(sqlx::types::Json))
        .bind(login.managed)
        .bind(&login.plan)
        .bind(&login.usage_note)
        .bind(login.out_of_credits)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    if let Err(error) = crate::routing::wake_waiting(state, node_id).await {
        let cause = error.into_cause();
        tracing::warn!("could not wake the conversations waiting for an account after node {node_id} reported usage: {}", cause);
    }

    let goals: Vec<Uuid> = sqlx::query_scalar("select g.conversation_id from goals g join conversations c on c.id = g.conversation_id where c.node_id = $1").bind(node_id).fetch_all(&state.pool).await?;

    for conversation in goals {
        crate::goals::refresh(state, conversation).await?;
    }

    publish_node(state, node_id).await
}

const FULL_TRANSCRIPT_CHUNK_BYTES: i64 = 256 * 1024;
const TRANSCRIPT_ROW_REFRESH_SECONDS: f64 = 3.0;

async fn store_transcript(state: &AppState, node_id: Uuid, path: String, offset: i64, data: String, size: Option<i64>) -> ApiResult<()> {
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) else {
        tracing::warn!("node {node_id} sent a transcript chunk that is not base64");

        return Ok(());
    };

    let chunk_bytes = bytes.len() as i64;
    let stored = match write_chunk(&state.config.data_dir, node_id, &path, offset, &bytes).await {
        Ok(stored) => stored,
        Err(WriteError::UnsafePath) => {
            tracing::warn!("node {node_id} sent a transcript path outside its folder: {path:?}");

            return Ok(());
        }
        Err(WriteError::Io(cause)) => return Err(crate::error::ApiError::internal(cause)),
    };

    sqlx::query(
        "insert into transcripts (node_id, path, bytes, size_bytes) values ($1, $2, $3, $7)
         on conflict (node_id, path) do update set bytes = excluded.bytes, size_bytes = excluded.size_bytes, updated_at = now()
         where $4 < $5 or transcripts.updated_at < now() - make_interval(secs => $6)",
    )
    .bind(node_id)
    .bind(&path)
    .bind(stored)
    .bind(chunk_bytes)
    .bind(FULL_TRANSCRIPT_CHUNK_BYTES)
    .bind(TRANSCRIPT_ROW_REFRESH_SECONDS)
    .bind(size)
    .execute(&state.pool)
    .await?;

    state.hub.send(node_id, ControlToNode::TranscriptAck { path: path.clone(), bytes: stored });

    if let Err(error) = crate::live_usage::record(state, node_id, &path, offset, stored).await {
        let cause = error.into_cause();
        tracing::warn!("live transcript usage could not be read: {}", cause);
    }


    if size.is_none_or(|size| stored >= size) {
        imports::sync_subagent(state, node_id, &path).await;
    }

    Ok(())
}
