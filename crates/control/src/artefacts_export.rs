use crate::api_access::EXPORT_SCOPE;
use crate::attachments;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::knowledge_access::ROLE_PAGE;
use crate::state::AppState;
use crate::store::CONVERSATION_GROUP_SQL;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use uuid::Uuid;

const INSTRUCTIONS_COLLECTION: &str = "instructions";
const GLOBAL_LAYER: &str = "global";
const ASSISTANT_PREFIX: &str = "assistant:";
const INSTRUCTIONS_PATH: &str = "AGENTS.md";

pub(crate) async fn refuse_if_moved(state: &AppState, owner: Uuid) -> ApiResult<()> {
    let moved = sqlx::query_scalar::<_, bool>(
        "select exists (select 1 from moved_to_artefacts where owner = $1)",
    )
    .bind(owner)
    .fetch_one(&state.pool)
    .await?;

    if moved {
        return Err(ApiError::moved_to_artefacts());
    }

    Ok(())
}

fn may_export(user: &AuthUser) -> ApiResult<()> {
    if user
        .scopes
        .as_ref()
        .is_some_and(|scopes| scopes.iter().any(|scope| scope == EXPORT_SCOPE))
    {
        return Ok(());
    }

    user.require_full_access()
}

#[derive(Serialize)]
pub struct Export {
    groups: Vec<GroupOut>,
    chats: Vec<ChatOut>,
    collections: Vec<CollectionOut>,
    pages: Vec<PageOut>,
    artefacts: Vec<ArtefactOut>,
}

#[derive(Serialize)]
struct GroupOut {
    id: Uuid,
    name: String,
}

#[derive(Serialize)]
struct ChatOut {
    id: Uuid,
    title: String,
}

#[derive(Clone, Serialize)]
struct AccessOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    group_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat_id: Option<Uuid>,
    level: &'static str,
}

#[derive(Serialize)]
struct CollectionOut {
    id: String,
    name: String,
    builtin: Option<String>,
    position: i32,
    access: Vec<AccessOut>,
}

#[derive(Serialize)]
struct AuthorOut {
    kind: &'static str,
    name: String,
}

#[derive(Serialize)]
struct PageVersionOut {
    title: String,
    body: String,
    author: AuthorOut,
    created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Serialize)]
struct PageOut {
    id: String,
    collection_id: String,
    parent_id: Option<Uuid>,
    title: String,
    body: String,
    position: i32,
    layer: Option<String>,
    access: Option<Vec<AccessOut>>,
    author: AuthorOut,
    edited_at: chrono::DateTime<chrono::Utc>,
    created_at: chrono::DateTime<chrono::Utc>,
    versions: Vec<PageVersionOut>,
}

#[derive(Serialize)]
struct VersionOut {
    version: i32,
    media_type: String,
    sha256: String,
    note: Option<String>,
    author: AuthorOut,
    created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Serialize)]
struct CommentOut {
    id: Uuid,
    body: String,
    anchor: Option<serde_json::Value>,
    resolved: bool,
    author: AuthorOut,
    created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Serialize)]
struct DataOut {
    key: String,
    value: serde_json::Value,
    updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Serialize)]
struct ArtefactOut {
    id: Uuid,
    kind: String,
    title: String,
    address: String,
    public: bool,
    design_system_id: Option<Uuid>,
    chat_id: Option<Uuid>,
    access: Vec<AccessOut>,
    created_at: chrono::DateTime<chrono::Utc>,
    updated_at: chrono::DateTime<chrono::Utc>,
    versions: Vec<VersionOut>,
    comments: Vec<CommentOut>,
    data: Vec<DataOut>,
}

#[derive(sqlx::FromRow)]
struct GroupRow {
    id: Uuid,
    name: String,
    created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(sqlx::FromRow)]
struct ArtefactRow {
    id: Uuid,
    kind: String,
    title: String,
    slug: String,
    public: bool,
    design_system_id: Option<Uuid>,
    conversation_id: Option<Uuid>,
    created_at: chrono::DateTime<chrono::Utc>,
    updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(sqlx::FromRow)]
struct VersionRow {
    artifact_id: Uuid,
    version: i32,
    author: String,
    media_type: String,
    sha256: String,
    note: Option<String>,
    created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(sqlx::FromRow)]
struct CommentRow {
    id: Uuid,
    artifact_id: Uuid,
    author_name: String,
    body: String,
    anchor: Option<serde_json::Value>,
    resolved: bool,
    created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(sqlx::FromRow)]
struct DataRow {
    artifact_id: Uuid,
    key: String,
    value: serde_json::Value,
    updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(sqlx::FromRow)]
struct LinkRow {
    artifact_id: Uuid,
    project_id: Option<Uuid>,
    conversation_id: Option<Uuid>,
    group_id: Option<Uuid>,
    permission: String,
}

#[derive(sqlx::FromRow)]
struct CollectionRow {
    id: Uuid,
    name: String,
    restricted: bool,
    builtin_key: Option<String>,
}

#[derive(sqlx::FromRow)]
struct PageRow {
    id: Uuid,
    collection_id: Uuid,
    parent_id: Option<Uuid>,
    title: String,
    body: String,
    position: i32,
    edited_by: String,
    edited_at: chrono::DateTime<chrono::Utc>,
    created_at: chrono::DateTime<chrono::Utc>,
    role: bool,
}

#[derive(sqlx::FromRow)]
struct ConversationRow {
    id: Uuid,
    title: String,
    group_id: Option<Uuid>,
}

#[derive(sqlx::FromRow)]
struct ProjectRow {
    id: Uuid,
    group_id: Option<Uuid>,
}

#[derive(sqlx::FromRow)]
struct AssistantRow {
    id: Uuid,
    name: String,
    created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(sqlx::FromRow)]
struct InstructionVersionRow {
    layer: String,
    text: String,
    author: Option<Uuid>,
    created_at: chrono::DateTime<chrono::Utc>,
}

fn agent_author() -> AuthorOut {
    AuthorOut {
        kind: "agent",
        name: "Agent".to_string(),
    }
}

fn person_author(name: &str) -> AuthorOut {
    AuthorOut {
        kind: "person",
        name: name.to_string(),
    }
}

fn level_rank(level: &str) -> i32 {
    match level {
        "edit" => 3,
        "suggest" => 2,
        _ => 1,
    }
}

fn level_name(rank: i32) -> &'static str {
    match rank {
        3 => "edit",
        2 => "suggest",
        _ => "view",
    }
}

fn access_out(entries: &BTreeMap<(bool, Uuid), i32>) -> Vec<AccessOut> {
    entries
        .iter()
        .map(|((is_chat, id), rank)| AccessOut {
            group_id: if *is_chat { None } else { Some(*id) },
            chat_id: if *is_chat { Some(*id) } else { None },
            level: level_name(*rank),
        })
        .collect()
}

fn group_by_artefact<T>(rows: Vec<T>, key: impl Fn(&T) -> Uuid) -> HashMap<Uuid, Vec<T>> {
    let mut grouped: HashMap<Uuid, Vec<T>> = HashMap::new();

    for row in rows {
        grouped.entry(key(&row)).or_default().push(row);
    }

    grouped
}

pub async fn export(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Export>> {
    may_export(&user)?;

    let mut tx = state.pool.begin().await?;
    sqlx::query("set transaction isolation level repeatable read, read only")
        .execute(&mut *tx)
        .await?;

    let owner = user.id;
    let groups: Vec<GroupRow> = sqlx::query_as(
        "select id, name, created_at from groups where owner = $1 order by lower(name), id",
    )
    .bind(owner)
    .fetch_all(&mut *tx)
    .await?;
    let artefacts: Vec<ArtefactRow> = sqlx::query_as("select id, kind, title, slug, public, design_system_id, conversation_id, created_at, updated_at from artifacts where owner = $1 order by created_at, id")
        .bind(owner)
        .fetch_all(&mut *tx)
        .await?;
    let artefact_ids: Vec<Uuid> = artefacts.iter().map(|row| row.id).collect();
    let mut versions = group_by_artefact(
        sqlx::query_as::<_, VersionRow>("select artifact_id, version, author, media_type, sha256, note, created_at from artifact_versions where artifact_id = any($1) order by artifact_id, version")
            .bind(&artefact_ids)
            .fetch_all(&mut *tx)
            .await?,
        |row| row.artifact_id,
    );
    let mut comments = group_by_artefact(
        sqlx::query_as::<_, CommentRow>("select id, artifact_id, author_name, body, anchor, resolved, created_at from artifact_comments where artifact_id = any($1) order by artifact_id, created_at, id")
            .bind(&artefact_ids)
            .fetch_all(&mut *tx)
            .await?,
        |row| row.artifact_id,
    );
    let mut data = group_by_artefact(
        sqlx::query_as::<_, DataRow>("select artifact_id, key, value, updated_at from artifact_data where artifact_id = any($1) order by artifact_id, key")
            .bind(&artefact_ids)
            .fetch_all(&mut *tx)
            .await?,
        |row| row.artifact_id,
    );
    let links = group_by_artefact(
        sqlx::query_as::<_, LinkRow>("select artifact_id, project_id, conversation_id, group_id, permission from artifact_links where artifact_id = any($1) order by id")
            .bind(&artefact_ids)
            .fetch_all(&mut *tx)
            .await?,
        |row| row.artifact_id,
    );
    let collections: Vec<CollectionRow> = sqlx::query_as("select id, name, restricted, builtin_key from knowledge_collections where owner = $1 order by builtin_key is not null, position, created_at, id")
        .bind(owner)
        .fetch_all(&mut *tx)
        .await?;
    let collection_ids: Vec<Uuid> = collections.iter().map(|row| row.id).collect();
    let collection_groups: Vec<(Uuid, Uuid)> = sqlx::query_as("select collection_id, group_id from knowledge_collection_groups where collection_id = any($1) order by collection_id, group_id")
        .bind(&collection_ids)
        .fetch_all(&mut *tx)
        .await?;
    let pages: Vec<PageRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "select p.id, p.collection_id, p.parent_id, p.title, p.body, p.position, p.edited_by, p.edited_at, p.created_at, {ROLE_PAGE} as role from knowledge_pages p where p.collection_id = any($1) order by p.collection_id, p.position, p.created_at, p.id"
    )))
    .bind(&collection_ids)
    .fetch_all(&mut *tx)
    .await?;
    let assistants: Vec<AssistantRow> = sqlx::query_as("select id, name, created_at from assistants where owner = $1 and archived_at is null order by lower(name), id").bind(owner).fetch_all(&mut *tx).await?;
    let assistant_ids: Vec<Uuid> = assistants.iter().map(|row| row.id).collect();
    let assistant_files: Vec<(Uuid, Vec<u8>)> = sqlx::query_as("select assistant_id, content from assistant_files where assistant_id = any($1) and path = $2")
        .bind(&assistant_ids)
        .bind(INSTRUCTIONS_PATH)
        .fetch_all(&mut *tx)
        .await?;
    let group_keys: Vec<String> = groups.iter().map(|row| row.id.to_string()).collect();
    let mut layer_keys: Vec<String> = vec![GLOBAL_LAYER.to_string()];
    layer_keys.extend(group_keys.iter().cloned());
    layer_keys.extend(
        assistant_ids
            .iter()
            .map(|id| format!("{ASSISTANT_PREFIX}{id}")),
    );
    let instruction_rows: Vec<InstructionVersionRow> = sqlx::query_as("select layer, text, author, created_at from instruction_versions where layer = any($1) order by layer, seq")
        .bind(&layer_keys)
        .fetch_all(&mut *tx)
        .await?;
    let author_ids: Vec<Uuid> = instruction_rows
        .iter()
        .filter_map(|row| row.author)
        .collect();
    let mut author_names: HashMap<Uuid, String> =
        sqlx::query_as("select id, name from users where id = any($1)")
            .bind(&author_ids)
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
    let user_created_at = sqlx::query_scalar::<_, chrono::DateTime<chrono::Utc>>(
        "select created_at from users where id = $1",
    )
    .bind(owner)
    .fetch_one(&mut *tx)
    .await?;
    author_names
        .entry(owner)
        .or_insert_with(|| user.name.clone());

    let project_ids: Vec<Uuid> = links
        .values()
        .flatten()
        .filter_map(|row| row.project_id)
        .collect();
    let projects: Vec<ProjectRow> =
        sqlx::query_as("select id, group_id from projects where id = any($1)")
            .bind(&project_ids)
            .fetch_all(&mut *tx)
            .await?;
    let project_conversations: Vec<(Uuid, Uuid)> =
        sqlx::query_as("select id, project_id from conversations where project_id = any($1)")
            .bind(&project_ids)
            .fetch_all(&mut *tx)
            .await?;
    let mut conversation_ids: BTreeSet<Uuid> = links
        .values()
        .flatten()
        .filter_map(|row| row.conversation_id)
        .collect();
    conversation_ids.extend(project_conversations.iter().map(|(id, _)| *id));
    conversation_ids.extend(artefacts.iter().filter_map(|row| row.conversation_id));
    let conversations: Vec<ConversationRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!("select id, title, {CONVERSATION_GROUP_SQL} as group_id from conversations where id = any($1)")))
        .bind(conversation_ids.iter().copied().collect::<Vec<_>>())
        .fetch_all(&mut *tx)
        .await?;
    let conversation_group: HashMap<Uuid, Option<Uuid>> = conversations
        .iter()
        .map(|row| (row.id, row.group_id))
        .collect();
    let conversation_titles: HashMap<Uuid, String> = conversations
        .iter()
        .map(|row| (row.id, row.title.clone()))
        .collect();
    let project_group: HashMap<Uuid, Option<Uuid>> =
        projects.iter().map(|row| (row.id, row.group_id)).collect();

    let group_of_conversation = |id: Uuid| conversation_group.get(&id).copied().flatten();

    let mut artefact_out: Vec<ArtefactOut> = Vec::new();
    let mut chat_ids: BTreeSet<Uuid> = BTreeSet::new();

    for artefact in &artefacts {
        let mut entries: BTreeMap<(bool, Uuid), i32> = BTreeMap::new();
        let mut add = |key: (bool, Uuid), level: &str| {
            let rank = level_rank(level);
            entries
                .entry(key)
                .and_modify(|held| *held = (*held).max(rank))
                .or_insert(rank);
        };

        for link in links.get(&artefact.id).into_iter().flatten() {
            if let Some(group_id) = link.group_id {
                add((false, group_id), &link.permission);
            } else if let Some(conversation_id) = link.conversation_id {
                match group_of_conversation(conversation_id) {
                    Some(group_id) => add((false, group_id), &link.permission),
                    None => {
                        add((true, conversation_id), &link.permission);
                        chat_ids.insert(conversation_id);
                    }
                }
            } else if let Some(project_id) = link.project_id {
                match project_group.get(&project_id).copied().flatten() {
                    Some(group_id) => add((false, group_id), &link.permission),
                    None => {
                        for (id, project) in &project_conversations {
                            if *project != project_id {
                                continue;
                            }

                            match group_of_conversation(*id) {
                                Some(group_id) => add((false, group_id), &link.permission),
                                None => {
                                    add((true, *id), &link.permission);
                                    chat_ids.insert(*id);
                                }
                            }
                        }
                    }
                }
            }
        }

        let conversation_title = artefact
            .conversation_id
            .and_then(|id| conversation_titles.get(&id));
        let versions_out: Vec<VersionOut> = versions
            .remove(&artefact.id)
            .unwrap_or_default()
            .into_iter()
            .map(|row| {
                let author = match row.author.as_str() {
                    "person" => person_author(&user.name),
                    _ if row.version == 1 => conversation_title
                        .map(|title| AuthorOut {
                            kind: "agent",
                            name: title.to_string(),
                        })
                        .unwrap_or_else(agent_author),
                    _ => agent_author(),
                };

                VersionOut {
                    version: row.version,
                    media_type: row.media_type,
                    sha256: row.sha256,
                    note: row.note,
                    author,
                    created_at: row.created_at,
                }
            })
            .collect();
        let comments_out: Vec<CommentOut> = comments
            .remove(&artefact.id)
            .unwrap_or_default()
            .into_iter()
            .map(|row| CommentOut {
                id: row.id,
                body: row.body,
                anchor: row.anchor,
                resolved: row.resolved,
                author: person_author(&row.author_name),
                created_at: row.created_at,
            })
            .collect();
        let data_out: Vec<DataOut> = data
            .remove(&artefact.id)
            .unwrap_or_default()
            .into_iter()
            .map(|row| DataOut {
                key: row.key,
                value: row.value,
                updated_at: row.updated_at,
            })
            .collect();

        artefact_out.push(ArtefactOut {
            id: artefact.id,
            kind: artefact.kind.clone(),
            title: artefact.title.clone(),
            address: artefact.slug.clone(),
            public: artefact.public,
            design_system_id: artefact.design_system_id,
            chat_id: artefact.conversation_id,
            access: access_out(&entries),
            created_at: artefact.created_at,
            updated_at: artefact.updated_at,
            versions: versions_out,
            comments: comments_out,
            data: data_out,
        });
    }

    let mut chat_rows: Vec<&ConversationRow> = conversations
        .iter()
        .filter(|row| chat_ids.contains(&row.id))
        .collect();
    chat_rows.sort_by(|a, b| {
        a.title
            .to_lowercase()
            .cmp(&b.title.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    let chats: Vec<ChatOut> = chat_rows
        .into_iter()
        .map(|row| ChatOut {
            id: row.id,
            title: row.title.clone(),
        })
        .collect();

    let readers_of = |collection: &CollectionRow| -> Vec<AccessOut> {
        let ids: Vec<Uuid> = if collection.restricted {
            collection_groups
                .iter()
                .filter(|(id, _)| *id == collection.id)
                .map(|(_, group)| *group)
                .collect()
        } else {
            groups.iter().map(|row| row.id).collect()
        };

        ids.into_iter()
            .map(|group_id| AccessOut {
                group_id: Some(group_id),
                chat_id: None,
                level: "edit",
            })
            .collect()
    };

    let mut collections_out: Vec<CollectionOut> = Vec::new();
    let mut pages_out: Vec<PageOut> = Vec::new();
    let role_pages: BTreeSet<Uuid> = pages
        .iter()
        .filter(|row| row.role)
        .map(|row| row.id)
        .collect();

    for (position, collection) in collections.iter().enumerate() {
        collections_out.push(CollectionOut {
            id: collection.id.to_string(),
            name: collection.name.clone(),
            builtin: collection.builtin_key.clone(),
            position: position as i32,
            access: readers_of(collection),
        });

        for page in pages
            .iter()
            .filter(|row| row.collection_id == collection.id)
        {
            let readers = readers_of(collection);
            let access = if page.role {
                Some(
                    readers
                        .iter()
                        .map(|entry| AccessOut {
                            level: "suggest",
                            ..entry.clone()
                        })
                        .collect(),
                )
            } else if page
                .parent_id
                .is_some_and(|parent| role_pages.contains(&parent))
            {
                Some(readers)
            } else {
                None
            };
            let author = if page.edited_by == user.name {
                person_author(&user.name)
            } else if page.edited_by.is_empty() {
                agent_author()
            } else {
                AuthorOut {
                    kind: "agent",
                    name: page.edited_by.clone(),
                }
            };

            pages_out.push(PageOut {
                id: page.id.to_string(),
                collection_id: page.collection_id.to_string(),
                parent_id: page.parent_id,
                title: page.title.clone(),
                body: page.body.clone(),
                position: page.position,
                layer: None,
                access,
                author,
                edited_at: page.edited_at,
                created_at: page.created_at,
                versions: Vec::new(),
            });
        }
    }

    collections_out.push(CollectionOut {
        id: INSTRUCTIONS_COLLECTION.to_string(),
        name: "Instructions".to_string(),
        builtin: Some(INSTRUCTIONS_COLLECTION.to_string()),
        position: collections_out.len() as i32,
        access: groups
            .iter()
            .map(|row| AccessOut {
                group_id: Some(row.id),
                chat_id: None,
                level: "suggest",
            })
            .collect(),
    });

    let mut versions_by_layer: HashMap<String, Vec<&InstructionVersionRow>> = HashMap::new();

    for row in &instruction_rows {
        versions_by_layer
            .entry(row.layer.clone())
            .or_default()
            .push(row);
    }

    let mut layers: Vec<(String, String, Option<Uuid>, Option<Uuid>)> =
        vec![(GLOBAL_LAYER.to_string(), "Global".to_string(), None, None)];

    for group in &groups {
        layers.push((
            group.id.to_string(),
            group.name.clone(),
            Some(group.id),
            None,
        ));
    }

    for assistant in &assistants {
        layers.push((
            format!("{ASSISTANT_PREFIX}{}", assistant.id),
            assistant.name.clone(),
            None,
            Some(assistant.id),
        ));
    }

    for (instruction_position, (key, name, group_id, assistant_id)) in layers.iter().enumerate() {
        let layer = match (group_id, assistant_id) {
            (None, None) => "all_groups".to_string(),
            (Some(group_id), _) => format!("group:{group_id}"),
            (None, Some(assistant_id)) => format!("assistant:{assistant_id}"),
        };
        let recorded = versions_by_layer.get(key).cloned().unwrap_or_default();
        let assistant_text = assistant_id.and_then(|id| {
            assistant_files
                .iter()
                .find(|(found, _)| *found == id)
                .map(|(_, content)| String::from_utf8_lossy(content).into_owned())
        });
        let current = match assistant_id {
            Some(_) => assistant_text.clone().unwrap_or_default(),
            None => recorded
                .last()
                .map(|row| row.text.clone())
                .unwrap_or_default(),
        };
        let mut earlier: Vec<PageVersionOut> = Vec::new();

        for row in &recorded {
            let author = match row.author {
                Some(author) => author_names
                    .get(&author)
                    .map(|name| person_author(name))
                    .unwrap_or_else(agent_author),
                None => agent_author(),
            };

            earlier.push(PageVersionOut {
                title: name.clone(),
                body: row.text.clone(),
                author,
                created_at: row.created_at,
            });
        }

        if let Some(last) = earlier.last()
            && (assistant_id.is_some() && last.body == current || assistant_id.is_none())
        {
            earlier.pop();
        }

        let fallback_created_at = match (group_id, assistant_id) {
            (Some(group_id), _) => groups
                .iter()
                .find(|row| row.id == *group_id)
                .map(|row| row.created_at)
                .unwrap_or(user_created_at),
            (None, Some(assistant_id)) => assistants
                .iter()
                .find(|row| row.id == *assistant_id)
                .map(|row| row.created_at)
                .unwrap_or(user_created_at),
            _ => user_created_at,
        };
        let current_version = recorded.last();
        let author = match current_version.and_then(|row| row.author) {
            Some(author) => author_names
                .get(&author)
                .map(|name| person_author(name))
                .unwrap_or_else(agent_author),
            None => agent_author(),
        };

        pages_out.push(PageOut {
            id: format!("{INSTRUCTIONS_COLLECTION}:{layer}"),
            collection_id: INSTRUCTIONS_COLLECTION.to_string(),
            parent_id: None,
            title: name.clone(),
            body: current,
            position: instruction_position as i32,
            layer: Some(layer),
            access: if assistant_id.is_some() {
                Some(Vec::new())
            } else {
                None
            },
            author,
            edited_at: current_version
                .map(|row| row.created_at)
                .unwrap_or(fallback_created_at),
            created_at: recorded
                .first()
                .map(|row| row.created_at)
                .unwrap_or(fallback_created_at),
            versions: earlier,
        });
    }

    Ok(Json(Export {
        groups: groups
            .into_iter()
            .map(|row| GroupOut {
                id: row.id,
                name: row.name,
            })
            .collect(),
        chats,
        collections: collections_out,
        pages: pages_out,
        artefacts: artefact_out,
    }))
}

pub async fn export_file(
    State(state): State<AppState>,
    user: AuthUser,
    Path(sha256): Path<String>,
) -> ApiResult<Response> {
    may_export(&user)?;

    let owned = sqlx::query_scalar::<_, bool>(
        "select exists (select 1 from artifact_versions v join artifacts a on a.id = v.artifact_id where a.owner = $1 and v.sha256 = $2)
             or exists (select 1 from artifact_artboards b join artifacts a on a.id = b.artifact_id where a.owner = $1 and b.sha256 = $2)",
    )
    .bind(user.id)
    .bind(&sha256)
    .fetch_one(&state.pool)
    .await?;

    if !owned {
        return Err(ApiError::not_found("That file"));
    }

    let bytes = tokio::fs::read(attachments::path_of(&state, &sha256))
        .await
        .map_err(|_| ApiError::not_found("That file"))?;

    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response())
}

#[derive(Serialize)]
pub struct ReadOnlyStatus {
    read_only: bool,
    since: Option<chrono::DateTime<chrono::Utc>>,
    host: Option<String>,
}

pub async fn read_only(
    State(state): State<AppState>,
    user: AuthUser,
) -> ApiResult<Json<ReadOnlyStatus>> {
    user.require_full_access()?;

    let row = sqlx::query_as::<_, (chrono::DateTime<chrono::Utc>, String)>(
        "select moved_at, host from moved_to_artefacts where owner = $1",
    )
    .bind(user.id)
    .fetch_optional(&state.pool)
    .await?;

    Ok(Json(match row {
        Some((since, host)) => ReadOnlyStatus {
            read_only: true,
            since: Some(since),
            host: Some(host),
        },
        None => ReadOnlyStatus {
            read_only: false,
            since: None,
            host: None,
        },
    }))
}

#[derive(serde::Deserialize)]
pub struct SetReadOnly {
    read_only: bool,
}

pub async fn set_read_only(
    State(state): State<AppState>,
    user: AuthUser,
    Json(request): Json<SetReadOnly>,
) -> ApiResult<StatusCode> {
    let export_token = user
        .scopes
        .as_ref()
        .is_some_and(|scopes| scopes.iter().any(|scope| scope == EXPORT_SCOPE));

    if request.read_only && !export_token {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "scope_not_granted",
            "Only Artefacts can make this content read-only. Start the import there.",
        ));
    }

    let host = sqlx::query_scalar::<_, String>("select hostname from client_tokens where id = $1")
        .bind(user.session)
        .fetch_optional(&state.pool)
        .await?
        .unwrap_or_default();

    let mut tx = state.pool.begin().await?;
    sqlx::query("select pg_advisory_xact_lock(artefact_changes_key($1))")
        .bind(user.id)
        .execute(&mut *tx)
        .await?;

    if !request.read_only {
        let in_use = sqlx::query_scalar::<_, bool>("select exists (select 1 from artefacts_connections where owner = $1 and in_use_since is not null)")
            .bind(user.id)
            .fetch_one(&mut *tx)
            .await?;

        if in_use && export_token {
            return Ok(StatusCode::NO_CONTENT);
        }

        if in_use {
            return Err(ApiError::conflict("artefacts_in_use", "Artefacts is in use. Go back to Mycelium's copies in Settings, Mycelium Next Migration."));
        }
    }

    if request.read_only {
        sqlx::query("insert into moved_to_artefacts (owner, host) values ($1, $2) on conflict (owner) do update set host = excluded.host").bind(user.id).bind(&host).execute(&mut *tx).await?;
    } else {
        sqlx::query("delete from moved_to_artefacts where owner = $1")
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
    }

    tx.commit().await?;

    Ok(StatusCode::NO_CONTENT)
}
