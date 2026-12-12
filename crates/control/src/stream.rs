use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use axum::http::header::ORIGIN;
use axum::http::{HeaderMap, StatusCode};
use crate::conversations::ClientEvents;
use crate::state::{AppState, Streamed};
use axum::extract::State;
use axum::body::{Body, Bytes};
use futures_util::{SinkExt, StreamExt};
use yawc::close::CloseCode;
use yawc::{Frame, HttpStream, IncomingUpgrade, OpCode, Options, WebSocket};
use axum::response::Response;
use tokio::sync::broadcast::{self, error::RecvError};
use mycelium_proto::conversation::Event;
use mycelium_proto::stream::StreamMessage;
use uuid::Uuid;

const FELL_BEHIND: u16 = 4000;

fn origin_of(url: &str) -> Option<String> {
    url::Url::parse(url).ok().map(|url| url.origin().ascii_serialization())
}

pub fn check_origin(state: &AppState, headers: &HeaderMap) -> ApiResult<()> {
    if let Some(origin) = headers.get(ORIGIN) {
        let own = origin_of(&state.config.public_url);

        let origin = origin.to_str().ok().map(str::to_string);
        let listed = origin.as_ref().is_some_and(|origin| state.config.extra_origins.contains(origin));

        if origin != own && !listed {
            return Err(ApiError::new(StatusCode::FORBIDDEN, "origin_not_allowed", "This page is not allowed to make that request. Use the address of the control plane itself."));
        }
    }

    Ok(())
}

pub async fn connect(State(state): State<AppState>, headers: HeaderMap, user: AuthUser, upgrade: IncomingUpgrade) -> ApiResult<Response> {
    check_origin(&state, &headers)?;

    let receiver = state.stream.subscribe();
    let (response, upgraded) = upgrade.upgrade(Options::default().with_balanced_compression()).map_err(|_| ApiError::bad_request("not_a_websocket", "Open the stream as a WebSocket."))?;

    tokio::spawn(async move {
        if let Ok(socket) = upgraded.await {
            forward(state, user, receiver, socket).await;
        }
    });

    Ok(response.map(Body::new))
}

async fn session_is_live(state: &AppState, session: Uuid) -> bool {
    let live = sqlx::query_scalar::<_, bool>(
        "select exists (select 1 from web_sessions where id = $1 and expires_at > now())
             or exists (select 1 from client_tokens where id = $1 and revoked_at is null and (expires_at is null or expires_at > now()))",
    )
    .bind(session)
    .fetch_one(&state.pool)
    .await;

    live.unwrap_or(true)
}

async fn forward(state: AppState, user: AuthUser, mut receiver: broadcast::Receiver<Streamed>, mut socket: WebSocket<HttpStream>) {
    let user_id = user.id;
    let mut recheck = tokio::time::interval(state.config.stream_recheck_interval);
    let mut heartbeat = tokio::time::interval(state.config.stream_heartbeat_interval);
    recheck.tick().await;
    heartbeat.tick().await;
    let mut shaped = ClientEvents::default();

    loop {
        tokio::select! {
            _ = recheck.tick() => {
                if let Some(session) = user.session {
                    if !session_is_live(&state, session).await {
                        break;
                    }
                }
            },
            _ = heartbeat.tick() => {
                if socket.send(Frame::ping(Bytes::new())).await.is_err() {
                    break;
                }
            },
            streamed = receiver.recv() => match streamed {
                Ok(streamed) => {
                    if streamed.owner.is_some_and(|owner| owner != user_id) {
                        continue;
                    }

                    let message = match streamed.message {
                        StreamMessage::Event(event) => StreamMessage::Event(Event { payload: shaped.shape(event.payload), ..event }),
                        message => message,
                    };

                    let Ok(text) = serde_json::to_string(&message) else {
                        continue;
                    };

                    if socket.send(Frame::text(text)).await.is_err() {
                        break;
                    }
                }
                Err(RecvError::Lagged(missed)) => {
                    tracing::info!("closing the stream of {user_id}, which fell {missed} messages behind");
                    let _ = socket.send(Frame::close(CloseCode::from(FELL_BEHIND), "fell behind")).await;
                    break;
                }
                Err(RecvError::Closed) => break,
            },
            incoming = socket.next() => match incoming {
                Some(frame) if frame.opcode() == OpCode::Close => break,
                None => break,
                Some(_) => {}
            },
        }
    }
}
