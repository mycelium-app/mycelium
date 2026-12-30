use crate::artefacts_app::{in_use, refused};
use crate::artefacts_client::{ArtefactsClient, ArtefactsError, host_of};
use crate::attachments::hex_digest;
use crate::error::ApiResult;
use crate::instruction_proposals;
use crate::instructions;
use crate::prompts;
use crate::state::AppState;
use axum::http::HeaderValue;
use axum::http::header::AUTHORIZATION;
use chrono::{DateTime, Utc};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use std::sync::PoisonError;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use uuid::Uuid;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const QUIET_BEFORE_PING: Duration = Duration::from_secs(90);
const PONG_WITHIN: Duration = Duration::from_secs(20);
pub(crate) const FIRST_RETRY: Duration = Duration::from_secs(1);
pub(crate) const LAST_RETRY: Duration = Duration::from_secs(60);
const REVOKED_CLOSE_CODE: u16 = 4401;
const REVISION_PREFIX: &str = "artefacts-";
const REVISION_DIGITS: usize = 20;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstructionEntry {
    pub id: Uuid,
    #[serde(default)]
    pub groups: Option<Vec<String>>,
    #[serde(default)]
    pub assistant: Option<String>,
    pub title: String,
    pub text: String,
    pub version: i64,
    pub edited_at: DateTime<Utc>,
}

impl InstructionEntry {
    pub fn layers(&self) -> Vec<String> {
        match (&self.assistant, &self.groups) {
            (Some(assistant), _) => assistant.parse::<Uuid>().ok().map(instructions::assistant_layer).into_iter().collect(),
            (None, None) => vec![instructions::GLOBAL.to_string()],
            (None, Some(groups)) => groups.clone(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Decision {
    pub suggestion_id: String,
    pub outcome: String,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct LiveMessage {
    pub instructions: Vec<InstructionEntry>,
    #[serde(default)]
    pub decisions: Vec<Decision>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CopiedPage {
    id: Uuid,
    parent_id: Option<Uuid>,
    title: String,
    text: String,
    position: i64,
    version: i64,
    edited_at: DateTime<Utc>,
}

pub(crate) struct Copied {
    pub origin: String,
    pub entries: Vec<InstructionEntry>,
    pub received_at: Option<DateTime<Utc>>,
}

impl Copied {
    pub fn entry(&self, layer: &str) -> Option<&InstructionEntry> {
        self.entries.iter().find(|entry| entry.layers().iter().any(|held| held == layer))
    }
}

pub(crate) fn revision_of<'a>(entries: impl IntoIterator<Item = &'a InstructionEntry>) -> String {
    let mut versions: Vec<String> = entries.into_iter().map(|entry| format!("{}:{}\n", entry.id, entry.version)).collect();

    versions.sort();

    let digest = hex_digest(versions.concat().as_bytes());

    format!("{REVISION_PREFIX}{}", &digest[..REVISION_DIGITS])
}

pub(crate) async fn copy_in_use(state: &AppState, owner: Uuid) -> ApiResult<Option<Copied>> {
    let copied = sqlx::query_as::<_, (Option<String>, Option<Json<Vec<InstructionEntry>>>, Option<DateTime<Utc>>)>(
        "select c.origin, k.instructions, k.received_at from artefacts_connections c left join artefacts_copies k on k.owner = c.owner where c.owner = $1 and c.in_use_since is not null",
    )
    .bind(owner)
    .fetch_optional(&state.pool)
    .await?;

    Ok(copied.map(|(origin, entries, received_at)| Copied { origin: origin.unwrap_or_default(), entries: entries.map(|entries| entries.0).unwrap_or_default(), received_at }))
}

pub(crate) async fn stored_entries(state: &AppState, owner: Uuid) -> ApiResult<Vec<InstructionEntry>> {
    let entries = sqlx::query_scalar::<_, Json<Vec<InstructionEntry>>>("select instructions from artefacts_copies where owner = $1").bind(owner).fetch_optional(&state.pool).await?;

    Ok(entries.map(|entries| entries.0).unwrap_or_default())
}

pub(crate) async fn keep(state: &AppState, owner: Uuid, message: LiveMessage) -> ApiResult<()> {
    let before = stored_entries(state, owner).await?;

    sqlx::query("insert into artefacts_copies (owner, instructions, received_at) values ($1, $2, now()) on conflict (owner) do update set instructions = excluded.instructions, received_at = excluded.received_at")
        .bind(owner)
        .bind(Json(&message.instructions))
        .execute(&state.pool)
        .await?;

    if before != message.instructions && in_use(state, owner).await?.is_some() {
        instructions::copy_changed(state, owner, &before, &message.instructions).await?;
    }

    for decision in message.decisions {
        let claimed = sqlx::query_as::<_, (Uuid, String, bool)>("update artefacts_suggestions set told_at = now() where suggestion_id = $1 and owner = $2 and told_at is null returning conversation_id, layer_name, role")
            .bind(&decision.suggestion_id)
            .bind(owner)
            .fetch_optional(&state.pool)
            .await?;

        if let Some((conversation_id, layer_name, role)) = claimed
            && decision.outcome == "declined"
        {
            let text = instruction_proposals::declined(&layer_name, role, decision.reason.as_deref());

            prompts::tell_agent(state, owner, conversation_id, text).await;
        }
    }

    Ok(())
}

pub(crate) async fn expect_decision(state: &AppState, suggestion_id: &str, owner: Uuid, conversation_id: Uuid, layer_name: &str, role: bool) -> ApiResult<()> {
    sqlx::query("insert into artefacts_suggestions (suggestion_id, owner, conversation_id, layer_name, role) values ($1, $2, $3, $4, $5) on conflict (suggestion_id) do nothing")
        .bind(suggestion_id)
        .bind(owner)
        .bind(conversation_id)
        .bind(layer_name)
        .bind(role)
        .execute(&state.pool)
        .await?;

    Ok(())
}

pub(crate) async fn read_swarm(state: &AppState, owner: Uuid, client: &ArtefactsClient) -> ApiResult<()> {
    let kept = sqlx::query_scalar::<_, Json<Vec<CopiedPage>>>("select swarm from artefacts_copies where owner = $1").bind(owner).fetch_optional(&state.pool).await?.map(|pages| pages.0).unwrap_or_default();
    let read: Result<Vec<CopiedPage>, ArtefactsError> = async {
        let collections = client.collections().await?;
        let Some(swarm) = collections.into_iter().find(|collection| collection.builtin.as_deref() == Some("swarm")) else {
            return Ok(Vec::new());
        };
        let mut pages = Vec::new();

        for listed in client.pages().await?.into_iter().filter(|page| page.collection_id == swarm.id) {
            let unchanged = kept.iter().find(|page| page.id == listed.id && page.version == listed.version);
            let text = match unchanged {
                Some(page) => page.text.clone(),
                None => client.page_text(listed.id).await?.body,
            };

            pages.push(CopiedPage { id: listed.id, parent_id: listed.parent_id, title: listed.title, text, position: listed.position, version: listed.version, edited_at: listed.edited_at });
        }

        Ok(pages)
    }
    .await;
    let pages = match read {
        Ok(pages) => pages,
        Err(error) => return Err(refused(state, owner, error).await),
    };

    sqlx::query("insert into artefacts_copies (owner, swarm) values ($1, $2) on conflict (owner) do update set swarm = excluded.swarm").bind(owner).bind(Json(pages)).execute(&state.pool).await?;

    Ok(())
}

pub(crate) enum Closed {
    Revoked,
    Lost,
}

enum Heard {
    Instructions(LiveMessage),
    Other,
    Closed(Closed),
}

fn heard(received: Option<Result<Message, tungstenite::Error>>) -> Heard {
    match received {
        Some(Ok(Message::Text(text))) => match serde_json::from_str::<LiveMessage>(&text) {
            Ok(message) => Heard::Instructions(message),
            Err(error) => {
                tracing::warn!("Artefacts sent instructions Mycelium cannot read: {error}");

                Heard::Other
            }
        },
        Some(Ok(Message::Close(Some(frame)))) if u16::from(frame.code) == REVOKED_CLOSE_CODE => Heard::Closed(Closed::Revoked),
        Some(Ok(Message::Close(_)) | Err(_)) | None => Heard::Closed(Closed::Lost),
        Some(Ok(_)) => Heard::Other,
    }
}

async fn open(origin: &str, network_token: &str) -> Result<Socket, Closed> {
    let request = format!("{}/api/live/instructions", origin.replacen("http", "ws", 1)).into_client_request();
    let authorisation = HeaderValue::from_str(&format!("Bearer {network_token}"));
    let (Ok(mut request), Ok(authorisation)) = (request, authorisation) else {
        return Err(Closed::Lost);
    };

    request.headers_mut().insert(AUTHORIZATION, authorisation);

    let connected = tokio::time::timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(request)).await;

    match connected {
        Ok(Ok((socket, _))) => Ok(socket),
        Ok(Err(tungstenite::Error::Http(response))) if response.status().as_u16() == 401 => Err(Closed::Revoked),
        _ => Err(Closed::Lost),
    }
}

pub(crate) async fn first_message(origin: &str, network_token: &str) -> Result<LiveMessage, Closed> {
    let mut socket = open(origin, network_token).await?;

    loop {
        match heard(socket.next().await) {
            Heard::Instructions(message) => return Ok(message),
            Heard::Closed(closed) => return Err(closed),
            Heard::Other => {}
        }
    }
}

pub(crate) fn follow_again(state: &AppState, owner: Uuid) {
    let mut feeds = state.hub.artefacts_instruction_feeds.lock().unwrap_or_else(PoisonError::into_inner);
    let task = tokio::spawn(follow(state.clone(), owner)).abort_handle();

    if let Some(replaced) = feeds.insert(owner, task) {
        replaced.abort();
    }
}

pub(crate) fn next_wait(wait: Duration) -> Duration {
    (wait * 2).min(LAST_RETRY)
}

async fn follow(state: AppState, owner: Uuid) {
    let mut wait = FIRST_RETRY;

    loop {
        let stored = in_use(&state, owner).await;
        let stored = match stored {
            Ok(Some(stored)) if stored.refused_at.is_none() => Some(stored),
            Ok(_) => return,
            Err(error) => {
                tracing::warn!("could not read the connection to Artefacts to follow its instructions: {}", error.into_cause());

                None
            }
        };
        let connection = stored.and_then(|stored| Some((stored.origin?, stored.network_token?)));

        if let Some((origin, network_token)) = connection {
            let opened = open(&origin, &network_token).await;
            let closed = match opened {
                Ok(mut socket) => {
                    let mut pinged = false;

                    loop {
                        let patience = if pinged { PONG_WITHIN } else { QUIET_BEFORE_PING };
                        let received = tokio::time::timeout(patience, socket.next()).await;
                        let Ok(received) = received else {
                            if pinged || socket.send(Message::Ping(Default::default())).await.is_err() {
                                break Closed::Lost;
                            }

                            pinged = true;

                            continue;
                        };

                        pinged = false;

                        match heard(received) {
                            Heard::Instructions(message) => {
                                wait = FIRST_RETRY;

                                let kept = keep(&state, owner, message).await;

                                if let Err(error) = kept {
                                    tracing::warn!("could not keep the instructions from Artefacts: {}", error.into_cause());
                                }
                            }
                            Heard::Closed(closed) => break closed,
                            Heard::Other => {}
                        }
                    }
                }
                Err(closed) => closed,
            };

            if matches!(closed, Closed::Revoked) {
                refused(&state, owner, ArtefactsError::Disconnected(host_of(&origin))).await;

                return;
            }
        }

        tokio::time::sleep(wait).await;
        wait = next_wait(wait);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn entry(id: u128, version: i64) -> InstructionEntry {
        serde_json::from_value(json!({"id": Uuid::from_u128(id), "groups": null, "title": "All groups", "text": "Be brief.", "version": version, "editedAt": "2027-01-04T11:40:00.000Z"})).unwrap()
    }

    #[test]
    fn a_message_without_decisions_and_with_fields_nobody_knows_is_read() {
        let message: Value = json!({"instructions": [{"id": Uuid::from_u128(1), "groups": ["atlas"], "title": "Work", "text": "Use the tide table.", "version": 2, "editedAt": "2027-01-04T11:40:00.000Z", "colour": "teal"}], "later": true});

        let read: LiveMessage = serde_json::from_value(message).unwrap();

        assert_eq!(read.instructions[0].layers(), vec!["atlas".to_string()]);
        assert!(read.decisions.is_empty());
    }

    #[test]
    fn an_entry_belongs_to_every_chat_or_to_its_assistant() {
        let assistant = Uuid::from_u128(7);
        let of_assistant = InstructionEntry { groups: Some(Vec::new()), assistant: Some(assistant.to_string()), ..entry(1, 1) };

        assert_eq!(entry(1, 1).layers(), vec!["global".to_string()]);
        assert_eq!(of_assistant.layers(), vec![format!("assistant:{assistant}")]);
    }

    #[test]
    fn the_revision_changes_with_a_version_and_not_with_the_order() {
        let first = revision_of([&entry(1, 1), &entry(2, 1)]);

        assert_eq!(first, revision_of([&entry(2, 1), &entry(1, 1)]));
        assert_ne!(first, revision_of([&entry(1, 2), &entry(2, 1)]));
        assert_eq!(first.len(), "artefacts-".len() + 20);
    }

    #[test]
    fn the_wait_before_connecting_again_doubles_up_to_a_minute() {
        let waits: Vec<u64> = std::iter::successors(Some(FIRST_RETRY), |wait| Some(next_wait(*wait))).take(8).map(|wait| wait.as_secs()).collect();

        assert_eq!(waits, vec![1, 2, 4, 8, 16, 32, 60, 60]);
    }
}
