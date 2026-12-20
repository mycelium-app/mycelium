use super::call::{ToolCall, ToolReply, data_block};
use crate::error::{ApiError, ApiResult};
use crate::group_issues::{self, Actor, IMAGE_PREFIX, IssueRow, NewIssue};
use crate::state::AppState;
use crate::store::{enum_text, parse_enum};
use base64::Engine;
use mycelium_proto::api::{IssueEntry, IssueEntryKind, IssueRelation, IssueStatus, IssueType};
use serde_json::{Value, json};
use uuid::Uuid;

const MOST_IMAGES: usize = 10;

pub fn definitions() -> Value {
    json!([
        {
            "name": "list_issues",
            "description": "List the issues of this conversation's group, newest first: number, type, state, status, title, labels, author, parent, sub-issue progress, blockers and comment count. Read one with read_issue, and open a new one with create_issue.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "state": {"type": "string", "enum": ["open", "closed", "all"], "description": "Which issues to list. Defaults to open."},
                    "query": {"type": "string", "description": "Optional words that must appear in the title or description."},
                },
            },
        },
        {
            "name": "read_issue",
            "description": "Read one issue of this conversation's group by its number: the description and every comment as Markdown, the status moves, labels, linked branches and owner, in order. Images in the Markdown are links starting /api/v1/attachments/; look at one with read_issue_image.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "number": {"type": "integer", "description": "The issue number, such as 14 for #14."},
                },
                "required": ["number"],
            },
        },
        {
            "name": "read_issue_image",
            "description": "Look at an image from an issue's description or comments. Give the issue number and the image link as read_issue shows it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "number": {"type": "integer", "description": "The issue number."},
                    "image": {"type": "string", "description": "The image link, such as /api/v1/attachments/<sha256>."},
                },
                "required": ["number", "image"],
            },
        },
        {
            "name": "comment_on_issue",
            "description": "Add a Markdown comment to an issue of this conversation's group, to answer the person or report progress. It renders like a chat message: ![description](artifact:<id>) or ![description](artifact:<id>#<artboard id>) shows an artefact or one artboard, images on consecutive lines form a gallery, callouts, task lists and footnotes render, and a mycelium-ui block shows its components, where a send_message button posts its text as the person's next comment on the issue. Close an issue with update_issue. You cannot edit or delete comments, and you cannot delete issues: those are the person's.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "number": {"type": "integer", "description": "The issue number."},
                    "body": {"type": "string", "description": "The comment, in Markdown."},
                    "images": {"type": "array", "items": {"type": "string"}, "description": "Optional PNG, JPEG or WebP files in the conversation folder to show in the comment, such as screenshots. A file the body links to as ![name](path) goes in at that place; the others go in after the text."},
                },
                "required": ["number", "body"],
            },
        },
        {
            "name": "submit_result",
            "description": "Team agents only. Hand the person a prepared result for an issue: puts it in your Ready for you list and, unless your duty turns this off, posts the write-up as a comment on the issue and links the branch you pushed through Mycelium. Submitting again for the same issue replaces the listed result, which is how a branch retested after main moves comes back Ready or goes Stale.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "number": {"type": "integer", "description": "The issue number."},
                    "branch": {"type": "string", "description": "The branch with the prepared change, starting with your branch prefix. Leave it out for a write-up without a change."},
                    "summary": {"type": "string", "description": "One line for the Ready for you list, such as \"Tests pass, 3 files, +84 -12\" or \"Write-up only: two directions, needs your call\"."},
                    "write_up": {"type": "string", "description": "The write-up in Markdown: the change, the test evidence, and the directions considered."},
                    "stale": {"type": "boolean", "description": "True when the branch no longer rebases cleanly on main or its tests fail, so the result shows as Stale until you submit it again."},
                },
                "required": ["number", "summary", "write_up"],
            },
        },
        {
            "name": "create_issue",
            "description": "Open a new issue, authored by this conversation. It goes in this conversation's group, or in a group the person has connected this one to in Settings, Agent connections. The description is Markdown and renders like a comment. Returns the new issue's number. Close it with update_issue. You cannot delete issues: that is the person's.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": {"type": "string", "description": "A short title."},
                    "description": {"type": "string", "description": "The issue's description, in Markdown."},
                    "group": {"type": "string", "description": "Optional name or id of a connected group to open it in. Defaults to this conversation's group."},
                    "project": {"type": "string", "description": "Optional name or id of the project it belongs to."},
                    "labels": {"type": "array", "items": {"type": "string"}, "description": "Optional labels."},
                    "type": {"type": "string", "description": "Optional type, such as Bug, Feature or Task. Defaults to Task."},
                    "parent": {"type": "integer", "description": "Optional number of the issue in the same group this is a sub-issue of."},
                    "owner": {"type": "string", "description": "Optional id of the conversation that owns the work, or \"this\" for this conversation."},
                    "status": {"type": "string", "enum": ["reported", "building", "releasing", "live"], "description": "Optional. Defaults to reported."},
                    "release_estimate": {"type": "string", "description": "Optional. When it is expected to ship, with the release it ships in."},
                },
                "required": ["title", "description"],
            },
        },
        {
            "name": "update_issue",
            "description": "Move an issue of this conversation's group along: set its status or type, add or remove labels, set its release estimate, link a branch, make a conversation its owner, make it a sub-issue of another issue, add or remove the issues that block it or that it blocks, and close or reopen it. Each change shows in the issue's timeline. Issues can be deleted only by the person.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "number": {"type": "integer", "description": "The issue number."},
                    "status": {"type": "string", "enum": ["reported", "building", "releasing", "live"]},
                    "type": {"type": "string", "description": "The type, by name, such as Bug, Feature or Task."},
                    "add_labels": {"type": "array", "items": {"type": "string"}, "description": "Labels to add."},
                    "remove_labels": {"type": "array", "items": {"type": "string"}, "description": "Labels to take off. One the issue does not have changes nothing."},
                    "release_estimate": {"type": "string", "description": "When it is expected to ship, such as 14:30 UTC, with the release it ships in. An empty string clears it."},
                    "branch": {"type": "string", "description": "A branch that carries the work."},
                    "owner": {"type": "string", "description": "The id of the conversation that owns the work, or \"this\" for this conversation."},
                    "parent": {"type": ["integer", "null"], "description": "The number of the issue this is a sub-issue of, or null to take it out of its parent."},
                    "blocked_by": {"type": "array", "items": {"type": "integer"}, "description": "Numbers of issues that block this one."},
                    "blocks": {"type": "array", "items": {"type": "integer"}, "description": "Numbers of issues this one blocks."},
                    "remove_blocked_by": {"type": "array", "items": {"type": "integer"}, "description": "Numbers of issues that no longer block this one."},
                    "remove_blocks": {"type": "array", "items": {"type": "integer"}, "description": "Numbers of issues this one no longer blocks."},
                    "open": {"type": "boolean", "description": "false closes the issue, true reopens it."},
                },
                "required": ["number"],
            },
        },
    ])
}

fn number_of(arguments: &Value, tool: &str) -> Result<i64, ToolReply> {
    arguments.get("number").and_then(Value::as_i64).filter(|number| *number > 0).ok_or_else(|| ToolReply::invalid(&format!("{tool} needs number, the issue number as an integer.")))
}

fn when(at: chrono::DateTime<chrono::Utc>) -> String {
    at.format("%Y-%m-%d %H:%M UTC").to_string()
}

fn author(entry: &IssueEntry) -> String {
    entry.author.clone().unwrap_or_else(|| "the person".to_string())
}

fn status_word(text: Option<&str>) -> String {
    text.and_then(|text| parse_enum::<IssueStatus>(text).ok()).map(|status| enum_text(&status)).unwrap_or_default()
}

fn changes(entry: &IssueEntry, added: &str, removed: &str) -> String {
    [(!entry.added.is_empty()).then(|| format!("{added} {}", entry.added.join(", "))), (!entry.removed.is_empty()).then(|| format!("{removed} {}", entry.removed.join(", ")))].into_iter().flatten().collect::<Vec<_>>().join(" and ")
}

fn event_line(entry: &IssueEntry) -> String {
    let who = author(entry);
    let what = match entry.kind {
        IssueEntryKind::Comment => String::new(),
        IssueEntryKind::Status => format!("moved this from {} to {}", status_word(entry.from.as_deref()), status_word(entry.to.as_deref())),
        IssueEntryKind::Labels => changes(entry, "added", "removed"),
        IssueEntryKind::Branch => format!("linked branch {}", entry.to.clone().unwrap_or_default()),
        IssueEntryKind::Owner => format!("made {} the owner", entry.to.clone().unwrap_or_default()),
        IssueEntryKind::Estimate => match &entry.to {
            Some(estimate) => format!("set the release estimate to {estimate}"),
            None => "cleared the release estimate".to_string(),
        },
        IssueEntryKind::Project => match &entry.to {
            Some(project) => format!("moved this to project {project}"),
            None => "removed the project".to_string(),
        },
        IssueEntryKind::Title => format!("renamed this to {}", entry.to.clone().unwrap_or_default()),
        IssueEntryKind::Closed => "closed this".to_string(),
        IssueEntryKind::Reopened => "reopened this".to_string(),
        IssueEntryKind::Type => format!("changed the type from {} to {}", entry.from.clone().unwrap_or_default(), entry.to.clone().unwrap_or_default()),
        IssueEntryKind::Parent => match (&entry.from, &entry.to) {
            (_, Some(parent)) => format!("made this a sub-issue of {parent}"),
            (Some(parent), None) => format!("took this out of {parent}"),
            (None, None) => String::new(),
        },
        IssueEntryKind::SubIssues => changes(entry, "added sub-issue", "removed sub-issue"),
        IssueEntryKind::BlockedBy => changes(entry, "marked this blocked by", "removed blocked by"),
        IssueEntryKind::Blocks => changes(entry, "marked this as blocking", "removed blocking"),
    };

    format!("{who} {what} at {}", when(entry.created_at))
}

fn summary(issue: &IssueRow, group: &str, types: &[IssueType]) -> ApiResult<String> {
    let proto = issue.to_proto()?;
    let type_name = types.iter().find(|found| found.id == proto.type_id).map(|found| found.name.as_str()).unwrap_or("no type");
    let mut parts = vec![
        format!("#{} in {group}", proto.number),
        type_name.to_string(),
        if proto.open { "open".to_string() } else { "closed".to_string() },
        format!("status {}", enum_text(&proto.status)),
    ];

    if !proto.labels.is_empty() {
        parts.push(format!("labels {}", proto.labels.join(", ")));
    }

    if let Some(title) = &proto.owner_conversation_title {
        parts.push(format!("owner {title} ({})", proto.owner_conversation_id.map(|id| id.to_string()).unwrap_or_default()));
    }

    if let Some(estimate) = &proto.release_estimate {
        parts.push(format!("release estimate {estimate}"));
    }

    if let Some(author) = &proto.author {
        parts.push(format!("opened by {author}"));
    }

    if let Some(parent) = &proto.parent {
        parts.push(format!("sub-issue of #{}", parent.number));
    }

    if proto.sub_issues > 0 {
        parts.push(format!("{} of {} sub-issues done", proto.sub_issues_done, proto.sub_issues));
    }

    if !proto.blocked_by.is_empty() {
        parts.push(format!("blocked by {}", proto.blocked_by.iter().map(|blocker| format!("#{}", blocker.number)).collect::<Vec<_>>().join(", ")));
    }

    if !proto.blocks.is_empty() {
        parts.push(format!("blocks {}", proto.blocks.iter().map(|blocked| format!("#{}", blocked.number)).collect::<Vec<_>>().join(", ")));
    }

    parts.push(format!("{} comments", proto.comments));

    Ok(parts.join(" · "))
}

async fn issue_in_group(call: &ToolCall<'_>, owner: Uuid, group_id: Uuid, number: i64) -> ApiResult<Result<IssueRow, ToolReply>> {
    Ok(match group_issues::find_by_number(call.caller.state, owner, group_id, number).await? {
        Some(issue) => Ok(issue),
        None => Err(ToolReply::text(&format!("This group has no issue #{number}. List them with list_issues."), true)),
    })
}

async fn attach_images(call: &ToolCall<'_>, owner: Uuid, conversation_id: Uuid, body: &str, paths: &[String]) -> ApiResult<Result<String, String>> {
    let state = call.caller.state;
    let conversation = crate::store::find_owned(&state.pool, conversation_id, owner).await?;
    let mut body = body.to_string();
    let mut appended = Vec::new();

    for path in paths {
        let answer = match crate::git::relay(state, conversation.node_id, conversation.cwd.clone(), mycelium_proto::link::GitCommand::ReadFile { path: path.clone() }).await {
            Ok(answer) => answer,
            Err(error) => return Ok(Err(format!("Nothing was posted. {path} could not be read: {}", error.message()))),
        };
        let bytes = base64::engine::general_purpose::STANDARD.decode(answer["data"].as_str().unwrap_or_default()).map_err(ApiError::internal)?;

        if bytes.len() > crate::attachments::MAX_ATTACHMENT_BYTES {
            return Ok(Err(format!("Nothing was posted. {path} is larger than 20 MB.")));
        }

        let Some(media_type) = crate::attachments::image_media_type(&bytes) else {
            return Ok(Err(format!("Nothing was posted. {path} is not a PNG, JPEG or WebP image.")));
        };
        let (sha256, _, _) = crate::attachments::store(state, owner, &bytes, media_type).await?;
        let link = format!("]({path})");

        if body.contains(&link) {
            body = body.replace(&link, &format!("]({IMAGE_PREFIX}{sha256})"));
        } else {
            let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
            appended.push(group_issues::image_markdown(name, &sha256));
        }
    }

    if !appended.is_empty() {
        body = format!("{}\n\n{}", body.trim_end(), appended.join("\n\n"));
    }

    Ok(Ok(body))
}

fn owner_conversation(named: &str, conversation_id: Uuid) -> ApiResult<Uuid> {
    if named == "this" {
        return Ok(conversation_id);
    }

    Uuid::parse_str(named).map_err(|_| ApiError::bad_request("owner_invalid", "owner is a conversation id, or \"this\"."))
}

async fn type_named(state: &AppState, group_id: Uuid, group_name: &str, name: &str) -> ApiResult<IssueType> {
    if let Some(found) = crate::issue_types::named(state, group_id, name).await? {
        return Ok(found);
    }

    let known: Vec<String> = crate::issue_types::in_group(state, group_id).await?.into_iter().map(|found| found.name).collect();

    Err(ApiError::bad_request("type_invalid", format!("{group_name} has no type called {}. Its types are {}.", name.trim(), known.join(", "))))
}

async fn numbered(state: &AppState, owner: Uuid, group_id: Uuid, number: i64) -> ApiResult<IssueRow> {
    group_issues::find_by_number(state, owner, group_id, number).await?.ok_or_else(|| ApiError::bad_request("issue_unknown", format!("This group has no issue #{number}. List them with list_issues.")))
}

async fn target_group(state: &AppState, owner: Uuid, own: (Uuid, &str), named: Option<&str>) -> ApiResult<(Uuid, String)> {
    let (own_id, own_name) = own;
    let Some(named) = named else {
        return Ok((own_id, own_name.to_string()));
    };
    let found = sqlx::query_as::<_, (Uuid, String)>("select id, name from groups where owner = $1 and (id::text = $2 or lower(name) = lower($2)) order by created_at limit 1").bind(owner).bind(named).fetch_optional(&state.pool).await?;
    let Some((id, name)) = found else {
        return Err(ApiError::bad_request("group_unknown", format!("There is no group called {named}.")));
    };

    if id != own_id && !crate::group_connections::active(state, owner, own_id, id).await? {
        return Err(ApiError::bad_request("group_not_connected", format!("{own_name} is not connected to {name}. Ask the person to connect them in Settings, Agent connections.")));
    }

    Ok((id, name))
}

async fn project_named(state: &AppState, owner: Uuid, group_id: Uuid, named: &str) -> ApiResult<Uuid> {
    let found = sqlx::query_scalar::<_, Uuid>("select id from projects where owner = $1 and archived_at is null and (id::text = $2 or lower(name) = lower($2)) order by group_id = $3 desc nulls last, created_at limit 1")
        .bind(owner)
        .bind(named)
        .bind(group_id)
        .fetch_optional(&state.pool)
        .await?;

    found.ok_or_else(|| ApiError::bad_request("project_unknown", format!("There is no project called {named}. List projects with list_places.")))
}

async fn create(call: &ToolCall<'_>, owner: Uuid, conversation_id: Uuid, own: (Uuid, &str)) -> ApiResult<IssueRow> {
    let state = call.caller.state;
    let arguments = &call.arguments;
    let text = |key: &str| arguments.get(key).and_then(Value::as_str).map(str::trim).filter(|value| !value.is_empty());
    let (group_id, group_name) = target_group(state, owner, own, text("group")).await?;
    let type_id = match text("type") {
        Some(name) => Some(type_named(state, group_id, &group_name, name).await?.id),
        None => None,
    };
    let project_id = match text("project") {
        Some(named) => Some(project_named(state, owner, group_id, named).await?),
        None => None,
    };
    let owner_conversation_id = match text("owner") {
        Some(named) => Some(crate::store::find_owned(&state.pool, owner_conversation(named, conversation_id)?, owner).await?.id),
        None => None,
    };
    let status = match text("status") {
        Some(status) => parse_enum::<IssueStatus>(status).map_err(|_| ApiError::bad_request("status_invalid", "status is one of reported, building, releasing or live."))?,
        None => IssueStatus::Reported,
    };
    let parent = match arguments.get("parent").and_then(Value::as_i64) {
        Some(number) => Some(numbered(state, owner, group_id, number).await?),
        None => None,
    };
    let actor = Actor::agent(state, conversation_id).await?;
    let request = NewIssue {
        title: text("title").unwrap_or_default().to_string(),
        body: arguments.get("description").and_then(Value::as_str).unwrap_or_default().to_string(),
        labels: arguments.get("labels").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(String::from).collect(),
        project_id,
        type_id,
        status,
        owner_conversation_id,
        release_estimate: group_issues::clean_estimate(text("release_estimate").unwrap_or_default())?,
    };
    let opened = group_issues::open(state, owner, group_id, &actor, request).await?;

    if let Some(parent) = &parent {
        group_issues::set_parent(state, owner, &opened, &actor, Some(parent)).await?;
    }

    group_issues::publish(state, owner, opened.id).await?;

    Ok(opened)
}

pub async fn call(call: ToolCall<'_>) -> ApiResult<ToolReply> {
    let Some((conversation_id, _)) = call.caller.conversation().await? else {
        return Ok(ToolReply::text("Issues belong to a group. Use this tool from a conversation in a group.", true));
    };
    let Some((group_id, group_name)) = call.caller.group().await? else {
        return Ok(ToolReply::text("This conversation is in no group, and issues belong to a group. Nothing was done.", true));
    };
    let owner = call.caller.owner().await?;
    let state = call.caller.state;
    let arguments = &call.arguments;

    if call.tool == "list_issues" {
        let wanted = arguments.get("state").and_then(Value::as_str).unwrap_or("open");
        let words: Vec<String> = arguments.get("query").and_then(Value::as_str).unwrap_or_default().split_whitespace().map(str::to_lowercase).collect();
        let issues = group_issues::in_group(state, owner, Some(group_id)).await?;
        let types = crate::issue_types::in_group(state, group_id).await?;
        let lines: Vec<String> = issues
            .iter()
            .filter(|issue| wanted == "all" || (wanted == "open") == issue.open)
            .filter(|issue| {
                let text = format!("{} {}", issue.title, issue.body).to_lowercase();

                words.iter().all(|word| text.contains(word))
            })
            .map(|issue| Ok(format!("{} · {}", summary(issue, &group_name, &types)?, issue.title)))
            .collect::<ApiResult<_>>()?;

        return Ok(ToolReply::text(&if lines.is_empty() { format!("{group_name} has no {wanted} issues that match.") } else { lines.join("\n") }, false));
    }

    if call.tool == "create_issue" {
        if arguments.get("title").and_then(Value::as_str).is_none_or(|title| title.trim().is_empty()) {
            return Ok(ToolReply::invalid("create_issue needs title, a short title for the issue, and description, in Markdown."));
        }

        return Ok(match create(&call, owner, conversation_id, (group_id, &group_name)).await {
            Ok(opened) => ToolReply::text(&format!("Opened issue #{} \"{}\". Its number is {}.", opened.number, opened.title, opened.number), false),
            Err(error) => ToolReply::text(&format!("Nothing was opened. {}", error.message()), true),
        });
    }

    let number = match number_of(arguments, call.tool) {
        Ok(number) => number,
        Err(reply) => return Ok(reply),
    };
    let issue = match issue_in_group(&call, owner, group_id, number).await? {
        Ok(issue) => issue,
        Err(reply) => return Ok(reply),
    };

    match call.tool {
        "read_issue" => {
            let entries = group_issues::entries(state, issue.id).await?;
            let actor = Actor::agent(state, conversation_id).await?;
            group_issues::start_reply(state, owner, &issue, &entries, &actor).await?;
            let types = crate::issue_types::in_group(state, group_id).await?;
            let mut parts = vec![
                format!("Issue #{} \"{}\" · {}", issue.number, issue.title, summary(&issue, &group_name, &types)?),
                data_block("issue_description", &[("author", Some(issue.author_name.clone().unwrap_or_else(|| "the person".to_string()))), ("at", Some(when(issue.to_proto()?.created_at)))], &issue.body),
            ];

            for entry in &entries {
                parts.push(match entry.kind {
                    IssueEntryKind::Comment => data_block("issue_comment", &[("author", Some(author(entry))), ("at", Some(when(entry.created_at)))], &entry.body),
                    _ => event_line(entry),
                });
            }

            Ok(ToolReply::text(&parts.join("\n\n"), false))
        }
        "read_issue_image" => {
            let link = arguments.get("image").and_then(Value::as_str).unwrap_or_default().trim();
            let sha256 = link.rsplit('/').next().unwrap_or_default();
            let entries = group_issues::entries(state, issue.id).await?;
            let mentioned = std::iter::once(issue.body.as_str()).chain(entries.iter().map(|entry| entry.body.as_str())).any(|text| group_issues::images_in(text).iter().any(|found| found == sha256));

            if !mentioned {
                return Ok(ToolReply::text(&format!("Issue #{number} shows no image {link}. Use a link read_issue shows."), true));
            }

            let media_type = sqlx::query_scalar::<_, String>("select media_type from attachments where owner = $1 and sha256 = $2").bind(owner).bind(sha256).fetch_optional(&state.pool).await?;
            let bytes = tokio::fs::read(crate::attachments::path_of(state, sha256)).await;

            match (media_type, bytes) {
                (Some(media_type), Ok(bytes)) => Ok(ToolReply::Image { data: base64::engine::general_purpose::STANDARD.encode(bytes), media_type }),
                _ => Ok(ToolReply::text(&format!("The image {link} is no longer stored."), true)),
            }
        }
        "comment_on_issue" => {
            let body = arguments.get("body").and_then(Value::as_str).unwrap_or_default();
            let paths: Vec<String> = arguments.get("images").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::trim).filter(|path| !path.is_empty()).map(String::from).collect();

            if body.trim().is_empty() {
                return Ok(ToolReply::invalid("comment_on_issue needs body, the comment in Markdown."));
            }

            if paths.len() > MOST_IMAGES {
                return Ok(ToolReply::text(&format!("Nothing was posted. A comment can carry up to {MOST_IMAGES} images."), true));
            }

            let body = match attach_images(&call, owner, conversation_id, body, &paths).await? {
                Ok(body) => body,
                Err(message) => return Ok(ToolReply::text(&message, true)),
            };
            let actor = Actor::agent(state, conversation_id).await?;

            match group_issues::comment(state, owner, &issue, &actor, &body).await {
                Ok(_) => Ok(ToolReply::text(&format!("Commented on #{number}."), false)),
                Err(error) => Ok(ToolReply::text(error.message(), true)),
            }
        }
        "submit_result" => {
            let Some((prefix, comment_write_up)) = crate::duties::submission_settings(state, conversation_id).await? else {
                return Ok(ToolReply::text("Only a team agent submits results. Comment on the issue with comment_on_issue instead.", true));
            };
            let text_of = |key: &str| arguments.get(key).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty());
            let (Some(summary), Some(write_up)) = (text_of("summary"), text_of("write_up")) else {
                return Ok(ToolReply::invalid("submit_result needs summary, one line for the Ready for you list, and write_up, the write-up in Markdown."));
            };
            let branch = text_of("branch");
            let stale = arguments.get("stale").and_then(Value::as_bool).unwrap_or(false);

            if let Some(branch) = branch
                && !branch.starts_with(&prefix)
            {
                return Ok(ToolReply::text(&format!("Nothing was submitted. Give the branch you pushed through Mycelium, which starts with {prefix}; {branch} does not."), true));
            }

            let mut write_up_entry_id = None;

            if comment_write_up {
                let actor = Actor::agent(state, conversation_id).await?;

                match group_issues::comment(state, owner, &issue, &actor, write_up).await {
                    Ok(entry) => write_up_entry_id = Some(entry.id),
                    Err(error) => return Ok(ToolReply::text(&format!("Nothing was submitted. {}", error.message()), true)),
                }

                if let Some(branch) = branch {
                    group_issues::link_branch(state, owner, &issue, &actor, branch).await?;
                }
            }

            crate::duties::record_result(state, conversation_id, issue.id, branch, stale, summary, write_up, write_up_entry_id).await?;

            Ok(ToolReply::text(&format!("Submitted a result for #{number}. It is in your Ready for you list."), false))
        }
        "update_issue" => {
            let actor = Actor::agent(state, conversation_id).await?;
            let mut done = Vec::new();
            let labels_in = |key: &str| arguments.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(|label| label.trim().to_string()).filter(|label| !label.is_empty()).collect::<Vec<_>>();
            let added = labels_in("add_labels");
            let removed = labels_in("remove_labels");
            let outcome: ApiResult<()> = async {
                if let Some(label) = added.iter().find(|label| removed.iter().any(|other| other.eq_ignore_ascii_case(label))) {
                    return Err(ApiError::bad_request("label_conflict", format!("{label} is in both add_labels and remove_labels. Put it in one of them.")));
                }

                if let Some(status) = arguments.get("status").and_then(Value::as_str) {
                    let status = parse_enum::<IssueStatus>(status).map_err(|_| ApiError::bad_request("status_invalid", "status is one of reported, building, releasing or live."))?;
                    group_issues::set_status(state, owner, &issue, &actor, status).await?;
                    done.push(format!("status {}", enum_text(&status)));
                }

                if !added.is_empty() || !removed.is_empty() {
                    let kept = issue.labels.iter().filter(|label| !removed.iter().any(|other| other.eq_ignore_ascii_case(label)));
                    let labels = group_issues::clean_labels(&kept.chain(&added).cloned().collect::<Vec<_>>())?;
                    group_issues::set_labels(state, owner, &issue, &actor, labels).await?;
                    done.push("labels".to_string());
                }

                if let Some(estimate) = arguments.get("release_estimate").and_then(Value::as_str) {
                    group_issues::set_estimate(state, owner, &issue, &actor, group_issues::clean_estimate(estimate)?).await?;
                    done.push("release estimate".to_string());
                }

                if let Some(branch) = arguments.get("branch").and_then(Value::as_str) {
                    group_issues::link_branch(state, owner, &issue, &actor, branch).await?;
                    done.push(format!("branch {}", branch.trim()));
                }

                if let Some(named) = arguments.get("owner").and_then(Value::as_str).map(str::trim) {
                    group_issues::link_owner(state, owner, &issue, &actor, owner_conversation(named, conversation_id)?).await?;
                    done.push("owner".to_string());
                }

                if let Some(name) = arguments.get("type").and_then(Value::as_str) {
                    let chosen = type_named(state, group_id, &group_name, name).await?;
                    group_issues::set_type(state, owner, &issue, &actor, chosen.id).await?;
                    done.push(format!("type {}", chosen.name));
                }

                if let Some(parent) = arguments.get("parent") {
                    let parent = match parent.as_i64() {
                        Some(number) => Some(numbered(state, owner, group_id, number).await?),
                        None if parent.is_null() => None,
                        None => return Err(ApiError::bad_request("parent_invalid", "parent is an issue number, or null.")),
                    };
                    group_issues::set_parent(state, owner, &issue, &actor, parent.as_ref()).await?;
                    done.push("parent".to_string());
                }

                for (key, relation, linked, said) in [
                    ("blocked_by", IssueRelation::BlockedBy, true, "blocked by"),
                    ("blocks", IssueRelation::Blocks, true, "blocks"),
                    ("remove_blocked_by", IssueRelation::BlockedBy, false, "no longer blocked by"),
                    ("remove_blocks", IssueRelation::Blocks, false, "no longer blocks"),
                ] {
                    for number in arguments.get(key).and_then(Value::as_array).into_iter().flatten() {
                        let number = number.as_i64().ok_or_else(|| ApiError::bad_request("link_invalid", format!("{key} is a list of issue numbers.")))?;
                        let other = numbered(state, owner, group_id, number).await?;

                        if linked {
                            group_issues::link(state, owner, &issue, &other, relation, &actor).await?;
                        } else {
                            group_issues::unlink(state, owner, &issue, &other, relation, &actor).await?;
                        }

                        group_issues::publish(state, owner, other.id).await?;
                        done.push(format!("{said} #{number}"));
                    }
                }

                if let Some(open) = arguments.get("open").and_then(Value::as_bool) {
                    group_issues::set_open(state, owner, &issue, &actor, open).await?;
                    done.push(if open { "open" } else { "closed" }.to_string());
                }

                Ok(())
            }
            .await;

            if !done.is_empty() {
                group_issues::publish(state, owner, issue.id).await?;

                if let Some(before) = issue.parent() {
                    group_issues::publish(state, owner, before.id).await?;
                }
            }

            match (outcome, done.is_empty()) {
                (Err(error), true) => Ok(ToolReply::text(&format!("Nothing was changed. {}", error.message()), true)),
                (Err(error), false) => Ok(ToolReply::text(&format!("Changed {} on #{number}, then stopped: {}", done.join(", "), error.message()), true)),
                (Ok(()), true) => Ok(ToolReply::invalid("update_issue needs at least one of status, type, add_labels, remove_labels, release_estimate, branch, owner, parent, blocked_by, blocks, remove_blocked_by, remove_blocks or open.")),
                (Ok(()), false) => Ok(ToolReply::text(&format!("Changed {} on #{number}.", done.join(", ")), false)),
            }
        }
        _ => Ok(ToolReply::invalid("Unknown issue tool.")),
    }
}
