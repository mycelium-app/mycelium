use crate::error::ApiResult;
use crate::state::AppState;
use mycelium_proto::link::{ControlToNode, GitCommand};
use std::io::SeekFrom;
use std::path::{Component, Path, PathBuf};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use uuid::Uuid;

#[derive(Debug)]
pub enum WriteError {
    UnsafePath,
    Io(std::io::Error),
}

impl From<std::io::Error> for WriteError {
    fn from(cause: std::io::Error) -> WriteError {
        WriteError::Io(cause)
    }
}

pub fn safe_relative(path: &str) -> Option<PathBuf> {
    if path.is_empty() || path.contains('\0') || path.contains('\\') {
        return None;
    }

    let relative = Path::new(path);

    if relative.components().all(|component| matches!(component, Component::Normal(_))) {
        return Some(relative.to_path_buf());
    }

    None
}

pub async fn write_chunk(data_dir: &Path, node_id: Uuid, path: &str, offset: i64, bytes: &[u8]) -> Result<i64, WriteError> {
    let relative = safe_relative(path).ok_or(WriteError::UnsafePath)?;
    let full = data_dir.join("transcripts").join(node_id.to_string()).join(relative);

    if let Some(parent) = full.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let current = match tokio::fs::metadata(&full).await {
        Ok(metadata) => metadata.len() as i64,
        Err(_) => 0,
    };

    if offset < 0 || offset > current {
        return Ok(current);
    }

    let mut file = tokio::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&full).await?;
    file.set_len(offset as u64).await?;
    file.seek(SeekFrom::Start(offset as u64)).await?;
    file.write_all(bytes).await?;
    file.flush().await?;

    Ok(offset + bytes.len() as i64)
}

struct StoredTranscript {
    path: String,
    bytes: i64,
}

async fn stored_transcript(state: &AppState, node_id: Uuid, session_id: &str) -> ApiResult<Option<StoredTranscript>> {
    let stored = sqlx::query_as::<_, (String, i64)>(
        "select path, bytes from transcripts
         where node_id = $1 and bytes > 0 and right(path, length($2) + 7) in ('/' || $2 || '.jsonl', '-' || $2 || '.jsonl')
         order by updated_at desc, bytes desc limit 1",
    )
    .bind(node_id)
    .bind(session_id)
    .fetch_optional(&state.pool)
    .await?;

    Ok(stored.map(|(path, bytes)| StoredTranscript { path, bytes }))
}

pub async fn is_stored(state: &AppState, node_id: Uuid, session_id: &str) -> ApiResult<bool> {
    Ok(stored_transcript(state, node_id, session_id).await?.is_some())
}

pub async fn restore_if_missing(state: &AppState, node_id: Uuid, cwd: &str, session_id: &str) {
    if let Err(error) = send_if_missing(state, node_id, cwd, session_id).await {
        let cause = error.into_cause();
        tracing::warn!("could not check that node {node_id} still has the transcript of session {session_id}, so it resumes as it is: {}", cause);
    }
}

async fn send_if_missing(state: &AppState, node_id: Uuid, cwd: &str, session_id: &str) -> ApiResult<()> {
    let Some(stored) = stored_transcript(state, node_id, session_id).await? else {
        return Ok(());
    };
    let answer = crate::git::relay(state, node_id, cwd.to_string(), GitCommand::Folder { session_id: Some(session_id.to_string()) }).await?;
    let held = &answer["transcript"];
    let is_newest = held["path"] == stored.path.as_str() || held["bytes"].as_i64().is_some_and(|bytes| bytes >= stored.bytes);

    if is_newest {
        return Ok(());
    }

    let session_folder = format!("{}/", stored.path.trim_end_matches(".jsonl"));
    let mut paths = sqlx::query_scalar::<_, String>("select path from transcripts where node_id = $1 and bytes > 0 and starts_with(path, $2) order by path").bind(node_id).bind(&session_folder).fetch_all(&state.pool).await?;
    paths.push(stored.path);

    for path in paths {
        let content = match tokio::fs::read(state.config.data_dir.join("transcripts").join(node_id.to_string()).join(&path)).await {
            Ok(content) => content,
            Err(error) => {
                tracing::warn!("the stored transcript {path} of node {node_id} could not be read: {error}");

                continue;
            }
        };
        let size = Some(content.len() as i64);
        crate::standby::send_chunks(state, node_id, &content, 0, |offset, data| ControlToNode::RestoreTranscript { path: path.clone(), offset, data, size });
    }

    Ok(())
}
