use crate::artefacts_live::{FIRST_RETRY, LAST_RETRY, next_wait};
use crate::error::ApiResult;
use crate::memories_app;
use crate::memories_contract::{self, AppAnswer, AppRequest, CONTRACT, Copied, FromApp, ToApp, Token};
use crate::memories_saving;
use crate::memories_store::{MemoriesRepository, StoredMemories};
use crate::state::{AppState, MovedTo};
use mycelium_proto::link::ControlToNode;
use mycelium_proto::stream::StreamMessage;
use std::collections::{BTreeMap, HashMap};
use std::sync::PoisonError;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

const APP_NAME: &str = "Mycelium";
const NOT_THE_CONTRACT_CODE: i32 = 64;

pub(crate) enum Heard {
    Line(String),
    Closed(Option<i32>),
    Ask(AppRequest, oneshot::Sender<AppAnswer>),
}

pub(crate) struct Session {
    pub owner: Uuid,
    pub node_id: Uuid,
    pub heard: mpsc::UnboundedSender<Heard>,
    pub is_complete: bool,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Unreachable;

enum Ended {
    Over,
    Offline,
    Lost,
    Faulty,
}

struct Open {
    state: AppState,
    node_id: Uuid,
    session_id: Uuid,
    is_running: bool,
}

impl Open {
    fn say(&self, message: &FromApp) -> bool {
        serde_json::to_string(message).is_ok_and(|line| self.state.hub.send(self.node_id, ControlToNode::MemoriesLine { session_id: self.session_id, line }))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.state.hub.close_memories(self.session_id);

        if self.is_running {
            self.state.hub.send(self.node_id, ControlToNode::MemoriesClose { session_id: self.session_id });
        }
    }
}

pub(crate) async fn request(state: &AppState, owner: Uuid, request: AppRequest, within: Duration) -> Result<AppAnswer, Unreachable> {
    let (answer, answered) = oneshot::channel();

    if !state.hub.ask_memories(owner, Heard::Ask(request, answer)) {
        return Err(Unreachable);
    }

    tokio::time::timeout(within, answered).await.ok().and_then(Result::ok).ok_or(Unreachable)
}

pub(crate) fn follow_again(state: &AppState, owner: Uuid) {
    let mut feeds = state.hub.memories_feeds.lock().unwrap_or_else(PoisonError::into_inner);
    let task = tokio::spawn(follow(state.clone(), owner)).abort_handle();

    if let Some(replaced) = feeds.insert(owner, task) {
        replaced.abort();
    }
}

pub(crate) async fn resume(state: AppState) {
    let connected = MemoriesRepository(&state.pool).owners_with_token(None).await;
    let connected = match connected {
        Ok(connected) => connected,
        Err(cause) => {
            tracing::error!("could not find the connections to Memories: {cause}");

            return;
        }
    };

    for owner in connected {
        follow_again(&state, owner);
    }
}

pub(crate) async fn machines_changed(state: &AppState, node_id: Uuid) -> ApiResult<()> {
    let owner = sqlx::query_scalar::<_, Uuid>("select created_by from nodes where id = $1").bind(node_id).fetch_optional(&state.pool).await?;

    if let Some(owner) = owner {
        state.publish(Some(owner), StreamMessage::MemoriesAppChanged);
    }

    Ok(())
}

pub(crate) async fn found(state: &AppState, node_id: Uuid, found: bool) -> ApiResult<()> {
    state.hub.note_memories(node_id, found);
    machines_changed(state, node_id).await?;

    if found {
        for owner in MemoriesRepository(&state.pool).owners_with_token(Some(node_id)).await? {
            follow_again(state, owner);
        }
    }

    Ok(())
}

async fn follow(state: AppState, owner: Uuid) {
    let mut wait = FIRST_RETRY;

    loop {
        let talked = talk(&state, owner, &mut wait).await;

        match talked {
            Ok(Ended::Over | Ended::Offline) => return,
            Ok(Ended::Faulty) => {
                tokio::time::sleep(LAST_RETRY).await;

                continue;
            }
            Ok(Ended::Lost) => {}
            Err(cause) => tracing::warn!("could not keep the connection to Memories: {cause}"),
        }

        tokio::time::sleep(wait).await;
        wait = next_wait(wait);
    }
}

fn error_text(message: &ToApp, name: &str) -> Option<String> {
    let text = match message {
        ToApp::NoNetwork => format!("Memories needs a network. Set one up in Runtime's settings on {name}."),
        ToApp::Denied => "Mycelium was not allowed in the Memories window. Press Connect to ask again.".to_string(),
        ToApp::Expired => "Nobody answered in the Memories window. Press Connect to ask again.".to_string(),
        ToApp::NotConnected => "Mycelium was disconnected in the Memories window. Agents use Mycelium's own memories again.".to_string(),
        ToApp::OtherContract {} => format!("Memories on {name} is of another version. Update Mycelium Runtime and Mycelium, then press Connect."),
        _ => return None,
    };

    Some(text)
}

async fn went_off(state: &AppState, owner: Uuid, stored: &StoredMemories) -> sqlx::Result<()> {
    if MemoriesRepository(&state.pool).went_off(owner, stored.created_at).await? {
        state.publish(Some(owner), StreamMessage::MemoriesAppChanged);
    }

    Ok(())
}

async fn talk(state: &AppState, owner: Uuid, wait: &mut Duration) -> sqlx::Result<Ended> {
    let repository = MemoriesRepository(&state.pool);
    let Some(stored) = repository.read(owner).await? else {
        return Ok(Ended::Over);
    };
    let (Some(node_id), Some(token)) = (stored.node_id, stored.token.as_deref()) else {
        return Ok(Ended::Over);
    };

    if !state.hub.is_online(node_id) {
        went_off(state, owner, &stored).await?;

        return Ok(Ended::Offline);
    }

    let session_id = Uuid::new_v4();
    let (sender, mut heard) = mpsc::unbounded_channel();
    state.hub.open_memories(session_id, Session { owner, node_id, heard: sender, is_complete: false });
    let mut open = Open { state: state.clone(), node_id, session_id, is_running: false };
    open.is_running = state.hub.send(node_id, ControlToNode::MemoriesOpen { session_id });
    let mut is_waiting = stored.state == "waiting";
    let connect = FromApp::Connect { contract: CONTRACT, app: APP_NAME, address: state.config.public_url.clone(), token: Token(token.to_string()), ask: is_waiting };
    let mut answers: HashMap<u64, oneshot::Sender<AppAnswer>> = HashMap::new();
    let mut asked = 0;
    let mut collected: BTreeMap<Uuid, Option<Copied>> = BTreeMap::new();
    let mut is_complete = false;
    let mut ended = Ended::Lost;

    if open.is_running && open.say(&connect) {
        while let Some(next) = heard.recv().await {
            let line = match next {
                Heard::Line(line) => line,
                Heard::Ask(request, answer) => {
                    asked += 1;
                    answers.insert(asked, answer);
                    open.say(&FromApp::Ask { id: asked, request });

                    continue;
                }
                Heard::Closed(code) => {
                    open.is_running = false;

                    if code == Some(NOT_THE_CONTRACT_CODE) {
                        tracing::error!("Memories on node {node_id} could not read what Mycelium sent it");
                        ended = Ended::Faulty;
                    }

                    break;
                }
            };
            let message = match memories_contract::read(&line) {
                Ok(message) => message,
                Err(kind) => {
                    tracing::warn!("Memories on node {node_id} sent a message Mycelium cannot read: {kind}");

                    continue;
                }
            };

            match message {
                ToApp::Waiting => {}
                ToApp::Connected => {
                    is_waiting = false;
                    *wait = FIRST_RETRY;

                    if repository.connected(owner, stored.created_at).await? {
                        state.publish(Some(owner), StreamMessage::MemoriesAppChanged);
                    }
                }
                message @ (ToApp::Denied | ToApp::Expired | ToApp::NoNetwork | ToApp::OtherContract {} | ToApp::NotConnected) => {
                    if !is_waiting && !matches!(message, ToApp::NotConnected) {
                        break;
                    }

                    let error = error_text(&message, stored.node_name.as_deref().unwrap_or_default());

                    let forgotten = repository.forget(owner, Some(stored.created_at), error.as_deref()).await?;

                    if let Some(back) = forgotten {
                        state.hub.cancel_move(MovedTo::Memories, owner);
                        memories_app::went_back(state, owner, back);
                    }

                    return Ok(Ended::Over);
                }
                ToApp::Refused {} => {
                    tracing::warn!("Memories on node {node_id} refused to talk to Mycelium");

                    break;
                }
                ToApp::Rules(rules) => repository.keep_rules(owner, stored.created_at, &rules).await?,
                ToApp::Update { memories } => {
                    if !is_complete {
                        collected.extend(memories);
                    } else if !repository.keep_copy(owner, stored.created_at, false, &memories).await? {
                        return Ok(Ended::Over);
                    }

                    open.say(&FromApp::Applied);
                }
                ToApp::Complete => {
                    if !repository.keep_copy(owner, stored.created_at, true, &collected).await? {
                        return Ok(Ended::Over);
                    }

                    collected.clear();
                    is_complete = true;
                    state.hub.complete_memories(session_id);
                    memories_saving::send_waiting(state, owner, Duration::ZERO);
                }
                ToApp::InReach(is_in_reach) => tracing::debug!("Memories on node {node_id} is in reach: {is_in_reach}"),
                ToApp::Answer { id, answer } => {
                    if let Some(waiting) = answers.remove(&id) {
                        let _ = waiting.send(answer);
                    }
                }
            }
        }
    }

    went_off(state, owner, &stored).await?;

    if !state.hub.is_online(node_id) {
        return Ok(Ended::Offline);
    }

    Ok(ended)
}
