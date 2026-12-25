use crate::attachments::{self, MAX_ATTACHMENT_BYTES};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::collections::HashSet;
use uuid::Uuid;

const ARTBOARD_MEDIA_TYPE: &str = "text/html";

pub struct SplitDesign {
    pub document: Vec<u8>,
    pub artboards: Vec<StoredArtboard>,
}

pub struct StoredArtboard {
    name: String,
    sha256: String,
    html: Option<String>,
}

pub fn parse(bytes: &[u8]) -> ApiResult<Value> {
    let invalid = || ApiError::bad_request("design_invalid", "The design must be JSON with a pages list, and each page needs an id and an items list.");
    let design: Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    let well_formed = design["pages"].as_array().is_some_and(|pages| pages.iter().all(|page| page["id"].is_string() && page["items"].is_array()));

    if !well_formed {
        return Err(invalid());
    }

    Ok(design)
}

fn artboards_in(design: &mut Value) -> impl Iterator<Item = &mut Value> {
    let pages = design["pages"].as_array_mut().into_iter().flatten();

    pages.filter_map(|page| page["items"].as_array_mut()).flatten().filter(|item| item["type"] == "artboard")
}

pub fn split(bytes: Vec<u8>) -> ApiResult<SplitDesign> {
    let mut design = parse(&bytes)?;
    let mut artboards = Vec::new();

    for artboard in artboards_in(&mut design) {
        let name = artboard["name"].as_str().or_else(|| artboard["id"].as_str()).unwrap_or_default().to_string();
        let Some(fields) = artboard.as_object_mut() else {
            continue;
        };

        if let Some(Value::String(html)) = fields.get_mut("html") {
            let html = std::mem::take(html);

            if html.len() > MAX_ATTACHMENT_BYTES {
                return Err(ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "artboard_too_large", format!("The artboard \"{name}\" is larger than 20 MB. Use a smaller file.")));
            }

            let sha256 = attachments::hex_digest(html.as_bytes());

            fields.remove("html");
            fields.insert("html_sha256".into(), json!(sha256));
            artboards.push(StoredArtboard { name, sha256, html: Some(html) });
        } else if let Some(sha256) = fields.get("html_sha256") {
            artboards.push(StoredArtboard { name, sha256: sha256.as_str().unwrap_or_default().to_string(), html: None });
        }
    }

    let document = if artboards.is_empty() { bytes } else { serde_json::to_vec(&design).map_err(ApiError::internal)? };

    Ok(SplitDesign { document, artboards })
}

async fn stored_in(state: &AppState, artifact_id: Uuid) -> ApiResult<HashSet<String>> {
    let stored = sqlx::query_scalar::<_, String>("select sha256 from artifact_artboards where artifact_id = $1").bind(artifact_id).fetch_all(&state.pool).await?;

    Ok(stored.into_iter().collect())
}

pub async fn store(state: &AppState, owner: Uuid, artifact_id: Option<Uuid>, artboards: &[StoredArtboard]) -> ApiResult<()> {
    let stored = match artifact_id {
        Some(artifact_id) => stored_in(state, artifact_id).await?,
        None => HashSet::new(),
    };

    if let Some(artboard) = artboards.iter().find(|artboard| artboard.html.is_none() && !stored.contains(&artboard.sha256)) {
        return Err(ApiError::bad_request("artboard_html_missing", format!("The artboard \"{}\" has no HTML stored in this design. Send its html.", artboard.name)));
    }

    for html in artboards.iter().filter(|artboard| !stored.contains(&artboard.sha256)).filter_map(|artboard| artboard.html.as_deref()) {
        attachments::store(state, owner, html.as_bytes(), ARTBOARD_MEDIA_TYPE).await?;
    }

    Ok(())
}

pub async fn link(tx: &mut PgConnection, artifact_id: Uuid, artboards: &[StoredArtboard]) -> ApiResult<()> {
    let hashes: Vec<&str> = artboards.iter().map(|artboard| artboard.sha256.as_str()).collect();

    sqlx::query("insert into artifact_artboards (artifact_id, sha256) select $1, unnest($2::text[]) on conflict do nothing").bind(artifact_id).bind(hashes).execute(tx).await?;

    Ok(())
}

pub async fn fill_html(state: &AppState, artifact_id: Uuid, artboards: impl IntoIterator<Item = &mut Value>) -> ApiResult<()> {
    let stored = stored_in(state, artifact_id).await?;

    for artboard in artboards {
        let Some(sha256) = artboard["html_sha256"].as_str().filter(|sha256| stored.contains(*sha256)) else {
            continue;
        };
        let html = tokio::fs::read(attachments::path_of(state, sha256)).await.map_err(|_| ApiError::not_found("That content"))?;

        artboard["html"] = json!(String::from_utf8_lossy(&html));
    }

    Ok(())
}

pub async fn joined(state: &AppState, artifact_id: Uuid, bytes: Vec<u8>, with_references: bool) -> ApiResult<Vec<u8>> {
    let mut design = parse(&bytes)?;

    if !artboards_in(&mut design).any(|artboard| artboard["html_sha256"].is_string()) {
        return Ok(bytes);
    }

    fill_html(state, artifact_id, artboards_in(&mut design)).await?;

    if !with_references {
        for fields in artboards_in(&mut design).filter_map(Value::as_object_mut) {
            fields.remove("html_sha256");
        }
    }

    serde_json::to_vec(&design).map_err(ApiError::internal)
}
