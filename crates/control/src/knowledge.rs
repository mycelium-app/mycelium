use crate::artifacts;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::groups;
use crate::instruction_proposals;
use crate::instructions;
use crate::knowledge_access::{ROLE_PAGE, Reader, VISIBLE, reader_of};
use crate::mcp::call::model_class_of;
use crate::memories::{Asker, group_of_chat, reading, usable_banks};
use crate::state::AppState;
use crate::store::{parse_enum, text_without_nul};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use mycelium_proto::api::{
    CreateKnowledgeCollectionRequest, CreateKnowledgePageRequest, DeclineInstructionProposalRequest, InstructionProposal, KnowledgeCollection, KnowledgeCollectionKind, KnowledgePage, KnowledgePageSummary, KnowledgeSearchKind, KnowledgeSearchQuery,
    KnowledgeSearchResult, KnowledgeSearchResults, PatchKnowledgeCollectionRequest, PatchKnowledgePageRequest,
};
use mycelium_proto::stream::StreamMessage;
use sqlx::PgConnection;
use uuid::Uuid;

const INSTRUCTIONS_COLLECTION: &str = "instructions";
const INSTRUCTIONS_PREFIX: &str = "instructions:";
const MOST_NAME_CHARACTERS: usize = 200;
const MOST_TITLE_CHARACTERS: usize = 300;
const MOST_BODY_CHARACTERS: usize = 1_000_000;
const MOST_RESULTS: i64 = 100;
const SNIPPET_OPTIONS: &str = "StartSel=\u{E000}, StopSel=\u{E001}, MaxWords=32, MinWords=16";
const PERSON: &str = "You";

#[derive(sqlx::FromRow)]
struct CollectionRow {
    id: Uuid,
    name: String,
    restricted: bool,
    group_ids: Vec<Uuid>,
    position: i32,
}

#[derive(sqlx::FromRow)]
struct SummaryRow {
    id: Uuid,
    collection_id: Uuid,
    parent_id: Option<Uuid>,
    title: String,
    position: i32,
    edited_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct PageRow {
    id: Uuid,
    collection_id: Uuid,
    parent_id: Option<Uuid>,
    title: String,
    body: String,
    edited_by: String,
    edited_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct HitRow {
    kind: String,
    id: Uuid,
    title: String,
    collection_id: Option<Uuid>,
    collection_name: Option<String>,
    path: Vec<String>,
    snippet: String,
    edited_at: DateTime<Utc>,
}

impl CollectionRow {
    fn to_proto(self, pages: &[SummaryRow]) -> KnowledgeCollection {
        let pages = pages
            .iter()
            .filter(|page| page.collection_id == self.id)
            .map(|page| KnowledgePageSummary { id: page.id.to_string(), parent_id: page.parent_id, title: page.title.clone(), position: page.position, edited_at: Some(page.edited_at) })
            .collect();

        KnowledgeCollection { id: self.id.to_string(), name: self.name, kind: KnowledgeCollectionKind::Pages, restricted: self.restricted, group_ids: self.group_ids, position: self.position, pages }
    }
}

impl PageRow {
    fn to_proto(self) -> KnowledgePage {
        KnowledgePage { id: self.id.to_string(), collection_id: self.collection_id.to_string(), parent_id: self.parent_id, title: self.title, body: self.body, edited_by: Some(self.edited_by), edited_at: Some(self.edited_at), proposals: Vec::new() }
    }
}

impl HitRow {
    fn to_proto(self) -> ApiResult<KnowledgeSearchResult> {
        Ok(KnowledgeSearchResult { kind: parse_enum(&self.kind)?, id: self.id, title: self.title, collection_id: self.collection_id, collection_name: self.collection_name, path: self.path, snippet_html: snippet_html(&self.snippet), edited_at: self.edited_at })
    }
}

fn snippet_html(snippet: &str) -> String {
    let words = snippet.split_whitespace().collect::<Vec<&str>>().join(" ");
    let escaped = words.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;");

    escaped.replace('\u{E000}', "<mark>").replace('\u{E001}', "</mark>")
}

async fn token_conversation(state: &AppState, user: &AuthUser) -> ApiResult<Option<Uuid>> {
    let conversation = sqlx::query_scalar::<_, Option<Uuid>>("select conversation_id from client_tokens where id = $1").bind(user.session).fetch_optional(&state.pool).await?;

    Ok(conversation.flatten())
}

async fn reader_for(state: &AppState, user: &AuthUser) -> ApiResult<Reader> {
    match token_conversation(state, user).await? {
        Some(conversation_id) => reader_of(state, conversation_id).await,
        None => Ok(Reader { sees_all: true, group_id: None }),
    }
}

async fn author_of(state: &AppState, user: &AuthUser) -> ApiResult<String> {
    let Some(conversation_id) = token_conversation(state, user).await? else {
        return Ok(user.name.clone());
    };

    Ok(sqlx::query_scalar::<_, String>("select title from conversations where id = $1").bind(conversation_id).fetch_one(&state.pool).await?)
}

fn shown_to(user: &AuthUser, page: KnowledgePage) -> Json<KnowledgePage> {
    let edited_by = page.edited_by.map(|name| if name == user.name { PERSON.to_string() } else { name });

    Json(KnowledgePage { edited_by, ..page })
}

pub fn announce(state: &AppState, owner: Uuid, collection_id: impl ToString, page_id: Option<String>) {
    state.publish(Some(owner), StreamMessage::KnowledgeChanged { collection_id: collection_id.to_string(), page_id });
}

pub fn announce_instructions(state: &AppState, owner: Uuid, layer: &str) {
    announce(state, owner, INSTRUCTIONS_COLLECTION, Some(layer.to_string()));
}

fn collection_missing() -> ApiError {
    ApiError::not_found("That collection")
}

fn page_missing() -> ApiError {
    ApiError::not_found("That page")
}

fn role_is_the_persons() -> ApiError {
    ApiError::conflict("role_needs_approval", "This page is the role of a team agent, so an agent cannot change it directly. Propose the new text with knowledge_write.")
}

fn valid_name(name: &str) -> ApiResult<String> {
    let name = text_without_nul(name.trim());

    if name.is_empty() {
        return Err(ApiError::bad_request("name_required", "Enter a name for the collection."));
    }

    if name.chars().count() > MOST_NAME_CHARACTERS {
        return Err(ApiError::bad_request("name_invalid", "Use up to 200 characters in the collection name."));
    }

    Ok(name)
}

fn valid_title(title: &str) -> ApiResult<String> {
    let title = text_without_nul(title.trim());

    if title.is_empty() {
        return Err(ApiError::bad_request("title_required", "Enter a title for the page."));
    }

    if title.chars().count() > MOST_TITLE_CHARACTERS {
        return Err(ApiError::bad_request("title_invalid", "Use up to 300 characters in the page title."));
    }

    Ok(title)
}

fn valid_body(body: &str) -> ApiResult<String> {
    if body.chars().count() > MOST_BODY_CHARACTERS {
        return Err(ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "page_too_long", "The page is longer than 1,000,000 characters. Split it into smaller pages."));
    }

    Ok(text_without_nul(body))
}

fn placed(mut others: Vec<Uuid>, moved: Uuid, position: i32) -> Vec<Uuid> {
    let index = usize::try_from(position).unwrap_or(0).min(others.len());
    others.insert(index, moved);

    others
}

async fn find_collection(state: &AppState, owner: Uuid, id: Uuid) -> ApiResult<KnowledgeCollection> {
    let everything = Reader { sees_all: true, group_id: None };
    let found = collections_for(state, owner, &everything).await?.into_iter().find(|collection| collection.id == id.to_string());

    found.ok_or_else(collection_missing)
}

async fn lock_collection(connection: &mut PgConnection, owner: Uuid, reader: &Reader, id: Uuid) -> ApiResult<()> {
    let found = sqlx::query_scalar::<_, Uuid>(sqlx::AssertSqlSafe(format!("select c.id from knowledge_collections c where c.owner = $1 and {VISIBLE} and c.id = $4 for update of c")))
        .bind(owner)
        .bind(reader.sees_all)
        .bind(reader.group_id)
        .bind(id)
        .fetch_optional(connection)
        .await?;

    found.map(|_| ()).ok_or_else(collection_missing)
}

pub async fn collections_for(state: &AppState, owner: Uuid, reader: &Reader) -> ApiResult<Vec<KnowledgeCollection>> {
    let rows = sqlx::query_as::<_, CollectionRow>(sqlx::AssertSqlSafe(format!(
        "select c.id, c.name, c.restricted, c.position, array(select l.group_id from knowledge_collection_groups l join groups on groups.id = l.group_id where l.collection_id = c.id order by lower(groups.name)) as group_ids
         from knowledge_collections c where c.owner = $1 and {VISIBLE} order by c.builtin_key is not null, c.position, c.created_at, c.id"
    )))
    .bind(owner)
    .bind(reader.sees_all)
    .bind(reader.group_id)
    .fetch_all(&state.pool)
    .await?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let pages = sqlx::query_as::<_, SummaryRow>("select id, collection_id, parent_id, title, position, edited_at from knowledge_pages where collection_id = any($1) order by position, created_at, id").bind(ids).fetch_all(&state.pool).await?;

    Ok(rows.into_iter().map(|row| row.to_proto(&pages)).collect())
}

async fn instructions_collection(state: &AppState, user: &AuthUser, position: usize) -> ApiResult<KnowledgeCollection> {
    let layers = instructions::pages_of(state, user).await?;
    let pages = layers.into_iter().zip(0..).map(|(layer, position)| KnowledgePageSummary { id: layer.key, parent_id: None, title: layer.name, position, edited_at: layer.edited_at }).collect();

    Ok(KnowledgeCollection { id: INSTRUCTIONS_COLLECTION.to_string(), name: "Instructions".to_string(), kind: KnowledgeCollectionKind::Instructions, restricted: false, group_ids: Vec::new(), position: position as i32, pages })
}

pub async fn list_collections(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<KnowledgeCollection>>> {
    let reader = reader_for(&state, &user).await?;
    let mut collections = collections_for(&state, user.id, &reader).await?;
    let instructions = instructions_collection(&state, &user, collections.len()).await?;
    collections.push(instructions);

    Ok(Json(collections))
}

pub async fn create_collection(State(state): State<AppState>, user: AuthUser, Json(request): Json<CreateKnowledgeCollectionRequest>) -> ApiResult<(StatusCode, Json<KnowledgeCollection>)> {
    user.require_full_access()?;

    let name = valid_name(&request.name)?;
    let id = sqlx::query_scalar::<_, Uuid>("insert into knowledge_collections (owner, name, position) values ($1, $2, (select coalesce(max(position) + 1, 0) from knowledge_collections where owner = $1 and builtin_key is null)) returning id")
        .bind(user.id)
        .bind(name)
        .fetch_one(&state.pool)
        .await?;
    let collection = find_collection(&state, user.id, id).await?;
    announce(&state, user.id, id, None);

    Ok((StatusCode::CREATED, Json(collection)))
}

pub async fn patch_collection(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<PatchKnowledgeCollectionRequest>) -> ApiResult<Json<KnowledgeCollection>> {
    user.require_full_access()?;

    let name = request.name.as_deref().map(valid_name).transpose()?;

    for group_id in request.group_ids.iter().flatten() {
        groups::find_owned(&state, *group_id, user.id).await?;
    }

    let mut tx = state.pool.begin().await?;
    lock_collection(&mut tx, user.id, &Reader { sees_all: true, group_id: None }, id).await?;
    sqlx::query("update knowledge_collections set name = coalesce($2, name), restricted = coalesce($3, restricted) where id = $1").bind(id).bind(name).bind(request.restricted).execute(&mut *tx).await?;

    if let Some(group_ids) = &request.group_ids {
        sqlx::query("delete from knowledge_collection_groups where collection_id = $1").bind(id).execute(&mut *tx).await?;
        sqlx::query("insert into knowledge_collection_groups (collection_id, group_id) select distinct $1, wanted from unnest($2::uuid[]) as wanted").bind(id).bind(group_ids).execute(&mut *tx).await?;
    }

    if let Some(position) = request.position {
        let others = sqlx::query_scalar::<_, Uuid>("select id from knowledge_collections where owner = $1 and id <> $2 order by builtin_key is not null, position, created_at, id").bind(user.id).bind(id).fetch_all(&mut *tx).await?;
        sqlx::query("update knowledge_collections c set position = wanted.place - 1 from unnest($1::uuid[]) with ordinality as wanted(id, place) where c.id = wanted.id").bind(placed(others, id, position)).execute(&mut *tx).await?;
    }

    tx.commit().await?;

    let collection = find_collection(&state, user.id, id).await?;
    announce(&state, user.id, id, None);

    Ok(Json(collection))
}

pub async fn delete_collection(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    user.require_full_access()?;

    let built_in = sqlx::query_scalar::<_, bool>("select builtin_key is not null from knowledge_collections where id = $1 and owner = $2").bind(id).bind(user.id).fetch_optional(&state.pool).await?;

    if built_in.ok_or_else(collection_missing)? {
        return Err(ApiError::conflict("collection_built_in", "This collection holds the roles of your team agents, so it cannot be deleted."));
    }

    sqlx::query("delete from knowledge_collections where id = $1").bind(id).execute(&state.pool).await?;

    announce(&state, user.id, id, None);

    Ok(StatusCode::NO_CONTENT)
}

pub async fn read_for(state: &AppState, owner: Uuid, reader: &Reader, id: Uuid) -> ApiResult<KnowledgePage> {
    let row = sqlx::query_as::<_, PageRow>(sqlx::AssertSqlSafe(format!(
        "select p.id, p.collection_id, p.parent_id, p.title, p.body, p.edited_by, p.edited_at
         from knowledge_pages p join knowledge_collections c on c.id = p.collection_id where c.owner = $1 and {VISIBLE} and p.id = $4"
    )))
    .bind(owner)
    .bind(reader.sees_all)
    .bind(reader.group_id)
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;

    row.map(PageRow::to_proto).ok_or_else(page_missing)
}

async fn check_parent(connection: &mut PgConnection, collection_id: Uuid, parent_id: Uuid, page_id: Option<Uuid>) -> ApiResult<()> {
    let line = sqlx::query_scalar::<_, Uuid>(
        "with recursive line as (
             select id, parent_id from knowledge_pages where id = $1 and collection_id = $2
             union
             select p.id, p.parent_id from knowledge_pages p join line on p.id = line.parent_id)
         select id from line",
    )
    .bind(parent_id)
    .bind(collection_id)
    .fetch_all(connection)
    .await?;

    if line.is_empty() {
        return Err(ApiError::bad_request("parent_invalid", "Choose a parent page in the same collection."));
    }

    if page_id.is_some_and(|page_id| line.contains(&page_id)) {
        return Err(ApiError::bad_request("parent_invalid", "A page cannot go under itself or a page below it. Choose another parent."));
    }

    Ok(())
}

pub async fn create_for(state: &AppState, owner: Uuid, reader: &Reader, edited_by: &str, request: CreateKnowledgePageRequest) -> ApiResult<KnowledgePage> {
    let title = valid_title(&request.title)?;
    let body = valid_body(request.body.as_deref().unwrap_or_default())?;
    let mut tx = state.pool.begin().await?;
    lock_collection(&mut tx, owner, reader, request.collection_id).await?;

    if let Some(parent_id) = request.parent_id {
        check_parent(&mut tx, request.collection_id, parent_id, None).await?;
    }

    let id = sqlx::query_scalar::<_, Uuid>(
        "insert into knowledge_pages (collection_id, parent_id, title, body, edited_by, position)
         values ($1, $2, $3, $4, $5, (select coalesce(max(position) + 1, 0) from knowledge_pages where collection_id = $1 and parent_id is not distinct from $2)) returning id",
    )
    .bind(request.collection_id)
    .bind(request.parent_id)
    .bind(title)
    .bind(body)
    .bind(edited_by)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    announce(state, owner, request.collection_id, Some(id.to_string()));

    read_for(state, owner, reader, id).await
}

pub async fn update_for(state: &AppState, owner: Uuid, reader: &Reader, edited_by: &str, id: Uuid, request: PatchKnowledgePageRequest) -> ApiResult<KnowledgePage> {
    let title = request.title.as_deref().map(valid_title).transpose()?;
    let body = request.body.as_deref().map(valid_body).transpose()?;
    let found = read_for(state, owner, reader, id).await?;
    let collection_id = found.collection_id.parse::<Uuid>().map_err(ApiError::internal)?;
    let mut tx = state.pool.begin().await?;
    lock_collection(&mut tx, owner, reader, collection_id).await?;

    let current = sqlx::query_as::<_, (Option<Uuid>, DateTime<Utc>)>("select parent_id, edited_at from knowledge_pages where id = $1 for update").bind(id).fetch_optional(&mut *tx).await?;
    let (current_parent, edited_at) = current.ok_or_else(page_missing)?;

    if request.base_edited_at.is_some_and(|base| base < edited_at) {
        return Err(ApiError::conflict("edited_elsewhere", "This page was changed after you opened it. Open it again to see the newer text, then make your change."));
    }

    if title.is_some() || body.is_some() {
        sqlx::query("update knowledge_pages set title = coalesce($2, title), body = coalesce($3, body), edited_by = $4, edited_at = greatest(clock_timestamp(), edited_at + interval '1 microsecond') where id = $1")
            .bind(id)
            .bind(title)
            .bind(body)
            .bind(edited_by)
            .execute(&mut *tx)
            .await?;
    }

    let parent = request.parent_id.unwrap_or(current_parent);
    let changes_parent = parent != current_parent;

    if let Some(parent_id) = parent.filter(|_| changes_parent) {
        check_parent(&mut tx, collection_id, parent_id, Some(id)).await?;
    }

    if changes_parent || request.position.is_some() {
        let siblings = sqlx::query_scalar::<_, Uuid>("select id from knowledge_pages where collection_id = $1 and parent_id is not distinct from $2 and id <> $3 order by position, created_at, id")
            .bind(collection_id)
            .bind(parent)
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
        sqlx::query("update knowledge_pages set parent_id = $2 where id = $1").bind(id).bind(parent).execute(&mut *tx).await?;
        sqlx::query("update knowledge_pages p set position = wanted.place - 1 from unnest($1::uuid[]) with ordinality as wanted(id, place) where p.id = wanted.id and p.position <> wanted.place - 1")
            .bind(placed(siblings, id, request.position.unwrap_or(i32::MAX)))
            .execute(&mut *tx)
            .await?;
    }

    tx.commit().await?;
    announce(state, owner, collection_id, Some(id.to_string()));
    instruction_proposals::republish_layer(state, &instruction_proposals::page_layer(id)).await?;

    read_for(state, owner, reader, id).await
}

pub async fn is_role(state: &AppState, id: Uuid) -> ApiResult<bool> {
    let is_role = sqlx::query_scalar::<_, bool>(sqlx::AssertSqlSafe(format!("select exists (select 1 from knowledge_pages p where p.id = $1 and {ROLE_PAGE})"))).bind(id).fetch_one(&state.pool).await?;

    Ok(is_role)
}

pub async fn apply_proposal(state: &AppState, user: &AuthUser, id: Uuid, base: &str, text: &str) -> ApiResult<()> {
    let everything = Reader { sees_all: true, group_id: None };
    let page = read_for(state, user.id, &everything, id).await?;
    let merged = instructions::rebase(base, &page.body, text)
        .ok_or_else(|| ApiError::conflict("instructions_overlap", format!("A newer change to {} edits the same lines as this one. Ask the agent to propose it again on the current text.", page.title)))?;
    let request = PatchKnowledgePageRequest { body: Some(merged), base_edited_at: page.edited_at, ..Default::default() };
    update_for(state, user.id, &everything, &user.name, id, request).await?;

    Ok(())
}

async fn instructions_page(state: &AppState, user: &AuthUser, key: &str) -> ApiResult<KnowledgePage> {
    let page = instructions::page_of(state, user, key).await?;
    let proposals = instruction_proposals::waiting_on(state, user.id, &page.key, &page.text).await?;

    Ok(KnowledgePage { id: format!("{INSTRUCTIONS_PREFIX}{}", page.key), collection_id: INSTRUCTIONS_COLLECTION.to_string(), parent_id: None, title: page.name, body: page.text, edited_by: page.edited_by, edited_at: page.edited_at, proposals })
}

fn page_id(id: &str) -> ApiResult<Uuid> {
    id.parse::<Uuid>().map_err(|_| page_missing())
}

pub async fn get_page(State(state): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<KnowledgePage>> {
    if let Some(key) = id.strip_prefix(INSTRUCTIONS_PREFIX) {
        return Ok(shown_to(&user, instructions_page(&state, &user, key).await?));
    }

    let reader = reader_for(&state, &user).await?;

    Ok(shown_to(&user, read_for(&state, user.id, &reader, page_id(&id)?).await?))
}

pub async fn create_page(State(state): State<AppState>, user: AuthUser, Json(request): Json<CreateKnowledgePageRequest>) -> ApiResult<(StatusCode, Json<KnowledgePage>)> {
    let reader = reader_for(&state, &user).await?;
    let author = author_of(&state, &user).await?;
    let page = create_for(&state, user.id, &reader, &author, request).await?;

    Ok((StatusCode::CREATED, shown_to(&user, page)))
}

pub async fn patch_page(State(state): State<AppState>, user: AuthUser, Path(id): Path<String>, Json(request): Json<PatchKnowledgePageRequest>) -> ApiResult<Json<KnowledgePage>> {
    if let Some(key) = id.strip_prefix(INSTRUCTIONS_PREFIX) {
        let (Some(body), Some(base)) = (&request.body, &request.base) else {
            return Err(ApiError::bad_request("base_required", "Send the new text as body and the text it was edited from as base."));
        };

        instructions::save_page(&state, &user, key, base, body).await?;

        return Ok(shown_to(&user, instructions_page(&state, &user, key).await?));
    }

    let reader = reader_for(&state, &user).await?;
    let author = author_of(&state, &user).await?;
    let id = page_id(&id)?;

    if token_conversation(&state, &user).await?.is_some() && is_role(&state, id).await? {
        return Err(role_is_the_persons());
    }

    Ok(shown_to(&user, update_for(&state, user.id, &reader, &author, id, request).await?))
}

pub async fn delete_page(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let reader = reader_for(&state, &user).await?;
    let page = read_for(&state, user.id, &reader, id).await?;
    let (holds_team, holds_role) = sqlx::query_as::<_, (bool, bool)>(sqlx::AssertSqlSafe(format!(
        "with recursive below as (
             select id from knowledge_pages where id = $1
             union
             select p.id from knowledge_pages p join below on p.parent_id = below.id)
         select bool_or(p.builtin_key is not null), bool_or({ROLE_PAGE}) from knowledge_pages p join below on below.id = p.id"
    )))
    .bind(id)
    .fetch_one(&state.pool)
    .await?;

    if holds_team {
        return Err(ApiError::conflict("page_built_in", "The roles of your team agents are kept under this page, so it cannot be deleted. Delete a single role instead."));
    }

    if holds_role && token_conversation(&state, &user).await?.is_some() {
        return Err(role_is_the_persons());
    }

    sqlx::query("delete from knowledge_pages where id = $1").bind(id).execute(&state.pool).await?;
    announce(&state, user.id, page.collection_id, Some(page.id));

    Ok(StatusCode::NO_CONTENT)
}

async fn check_proposal(state: &AppState, user: &AuthUser, page: &str, id: Uuid) -> ApiResult<()> {
    let key = page.strip_prefix(INSTRUCTIONS_PREFIX).ok_or_else(page_missing)?;

    instruction_proposals::check_layer(state, id, user.id, key).await
}

pub async fn accept_proposal(State(state): State<AppState>, user: AuthUser, Path((page, id)): Path<(String, Uuid)>) -> ApiResult<Json<InstructionProposal>> {
    check_proposal(&state, &user, &page, id).await?;

    instruction_proposals::approve(State(state), user, Path(id)).await
}

pub async fn decline_proposal(State(state): State<AppState>, user: AuthUser, Path((page, id)): Path<(String, Uuid)>, request: Option<Json<DeclineInstructionProposalRequest>>) -> ApiResult<Json<InstructionProposal>> {
    check_proposal(&state, &user, &page, id).await?;

    instruction_proposals::decline(State(state), user, Path(id), request).await
}

pub async fn search_for(state: &AppState, owner: Uuid, reader: &Reader, chat: Option<Uuid>, query: &KnowledgeSearchQuery) -> ApiResult<KnowledgeSearchResults> {
    let text = text_without_nul(query.q.trim());

    if text.is_empty() {
        return Err(ApiError::bad_request("query_required", "Enter something to search for."));
    }

    let wants = |kind: KnowledgeSearchKind| query.kind == KnowledgeSearchKind::Everything || query.kind == kind;
    let beyond_pages = reader.sees_all && query.collection.is_none();
    let (pages, artefacts, memories) = (wants(KnowledgeSearchKind::Pages), beyond_pages && wants(KnowledgeSearchKind::Artefacts), beyond_pages && wants(KnowledgeSearchKind::Memories));

    if artefacts {
        artifacts::index_texts(state, owner).await?;
    }

    let source = if memories {
        let asker = match chat {
            Some(conversation_id) => {
                let group = group_of_chat(&state.pool, conversation_id).await?;
                let group_id = group.as_ref().map(|(group_id, _)| *group_id);
                let model_class = model_class_of(state, conversation_id).await?;
                let banks = usable_banks(&state.pool, owner, model_class, group_id).await?.into_iter().map(|(bank_id, _)| bank_id).collect();

                Asker::Chat { group, banks: Some(banks) }
            }
            None => Asker::Person,
        };

        reading(&state.pool, owner, asker).await?.source
    } else {
        "memories".to_string()
    };

    let matches = format!(
        "with hits as (
             select 'page' as kind, p.id, ts_rank(p.search, websearch_to_tsquery('english', $4)) as rank, p.edited_at
             from knowledge_pages p join knowledge_collections c on c.id = p.collection_id
             where $5 and c.owner = $1 and {VISIBLE} and ($8::uuid is null or c.id = $8) and p.search @@ websearch_to_tsquery('english', $4)
             union all
             select 'artefact', a.id, ts_rank(setweight(to_tsvector('english', a.title), 'A') || coalesce(t.search, ''), websearch_to_tsquery('english', $4)), a.updated_at
             from artifacts a left join artifact_texts t on t.artifact_id = a.id
             where $6 and a.owner = $1 and (setweight(to_tsvector('english', a.title), 'A') || coalesce(t.search, '')) @@ websearch_to_tsquery('english', $4)
             union all
             select 'memory', m.id, ts_rank(to_tsvector('english', m.text), websearch_to_tsquery('english', $4)), m.updated_at
             from {source} m where $7 and m.owner = $1 and to_tsvector('english', m.text) @@ websearch_to_tsquery('english', $4)
         )"
    );
    let total = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!("{matches} select count(*) from hits")))
        .bind(owner)
        .bind(reader.sees_all)
        .bind(reader.group_id)
        .bind(&text)
        .bind(pages)
        .bind(artefacts)
        .bind(memories)
        .bind(query.collection)
        .fetch_one(&state.pool)
        .await?;
    let rows = sqlx::query_as::<_, HitRow>(sqlx::AssertSqlSafe(format!(
        "{matches}, shown as (select * from hits order by rank desc, edited_at desc, id limit $9 offset $10)
         select shown.kind, shown.id, shown.edited_at, found.title, found.collection_id, found.collection_name, found.path,
                ts_headline('english', translate(found.text, E'\\uE000\\uE001', ''), websearch_to_tsquery('english', $4), $11) as snippet
         from shown join lateral (
             select p.title, left(p.body, 250000) as text, c.id as collection_id, c.name as collection_name,
                    c.name || array(
                        with recursive line as (
                            select above.parent_id, above.title, 1 as depth from knowledge_pages above where above.id = p.parent_id
                            union all
                            select above.parent_id, above.title, line.depth + 1 from knowledge_pages above join line on above.id = line.parent_id)
                        select line.title from line order by line.depth desc) as path
             from knowledge_pages p join knowledge_collections c on c.id = p.collection_id where shown.kind = 'page' and p.id = shown.id
             union all
             select a.title, coalesce(t.body, ''), null, null, array_remove(array['Artefacts', (select pr.name from conversations o join projects pr on pr.id = o.project_id where o.id = a.conversation_id)], null)
             from artifacts a left join artifact_texts t on t.artifact_id = a.id where shown.kind = 'artefact' and a.id = shown.id
             union all
             select 'Memory', m.text, null, null, 'Memories'::text || array(select g.name from groups g where 'group:' || g.id = any(m.scopes) order by lower(g.name))
             from {source} m where shown.kind = 'memory' and m.id = shown.id
         ) found on true
         order by shown.rank desc, shown.edited_at desc, shown.id"
    )))
    .bind(owner)
    .bind(reader.sees_all)
    .bind(reader.group_id)
    .bind(&text)
    .bind(pages)
    .bind(artefacts)
    .bind(memories)
    .bind(query.collection)
    .bind(query.limit.clamp(1, MOST_RESULTS))
    .bind(query.offset.max(0))
    .bind(SNIPPET_OPTIONS)
    .fetch_all(&state.pool)
    .await?;
    let results = rows.into_iter().map(HitRow::to_proto).collect::<ApiResult<Vec<KnowledgeSearchResult>>>()?;

    Ok(KnowledgeSearchResults { results, total })
}

pub async fn search(State(state): State<AppState>, user: AuthUser, Query(query): Query<KnowledgeSearchQuery>) -> ApiResult<Json<KnowledgeSearchResults>> {
    let reader = reader_for(&state, &user).await?;

    let chat = token_conversation(&state, &user).await?;

    Ok(Json(search_for(&state, user.id, &reader, chat, &query).await?))
}
