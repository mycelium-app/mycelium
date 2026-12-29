use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::find_owned;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use mycelium_proto::conversation::Attachment;
use mycelium_proto::link::PromptAttachment;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_ATTACHMENTS_PER_MESSAGE: usize = 10;
pub const MAX_MESSAGE_ATTACHMENT_BYTES: i64 = 40 * 1024 * 1024;
const MAX_NAME_CHARACTERS: usize = 200;
const FALLBACK_MEDIA_TYPE: &str = "application/octet-stream";
const PLAYABLE_VIDEO_TYPES: [&str; 4] = ["video/mp4", "video/webm", "video/ogg", "video/quicktime"];
const PLAYER_PAGE: &str = include_str!("attachment_player.html");
const WEBM_MEDIA_TYPE: &str = "video/webm";
const MOST_CONVERSION_TIME: std::time::Duration = std::time::Duration::from_secs(120);
static CONVERSION_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

#[derive(Deserialize)]
pub struct UploadQuery {
    name: Option<String>,
}

#[derive(Deserialize)]
pub struct DownloadQuery {
    download: Option<String>,
}

pub fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn path_of(state: &AppState, sha256: &str) -> std::path::PathBuf {
    state.config.data_dir.join("attachments").join(sha256)
}

fn webm_path_of(state: &AppState, sha256: &str) -> std::path::PathBuf {
    state.config.data_dir.join("attachment-webm").join(sha256)
}

fn clean_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    let limited: String = base.chars().filter(|character| !character.is_control()).take(MAX_NAME_CHARACTERS).collect();

    if limited.is_empty() { "attachment".to_string() } else { limited }
}

fn clean_media_type(media_type: Option<&HeaderValue>) -> String {
    let text = media_type.and_then(|value| value.to_str().ok()).and_then(|value| value.split(';').next()).map(|value| value.trim().to_ascii_lowercase()).unwrap_or_default();

    if text.contains('/') && !text.contains(char::is_whitespace) { text } else { FALLBACK_MEDIA_TYPE.to_string() }
}

pub async fn store(state: &AppState, owner: Uuid, body: &[u8], media_type: &str) -> ApiResult<(String, String, i64)> {
    let sha256 = hex_digest(body);
    let path = path_of(state, &sha256);

    if !path.exists() {
        let directory = state.config.data_dir.join("attachments");
        tokio::fs::create_dir_all(&directory).await.map_err(ApiError::internal)?;
        let partial = directory.join(format!("{sha256}.{}.partial", Uuid::new_v4()));
        tokio::fs::write(&partial, body).await.map_err(ApiError::internal)?;
        tokio::fs::rename(&partial, &path).await.map_err(ApiError::internal)?;
    }

    let size = body.len() as i64;
    let stored = sqlx::query_as::<_, (String, i64)>(
        "insert into attachments (owner, sha256, media_type, size) values ($1, $2, $3, $4)
         on conflict (owner, sha256) do update set media_type = attachments.media_type returning media_type, size",
    )
    .bind(owner)
    .bind(&sha256)
    .bind(media_type)
    .bind(size)
    .fetch_one(&state.pool)
    .await?;

    Ok((sha256, stored.0, stored.1))
}

pub fn media_type_of(headers: &HeaderMap) -> String {
    clean_media_type(headers.get(header::CONTENT_TYPE))
}

pub async fn upload(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Query(query): Query<UploadQuery>, headers: HeaderMap, body: Bytes) -> ApiResult<(StatusCode, Json<Attachment>)> {
    find_owned(&state.pool, id, user.id).await?;

    Ok((StatusCode::CREATED, Json(accept(&state, user.id, query, &headers, &body).await?)))
}

pub async fn accept(state: &AppState, owner: Uuid, query: UploadQuery, headers: &HeaderMap, body: &[u8]) -> ApiResult<Attachment> {
    if body.is_empty() {
        return Err(ApiError::bad_request("attachment_empty", "The file is empty. Choose a file that has content."));
    }

    if body.len() > MAX_ATTACHMENT_BYTES {
        return Err(too_large());
    }

    let (sha256, media_type, size) = store(state, owner, body, &media_type_of(headers)).await?;
    let name = clean_name(query.name.as_deref().unwrap_or_default());

    Ok(Attachment { sha256, name, media_type, size })
}

fn too_large() -> ApiError {
    ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "attachment_too_large", "The file is larger than 20 MB. Choose a smaller file.")
}

pub async fn owned_media_type(state: &AppState, owner: Uuid, sha256: &str) -> ApiResult<String> {
    let media_type = sqlx::query_scalar::<_, String>("select media_type from attachments where owner = $1 and sha256 = $2").bind(owner).bind(sha256).fetch_optional(&state.pool).await?;

    media_type.ok_or_else(|| ApiError::not_found("That attachment"))
}

pub fn plays_inline(media_type: &str) -> bool {
    PLAYABLE_VIDEO_TYPES.contains(&media_type)
}

fn encoded_file_name(name: &str) -> String {
    name.bytes().map(|byte| if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) { (byte as char).to_string() } else { format!("%{byte:02X}") }).collect()
}

fn requested_range(headers: &HeaderMap, length: usize) -> Option<(usize, usize)> {
    let spec = headers.get(header::RANGE)?.to_str().ok()?.strip_prefix("bytes=")?;
    let (start, end) = spec.split_once('-')?;
    let last = length.checked_sub(1)?;
    let range = match (start.trim(), end.trim()) {
        ("", suffix) => (length.saturating_sub(suffix.parse().ok()?), last),
        (start, "") => (start.parse().ok()?, last),
        (start, end) => (start.parse().ok()?, end.parse::<usize>().ok()?.min(last)),
    };

    (range.0 <= range.1).then_some(range)
}

pub async fn get(State(state): State<AppState>, user: AuthUser, Path(sha256): Path<String>, Query(query): Query<DownloadQuery>, headers: HeaderMap) -> ApiResult<Response> {
    let media_type = owned_media_type(&state, user.id, &sha256).await?;
    let bytes = tokio::fs::read(path_of(&state, &sha256)).await.map_err(|_| ApiError::not_found("That attachment"))?;
    let shown_inline = (media_type.starts_with("image/") && media_type != "image/svg+xml") || plays_inline(&media_type);
    let disposition = match query.download.as_deref() {
        Some(name) => format!("attachment; filename*=UTF-8''{}", encoded_file_name(&clean_name(name))),
        None if shown_inline => "inline".to_string(),
        None => "attachment".to_string(),
    };
    let served_type = if shown_inline { media_type.as_str() } else { FALLBACK_MEDIA_TYPE };

    Ok(served(bytes, served_type, &sha256, disposition, &headers))
}

pub async fn webm(State(state): State<AppState>, user: AuthUser, Path(sha256): Path<String>, headers: HeaderMap) -> ApiResult<Response> {
    let media_type = owned_media_type(&state, user.id, &sha256).await?;

    if !plays_inline(&media_type) {
        return Err(ApiError::bad_request("not_a_video", "This attachment is not a video that plays here. Download it instead."));
    }

    let copy = webm_path_of(&state, &sha256);

    if !copy.exists() {
        convert_to_webm(&state, &sha256, &copy).await?;
    }

    let bytes = tokio::fs::read(&copy).await.map_err(ApiError::internal)?;

    Ok(served(bytes, WEBM_MEDIA_TYPE, &format!("{sha256}.webm"), "inline".to_string(), &headers))
}

fn served(bytes: Vec<u8>, media_type: &str, etag: &str, disposition: String, headers: &HeaderMap) -> Response {
    let common = [
        (header::CONTENT_TYPE, media_type.to_string()),
        (header::CACHE_CONTROL, "private, max-age=31536000, immutable".to_string()),
        (header::ETAG, format!("\"{etag}\"")),
        (header::CONTENT_DISPOSITION, disposition),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        (header::CONTENT_SECURITY_POLICY, "sandbox".to_string()),
        (header::ACCEPT_RANGES, "bytes".to_string()),
    ];

    match requested_range(headers, bytes.len()) {
        Some((start, end)) => (StatusCode::PARTIAL_CONTENT, common, [(header::CONTENT_RANGE, format!("bytes {start}-{end}/{}", bytes.len()))], bytes[start..=end].to_vec()).into_response(),
        None => (common, bytes).into_response(),
    }
}

async fn convert_to_webm(state: &AppState, sha256: &str, copy: &std::path::Path) -> ApiResult<()> {
    let _slot = CONVERSION_SLOTS.acquire().await.map_err(ApiError::internal)?;

    if copy.exists() {
        return Ok(());
    }

    let directory = copy.parent().ok_or_else(|| ApiError::internal("a WebM copy has no folder"))?;
    tokio::fs::create_dir_all(&directory).await.map_err(ApiError::internal)?;
    let partial = directory.join(format!("{sha256}.{}.partial", Uuid::new_v4()));
    let mut command = tokio::process::Command::new(&state.config.ffmpeg_binary);

    command
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(path_of(state, sha256))
        .args(["-map", "0:v:0", "-map", "0:a:0?", "-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-row-mt", "1", "-b:v", "0", "-crf", "34", "-c:a", "libopus", "-f", "webm"])
        .arg(&partial)
        .kill_on_drop(true);

    let finished = tokio::time::timeout(MOST_CONVERSION_TIME, command.output()).await;
    let outcome = match finished {
        Err(_) => Err(ApiError::new(StatusCode::GATEWAY_TIMEOUT, "video_conversion_timeout", "The video took longer than 2 minutes to convert. Download it to watch it.")),
        Ok(Err(_)) => Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "ffmpeg_unavailable", "ffmpeg is not installed on the control plane, so this video cannot be converted to play here. Download it to watch it.")),
        Ok(Ok(output)) if !output.status.success() => Err(ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "video_not_converted", "Mycelium could not convert this video to play here. Download it to watch it.")),
        Ok(Ok(_)) => tokio::fs::rename(&partial, copy).await.map_err(ApiError::internal),
    };

    if outcome.is_err() {
        let _ = tokio::fs::remove_file(&partial).await;
    }

    outcome
}

pub async fn player(State(state): State<AppState>, user: AuthUser, Path(sha256): Path<String>) -> ApiResult<Response> {
    let media_type = owned_media_type(&state, user.id, &sha256).await?;

    if !plays_inline(&media_type) {
        return Err(ApiError::bad_request("not_a_video", "This attachment is not a video that plays here. Download it instead."));
    }

    let page = PLAYER_PAGE.replace("{sha256}", &sha256);

    Ok((
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8".to_string()),
            (header::CACHE_CONTROL, "private, no-cache".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'; media-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src 'self' data:".to_string()),
        ],
        page,
    )
        .into_response())
}

pub async fn confirm(state: &AppState, owner: Uuid, requested: &[Attachment]) -> ApiResult<Vec<Attachment>> {
    if requested.len() > MAX_ATTACHMENTS_PER_MESSAGE {
        return Err(ApiError::bad_request("too_many_attachments", "Attach no more than 10 files to one message."));
    }

    let mut confirmed = Vec::new();

    for attachment in requested {
        let row = sqlx::query_as::<_, (String, i64)>("select media_type, size from attachments where owner = $1 and sha256 = $2").bind(owner).bind(&attachment.sha256).fetch_optional(&state.pool).await?;
        let Some((media_type, size)) = row else {
            return Err(ApiError::bad_request("attachment_missing", format!("{} was not uploaded. Attach it again.", attachment.name)));
        };

        confirmed.push(Attachment { sha256: attachment.sha256.clone(), name: clean_name(&attachment.name), media_type, size });
    }

    let total: i64 = confirmed.iter().map(|attachment| attachment.size).sum();

    if total > MAX_MESSAGE_ATTACHMENT_BYTES {
        return Err(ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "attachments_too_large", "The files together are larger than 40 MB. Send them in separate messages."));
    }

    Ok(confirmed)
}

pub async fn read(state: &AppState, attachment: &Attachment) -> ApiResult<Vec<u8>> {
    tokio::fs::read(path_of(state, &attachment.sha256)).await.map_err(|_| ApiError::conflict("attachment_lost", format!("{} is no longer stored. Attach it again.", attachment.name)))
}

pub async fn is_used(tx: &mut sqlx::PgConnection, owner: Uuid, sha256: &str) -> ApiResult<bool> {
    let used = sqlx::query_scalar::<_, bool>(
        "select exists (select 1 from events e join conversations c on c.id = e.conversation_id where c.owner = $1 and e.kind = 'user_message' and jsonb_typeof(e.payload->'attachments') = 'array' and e.payload->'attachments' @> jsonb_build_array(jsonb_build_object('sha256', $2::text)))
             or exists (select 1 from queued_prompts q join conversations c on c.id = q.conversation_id where c.owner = $1 and q.attachments @> jsonb_build_array(jsonb_build_object('sha256', $2::text)))
             or exists (select 1 from remote_images where owner = $1 and sha256 = $2)
             or exists (select 1 from projects where owner = $1 and avatar_sha256 = $2)
             or exists (select 1 from assistants where owner = $1 and avatar_sha256 = $2)
             or exists (select 1 from artifact_versions v join artifacts a on a.id = v.artifact_id where a.owner = $1 and $2 in (v.sha256, v.thumbnail_sha256))
             or exists (select 1 from artifact_artboards b join artifacts a on a.id = b.artifact_id where a.owner = $1 and b.sha256 = $2)
             or exists (select 1 from artboard_renders r join artifacts a on a.id = r.artifact_id where a.owner = $1 and r.sha256 = $2)
             or exists (select 1 from group_issues where owner = $1 and strpos(body, $2) > 0)
             or exists (select 1 from group_issue_entries e join group_issues i on i.id = e.issue_id where i.owner = $1 and strpos(e.body, $2) > 0)
             or exists (select 1 from group_issue_drafts where owner = $1 and strpos(body, $2) > 0)",
    )
    .bind(owner)
    .bind(sha256)
    .fetch_one(tx)
    .await?;

    Ok(used)
}

pub async fn for_node(state: &AppState, attachments: &[Attachment]) -> ApiResult<Vec<PromptAttachment>> {
    let mut loaded = Vec::new();

    for attachment in attachments {
        let bytes = read(state, attachment).await?;
        loaded.push(PromptAttachment { name: attachment.name.clone(), media_type: attachment.media_type.clone(), data: base64::engine::general_purpose::STANDARD.encode(bytes), sha256: Some(attachment.sha256.clone()) });
    }

    Ok(loaded)
}

pub fn image_media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}
