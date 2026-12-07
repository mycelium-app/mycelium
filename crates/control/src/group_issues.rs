use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::{enum_text, parse_enum};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use mycelium_proto::api::{CreateGroupIssueRequest, GroupIssue, GroupIssueDetail, GroupIssueDraft, IssueCommentRequest, IssueEntry, IssueEntryKind, IssueStatus, PromptRequest, UpdateGroupIssueRequest};
use mycelium_proto::conversation::Attachment;
use mycelium_proto::stream::StreamMessage;
use serde::{Deserialize, Serialize};
use sqlx::types::Json as Jsonb;
use uuid::Uuid;

pub const LONGEST_TITLE: usize = 256;
const LONGEST_LABEL: usize = 32;
const MOST_LABELS: usize = 20;
const LONGEST_BODY: usize = 65_536;
const LONGEST_ESTIMATE: usize = 120;
pub const IMAGE_PREFIX: &str = "/api/v1/attachments/";

const ISSUE_SELECT: &str = "select i.id, i.group_id, i.number, i.title, i.body, i.open, i.status, i.labels, i.project_id, i.owner_conversation_id, c.title as owner_conversation_title, i.release_estimate,
     (select count(*) from group_issue_entries e where e.issue_id = i.id and e.kind = 'comment') as comments,
     array(select distinct e.author_name from group_issue_entries e where e.issue_id = i.id and e.author_name is not null order by e.author_name) as participants,
     i.updated_at > coalesce(i.read_at, '-infinity') as unread, i.created_at, i.updated_at, i.closed_at, i.pinned_at
     from group_issues i left join conversations c on c.id = i.owner_conversation_id";

const ENTRY_COLUMNS: &str = "id, issue_id, kind, author_name, author_conversation_id, author_is_assistant, body, detail, created_at, edited_at";

#[derive(sqlx::FromRow)]
pub struct IssueRow {
    pub id: Uuid,
    pub group_id: Uuid,
    pub number: i32,
    pub title: String,
    pub body: String,
    pub open: bool,
    status: String,
    pub labels: Vec<String>,
    project_id: Option<Uuid>,
    owner_conversation_id: Option<Uuid>,
    owner_conversation_title: Option<String>,
    release_estimate: Option<String>,
    comments: i64,
    participants: Vec<String>,
    unread: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    closed_at: Option<DateTime<Utc>>,
    pinned_at: Option<DateTime<Utc>>,
}

impl IssueRow {
    pub fn status(&self) -> ApiResult<IssueStatus> {
        parse_enum(&self.status)
    }

    pub fn to_proto(&self) -> ApiResult<GroupIssue> {
        Ok(GroupIssue {
            id: self.id,
            group_id: self.group_id,
            number: self.number,
            title: self.title.clone(),
            body: self.body.clone(),
            open: self.open,
            status: self.status()?,
            labels: self.labels.clone(),
            project_id: self.project_id,
            owner_conversation_id: self.owner_conversation_id,
            owner_conversation_title: self.owner_conversation_title.clone(),
            release_estimate: self.release_estimate.clone(),
            comments: self.comments,
            participants: self.participants.clone(),
            unread: self.unread,
            created_at: self.created_at,
            updated_at: self.updated_at,
            closed_at: self.closed_at,
            pinned_at: self.pinned_at,
        })
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Detail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    added: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    removed: Vec<String>,
}

#[derive(sqlx::FromRow)]
struct EntryRow {
    id: Uuid,
    issue_id: Uuid,
    kind: String,
    author_name: Option<String>,
    author_conversation_id: Option<Uuid>,
    author_is_assistant: bool,
    body: String,
    detail: Jsonb<Detail>,
    created_at: DateTime<Utc>,
    edited_at: Option<DateTime<Utc>>,
}

impl EntryRow {
    fn to_proto(self) -> ApiResult<IssueEntry> {
        let Jsonb(detail) = self.detail;

        Ok(IssueEntry {
            id: self.id,
            issue_id: self.issue_id,
            kind: parse_enum(&self.kind)?,
            author: self.author_name,
            author_conversation_id: self.author_conversation_id,
            author_is_assistant: self.author_is_assistant,
            body: self.body,
            from: detail.from,
            to: detail.to,
            added: detail.added,
            removed: detail.removed,
            created_at: self.created_at,
            edited_at: self.edited_at,
        })
    }
}

pub enum Actor {
    Person,
    Agent { conversation_id: Uuid, name: String, assistant: bool },
}

impl Actor {
    pub async fn agent(state: &AppState, conversation_id: Uuid) -> ApiResult<Actor> {
        let (assistant, agent, model) = sqlx::query_as::<_, (Option<String>, String, Option<String>)>("select a.name, c.agent, c.model from conversations c left join assistants a on a.id = c.assistant_id where c.id = $1")
            .bind(conversation_id)
            .fetch_one(&state.pool)
            .await?;
        let chat_model = model.filter(|_| agent == crate::chats::CHAT_AGENT);
        let is_assistant = assistant.is_some();
        let name = assistant.or(chat_model).unwrap_or_else(|| crate::goals::agent_name(&agent).to_string());

        Ok(Actor::Agent { conversation_id, name, assistant: is_assistant })
    }
}

#[derive(Deserialize)]
pub struct ListQuery {
    group_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct UploadQuery {
    name: Option<String>,
}

pub fn image_markdown(name: &str, sha256: &str) -> String {
    format!("![{}]({IMAGE_PREFIX}{sha256})", name.replace(['[', ']', '\n'], " "))
}

pub fn images_in(markdown: &str) -> Vec<String> {
    markdown.match_indices(IMAGE_PREFIX).filter_map(|(at, _)| {
        let sha: String = markdown[at + IMAGE_PREFIX.len()..].chars().take_while(char::is_ascii_hexdigit).collect();

        (sha.len() == 64).then_some(sha)
    }).collect()
}

fn clean_title(title: &str) -> ApiResult<String> {
    let title = title.trim();

    if title.is_empty() {
        return Err(ApiError::bad_request("title_required", "Enter a title for the issue."));
    }

    if title.chars().count() > LONGEST_TITLE {
        return Err(ApiError::bad_request("title_too_long", format!("Title must be {LONGEST_TITLE} characters or fewer.")));
    }

    Ok(title.to_string())
}

fn clean_body(body: &str) -> ApiResult<String> {
    if body.chars().count() > LONGEST_BODY {
        return Err(ApiError::bad_request("body_too_long", format!("Text must be {LONGEST_BODY} characters or fewer.")));
    }

    Ok(body.trim_end().to_string())
}

pub fn clean_labels(labels: &[String]) -> ApiResult<Vec<String>> {
    let mut cleaned: Vec<String> = Vec::new();

    for label in labels {
        let label = label.trim();

        if label.is_empty() || cleaned.iter().any(|kept| kept.eq_ignore_ascii_case(label)) {
            continue;
        }

        if label.chars().count() > LONGEST_LABEL || label.contains(['\n', ',']) {
            return Err(ApiError::bad_request("label_invalid", format!("A label must be one line of {LONGEST_LABEL} characters or fewer, without commas.")));
        }

        cleaned.push(label.to_string());
    }

    if cleaned.len() > MOST_LABELS {
        return Err(ApiError::bad_request("too_many_labels", format!("An issue can have up to {MOST_LABELS} labels.")));
    }

    Ok(cleaned)
}

pub fn clean_estimate(estimate: &str) -> ApiResult<Option<String>> {
    let estimate = estimate.trim();

    if estimate.chars().count() > LONGEST_ESTIMATE {
        return Err(ApiError::bad_request("estimate_too_long", format!("A release estimate must be {LONGEST_ESTIMATE} characters or fewer.")));
    }

    Ok(Some(estimate.to_string()).filter(|estimate| !estimate.is_empty()))
}

pub async fn find(state: &AppState, owner: Uuid, id: Uuid) -> ApiResult<IssueRow> {
    let row = sqlx::query_as::<_, IssueRow>(sqlx::AssertSqlSafe(format!("{ISSUE_SELECT} where i.id = $1 and i.owner = $2"))).bind(id).bind(owner).fetch_optional(&state.pool).await?;

    row.ok_or_else(|| ApiError::not_found("That issue"))
}

pub async fn find_by_number(state: &AppState, owner: Uuid, group_id: Uuid, number: i64) -> ApiResult<Option<IssueRow>> {
    Ok(sqlx::query_as::<_, IssueRow>(sqlx::AssertSqlSafe(format!("{ISSUE_SELECT} where i.group_id = $1 and i.number = $2 and i.owner = $3"))).bind(group_id).bind(number as i32).bind(owner).fetch_optional(&state.pool).await?)
}

pub async fn in_group(state: &AppState, owner: Uuid, group_id: Option<Uuid>) -> ApiResult<Vec<IssueRow>> {
    Ok(sqlx::query_as::<_, IssueRow>(sqlx::AssertSqlSafe(format!("{ISSUE_SELECT} where i.owner = $1 and ($2::uuid is null or i.group_id = $2) order by i.open desc, i.number desc"))).bind(owner).bind(group_id).fetch_all(&state.pool).await?)
}

pub async fn entries(state: &AppState, issue_id: Uuid) -> ApiResult<Vec<IssueEntry>> {
    let rows = sqlx::query_as::<_, EntryRow>(sqlx::AssertSqlSafe(format!("select {ENTRY_COLUMNS} from group_issue_entries where issue_id = $1 order by created_at, id"))).bind(issue_id).fetch_all(&state.pool).await?;

    rows.into_iter().map(EntryRow::to_proto).collect()
}

pub async fn publish(state: &AppState, owner: Uuid, id: Uuid) -> ApiResult<GroupIssue> {
    let issue = find(state, owner, id).await?.to_proto()?;

    state.publish(Some(owner), StreamMessage::GroupIssue(issue.clone()));

    Ok(issue)
}

async fn touch(state: &AppState, issue_id: Uuid, actor: &Actor) -> ApiResult<()> {
    let sql = match actor {
        Actor::Person => "update group_issues set updated_at = now(), read_at = now() where id = $1",
        Actor::Agent { .. } => "update group_issues set updated_at = now() where id = $1",
    };

    sqlx::query(sql).bind(issue_id).execute(&state.pool).await?;

    Ok(())
}

async fn record(state: &AppState, owner: Uuid, issue_id: Uuid, actor: &Actor, kind: IssueEntryKind, body: &str, detail: Detail) -> ApiResult<IssueEntry> {
    let (author_name, author_conversation_id, author_is_assistant) = match actor {
        Actor::Person => (None, None, false),
        Actor::Agent { conversation_id, name, assistant } => (Some(name.clone()), Some(*conversation_id), *assistant),
    };
    let row = sqlx::query_as::<_, EntryRow>(
        sqlx::AssertSqlSafe(format!("insert into group_issue_entries (issue_id, kind, author_name, author_conversation_id, author_is_assistant, body, detail) values ($1, $2, $3, $4, $5, $6, $7) returning {ENTRY_COLUMNS}")),
    )
    .bind(issue_id)
    .bind(enum_text(&kind))
    .bind(author_name)
    .bind(author_conversation_id)
    .bind(author_is_assistant)
    .bind(body)
    .bind(Jsonb(detail))
    .fetch_one(&state.pool)
    .await?;
    let entry = row.to_proto()?;

    touch(state, issue_id, actor).await?;
    state.publish(Some(owner), StreamMessage::IssueEntry(entry.clone()));

    Ok(entry)
}

pub async fn comment(state: &AppState, owner: Uuid, issue: &IssueRow, actor: &Actor, body: &str) -> ApiResult<IssueEntry> {
    let body = clean_body(body)?;

    if body.trim().is_empty() {
        return Err(ApiError::bad_request("comment_required", "Enter a comment."));
    }

    let entry = record(state, owner, issue.id, actor, IssueEntryKind::Comment, &body, Detail::default()).await?;

    publish(state, owner, issue.id).await?;

    if matches!(actor, Actor::Person) {
        notify_assistants(state, owner, issue.group_id, format!("The person commented on issue #{} \"{}\". Read it with read_issue and reply with comment_on_issue if it is for you.", issue.number, issue.title));
    }

    Ok(entry)
}

pub async fn set_status(state: &AppState, owner: Uuid, issue: &IssueRow, actor: &Actor, status: IssueStatus) -> ApiResult<()> {
    let before = issue.status()?;

    if before == status {
        return Ok(());
    }

    sqlx::query("update group_issues set status = $2 where id = $1").bind(issue.id).bind(enum_text(&status)).execute(&state.pool).await?;
    record(state, owner, issue.id, actor, IssueEntryKind::Status, "", Detail { from: Some(enum_text(&before)), to: Some(enum_text(&status)), ..Detail::default() }).await?;

    Ok(())
}

pub async fn set_labels(state: &AppState, owner: Uuid, issue: &IssueRow, actor: &Actor, labels: Vec<String>) -> ApiResult<()> {
    let added: Vec<String> = labels.iter().filter(|label| !issue.labels.contains(label)).cloned().collect();
    let removed: Vec<String> = issue.labels.iter().filter(|label| !labels.contains(label)).cloned().collect();

    if added.is_empty() && removed.is_empty() {
        return Ok(());
    }

    sqlx::query("update group_issues set labels = $2 where id = $1").bind(issue.id).bind(&labels).execute(&state.pool).await?;
    record(state, owner, issue.id, actor, IssueEntryKind::Labels, "", Detail { added, removed, ..Detail::default() }).await?;

    Ok(())
}

pub async fn set_estimate(state: &AppState, owner: Uuid, issue: &IssueRow, actor: &Actor, estimate: Option<String>) -> ApiResult<()> {
    if issue.release_estimate == estimate {
        return Ok(());
    }

    sqlx::query("update group_issues set release_estimate = $2 where id = $1").bind(issue.id).bind(&estimate).execute(&state.pool).await?;
    record(state, owner, issue.id, actor, IssueEntryKind::Estimate, "", Detail { from: issue.release_estimate.clone(), to: estimate, ..Detail::default() }).await?;

    Ok(())
}

pub async fn link_branch(state: &AppState, owner: Uuid, issue: &IssueRow, actor: &Actor, branch: &str) -> ApiResult<()> {
    let branch = branch.trim();

    if branch.is_empty() || branch.chars().count() > LONGEST_TITLE || branch.contains(char::is_whitespace) {
        return Err(ApiError::bad_request("branch_invalid", "Give the branch name, one word without spaces."));
    }

    record(state, owner, issue.id, actor, IssueEntryKind::Branch, "", Detail { to: Some(branch.to_string()), ..Detail::default() }).await?;

    Ok(())
}

pub async fn link_owner(state: &AppState, owner: Uuid, issue: &IssueRow, actor: &Actor, conversation_id: Uuid) -> ApiResult<()> {
    let found = crate::store::find_owned(&state.pool, conversation_id, owner).await?;

    if issue.owner_conversation_id == Some(found.id) {
        return Ok(());
    }

    sqlx::query("update group_issues set owner_conversation_id = $2 where id = $1").bind(issue.id).bind(found.id).execute(&state.pool).await?;
    record(state, owner, issue.id, actor, IssueEntryKind::Owner, "", Detail { from: issue.owner_conversation_title.clone(), to: Some(found.title), ..Detail::default() }).await?;

    Ok(())
}

fn notify_assistants(state: &AppState, owner: Uuid, group_id: Uuid, text: String) {
    let state = state.clone();

    tokio::spawn(async move {
        let assistants = sqlx::query_scalar::<_, Uuid>("select id from assistants where owner = $1 and group_id = $2 and archived_at is null order by created_at").bind(owner).bind(group_id).fetch_all(&state.pool).await;

        for assistant in assistants.unwrap_or_default() {
            let request = PromptRequest { text: text.clone(), origin: Some(crate::watches::EVENT_ORIGIN.to_string()), ..Default::default() };

            if let Err(error) = crate::assistants::wake(&state, owner, assistant, request, &crate::assistants::StartOverrides::default()).await {
                tracing::warn!("could not tell assistant {assistant} about an issue: {}", error.message());
            }
        }
    });
}

pub async fn read_draft(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<GroupIssueDraft>> {
    let draft = sqlx::query_as::<_, (Option<Uuid>, String, String, Vec<String>, Option<Uuid>)>("select group_id, title, body, labels, project_id from group_issue_drafts where owner = $1")
        .bind(user.id)
        .fetch_optional(&state.pool)
        .await?
        .map(|(group_id, title, body, labels, project_id)| GroupIssueDraft { group_id, title, body, labels, project_id });

    Ok(Json(draft.unwrap_or_default()))
}

pub async fn save_draft(State(state): State<AppState>, user: AuthUser, Json(draft): Json<GroupIssueDraft>) -> ApiResult<StatusCode> {
    if draft.title.chars().count() > LONGEST_TITLE {
        return Err(ApiError::bad_request("title_too_long", format!("Title must be {LONGEST_TITLE} characters or fewer.")));
    }

    let body = clean_body(&draft.body)?;
    let labels = clean_labels(&draft.labels)?;

    if let Some(group_id) = draft.group_id {
        crate::groups::find_owned(&state, group_id, user.id).await?;
    }

    if let Some(project_id) = draft.project_id {
        crate::projects::find_owned(&state, project_id, user.id).await?;
    }

    sqlx::query(
        "insert into group_issue_drafts (owner, group_id, title, body, labels, project_id) values ($1, $2, $3, $4, $5, $6)
         on conflict (owner) do update set group_id = excluded.group_id, title = excluded.title, body = excluded.body, labels = excluded.labels, project_id = excluded.project_id, updated_at = now()",
    )
    .bind(user.id)
    .bind(draft.group_id)
    .bind(&draft.title)
    .bind(&body)
    .bind(&labels)
    .bind(draft.project_id)
    .execute(&state.pool)
    .await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn discard_draft(State(state): State<AppState>, user: AuthUser) -> ApiResult<StatusCode> {
    sqlx::query("delete from group_issue_drafts where owner = $1").bind(user.id).execute(&state.pool).await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn list(State(state): State<AppState>, user: AuthUser, Query(query): Query<ListQuery>) -> ApiResult<Json<Vec<GroupIssue>>> {
    let rows = in_group(&state, user.id, query.group_id).await?;

    Ok(Json(rows.iter().map(IssueRow::to_proto).collect::<ApiResult<_>>()?))
}

pub async fn create(State(state): State<AppState>, user: AuthUser, Json(request): Json<CreateGroupIssueRequest>) -> ApiResult<(StatusCode, Json<GroupIssue>)> {
    let group = crate::groups::find_owned(&state, request.group_id, user.id).await?;
    let title = clean_title(&request.title)?;
    let body = clean_body(&request.body)?;
    let labels = clean_labels(&request.labels)?;

    if let Some(project_id) = request.project_id {
        crate::projects::find_owned(&state, project_id, user.id).await?;
    }

    let mut transaction = state.pool.begin().await?;
    sqlx::query("select id from groups where id = $1 for update").bind(group.id).execute(&mut *transaction).await?;
    let id = sqlx::query_scalar::<_, Uuid>(
        "insert into group_issues (owner, group_id, number, title, body, labels, project_id, read_at)
         values ($1, $2, coalesce((select max(number) from group_issues where group_id = $2), 0) + 1, $3, $4, $5, $6, now()) returning id",
    )
    .bind(user.id)
    .bind(group.id)
    .bind(&title)
    .bind(&body)
    .bind(&labels)
    .bind(request.project_id)
    .fetch_one(&mut *transaction)
    .await?;
    sqlx::query("delete from group_issue_drafts where owner = $1").bind(user.id).execute(&mut *transaction).await?;
    transaction.commit().await?;

    let issue = publish(&state, user.id, id).await?;

    notify_assistants(&state, user.id, group.id, format!("The person opened issue #{} \"{}\" in {}. Read it with read_issue, and pick it up if it is yours.", issue.number, issue.title, group.name));

    Ok((StatusCode::CREATED, Json(issue)))
}

pub async fn show(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<GroupIssueDetail>> {
    let issue = find(&state, user.id, id).await?;

    Ok(Json(GroupIssueDetail { entries: entries(&state, issue.id).await?, issue: issue.to_proto()? }))
}

pub async fn update(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<UpdateGroupIssueRequest>) -> ApiResult<Json<GroupIssue>> {
    let issue = find(&state, user.id, id).await?;
    let actor = Actor::Person;

    if let Some(title) = &request.title {
        let title = clean_title(title)?;

        if title != issue.title {
            sqlx::query("update group_issues set title = $2 where id = $1").bind(issue.id).bind(&title).execute(&state.pool).await?;
            record(&state, user.id, issue.id, &actor, IssueEntryKind::Title, "", Detail { from: Some(issue.title.clone()), to: Some(title), ..Detail::default() }).await?;
        }
    }

    if let Some(body) = &request.body {
        let body = clean_body(body)?;

        sqlx::query("update group_issues set body = $2 where id = $1").bind(issue.id).bind(&body).execute(&state.pool).await?;
        touch(&state, issue.id, &actor).await?;
    }

    if let Some(status) = request.status {
        set_status(&state, user.id, &issue, &actor, status).await?;
    }

    if let Some(labels) = &request.labels {
        set_labels(&state, user.id, &issue, &actor, clean_labels(labels)?).await?;
    }

    if let Some(project_id) = request.project_id.filter(|project_id| *project_id != issue.project_id) {
        let name = match project_id {
            Some(project_id) => Some(crate::projects::find_owned(&state, project_id, user.id).await?.name),
            None => None,
        };

        sqlx::query("update group_issues set project_id = $2 where id = $1").bind(issue.id).bind(project_id).execute(&state.pool).await?;
        record(&state, user.id, issue.id, &actor, IssueEntryKind::Project, "", Detail { to: name, ..Detail::default() }).await?;
    }

    if let Some(open) = request.open.filter(|open| *open != issue.open) {
        sqlx::query("update group_issues set open = $2, closed_at = case when $2 then null else now() end where id = $1").bind(issue.id).bind(open).execute(&state.pool).await?;
        record(&state, user.id, issue.id, &actor, if open { IssueEntryKind::Reopened } else { IssueEntryKind::Closed }, "", Detail::default()).await?;
    }

    if let Some(pinned) = request.pinned {
        sqlx::query("update group_issues set pinned_at = case when $2 then coalesce(pinned_at, now()) else null end where id = $1").bind(issue.id).bind(pinned).execute(&state.pool).await?;
    }

    Ok(Json(publish(&state, user.id, issue.id).await?))
}

pub async fn delete(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let issue = find(&state, user.id, id).await?;

    sqlx::query("delete from group_issues where id = $1").bind(issue.id).execute(&state.pool).await?;
    state.publish(Some(user.id), StreamMessage::GroupIssueRemoved { issue_id: issue.id });

    Ok(StatusCode::NO_CONTENT)
}

pub async fn read(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<GroupIssue>> {
    let issue = find(&state, user.id, id).await?;

    sqlx::query("update group_issues set read_at = greatest(updated_at, now()) where id = $1").bind(issue.id).execute(&state.pool).await?;

    Ok(Json(publish(&state, user.id, issue.id).await?))
}

pub async fn add_comment(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<IssueCommentRequest>) -> ApiResult<(StatusCode, Json<IssueEntry>)> {
    let issue = find(&state, user.id, id).await?;

    Ok((StatusCode::CREATED, Json(comment(&state, user.id, &issue, &Actor::Person, &request.body).await?)))
}

async fn own_comment(state: &AppState, owner: Uuid, issue_id: Uuid, entry_id: Uuid) -> ApiResult<IssueRow> {
    let issue = find(state, owner, issue_id).await?;
    let found = sqlx::query_scalar::<_, bool>("select author_conversation_id is null and author_name is null from group_issue_entries where id = $1 and issue_id = $2 and kind = 'comment'").bind(entry_id).bind(issue.id).fetch_optional(&state.pool).await?;

    match found {
        None => Err(ApiError::not_found("That comment")),
        Some(false) => Err(ApiError::new(StatusCode::FORBIDDEN, "not_your_comment", "You can only change your own comments.")),
        Some(true) => Ok(issue),
    }
}

pub async fn edit_comment(State(state): State<AppState>, user: AuthUser, Path((id, entry_id)): Path<(Uuid, Uuid)>, Json(request): Json<IssueCommentRequest>) -> ApiResult<Json<IssueEntry>> {
    let issue = own_comment(&state, user.id, id, entry_id).await?;
    let body = clean_body(&request.body)?;

    if body.trim().is_empty() {
        return Err(ApiError::bad_request("comment_required", "Enter a comment."));
    }

    let row = sqlx::query_as::<_, EntryRow>(sqlx::AssertSqlSafe(format!("update group_issue_entries set body = $2, edited_at = now() where id = $1 returning {ENTRY_COLUMNS}")))
        .bind(entry_id)
        .bind(&body)
        .fetch_one(&state.pool)
        .await?;
    let entry = row.to_proto()?;

    touch(&state, issue.id, &Actor::Person).await?;
    state.publish(Some(user.id), StreamMessage::IssueEntry(entry.clone()));
    publish(&state, user.id, issue.id).await?;

    Ok(Json(entry))
}

pub async fn delete_comment(State(state): State<AppState>, user: AuthUser, Path((id, entry_id)): Path<(Uuid, Uuid)>) -> ApiResult<StatusCode> {
    let issue = own_comment(&state, user.id, id, entry_id).await?;

    sqlx::query("delete from group_issue_entries where id = $1").bind(entry_id).execute(&state.pool).await?;
    publish(&state, user.id, issue.id).await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn upload_image(State(state): State<AppState>, user: AuthUser, Query(query): Query<UploadQuery>, headers: HeaderMap, body: Bytes) -> ApiResult<(StatusCode, Json<Attachment>)> {
    let media_type = crate::attachments::media_type_of(&headers);

    if !media_type.starts_with("image/") || media_type == "image/svg+xml" {
        return Err(ApiError::bad_request("image_required", "Choose a PNG, JPEG, GIF or WebP image."));
    }

    if body.is_empty() {
        return Err(ApiError::bad_request("attachment_empty", "The file is empty. Choose a file that has content."));
    }

    if body.len() > crate::attachments::MAX_ATTACHMENT_BYTES {
        return Err(ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "attachment_too_large", "The file is larger than 20 MB. Choose a smaller file."));
    }

    let (sha256, media_type, size) = crate::attachments::store(&state, user.id, &body, &media_type).await?;
    let name = query.name.as_deref().map(str::trim).filter(|name| !name.is_empty()).unwrap_or("image").chars().filter(|character| !character.is_control()).take(200).collect();

    Ok((StatusCode::CREATED, Json(Attachment { sha256, name, media_type, size })))
}
