use crate::auth::AuthUser;
use crate::client_tools::{self, Notice};
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, Streamed};
use crate::store::{find_owned, parse_enum};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use mycelium_proto::conversation::{Event, EventKind};
use mycelium_proto::stream::StreamMessage;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::convert::Infallible;
use tokio::sync::broadcast::{self, error::RecvError};
use uuid::Uuid;

#[derive(Deserialize)]
pub struct StreamQuery {
    after: Option<i64>,
}

struct Watch {
    state: AppState,
    id: Uuid,
    sent_seq: i64,
    backlog: VecDeque<SseEvent>,
    events: broadcast::Receiver<Streamed>,
    calls: broadcast::Receiver<Notice>,
}

pub async fn stream(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Query(query): Query<StreamQuery>, headers: HeaderMap) -> ApiResult<Response> {
    find_owned(&state.pool, id, user.id).await?;

    let events = state.stream.subscribe();
    let calls = state.hub.subscribe_client_tools(id);
    let resumed_after = headers.get("last-event-id").and_then(|value| value.to_str().ok()).and_then(|value| value.trim().parse::<i64>().ok());
    let after = query.after.or(resumed_after);
    let mut backlog = VecDeque::new();
    let mut sent_seq = 0;

    if let Some(after) = after {
        let rows = sqlx::query_as::<_, (i64, String, Value, chrono::DateTime<chrono::Utc>)>("select seq, kind, payload, created_at from events where conversation_id = $1 and seq > $2 order by seq").bind(id).bind(after).fetch_all(&state.pool).await?;

        sent_seq = after;

        for (seq, kind, payload, created_at) in rows {
            sent_seq = seq;
            backlog.push_back(sse_of(&state, Event { conversation_id: id, seq, kind: parse_enum(&kind)?, payload, created_at: Some(created_at) }).await?);
        }
    }

    for notice in client_tools::waiting(&state, id).await? {
        backlog.push_back(notice_event(notice));
    }

    let watch = Watch { state: state.clone(), id, sent_seq, backlog, events, calls };
    let sent = futures_util::stream::unfold(watch, next);

    Ok(Sse::new(sent).keep_alive(KeepAlive::new().interval(state.config.mcp_keep_alive)).into_response())
}

async fn next(mut watch: Watch) -> Option<(Result<SseEvent, Infallible>, Watch)> {
    loop {
        if let Some(sent) = watch.backlog.pop_front() {
            return Some((Ok(sent), watch));
        }

        tokio::select! {
            streamed = watch.events.recv() => match streamed {
                Ok(Streamed { message: StreamMessage::Event(event), .. }) if event.conversation_id == watch.id && event.seq > watch.sent_seq => {
                    watch.sent_seq = event.seq;

                    match sse_of(&watch.state, event).await {
                        Ok(sent) => return Some((Ok(sent), watch)),
                        Err(error) => {
                            let cause = error.into_cause();
                            tracing::warn!("could not stream an event of conversation {}: {}", watch.id, cause);
                        }
                    }
                }
                Ok(_) => {}
                Err(RecvError::Lagged(_) | RecvError::Closed) => return None,
            },
            notice = watch.calls.recv() => match notice {
                Ok(notice) => return Some((Ok(notice_event(notice)), watch)),
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return None,
            },
        }
    }
}

fn notice_event(notice: Notice) -> SseEvent {
    SseEvent::default().event(notice.event).data(notice.data.to_string())
}

async fn sse_of(state: &AppState, event: Event) -> ApiResult<SseEvent> {
    let mut data = serde_json::to_value(&event).map_err(ApiError::internal)?;

    if event.kind == EventKind::TurnEnd {
        let (agent, account, model, provider_id) = sqlx::query_as::<_, (String, Option<String>, Option<String>, Option<Uuid>)>("select agent, account, model, provider_id from conversations where id = $1").bind(event.conversation_id).fetch_one(&state.pool).await?;

        data["agent"] = json!(agent);
        data["account"] = json!(account);
        data["model"] = json!(model);
        data["provider_id"] = json!(provider_id);
    }

    let name = data["kind"].as_str().unwrap_or("event").to_string();

    Ok(SseEvent::default().id(event.seq.to_string()).event(name).data(data.to_string()))
}
