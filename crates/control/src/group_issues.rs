use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::{enum_text, parse_enum};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use mycelium_proto::api::{CreateGroupIssueRequest, GroupIssue, GroupIssueDetail, GroupIssueDraft, IssueCommentRequest, IssueEntry, IssueEntryKind, IssueReplier, IssueLinkRequest, IssueRef, IssueRelation, IssueStatus, PromptRequest, ReadGroupIssuesRequest, UpdateGroupIssueRequest};
use mycelium_proto::conversation::Attachment;
use mycelium_proto::stream::StreamMessage;
use serde::{Deserialize, Serialize};
use sqlx::types::Json as Jsonb;
use std::sync::PoisonError;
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
     i.updated_at > coalesce(i.read_at, '-infinity') as unread, i.created_at, i.updated_at, i.closed_at, i.pinned_at, i.type_id, i.collapsed, i.author_conversation_id, i.author_name,
     (select to_jsonb(r) from (select r.id, r.group_id, r.number, r.title, r.open, r.status from group_issues r where r.id = i.parent_id) r) as parent,
     coalesce((select jsonb_agg(to_jsonb(r) order by r.number) from (select r.id, r.group_id, r.number, r.title, r.open, r.status from group_issue_blocks k join group_issues r on r.id = k.blocker_id where k.blocked_id = i.id) r), '[]') as blocked_by,
     coalesce((select jsonb_agg(to_jsonb(r) order by r.number) from (select r.id, r.group_id, r.number, r.title, r.open, r.status from group_issue_blocks k join group_issues r on r.id = k.blocked_id where k.blocker_id = i.id) r), '[]') as blocks,
     (select count(*) from group_issues s where s.parent_id = i.id) as sub_issues,
     (select count(*) from group_issues s where s.parent_id = i.id and not s.open) as sub_issues_done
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
    pub closed_at: Option<DateTime<Utc>>,
    pinned_at: Option<DateTime<Utc>>,
    pub type_id: Uuid,
    collapsed: bool,
    author_conversation_id: Option<Uuid>,
    pub author_name: Option<String>,
    parent: Option<Jsonb<IssueRef>>,
    blocked_by: Jsonb<Vec<IssueRef>>,
    blocks: Jsonb<Vec<IssueRef>>,
    sub_issues: i64,
    sub_issues_done: i64,
}

impl IssueRow {
    pub fn reference(&self) -> String {
        reference(self.number, &self.title)
    }

    pub fn parent(&self) -> Option<&IssueRef> {
        self.parent.as_ref().map(|Jsonb(parent)| parent)
    }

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
            type_id: self.type_id,
            parent: self.parent().cloned(),
            blocked_by: self.blocked_by.0.clone(),
            blocks: self.blocks.0.clone(),
            sub_issues: self.sub_issues,
            sub_issues_done: self.sub_issues_done,
            collapsed: self.collapsed,
            author_conversation_id: self.author_conversation_id,
            author: self.author_name.clone(),
        })
    }
}

pub fn reference(number: i32, title: &str) -> String {
    format!("#{number} {title}")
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
    Service { name: String },
}

impl Actor {
    fn announced_as(&self) -> Option<String> {
        match self {
            Actor::Person => Some("The person".to_string()),
            Actor::Service { name } => Some(name.clone()),
            Actor::Agent { .. } => None,
        }
    }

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

async fn related(state: &AppState, id: Uuid) -> ApiResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "select parent_id from group_issues where id = $1 and parent_id is not null
         union select id from group_issues where parent_id = $1
         union select blocker_id from group_issue_blocks where blocked_id = $1
         union select blocked_id from group_issue_blocks where blocker_id = $1",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?)
}

pub async fn publish(state: &AppState, owner: Uuid, id: Uuid) -> ApiResult<GroupIssue> {
    let issue = find(state, owner, id).await?.to_proto()?;
    let related = related(state, id).await?;

    state.publish(Some(owner), StreamMessage::GroupIssue(issue.clone()));

    for neighbour in related {
        if let Some(row) = sqlx::query_as::<_, IssueRow>(sqlx::AssertSqlSafe(format!("{ISSUE_SELECT} where i.id = $1 and i.owner = $2"))).bind(neighbour).bind(owner).fetch_optional(&state.pool).await? {
            state.publish(Some(owner), StreamMessage::GroupIssue(row.to_proto()?));
        }
    }

    Ok(issue)
}

async fn touch(state: &AppState, issue_id: Uuid, actor: &Actor) -> ApiResult<()> {
    let sql = match actor {
        Actor::Person => "update group_issues set updated_at = now(), read_at = now() where id = $1",
        Actor::Agent { .. } | Actor::Service { .. } => "update group_issues set updated_at = now() where id = $1",
    };

    sqlx::query(sql).bind(issue_id).execute(&state.pool).await?;

    Ok(())
}

async fn record(state: &AppState, owner: Uuid, issue_id: Uuid, actor: &Actor, kind: IssueEntryKind, body: &str, detail: Detail) -> ApiResult<IssueEntry> {
    let (author_name, author_conversation_id, author_is_assistant) = match actor {
        Actor::Person => (None, None, false),
        Actor::Agent { conversation_id, name, assistant } => (Some(name.clone()), Some(*conversation_id), *assistant),
        Actor::Service { name } => (Some(name.clone()), None, false),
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

    if let Actor::Agent { conversation_id, .. } = actor {
        end_reply(state, *conversation_id, Some(issue.id));
    }

    if let Some(who) = actor.announced_as() {
        notify_assistants(state, owner, issue.group_id, issue.project_id, format!("{who} commented on issue #{} \"{}\". Read it with read_issue and reply with comment_on_issue if it is for you.", issue.number, issue.title));
    }

    Ok(entry)
}

#[derive(Debug, Clone)]
pub struct IssueReply {
    owner: Uuid,
    issue_id: Uuid,
    name: String,
}

pub async fn start_reply(state: &AppState, owner: Uuid, issue: &IssueRow, entries: &[IssueEntry], actor: &Actor) -> ApiResult<()> {
    let Actor::Agent { conversation_id, name, .. } = actor else {
        return Ok(());
    };
    let awaits_reply = entries.iter().rev().find(|entry| entry.kind == IssueEntryKind::Comment).is_some_and(|entry| entry.author_conversation_id.is_none());
    let working = sqlx::query_scalar::<_, bool>("select status = 'working' or agent_active from conversations where id = $1").bind(conversation_id).fetch_optional(&state.pool).await?.unwrap_or(false);

    if !awaits_reply || !working {
        return Ok(());
    }

    let moved = state.issue_replies.lock().unwrap_or_else(PoisonError::into_inner).insert(*conversation_id, IssueReply { owner, issue_id: issue.id, name: name.clone() });

    if let Some(earlier) = moved.filter(|earlier| earlier.issue_id != issue.id) {
        publish_replies(state, earlier.owner, earlier.issue_id);
    }

    publish_replies(state, owner, issue.id);

    Ok(())
}

pub fn end_reply(state: &AppState, conversation_id: Uuid, issue_id: Option<Uuid>) {
    let ended = {
        let mut replies = state.issue_replies.lock().unwrap_or_else(PoisonError::into_inner);
        let matches = replies.get(&conversation_id).is_some_and(|reply| issue_id.is_none_or(|issue_id| reply.issue_id == issue_id));

        if matches { replies.remove(&conversation_id) } else { None }
    };

    if let Some(reply) = ended {
        publish_replies(state, reply.owner, reply.issue_id);
    }
}

pub fn repliers(state: &AppState, issue_id: Uuid) -> Vec<IssueReplier> {
    let replies = state.issue_replies.lock().unwrap_or_else(PoisonError::into_inner);
    let mut replying: Vec<IssueReplier> = replies.iter().filter(|(_, reply)| reply.issue_id == issue_id).map(|(conversation_id, reply)| IssueReplier { conversation_id: *conversation_id, name: reply.name.clone() }).collect();
    replying.sort();

    replying
}

fn publish_replies(state: &AppState, owner: Uuid, issue_id: Uuid) {
    state.publish(Some(owner), StreamMessage::IssueReplying { issue_id, replying: repliers(state, issue_id) });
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

pub async fn set_open(state: &AppState, owner: Uuid, issue: &IssueRow, actor: &Actor, open: bool) -> ApiResult<()> {
    if issue.open == open {
        return Ok(());
    }

    sqlx::query("update group_issues set open = $2, closed_at = case when $2 then null else now() end where id = $1").bind(issue.id).bind(open).execute(&state.pool).await?;
    record(state, owner, issue.id, actor, if open { IssueEntryKind::Reopened } else { IssueEntryKind::Closed }, "", Detail::default()).await?;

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

pub async fn set_type(state: &AppState, owner: Uuid, issue: &IssueRow, actor: &Actor, type_id: Uuid) -> ApiResult<()> {
    if issue.type_id == type_id {
        return Ok(());
    }

    let types = crate::issue_types::in_group(state, issue.group_id).await?;
    let Some(chosen) = types.iter().find(|found| found.id == type_id) else {
        return Err(ApiError::bad_request("type_invalid", "Choose a type from the issue's group."));
    };
    let before = types.iter().find(|found| found.id == issue.type_id).map(|found| found.name.clone());

    sqlx::query("update group_issues set type_id = $2 where id = $1").bind(issue.id).bind(type_id).execute(&state.pool).await?;
    record(state, owner, issue.id, actor, IssueEntryKind::Type, "", Detail { from: before, to: Some(chosen.name.clone()), ..Detail::default() }).await?;

    Ok(())
}

async fn would_nest_in_itself(state: &AppState, child: Uuid, parent: Uuid) -> ApiResult<bool> {
    Ok(sqlx::query_scalar(
        "with recursive above(id) as (select $2::uuid union select i.parent_id from group_issues i join above a on i.id = a.id where i.parent_id is not null)
         select exists(select 1 from above where id = $1)",
    )
    .bind(child)
    .bind(parent)
    .fetch_one(&state.pool)
    .await?)
}

async fn would_block_itself(state: &AppState, blocker: Uuid, blocked: Uuid) -> ApiResult<bool> {
    Ok(sqlx::query_scalar(
        "with recursive downstream(id) as (select $2::uuid union select k.blocked_id from group_issue_blocks k join downstream d on k.blocker_id = d.id)
         select exists(select 1 from downstream where id = $1)",
    )
    .bind(blocker)
    .bind(blocked)
    .fetch_one(&state.pool)
    .await?)
}

pub async fn set_parent(state: &AppState, owner: Uuid, child: &IssueRow, actor: &Actor, parent: Option<&IssueRow>) -> ApiResult<()> {
    let before = child.parent().cloned();

    if before.as_ref().map(|found| found.id) == parent.map(|found| found.id) {
        return Ok(());
    }

    if let Some(parent) = parent {
        if parent.id == child.id || would_nest_in_itself(state, child.id, parent.id).await? {
            return Err(ApiError::bad_request("parent_loop", format!("{} is already below {}, so it cannot be its parent.", parent.reference(), child.reference())));
        }
    }

    sqlx::query("update group_issues set parent_id = $2 where id = $1").bind(child.id).bind(parent.map(|found| found.id)).execute(&state.pool).await?;
    record(state, owner, child.id, actor, IssueEntryKind::Parent, "", Detail { from: before.as_ref().map(|found| reference(found.number, &found.title)), to: parent.map(IssueRow::reference), ..Detail::default() }).await?;

    if let Some(before) = &before {
        record(state, owner, before.id, actor, IssueEntryKind::SubIssues, "", Detail { removed: vec![child.reference()], ..Detail::default() }).await?;
    }

    if let Some(parent) = parent {
        record(state, owner, parent.id, actor, IssueEntryKind::SubIssues, "", Detail { added: vec![child.reference()], ..Detail::default() }).await?;
    }

    Ok(())
}

pub async fn block(state: &AppState, owner: Uuid, blocker: &IssueRow, blocked: &IssueRow, actor: &Actor) -> ApiResult<()> {
    if blocker.id == blocked.id || would_block_itself(state, blocker.id, blocked.id).await? {
        return Err(ApiError::bad_request("block_loop", format!("{} already waits on {}, so it cannot block it.", blocker.reference(), blocked.reference())));
    }

    let added = sqlx::query("insert into group_issue_blocks (blocker_id, blocked_id) values ($1, $2) on conflict do nothing").bind(blocker.id).bind(blocked.id).execute(&state.pool).await?.rows_affected() > 0;

    if added {
        record(state, owner, blocked.id, actor, IssueEntryKind::BlockedBy, "", Detail { added: vec![blocker.reference()], ..Detail::default() }).await?;
        record(state, owner, blocker.id, actor, IssueEntryKind::Blocks, "", Detail { added: vec![blocked.reference()], ..Detail::default() }).await?;
    }

    Ok(())
}

pub async fn unblock(state: &AppState, owner: Uuid, blocker: &IssueRow, blocked: &IssueRow, actor: &Actor) -> ApiResult<()> {
    let removed = sqlx::query("delete from group_issue_blocks where blocker_id = $1 and blocked_id = $2").bind(blocker.id).bind(blocked.id).execute(&state.pool).await?.rows_affected() > 0;

    if removed {
        record(state, owner, blocked.id, actor, IssueEntryKind::BlockedBy, "", Detail { removed: vec![blocker.reference()], ..Detail::default() }).await?;
        record(state, owner, blocker.id, actor, IssueEntryKind::Blocks, "", Detail { removed: vec![blocked.reference()], ..Detail::default() }).await?;
    }

    Ok(())
}

pub async fn link(state: &AppState, owner: Uuid, issue: &IssueRow, other: &IssueRow, relation: IssueRelation, actor: &Actor) -> ApiResult<()> {
    match relation {
        IssueRelation::Parent => set_parent(state, owner, issue, actor, Some(other)).await,
        IssueRelation::SubIssue => set_parent(state, owner, other, actor, Some(issue)).await,
        IssueRelation::BlockedBy => block(state, owner, other, issue, actor).await,
        IssueRelation::Blocks => block(state, owner, issue, other, actor).await,
    }
}

pub async fn unlink(state: &AppState, owner: Uuid, issue: &IssueRow, other: &IssueRow, relation: IssueRelation, actor: &Actor) -> ApiResult<()> {
    match relation {
        IssueRelation::Parent if issue.parent().map(|found| found.id) == Some(other.id) => set_parent(state, owner, issue, actor, None).await,
        IssueRelation::SubIssue if other.parent().map(|found| found.id) == Some(issue.id) => set_parent(state, owner, other, actor, None).await,
        IssueRelation::Parent | IssueRelation::SubIssue => Ok(()),
        IssueRelation::BlockedBy => unblock(state, owner, other, issue, actor).await,
        IssueRelation::Blocks => unblock(state, owner, issue, other, actor).await,
    }
}

pub struct NewIssue {
    pub title: String,
    pub body: String,
    pub labels: Vec<String>,
    pub project_id: Option<Uuid>,
    pub type_id: Option<Uuid>,
    pub status: IssueStatus,
    pub owner_conversation_id: Option<Uuid>,
    pub release_estimate: Option<String>,
}

pub async fn open(state: &AppState, owner: Uuid, group_id: Uuid, actor: &Actor, request: NewIssue) -> ApiResult<IssueRow> {
    let title = clean_title(&request.title)?;
    let body = clean_body(&request.body)?;
    let labels = clean_labels(&request.labels)?;
    let issue_type = crate::issue_types::chosen_or_default(state, group_id, request.type_id).await?;
    let (author_conversation_id, author_name) = match actor {
        Actor::Person => (None, None),
        Actor::Agent { conversation_id, name, .. } => (Some(*conversation_id), Some(name.clone())),
        Actor::Service { name } => (None, Some(name.clone())),
    };

    if let Some(project_id) = request.project_id {
        crate::projects::find_owned(state, project_id, owner).await?;
    }

    let mut transaction = state.pool.begin().await?;
    sqlx::query("select id from groups where id = $1 for update").bind(group_id).execute(&mut *transaction).await?;
    let id = sqlx::query_scalar::<_, Uuid>(
        "insert into group_issues (owner, group_id, number, title, body, labels, project_id, type_id, status, owner_conversation_id, release_estimate, author_conversation_id, author_name, read_at)
         values ($1, $2, coalesce((select max(number) from group_issues where group_id = $2), 0) + 1, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, case when $11::uuid is null and $12::text is null then now() end) returning id",
    )
    .bind(owner)
    .bind(group_id)
    .bind(&title)
    .bind(&body)
    .bind(&labels)
    .bind(request.project_id)
    .bind(issue_type.id)
    .bind(enum_text(&request.status))
    .bind(request.owner_conversation_id)
    .bind(&request.release_estimate)
    .bind(author_conversation_id)
    .bind(&author_name)
    .fetch_one(&mut *transaction)
    .await?;

    if matches!(actor, Actor::Person) {
        sqlx::query("delete from group_issue_drafts where owner = $1").bind(owner).execute(&mut *transaction).await?;
    }

    transaction.commit().await?;

    let opened = find(state, owner, id).await?;
    if let Some(opener) = actor.announced_as() {
        let group_name = sqlx::query_scalar::<_, String>("select name from groups where id = $1").bind(group_id).fetch_one(&state.pool).await?;

        notify_assistants(state, owner, group_id, opened.project_id, format!("{opener} opened issue #{} \"{}\" in {group_name}. Read it with read_issue, and pick it up if it is yours.", opened.number, opened.title));

        if let Some(conversation_id) = request.owner_conversation_id {
            crate::watches::tell(state, owner, conversation_id, format!("{opener} opened issue #{} \"{}\" in {group_name} and made you its owner. Read it with read_issue, and pick it up.", opened.number, opened.title), crate::watches::EVENT_ORIGIN).await?;
        }
    }

    Ok(opened)
}

fn notify_assistants(state: &AppState, owner: Uuid, group_id: Uuid, project_id: Option<Uuid>, text: String) {
    let state = state.clone();

    tokio::spawn(async move {
        if let Some(project_id) = project_id
            && let Err(error) = crate::duties::wake_for(&state, owner, &[project_id], "issue", &text).await
        {
            tracing::warn!("could not wake the duties for an issue: {}", error.into_cause());
        }

        let assistants = sqlx::query_scalar::<_, Uuid>("select id from assistants a where owner = $1 and group_id = $2 and archived_at is null and not exists (select 1 from duties d where d.assistant_id = a.id) order by created_at").bind(owner).bind(group_id).fetch_all(&state.pool).await;

        for assistant in assistants.unwrap_or_default() {
            let request = PromptRequest { text: text.clone(), origin: Some(crate::watches::EVENT_ORIGIN.to_string()), ..Default::default() };

            if let Err(error) = crate::assistants::wake(&state, owner, assistant, request, &crate::assistants::StartOverrides::default()).await {
                let cause = error.into_cause();
                tracing::warn!("could not tell assistant {assistant} about an issue: {}", cause);
            }
        }
    });
}

pub async fn read_draft(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<GroupIssueDraft>> {
    let draft = sqlx::query_as::<_, (Option<Uuid>, String, String, Vec<String>, Option<Uuid>, Option<Uuid>)>("select group_id, title, body, labels, project_id, type_id from group_issue_drafts where owner = $1")
        .bind(user.id)
        .fetch_optional(&state.pool)
        .await?
        .map(|(group_id, title, body, labels, project_id, type_id)| GroupIssueDraft { group_id, title, body, labels, project_id, type_id });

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

    if let Some(type_id) = draft.type_id {
        let owned: bool = sqlx::query_scalar("select exists(select 1 from group_issue_types t join groups g on g.id = t.group_id where t.id = $1 and g.owner = $2)").bind(type_id).bind(user.id).fetch_one(&state.pool).await?;

        if !owned {
            return Err(ApiError::not_found("That type"));
        }
    }

    sqlx::query(
        "insert into group_issue_drafts (owner, group_id, title, body, labels, project_id, type_id) values ($1, $2, $3, $4, $5, $6, $7)
         on conflict (owner) do update set group_id = excluded.group_id, title = excluded.title, body = excluded.body, labels = excluded.labels, project_id = excluded.project_id, type_id = excluded.type_id, updated_at = now()",
    )
    .bind(user.id)
    .bind(draft.group_id)
    .bind(&draft.title)
    .bind(&body)
    .bind(&labels)
    .bind(draft.project_id)
    .bind(draft.type_id)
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
    let opened = open(&state, user.id, group.id, &Actor::Person, NewIssue { title: request.title, body: request.body, labels: request.labels, project_id: request.project_id, type_id: request.type_id, status: IssueStatus::Reported, owner_conversation_id: None, release_estimate: None }).await?;
    let issue = publish(&state, user.id, opened.id).await?;

    Ok((StatusCode::CREATED, Json(issue)))
}

pub async fn show(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<GroupIssueDetail>> {
    let issue = find(&state, user.id, id).await?;

    Ok(Json(GroupIssueDetail { entries: entries(&state, issue.id).await?, replying: repliers(&state, issue.id), issue: issue.to_proto()? }))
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

    if let Some(open) = request.open {
        set_open(&state, user.id, &issue, &actor, open).await?;
    }

    if let Some(pinned) = request.pinned {
        sqlx::query("update group_issues set pinned_at = case when $2 then coalesce(pinned_at, now()) else null end where id = $1").bind(issue.id).bind(pinned).execute(&state.pool).await?;
    }

    if let Some(type_id) = request.type_id {
        set_type(&state, user.id, &issue, &actor, type_id).await?;
    }

    if let Some(collapsed) = request.collapsed {
        sqlx::query("update group_issues set collapsed = $2 where id = $1").bind(issue.id).bind(collapsed).execute(&state.pool).await?;
    }

    Ok(Json(publish(&state, user.id, issue.id).await?))
}

pub async fn add_link(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<IssueLinkRequest>) -> ApiResult<Json<GroupIssue>> {
    let issue = find(&state, user.id, id).await?;
    let other = find(&state, user.id, request.issue_id).await?;

    link(&state, user.id, &issue, &other, request.relation, &Actor::Person).await?;
    publish(&state, user.id, other.id).await?;

    Ok(Json(publish(&state, user.id, issue.id).await?))
}

pub async fn remove_link(State(state): State<AppState>, user: AuthUser, Path((id, relation, other_id)): Path<(Uuid, IssueRelation, Uuid)>) -> ApiResult<Json<GroupIssue>> {
    let issue = find(&state, user.id, id).await?;
    let other = find(&state, user.id, other_id).await?;

    unlink(&state, user.id, &issue, &other, relation, &Actor::Person).await?;
    publish(&state, user.id, other.id).await?;

    Ok(Json(publish(&state, user.id, issue.id).await?))
}

pub async fn delete(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let issue = find(&state, user.id, id).await?;
    let related = related(&state, issue.id).await?;

    sqlx::query("delete from group_issues where id = $1").bind(issue.id).execute(&state.pool).await?;
    state.publish(Some(user.id), StreamMessage::GroupIssueRemoved { issue_id: issue.id });

    for neighbour in related {
        publish(&state, user.id, neighbour).await?;
    }

    Ok(StatusCode::NO_CONTENT)
}

pub async fn read(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<GroupIssue>> {
    let issue = find(&state, user.id, id).await?;

    sqlx::query("update group_issues set read_at = greatest(updated_at, now()) where id = $1").bind(issue.id).execute(&state.pool).await?;

    Ok(Json(publish(&state, user.id, issue.id).await?))
}

pub async fn read_many(State(state): State<AppState>, user: AuthUser, Json(request): Json<ReadGroupIssuesRequest>) -> ApiResult<Json<Vec<GroupIssue>>> {
    let marked: Vec<Uuid> = sqlx::query_scalar("update group_issues set read_at = greatest(updated_at, now()) where owner = $1 and id = any($2) returning id").bind(user.id).bind(&request.ids).fetch_all(&state.pool).await?;
    let mut issues = Vec::new();

    for id in marked {
        let issue = find(&state, user.id, id).await?.to_proto()?;

        state.publish(Some(user.id), StreamMessage::GroupIssue(issue.clone()));
        issues.push(issue);
    }

    Ok(Json(issues))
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

pub async fn upload_image(State(state): State<AppState>, user: AuthUser, Query(query): Query<crate::attachments::UploadQuery>, headers: HeaderMap, body: Bytes) -> ApiResult<(StatusCode, Json<Attachment>)> {
    Ok((StatusCode::CREATED, Json(crate::attachments::accept(&state, user.id, query, &headers, &body).await?)))
}
