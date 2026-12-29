use crate::artefacts_live::{self, InstructionEntry, revision_of};
use crate::assistants::{self, INSTRUCTIONS_PATH};
use crate::auth::AuthUser;
use crate::chats::{RICH_MARKDOWN_INSTRUCTIONS, generated_ui_instructions};
use crate::mcp::tools_instructions;
use crate::error::{ApiError, ApiResult};
use crate::forges::{self, ForgeApi};
use crate::instruction_proposals;
use crate::groups::{self, GroupRow};
use crate::knowledge;
use crate::projects::valid_repository;
use crate::state::AppState;
use crate::store::{publish_node, text_without_nul};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use mycelium_proto::api::{Extensions, InstructionLayer, InstructionSource, InstructionVersion, Instructions, SaveInstructionsRequest, SetInstructionSourceRequest};
use mycelium_proto::link::ControlToNode;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use uuid::Uuid;

pub const GLOBAL: &str = "global";
const DEFAULT_PATH: &str = "AGENTS.md";
const ASSISTANT_PREFIX: &str = "assistant:";
const WRITE_ATTEMPTS: usize = 3;

pub fn assistant_layer(id: Uuid) -> String {
    format!("{ASSISTANT_PREFIX}{id}")
}

#[derive(sqlx::FromRow)]
struct SourceRow {
    forge_id: Uuid,
    repository: String,
    path: String,
}

#[derive(sqlx::FromRow)]
pub struct VersionRow {
    pub id: String,
    pub text: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

pub struct Layer {
    pub key: String,
    pub name: String,
    group_id: Option<Uuid>,
    assistant_id: Option<Uuid>,
}

impl Layer {
    fn global() -> Layer {
        Layer { key: GLOBAL.to_string(), name: "Global".to_string(), group_id: None, assistant_id: None }
    }

    fn of_group(group: GroupRow) -> Layer {
        Layer { key: group.id.to_string(), name: group.name, group_id: Some(group.id), assistant_id: None }
    }

    fn of_assistant(id: Uuid, name: String) -> Layer {
        Layer { key: assistant_layer(id), name, group_id: None, assistant_id: Some(id) }
    }

    fn path(&self, global_path: &str) -> String {
        if self.group_id.is_none() {
            return global_path.to_string();
        }

        let (directory, file) = global_path.rsplit_once('/').map(|(directory, file)| (format!("{directory}/"), file)).unwrap_or((String::new(), global_path));

        match file.rsplit_once('.') {
            Some((stem, extension)) => format!("{directory}{stem}.{}.{extension}", self.name),
            None => format!("{directory}{file}.{}", self.name),
        }
    }
}

pub struct LayerSummary {
    pub key: String,
    pub name: String,
    pub edited_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub struct LayerPage {
    pub key: String,
    pub name: String,
    pub text: String,
    pub edited_by: Option<String>,
    pub edited_at: Option<chrono::DateTime<chrono::Utc>>,
}

async fn source(state: &AppState) -> ApiResult<Option<SourceRow>> {
    Ok(sqlx::query_as::<_, SourceRow>("select forge_id, repository, path from instruction_source").fetch_optional(&state.pool).await?)
}

async fn latest(state: &AppState, layer: &str) -> ApiResult<Option<VersionRow>> {
    Ok(sqlx::query_as::<_, VersionRow>("select id, text, created_at from instruction_versions where layer = $1 order by seq desc limit 1").bind(layer).fetch_optional(&state.pool).await?)
}

fn copied_version(entry: &InstructionEntry) -> VersionRow {
    VersionRow { id: revision_of([entry]), text: entry.text.clone(), created_at: entry.edited_at }
}

pub async fn current(state: &AppState, owner: Uuid, layer: &str) -> ApiResult<Option<VersionRow>> {
    match artefacts_live::copy_in_use(state, owner).await? {
        Some(copy) => Ok(copy.entry(layer).map(copied_version)),
        None => latest(state, layer).await,
    }
}

pub async fn extensions_of(state: &AppState, owner: Uuid) -> ApiResult<Extensions> {
    let stored = sqlx::query_as::<_, (bool, bool, bool)>("select generated_ui, rich_markdown, mycelium_tools from user_settings where owner = $1").bind(owner).fetch_optional(&state.pool).await?;
    let (generated_ui, rich_markdown, mycelium_tools) = stored.unwrap_or((true, true, true));

    Ok(Extensions { generated_ui, rich_markdown, mycelium_tools })
}

pub async fn current_revision(state: &AppState, owner: Uuid) -> ApiResult<Option<String>> {
    if let Some(copy) = artefacts_live::copy_in_use(state, owner).await? {
        return Ok(Some(revision_of(&copy.entries)));
    }

    Ok(sqlx::query_scalar::<_, String>("select id from instruction_versions order by seq desc limit 1").fetch_optional(&state.pool).await?)
}

pub async fn on_older_revision(state: &AppState, conversation_id: Uuid) -> ApiResult<bool> {
    let conversation = sqlx::query_as::<_, (Uuid, Option<String>)>("select owner, instructions_revision from conversations where id = $1").bind(conversation_id).fetch_optional(&state.pool).await?;
    let Some((owner, held)) = conversation else {
        return Ok(false);
    };
    let Some(current) = current_revision(state, owner).await? else {
        return Ok(false);
    };

    Ok(held.as_deref() != Some(current.as_str()))
}

async fn layers_of(state: &AppState, user: &AuthUser) -> ApiResult<Vec<Layer>> {
    let groups = sqlx::query_as::<_, GroupRow>("select id, name, created_at, always_open, icon, builtin_key from groups where owner = $1 order by lower(name), id").bind(user.id).fetch_all(&state.pool).await?;
    let mut layers = vec![Layer::global()];
    layers.extend(groups.into_iter().map(Layer::of_group));

    Ok(layers)
}

pub async fn find_layer(state: &AppState, user: &AuthUser, key: &str) -> ApiResult<Layer> {
    if key == GLOBAL {
        return Ok(Layer::global());
    }

    if let Some(assistant_id) = key.strip_prefix(ASSISTANT_PREFIX) {
        let id = assistant_id.parse::<Uuid>().map_err(|_| ApiError::not_found("That instructions layer"))?;
        let assistant = assistants::find_owned(state, id, user.id).await?;

        return Ok(Layer::of_assistant(id, assistant.name));
    }

    let id = key.parse::<Uuid>().map_err(|_| ApiError::not_found("That instructions layer"))?;

    Ok(Layer::of_group(groups::find_owned(state, id, user.id).await?))
}

pub async fn pages_of(state: &AppState, user: &AuthUser) -> ApiResult<Vec<LayerSummary>> {
    let assistants = sqlx::query_as::<_, (Uuid, String)>("select id, name from assistants where owner = $1 and archived_at is null order by lower(name), id").bind(user.id).fetch_all(&state.pool).await?;
    let layers: Vec<Layer> = layers_of(state, user).await?.into_iter().chain(assistants.into_iter().map(|(id, name)| Layer::of_assistant(id, name))).collect();
    let keys: Vec<String> = layers.iter().map(|layer| layer.key.clone()).collect();
    let edited: HashMap<String, chrono::DateTime<chrono::Utc>> = match artefacts_live::copy_in_use(state, user.id).await? {
        Some(copy) => keys.into_iter().filter_map(|key| copy.entry(&key).map(|entry| entry.edited_at).map(|edited_at| (key, edited_at))).collect(),
        None => sqlx::query_as::<_, (String, chrono::DateTime<chrono::Utc>)>("select layer, max(created_at) from instruction_versions where layer = any($1) group by layer").bind(keys).fetch_all(&state.pool).await?.into_iter().collect(),
    };

    Ok(layers.into_iter().map(|layer| LayerSummary { edited_at: edited.get(&layer.key).copied(), key: layer.key, name: layer.name }).collect())
}

pub async fn page_of(state: &AppState, user: &AuthUser, key: &str) -> ApiResult<LayerPage> {
    let layer = find_layer(state, user, key).await?;
    let version = current(state, user.id, &layer.key).await?;
    let edited_by = sqlx::query_scalar::<_, String>("select u.name from instruction_versions v join users u on u.id = v.author where v.id = $1").bind(version.as_ref().map(|version| version.id.as_str())).fetch_optional(&state.pool).await?;
    let edited_at = version.as_ref().map(|version| version.created_at);
    let text = match layer.assistant_id {
        Some(assistant_id) => assistants::instructions_of(state, assistant_id).await?,
        None => version.map(|version| version.text).unwrap_or_default(),
    };

    Ok(LayerPage { key: layer.key, name: layer.name, text, edited_by, edited_at })
}

pub async fn save_page(state: &AppState, user: &AuthUser, key: &str, base: &str, text: &str) -> ApiResult<()> {
    crate::artefacts_export::refuse_if_moved(state, user.id).await?;
    let layer = find_layer(state, user, key).await?;

    if let Some(assistant_id) = layer.assistant_id {
        record_assistant_version(state, assistant_id, &assistants::instructions_of(state, assistant_id).await?).await?;
    }

    apply(state, user, &layer, base, &text_without_nul(text)).await
}

async fn describe(state: &AppState, user: &AuthUser) -> ApiResult<Instructions> {
    let source = source(state).await?;
    let copy = artefacts_live::copy_in_use(state, user.id).await?;
    let mut layers = Vec::new();

    for layer in layers_of(state, user).await? {
        let version = current(state, user.id, &layer.key).await?;
        let artefacts_url = copy.as_ref().and_then(|copy| copy.entry(&layer.key).map(|entry| format!("{}/pages/{}", copy.origin, entry.id)));

        layers.push(InstructionLayer {
            artefacts_url,
            path: source.as_ref().map(|source| layer.path(&source.path)),
            text: version.as_ref().map(|version| version.text.clone()).unwrap_or_default(),
            version: version.map(|version| InstructionVersion { id: version.id, created_at: version.created_at }),
            layer: layer.key,
            name: layer.name,
        });
    }

    Ok(Instructions {
        source: source.map(|source| InstructionSource { forge_id: source.forge_id, repository: source.repository, path: source.path }),
        revision: current_revision(state, user.id).await?,
        follows_artefacts: copy.is_some(),
        received_at: copy.and_then(|copy| copy.received_at),
        layers,
    })
}

async fn forge_for(state: &AppState, owner: Uuid, source: &SourceRow) -> ApiResult<ForgeApi> {
    let forge = forges::find_owned(state, source.forge_id, owner).await?;

    Ok(ForgeApi::from_row(&forge)?.cached(&state.forge_cache))
}

async fn record(state: &AppState, owner: Uuid, layer: &Layer, text: &str, forge_commit: Option<String>) -> ApiResult<()> {
    let previous = latest(state, &layer.key).await?.map(|version| version.id).unwrap_or_default();
    let id = forge_commit.unwrap_or_else(|| {
        let digest = Sha256::digest(format!("{}\0{previous}\0{text}\0{}", layer.key, chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()).as_bytes());

        digest.iter().take(20).map(|byte| format!("{byte:02x}")).collect()
    });

    sqlx::query("insert into instruction_versions (id, layer, group_id, text, author) values ($1, $2, $3, $4, $5) on conflict (id) do nothing")
        .bind(id)
        .bind(&layer.key)
        .bind(layer.group_id)
        .bind(text)
        .bind(owner)
        .execute(&state.pool)
        .await?;
    instruction_proposals::republish_layer(state, &layer.key).await?;
    knowledge::announce_instructions(state, owner, &layer.key);

    Ok(())
}

pub async fn push_to(state: &AppState, node_id: Uuid, take_over: bool) -> ApiResult<()> {
    let owner = sqlx::query_scalar::<_, Uuid>("select created_by from nodes where id = $1").bind(node_id).fetch_optional(&state.pool).await?;
    let Some(owner) = owner else {
        return Ok(());
    };
    let Some(revision) = current_revision(state, owner).await? else {
        return Ok(());
    };
    let global = current(state, owner, GLOBAL).await?.map(|version| version.text);

    state.hub.send(node_id, ControlToNode::Instructions { revision, global, take_over });

    Ok(())
}

pub async fn take_over(State(state): State<AppState>, _user: AuthUser, Path(node_id): Path<Uuid>) -> ApiResult<StatusCode> {
    let exists = sqlx::query_scalar::<_, bool>("select exists (select 1 from nodes where id = $1 and revoked_at is null)").bind(node_id).fetch_one(&state.pool).await?;

    if !exists {
        return Err(ApiError::not_found("That node"));
    }

    if !state.hub.is_online(node_id) {
        return Err(ApiError::conflict("node_offline", "This node is offline. Start it, then let Mycelium manage its instruction files again."));
    }

    push_to(&state, node_id, true).await?;

    Ok(StatusCode::ACCEPTED)
}

pub async fn push_to_every_node(state: &AppState) -> ApiResult<()> {
    let nodes = sqlx::query_scalar::<_, Uuid>("select id from nodes where revoked_at is null").fetch_all(&state.pool).await?;

    for node_id in nodes {
        push_to(state, node_id, false).await?;
        publish_node(state, node_id).await?;
    }

    Ok(())
}

pub(crate) async fn source_changed(state: &AppState, owner: Uuid) -> ApiResult<()> {
    let entries = artefacts_live::stored_entries(state, owner).await?;

    copy_changed(state, owner, &[], &entries).await
}

pub(crate) async fn copy_changed(state: &AppState, owner: Uuid, before: &[InstructionEntry], after: &[InstructionEntry]) -> ApiResult<()> {
    let changed = before.iter().filter(|entry| !after.contains(entry)).chain(after.iter().filter(|entry| !before.contains(entry)));
    let mut keys: Vec<String> = changed.flat_map(InstructionEntry::layers).collect();

    keys.sort();
    keys.dedup();
    push_to_every_node(state).await?;

    for key in keys {
        instruction_proposals::republish_layer(state, &key).await?;
        knowledge::announce_instructions(state, owner, &key);
    }

    Ok(())
}

pub async fn went_back(state: &AppState, owner: Uuid) -> ApiResult<()> {
    if current_revision(state, owner).await?.is_none() {
        let nodes = sqlx::query_scalar::<_, Uuid>("select id from nodes where created_by = $1 and revoked_at is null").bind(owner).fetch_all(&state.pool).await?;

        for node_id in nodes {
            state.hub.send(node_id, ControlToNode::Instructions { revision: instruction_proposals::NO_REVISION.to_string(), global: Some(String::new()), take_over: false });
        }
    }

    source_changed(state, owner).await
}

pub async fn reload_assistant(state: &AppState, assistant_id: Uuid) -> ApiResult<()> {
    sqlx::query("update conversations set instructions_revision = null where assistant_id = $1").bind(assistant_id).execute(&state.pool).await?;

    Ok(())
}

async fn conversation_layers(state: &AppState, conversation_id: Uuid, with_global: bool) -> ApiResult<Vec<String>> {
    let owner = sqlx::query_scalar::<_, Uuid>("select owner from conversations where id = $1").bind(conversation_id).fetch_one(&state.pool).await?;
    let global = match with_global {
        true => current(state, owner, GLOBAL).await?.map(|version| version.text),
        false => None,
    };
    let group = crate::group_connections::group_of(state, conversation_id).await?.map(|group_id| group_id.to_string());
    let group_text = match &group {
        Some(key) => current(state, owner, key).await?.map(|version| version.text),
        None => None,
    };
    let assistant = sqlx::query_as::<_, (Uuid, Option<String>)>("select a.id, a.instructions_layer from conversations c join assistants a on a.id = c.assistant_id where c.id = $1").bind(conversation_id).fetch_optional(&state.pool).await?;
    let assistant_key = assistant.map(|(id, layer)| layer.unwrap_or_else(|| assistant_layer(id))).filter(|key| key != GLOBAL && Some(key) != group.as_ref());
    let assistant_id = assistant_key.as_deref().and_then(|key| key.strip_prefix(ASSISTANT_PREFIX)).and_then(|id| id.parse::<Uuid>().ok());
    let assistant_text = match (&assistant_key, assistant_id) {
        (_, Some(id)) => Some(assistants::instructions_of(state, id).await?),
        (Some(key), None) => current(state, owner, key).await?.map(|version| version.text),
        (None, None) => None,
    };

    Ok(global.into_iter().chain(group_text).chain(assistant_text).filter(|text| !text.trim().is_empty()).collect())
}

const TEACH_ME_INSTRUCTIONS: &str = "Teach me mode is on for this conversation. The person wants to learn, not to receive finished code. Answer with hints, explanations and questions that lead them to the solution, and show at most a short fragment where it clarifies a point. Do not edit, create or delete files, and do not run commands that change anything. If they ask you to just do it, offer to explain the approach first and tell them they can switch Teach me off. When they show they have understood something, call note_learned once with a sentence naming it.";

pub async fn teach_me_layer(state: &AppState, conversation_id: Uuid) -> ApiResult<Option<String>> {
    let on = sqlx::query_scalar::<_, bool>("select teach_me from conversations where id = $1").bind(conversation_id).fetch_optional(&state.pool).await?.unwrap_or(false);

    Ok(on.then(|| TEACH_ME_INSTRUCTIONS.to_string()))
}

pub async fn system_layer(state: &AppState, conversation_id: Uuid) -> ApiResult<Option<String>> {
    let system = sqlx::query_scalar::<_, Option<String>>("select chat_system from conversations where id = $1").bind(conversation_id).fetch_optional(&state.pool).await?;

    Ok(system.flatten())
}

pub async fn session_layer(state: &AppState, conversation_id: Uuid) -> ApiResult<Option<String>> {
    let owner = sqlx::query_scalar::<_, Uuid>("select owner from conversations where id = $1").bind(conversation_id).fetch_one(&state.pool).await?;
    let revision = current_revision(state, owner).await?;

    sqlx::query("update conversations set instructions_revision = $2 where id = $1").bind(conversation_id).bind(revision).execute(&state.pool).await?;

    let extensions = extensions_of(state, owner).await?;
    let teach_me = teach_me_layer(state, conversation_id).await?;
    let system = system_layer(state, conversation_id).await?;
    let layers: Vec<String> = conversation_layers(state, conversation_id, false)
        .await?
        .into_iter()
        .chain(extensions.generated_ui.then(generated_ui_instructions))
        .chain(extensions.rich_markdown.then(|| RICH_MARKDOWN_INSTRUCTIONS.to_string()))
        .chain(extensions.mycelium_tools.then(tools_instructions))
        .chain(teach_me)
        .chain(system)
        .collect();

    Ok((!layers.is_empty()).then(|| layers.join("\n\n")))
}

pub async fn assistant_chat_layers(state: &AppState, conversation_id: Uuid) -> ApiResult<Option<String>> {
    let assistant_id = sqlx::query_scalar::<_, Option<Uuid>>("select assistant_id from conversations where id = $1").bind(conversation_id).fetch_optional(&state.pool).await?.flatten();

    if assistant_id.is_none() {
        return Ok(None);
    }

    let layers = conversation_layers(state, conversation_id, true).await?;

    Ok((!layers.is_empty()).then(|| layers.join("\n\n")))
}

pub async fn get(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Instructions>> {
    Ok(Json(describe(&state, &user).await?))
}

pub async fn record_assistant_version(state: &AppState, assistant_id: Uuid, text: &str) -> ApiResult<()> {
    let key = assistant_layer(assistant_id);
    let unchanged = latest(state, &key).await?.is_some_and(|version| version.text == text);

    if unchanged {
        return Ok(());
    }

    let owner = sqlx::query_scalar::<_, Uuid>("select owner from assistants where id = $1").bind(assistant_id).fetch_one(&state.pool).await?;

    record(state, owner, &Layer::of_assistant(assistant_id, String::new()), text, None).await
}

pub fn rebase(base: &str, current: &str, edited: &str) -> Option<String> {
    if current == base {
        return Some(edited.to_string());
    }

    diffy::merge(base, current, edited).ok()
}

pub fn overlap(base: &str, current: &str, edited: &str) -> Option<String> {
    diffy::MergeOptions::new().set_conflict_style(diffy::ConflictStyle::Merge).merge(base, current, edited).err()
}

fn overlapping_edit(layer: &Layer) -> ApiError {
    ApiError::conflict("instructions_overlap", format!("A newer change to the {} instructions edits the same lines as this one. Ask the agent to propose it again on the current text.", layer.name))
}

pub async fn apply(state: &AppState, user: &AuthUser, layer: &Layer, base: &str, text: &str) -> ApiResult<()> {
    crate::artefacts_export::refuse_if_moved(state, user.id).await?;
    let current = latest(state, &layer.key).await?.map(|version| version.text).unwrap_or_default();

    if let Some(assistant_id) = layer.assistant_id {
        let merged = rebase(base, &current, text).ok_or_else(|| overlapping_edit(layer))?;
        assistants::store_file(state, assistant_id, INSTRUCTIONS_PATH, merged.as_bytes()).await?;
        assistants::publish(state, user.id, assistant_id).await?;
        crate::assistant_backup::trigger(state, user.id, assistant_id);

        return Ok(());
    }

    if layer.key == GLOBAL {
        user.require_operator(state)?;
    }

    let Some(source) = source(state).await? else {
        let merged = rebase(base, &current, text).ok_or_else(|| overlapping_edit(layer))?;

        if merged != current {
            record(state, user.id, layer, &merged, None).await?;
            push_to_every_node(state).await?;
        }

        return Ok(());
    };

    let api = forge_for(state, user.id, &source).await?;
    let path = layer.path(&source.path);
    let message = format!("docs: update {path}");
    let mut last_refusal = None;

    for _ in 0..WRITE_ATTEMPTS {
        let existing = api.file(&state.http, &source.repository, &path).await.map_err(|error| error.into_api(api.kind, &api.base_url))?;
        let upstream = existing.as_ref().map_or(current.as_str(), |file| file.text.as_str());

        if let Some(file) = &existing
            && file.text != current
        {
            record(state, user.id, layer, &file.text, Some(file.commit.clone())).await?;
        }

        let merged = rebase(base, upstream, text).ok_or_else(|| overlapping_edit(layer))?;

        if existing.is_some() && merged == upstream {
            push_to_every_node(state).await?;

            return Ok(());
        }

        let commit_read = existing.as_ref().map(|file| file.commit.clone());

        if let Some((refused_at, refusal)) = last_refusal.take()
            && refused_at == commit_read
        {
            return Err(forges::ForgeError::into_api(refusal, api.kind, &api.base_url));
        }

        match api.write_file(&state.http, &source.repository, &path, &merged, &message, existing.as_ref()).await {
            Ok(commit) => {
                record(state, user.id, layer, &merged, Some(commit)).await?;
                push_to_every_node(state).await?;

                return Ok(());
            }
            Err(refusal @ forges::ForgeError::WriteRefused(..)) => last_refusal = Some((commit_read, refusal)),
            Err(error) => return Err(error.into_api(api.kind, &api.base_url)),
        }
    }

    Err(ApiError::conflict("instructions_busy", format!("The {} instructions kept changing while Mycelium saved this edit. Nothing was lost: approve it again in a moment.", layer.name)))
}

pub async fn save(State(state): State<AppState>, user: AuthUser, Path(key): Path<String>, Json(request): Json<SaveInstructionsRequest>) -> ApiResult<Json<InstructionLayer>> {
    let layer = find_layer(&state, &user, &key).await?;
    let base = latest(&state, &layer.key).await?.map(|version| version.text).unwrap_or_default();

    apply(&state, &user, &layer, &base, &request.text).await?;

    layer_of(&state, &user, layer).await
}

pub async fn layer(State(state): State<AppState>, user: AuthUser, Path(key): Path<String>) -> ApiResult<Json<InstructionLayer>> {
    let layer = find_layer(&state, &user, &key).await?;

    layer_of(&state, &user, layer).await
}

async fn layer_of(state: &AppState, user: &AuthUser, layer: Layer) -> ApiResult<Json<InstructionLayer>> {
    let described = describe(state, user).await?;

    described.layers.into_iter().find(|candidate| candidate.layer == layer.key).map(Json).ok_or_else(|| ApiError::not_found("That instructions layer"))
}

pub async fn pull(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Instructions>> {
    crate::artefacts_export::refuse_if_moved(&state, user.id).await?;
    let Some(source) = source(&state).await? else {
        return Err(ApiError::conflict("no_source", "Connect a repository for the instructions before pulling."));
    };
    let api = forge_for(&state, user.id, &source).await?;

    for layer in layers_of(&state, &user).await? {
        let file = api.file(&state.http, &source.repository, &layer.path(&source.path)).await.map_err(|error| error.into_api(api.kind, &api.base_url))?;
        let Some(file) = file else {
            continue;
        };
        let current = latest(&state, &layer.key).await?;

        if current.is_none_or(|current| current.text != file.text) {
            record(&state, user.id, &layer, &file.text, Some(file.commit)).await?;
        }
    }

    push_to_every_node(&state).await?;

    Ok(Json(describe(&state, &user).await?))
}

pub async fn set_source(State(state): State<AppState>, user: AuthUser, Json(request): Json<SetInstructionSourceRequest>) -> ApiResult<Json<Instructions>> {
    user.require_operator(&state)?;
    crate::artefacts_export::refuse_if_moved(&state, user.id).await?;

    let repository = request.repository.trim();
    let path = request.path.as_deref().map(str::trim).filter(|path| !path.is_empty()).unwrap_or(DEFAULT_PATH);

    if !valid_repository(repository) {
        return Err(ApiError::bad_request("repository_invalid", "Enter the repository as owner/name, for example acme-org/agents-md."));
    }

    if path.starts_with('/') || path.ends_with('/') || path.split('/').any(|segment| segment.is_empty() || segment == "." || segment == "..") {
        return Err(ApiError::bad_request("path_invalid", "Enter the path of the file in the repository, for example AGENTS.md."));
    }

    forges::find_owned(&state, request.forge_id, user.id).await?;

    sqlx::query(
        "insert into instruction_source (forge_id, repository, path) values ($1, $2, $3)
         on conflict (singleton) do update set forge_id = excluded.forge_id, repository = excluded.repository, path = excluded.path",
    )
    .bind(request.forge_id)
    .bind(repository)
    .bind(path)
    .execute(&state.pool)
    .await?;

    Ok(Json(describe(&state, &user).await?))
}

pub async fn clear_source(State(state): State<AppState>, user: AuthUser) -> ApiResult<StatusCode> {
    user.require_operator(&state)?;

    sqlx::query("delete from instruction_source").execute(&state.pool).await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn get_extensions(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Extensions>> {
    Ok(Json(extensions_of(&state, user.id).await?))
}

pub async fn save_extensions(State(state): State<AppState>, user: AuthUser, Json(request): Json<Extensions>) -> ApiResult<Json<Extensions>> {
    sqlx::query("insert into user_settings (owner, generated_ui, rich_markdown, mycelium_tools) values ($1, $2, $3, $4)
         on conflict (owner) do update set generated_ui = excluded.generated_ui, rich_markdown = excluded.rich_markdown, mycelium_tools = excluded.mycelium_tools",
    )
    .bind(user.id)
    .bind(request.generated_ui)
    .bind(request.rich_markdown)
    .bind(request.mycelium_tools).execute(&state.pool).await?;

    Ok(Json(request))
}
