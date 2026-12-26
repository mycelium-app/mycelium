use crate::daemon::Daemon;
use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use mycelium_proto::link::{ControlToNode, MAX_MESSAGE_BYTES, NodeToControl, REPLACED_CLOSE_CODE};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async_with_config;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use uuid::Uuid;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const COPY_PART_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub struct Backoff {
    pub min: Duration,
    pub max: Duration,
}

impl Default for Backoff {
    fn default() -> Backoff {
        Backoff { min: Duration::from_secs(1), max: Duration::from_secs(60) }
    }
}

#[derive(Debug, Clone)]
pub struct Liveness {
    pub ping_every: Duration,
    pub dead_after: Duration,
}

impl Default for Liveness {
    fn default() -> Liveness {
        Liveness { ping_every: Duration::from_secs(25), dead_after: Duration::from_secs(90) }
    }
}

impl Backoff {
    pub fn ceiling_for(&self, attempt: u32) -> Duration {
        let factor = 2u32.checked_pow(attempt).unwrap_or(u32::MAX);

        self.min.saturating_mul(factor).min(self.max)
    }

    pub fn delay_for(&self, attempt: u32, jitter: f64) -> Duration {
        let ceiling = self.ceiling_for(attempt);
        let floor = ceiling / 2;

        floor + (ceiling - floor).mul_f64(jitter.clamp(0.0, 1.0))
    }
}

enum Ended {
    Revoked,
    Replaced,
    Dropped,
}

pub async fn run_link(daemon: Arc<Daemon>, mut outgoing: mpsc::UnboundedReceiver<NodeToControl>) -> Result<()> {
    let mut attempt = 0u32;

    loop {
        let mut established = false;
        let began = std::time::Instant::now();
        let result = connect_once(&daemon, &mut outgoing, &mut established).await;
        daemon.on_disconnected();

        match result {
            Ok(Ended::Revoked) => {
                daemon.forget_credential();

                return Ok(());
            }
            Ok(Ended::Replaced) => {
                tracing::error!("Another process connected as this node, so the control plane closed this connection. Stop the other `mycelium node run`, or revoke this node and join it again.");
                established = false;
            }
            Ok(Ended::Dropped) => tracing::warn!("the control plane closed the connection"),
            Err(error) if established => tracing::warn!("the link to the control plane ended after {} seconds: {error:#}", began.elapsed().as_secs()),
            Err(error) => tracing::warn!("cannot reach the control plane: {error:#}"),
        }

        if established {
            attempt = 0;
        }

        let delay = daemon.backoff().delay_for(attempt, rand::random::<f64>());
        attempt = attempt.saturating_add(1);
        tokio::time::sleep(delay).await;
    }
}

async fn connect_once(daemon: &Arc<Daemon>, outgoing: &mut mpsc::UnboundedReceiver<NodeToControl>, established: &mut bool) -> Result<Ended> {
    let url = daemon.config().connect_url()?;
    let mut request = url.as_str().into_client_request()?;
    request.headers_mut().insert("Authorization", format!("Bearer {}", daemon.config().bearer_token()).parse()?);

    let connecting = tokio::time::timeout(CONNECT_TIMEOUT, connect_async_with_config(request, Some(WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE_BYTES)).max_frame_size(Some(MAX_MESSAGE_BYTES))), false)).await.context("The control plane did not answer in time.")?;
    let mut socket = match connecting {
        Ok((socket, _)) => socket,
        Err(Error::Http(response)) if response.status() == StatusCode::UNAUTHORIZED => return Ok(Ended::Revoked),
        Err(error) => return Err(anyhow::Error::new(error).context(format!("connect to {url}"))),
    };

    let terminals = daemon.terminals_report();

    send(&mut socket, &daemon.hello().await).await?;
    send(&mut socket, &daemon.logins_report().await).await?;
    send(&mut socket, &terminals).await?;

    while outgoing.try_recv().is_ok() {}

    daemon.on_connected();
    *established = true;

    let liveness = daemon.liveness();
    let mut pings = tokio::time::interval(liveness.ping_every);
    pings.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut deadline = tokio::time::Instant::now() + liveness.dead_after;
    let mut copy_parts: VecDeque<(Uuid, NodeToControl)> = VecDeque::new();

    loop {
        tokio::select! {
            _ = pings.tick() => {
                socket.send(Message::Ping(Vec::new().into())).await.context("sending a ping")?;
            }
            _ = tokio::time::sleep_until(deadline) => {
                anyhow::bail!("The control plane has sent nothing for {} seconds.", liveness.dead_after.as_secs());
            }
            frame = socket.next() => {
                let Some(frame) = frame else {
                    return Ok(Ended::Dropped);
                };
                deadline = tokio::time::Instant::now() + liveness.dead_after;

                match frame.context("reading from the control plane")? {
                    Message::Text(text) => {
                        let Ok(message) = serde_json::from_str::<ControlToNode>(&text) else {
                            tracing::warn!("ignoring a message from the control plane that this node does not understand");
                            continue;
                        };

                        if matches!(message, ControlToNode::Revoked) {
                            return Ok(Ended::Revoked);
                        }

                        daemon.handle(message);
                    }
                    Message::Close(Some(frame)) if u16::from(frame.code) == REPLACED_CLOSE_CODE => return Ok(Ended::Replaced),
                    Message::Close(_) => return Ok(Ended::Dropped),
                    _ => {}
                }
            }
            message = outgoing.recv() => {
                let Some(message) = message else {
                    return Ok(Ended::Dropped);
                };

                if let NodeToControl::TurnEnd { conversation_id, .. } = &message {
                    daemon.keep_working_copy(*conversation_id);
                }

                if let NodeToControl::WorkingCopy { conversation_id, copy } = &message {
                    copy_parts.retain(|(waiting, _)| waiting != conversation_id);
                    let parts = in_parts(*conversation_id, copy.to_string());

                    if parts.len() > 1 {
                        copy_parts.extend(parts.into_iter().map(|part| (*conversation_id, part)));

                        continue;
                    }
                }

                send(&mut socket, &message).await.context("sending a message")?;
            }
            _ = std::future::ready(()), if !copy_parts.is_empty() => {
                if let Some((_, part)) = copy_parts.pop_front() {
                    send(&mut socket, &part).await.context("sending a message")?;
                }
            }
        }
    }
}

fn in_parts(conversation_id: Uuid, copy: String) -> Vec<NodeToControl> {
    let mut parts = Vec::new();
    let mut rest = copy.as_str();

    while !rest.is_empty() {
        let (data, after) = rest.split_at(rest.floor_char_boundary(COPY_PART_BYTES));
        parts.push(NodeToControl::WorkingCopyPart { conversation_id, first: parts.is_empty(), last: after.is_empty(), data: data.to_string() });
        rest = after;
    }

    parts
}

async fn send<S>(socket: &mut S, message: &NodeToControl) -> Result<()>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let text = serde_json::to_string(message)?;
    let described = format!("sending {} of {} bytes", text.split('"').nth(3).unwrap_or("a message"), text.len());
    socket.send(Message::text(text)).await.context(described)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ceiling_doubles_from_one_second_up_to_sixty() {
        let backoff = Backoff::default();

        let ceilings: Vec<u64> = (0..8).map(|attempt| backoff.ceiling_for(attempt).as_secs()).collect();

        assert_eq!(ceilings, [1, 2, 4, 8, 16, 32, 60, 60]);
    }

    #[test]
    fn a_huge_attempt_count_does_not_overflow() {
        assert_eq!(Backoff::default().ceiling_for(500), Duration::from_secs(60));
    }

    #[tokio::test]
    async fn a_failed_send_names_the_message_type_and_its_size() {
        let mut socket = std::pin::pin!(futures_util::sink::unfold((), |_, _: Message| async { Err::<(), Error>(Error::ConnectionClosed) }));

        let error = send(&mut socket, &NodeToControl::Pong).await.unwrap_err();

        assert_eq!(error.to_string(), "sending pong of 15 bytes");
    }

    #[test]
    fn jitter_spreads_the_delay_between_half_and_all_of_the_ceiling() {
        let backoff = Backoff::default();

        assert_eq!(backoff.delay_for(3, 0.0), Duration::from_secs(4));
        assert_eq!(backoff.delay_for(3, 1.0), Duration::from_secs(8));
        assert_eq!(backoff.delay_for(3, 0.5), Duration::from_secs(6));
    }
}
