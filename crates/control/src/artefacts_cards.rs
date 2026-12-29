use crate::artefacts_app::{StoredConnection, in_use, refused};
use crate::artefacts_client::{ArtefactsError, RemoteArtefact, host_of};
use crate::artefacts_live;
use crate::artifacts::{kind_text, parse_kind};
use crate::attachments::hex_digest;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::http::header::AUTHORIZATION;
use axum::http::HeaderValue;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use mycelium_proto::api::{Artifact, ArtifactKind, ArtifactOrigin};
use mycelium_proto::stream::StreamMessage;
use serde::Deserialize;
use std::sync::PoisonError;
use std::time::Duration;
use tokio::task::AbortHandle;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use uuid::Uuid;

const LIST_KEPT_FOR: Duration = Duration::from_secs(60);
const PING_EVERY: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_secs(60);
const REVOKED_CLOSE_CODE: u16 = 4401;
const SWARM_READ_EVERY: Duration = Duration::from_secs(2);
const SWARM_RETRY_AFTER: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(crate) struct CardFeed {
    task: Option<AbortHandle>,
    contacted: Option<Instant>,
    records: Vec<RemoteArtefact>,
}

#[derive(Deserialize)]
struct LiveChange {
    #[serde(rename = "type")]
    kind: String,
    id: Option<Uuid>,
    #[serde(default)]
    deleted: bool,
}

pub(crate) fn follow_again(state: &AppState, owner: Uuid) {
    let mut feeds = state.hub.artefacts_feeds.lock().unwrap_or_else(PoisonError::into_inner);
    let task = tokio::spawn(follow(state.clone(), owner)).abort_handle();
    let replaced = feeds.insert(owner, CardFeed { task: Some(task), ..Default::default() });

    if let Some(task) = replaced.and_then(|feed| feed.task) {
        task.abort();
    }
}

async fn follow(state: AppState, owner: Uuid) {
    let mut wait = FIRST_RETRY;

    loop {
        let stored = in_use(&state, owner).await;
        let stored = match stored {
            Ok(Some(stored)) if stored.refused_at.is_none() => Some(stored),
            Ok(_) => return,
            Err(error) => {
                tracing::warn!("could not read the connection to Artefacts to follow it: {}", error.into_cause());

                None
            }
        };
        let client = stored.as_ref().and_then(|stored| stored.client(&state).map(|client| (stored, client)));

        if let Some((stored, client)) = client {
            let request = format!("{}/api/live", client.origin.replacen("http", "ws", 1)).into_client_request();
            let authorisation = HeaderValue::from_str(&format!("Bearer {}", client.person_token));
            let (Ok(mut request), Ok(authorisation)) = (request, authorisation) else {
                return;
            };

            request.headers_mut().insert(AUTHORIZATION, authorisation);

            let connected = tokio::time::timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(request)).await;

            match connected {
                Ok(Ok((mut socket, _))) => {
                    wait = FIRST_RETRY;

                    let listed = client.artefacts().await;
                    let kept = match listed {
                        Ok(records) => keep(&state, owner, stored, records).await,
                        Err(error) => Err(refused(&state, owner, error).await),
                    };

                    if let Err(error) = kept {
                        tracing::warn!("could not read the artefacts in Artefacts: {}", error.message());
                    }

                    let mut ping = tokio::time::interval(PING_EVERY);
                    let mut heard = Instant::now();
                    let mut swarm_due = true;
                    let mut swarm_next = Instant::now();

                    loop {
                        tokio::select! {
                            () = tokio::time::sleep_until(swarm_next), if swarm_due => {
                                let read = artefacts_live::read_swarm(&state, owner, &client).await;

                                swarm_due = read.is_err();
                                swarm_next = Instant::now() + if swarm_due { SWARM_RETRY_AFTER } else { SWARM_READ_EVERY };

                                if let Err(error) = read {
                                    tracing::warn!("could not read the Swarm pages in Artefacts: {}", error.message());
                                }
                            }
                            _ = ping.tick() => {
                                if heard.elapsed() >= LIST_KEPT_FOR || socket.send(Message::Ping(Default::default())).await.is_err() {
                                    break;
                                }
                            }
                            received = socket.next() => {
                                let Some(Ok(message)) = received else {
                                    break;
                                };

                                heard = Instant::now();

                                if let Some(feed) = state.hub.artefacts_feeds.lock().unwrap_or_else(PoisonError::into_inner).get_mut(&owner)
                                    && feed.contacted.is_some()
                                {
                                    feed.contacted = Some(heard);
                                }

                                match message {
                                    Message::Text(text) => {
                                        let Ok(LiveChange { kind, id, deleted }) = serde_json::from_str::<LiveChange>(&text) else {
                                            continue;
                                        };

                                        if kind == "page" || kind == "collection" {
                                            swarm_due = true;

                                            continue;
                                        }

                                        let Some(id) = id.filter(|_| kind == "artefact") else {
                                            continue;
                                        };

                                        if deleted {
                                            removed(&state, owner, stored, id).await;

                                            continue;
                                        }

                                        let published = changed(&state, owner, stored, id).await;

                                        if let Err(error) = published {
                                            tracing::warn!("could not read a changed artefact in Artefacts: {}", error.message());
                                        }
                                    }
                                    Message::Close(Some(frame)) if u16::from(frame.code) == REVOKED_CLOSE_CODE => {
                                        refused(&state, owner, ArtefactsError::Disconnected(host_of(&client.origin))).await;

                                        return;
                                    }
                                    Message::Close(_) => break,
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                Ok(Err(tokio_tungstenite::tungstenite::Error::Http(response))) if response.status().as_u16() == 401 => {
                    refused(&state, owner, ArtefactsError::Disconnected(host_of(&client.origin))).await;

                    return;
                }
                _ => {}
            }
        }

        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(LAST_RETRY);
    }
}

async fn cards(state: &AppState, owner: Uuid, stored: &StoredConnection, records: &[RemoteArtefact]) -> ApiResult<Vec<Artifact>> {
    let chat_of = |record: &RemoteArtefact| record.chat_id.as_deref().and_then(|chat| Uuid::parse_str(chat).ok());
    let chats: Vec<Uuid> = records.iter().filter_map(chat_of).collect();
    let origins = sqlx::query_as::<_, (Uuid, String, Option<Uuid>, Option<String>, Option<String>)>("select c.id, c.title, c.project_id, p.name, p.icon from conversations c left join projects p on p.id = c.project_id where c.owner = $1 and c.id = any($2)")
        .bind(owner)
        .bind(&chats)
        .fetch_all(&state.pool)
        .await?;
    let origin = stored.origin.as_deref().unwrap_or_default();

    Ok(records
        .iter()
        .map(|record| {
            let found = origins.iter().find(|found| chat_of(record) == Some(found.0)).cloned();
            let origin_of = found.map(|(conversation_id, conversation_title, project_id, project_name, project_icon)| ArtifactOrigin { conversation_id, conversation_title, project_id, project_name, project_icon });
            let conversation_id = origin_of.as_ref().map(|found| found.conversation_id);

            Artifact {
                id: record.id,
                owner,
                conversation_id,
                project_ids: Vec::new(),
                conversation_ids: conversation_id.into_iter().collect(),
                group_ids: Vec::new(),
                origin: origin_of,
                kind: parse_kind(&record.kind).unwrap_or(ArtifactKind::File),
                design_system_id: record.design_system_id,
                title: record.title.clone(),
                slug: record.id.to_string(),
                public: record.is_public,
                latest_version: record.latest_version,
                thumbnail_version: record.has_thumbnail.then_some(record.latest_version),
                media_type: record.media_type.clone(),
                url: Some(format!("{origin}/artefacts/{}", record.id)),
                open_url: Some(format!("{origin}/content/artefacts/{}", record.id)),
                created_at: record.created_at,
                updated_at: record.updated_at,
                versions: Vec::new(),
                deleted: false,
            }
        })
        .collect())
}

async fn keep(state: &AppState, owner: Uuid, stored: &StoredConnection, records: Vec<RemoteArtefact>) -> ApiResult<()> {
    let previous = {
        let mut feeds = state.hub.artefacts_feeds.lock().unwrap_or_else(PoisonError::into_inner);
        let feed = feeds.entry(owner).or_default();
        let listed_before = feed.contacted.replace(Instant::now()).is_some();
        let previous = std::mem::replace(&mut feed.records, records.clone());

        listed_before.then_some(previous)
    };
    let Some(previous) = previous else {
        return Ok(());
    };
    let changed: Vec<RemoteArtefact> = records.iter().filter(|record| !previous.contains(record)).cloned().collect();

    for artifact in cards(state, owner, stored, &changed).await? {
        state.publish(Some(owner), StreamMessage::Artifact(artifact));
    }

    let gone: Vec<RemoteArtefact> = previous.into_iter().filter(|before| records.iter().all(|record| record.id != before.id)).collect();

    for mut artifact in cards(state, owner, stored, &gone).await? {
        artifact.deleted = true;
        state.publish(Some(owner), StreamMessage::Artifact(artifact));
    }

    Ok(())
}

async fn records(state: &AppState, owner: Uuid, stored: &StoredConnection) -> ApiResult<Vec<RemoteArtefact>> {
    if stored.refused_at.is_none() {
        let feeds = state.hub.artefacts_feeds.lock().unwrap_or_else(PoisonError::into_inner);

        if let Some(feed) = feeds.get(&owner).filter(|feed| feed.contacted.is_some_and(|contacted| contacted.elapsed() < LIST_KEPT_FOR)) {
            return Ok(feed.records.clone());
        }
    }

    let Some(client) = stored.client(state) else {
        return Err(ApiError::from(ArtefactsError::Disconnected(host_of(stored.origin.as_deref().unwrap_or_default()))));
    };
    let listed = client.artefacts().await;

    match listed {
        Ok(records) => {
            keep(state, owner, stored, records.clone()).await?;

            Ok(records)
        }
        Err(error) => Err(refused(state, owner, error).await),
    }
}

pub(crate) async fn list(state: &AppState, owner: Uuid, stored: &StoredConnection, kind: Option<&str>, words: Option<&str>, project: Option<Uuid>) -> ApiResult<Vec<Artifact>> {
    let records = records(state, owner, stored).await?;
    let words = words.map(str::to_lowercase);
    let mut artifacts: Vec<Artifact> = cards(state, owner, stored, &records)
        .await?
        .into_iter()
        .filter(|artifact| kind.is_none_or(|kind| kind_text(artifact.kind) == kind))
        .filter(|artifact| words.as_deref().is_none_or(|words| artifact.title.to_lowercase().contains(words) || artifact.slug.contains(words)))
        .filter(|artifact| project.is_none_or(|project| artifact.origin.as_ref().is_some_and(|origin| origin.project_id == Some(project))))
        .collect();

    artifacts.sort_by(|left, right| right.updated_at.cmp(&left.updated_at).then(left.id.cmp(&right.id)));

    Ok(artifacts)
}

pub(crate) async fn get(state: &AppState, owner: Uuid, stored: &StoredConnection, id: Uuid) -> ApiResult<Artifact> {
    let records: Vec<RemoteArtefact> = records(state, owner, stored).await?.into_iter().filter(|record| record.id == id).collect();
    let found = cards(state, owner, stored, &records).await?.pop();

    found.ok_or_else(|| ApiError::not_found("That artefact"))
}

pub(crate) async fn thumbnail(state: &AppState, owner: Uuid, stored: &StoredConnection, id: Uuid) -> ApiResult<(String, Vec<u8>)> {
    let record = records(state, owner, stored).await?.into_iter().find(|record| record.id == id).ok_or_else(|| ApiError::not_found("That artefact"))?;
    let Some(client) = stored.client(state).filter(|_| record.has_thumbnail) else {
        return Err(ApiError::not_found("That snapshot"));
    };
    let drawn = client.version_bytes(id, record.latest_version, &["thumbnail"]).await;

    match drawn {
        Ok(bytes) => Ok((hex_digest(&bytes), bytes)),
        Err(error) => Err(refused(state, owner, error).await),
    }
}

pub(crate) async fn changed(state: &AppState, owner: Uuid, stored: &StoredConnection, id: Uuid) -> ApiResult<()> {
    let Some(client) = stored.client(state) else {
        return Ok(());
    };
    let read = client.artefact(id).await;
    let record = match read {
        Ok(record) => record,
        Err(ArtefactsError::Refused { status: 404, .. }) => {
            removed(state, owner, stored, id).await;

            return Ok(());
        }
        Err(error) => return Err(refused(state, owner, error).await),
    };

    if let Some(feed) = state.hub.artefacts_feeds.lock().unwrap_or_else(PoisonError::into_inner).get_mut(&owner)
        && feed.contacted.is_some()
    {
        feed.records.retain(|kept| kept.id != id);
        feed.records.push(record.clone());
    }

    for artifact in cards(state, owner, stored, &[record]).await? {
        state.publish(Some(owner), StreamMessage::Artifact(artifact));
    }

    Ok(())
}

async fn removed(state: &AppState, owner: Uuid, stored: &StoredConnection, id: Uuid) {
    let kept = {
        let mut feeds = state.hub.artefacts_feeds.lock().unwrap_or_else(PoisonError::into_inner);

        feeds.get_mut(&owner).and_then(|feed| feed.records.iter().position(|record| record.id == id).map(|at| feed.records.remove(at)))
    };
    let record = kept.unwrap_or_else(|| RemoteArtefact {
        id,
        kind: "file".to_string(),
        title: String::new(),
        latest_version: 1,
        media_type: None,
        design_system_id: None,
        is_public: false,
        has_thumbnail: false,
        chat_id: None,
        created_at: Utc::now(),
        updated_at: Utc::now(),
    });
    let shown = cards(state, owner, stored, &[record]).await;

    match shown {
        Ok(artifacts) => {
            for mut artifact in artifacts {
                artifact.deleted = true;
                state.publish(Some(owner), StreamMessage::Artifact(artifact));
            }
        }
        Err(error) => tracing::warn!("could not say that an artefact was deleted in Artefacts: {}", error.into_cause()),
    }
}
