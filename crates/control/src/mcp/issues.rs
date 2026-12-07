use super::call::{ToolCall, ToolReply, data_block};
use crate::error::{ApiError, ApiResult};
use crate::group_issues::{self, Actor, IMAGE_PREFIX, IssueRow};
use crate::store::{enum_text, parse_enum};
use base64::Engine;
use mycelium_proto::api::{IssueEntry, IssueEntryKind, IssueStatus};
use serde_json::{Value, json};
use uuid::Uuid;

const MOST_IMAGES: usize = 10;

pub fn definitions() -> Value {
    json!([
        {
            "name": "list_issues",
            "description": "List the issues of this conversation's group, newest first: number, state, status, title, labels and comment count. The person writes issues; you read them, comment and move them. Read one with read_issue.",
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
            "description": "Add a Markdown comment to an issue of this conversation's group, to answer the person or report progress. It renders like a virtual message: ![description](artifact:<id>) or ![description](artifact:<id>#<artboard id>) shows an artefact or one artboard, images on consecutive lines form a gallery, callouts, task lists and footnotes render, and a mycelium-ui block shows its components, where a send_message button posts its text as the person's next comment on the issue. You cannot edit or delete comments, and you cannot create, close or delete issues: those are the person's.",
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
            "name": "update_issue",
            "description": "Move an issue of this conversation's group along: set its status, add labels, set its release estimate, link a branch, or make a conversation its owner. Each change shows in the issue's timeline. Labels can only be added.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "number": {"type": "integer", "description": "The issue number."},
                    "status": {"type": "string", "enum": ["reported", "building", "releasing", "live"]},
                    "add_labels": {"type": "array", "items": {"type": "string"}, "description": "Labels to add."},
                    "release_estimate": {"type": "string", "description": "When it is expected to ship, such as 14:30 UTC, with the release it ships in. An empty string clears it."},
                    "branch": {"type": "string", "description": "A branch that carries the work."},
                    "owner": {"type": "string", "description": "The id of the conversation that owns the work, or \"this\" for this conversation."},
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

fn event_line(entry: &IssueEntry) -> String {
    let who = author(entry);
    let what = match entry.kind {
        IssueEntryKind::Comment => String::new(),
        IssueEntryKind::Status => format!("moved this from {} to {}", status_word(entry.from.as_deref()), status_word(entry.to.as_deref())),
        IssueEntryKind::Labels => [(!entry.added.is_empty()).then(|| format!("added {}", entry.added.join(", "))), (!entry.removed.is_empty()).then(|| format!("removed {}", entry.removed.join(", ")))].into_iter().flatten().collect::<Vec<_>>().join(" and "),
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
    };

    format!("{who} {what} at {}", when(entry.created_at))
}

fn summary(issue: &IssueRow, group: &str) -> ApiResult<String> {
    let proto = issue.to_proto()?;
    let mut parts = vec![
        format!("#{} in {group}", proto.number),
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
        let lines: Vec<String> = issues
            .iter()
            .filter(|issue| wanted == "all" || (wanted == "open") == issue.open)
            .filter(|issue| {
                let text = format!("{} {}", issue.title, issue.body).to_lowercase();

                words.iter().all(|word| text.contains(word))
            })
            .map(|issue| Ok(format!("{} · {}", summary(issue, &group_name)?, issue.title)))
            .collect::<ApiResult<_>>()?;

        return Ok(ToolReply::text(&if lines.is_empty() { format!("{group_name} has no {wanted} issues that match.") } else { lines.join("\n") }, false));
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
            let mut parts = vec![
                format!("Issue #{} \"{}\" · {}", issue.number, issue.title, summary(&issue, &group_name)?),
                data_block("issue_description", &[("author", Some("the person".to_string())), ("at", Some(when(issue.to_proto()?.created_at)))], &issue.body),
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
        "update_issue" => {
            let actor = Actor::agent(state, conversation_id).await?;
            let mut done = Vec::new();
            let outcome: ApiResult<()> = async {
                if let Some(status) = arguments.get("status").and_then(Value::as_str) {
                    let status = parse_enum::<IssueStatus>(status).map_err(|_| ApiError::bad_request("status_invalid", "status is one of reported, building, releasing or live."))?;
                    group_issues::set_status(state, owner, &issue, &actor, status).await?;
                    done.push(format!("status {}", enum_text(&status)));
                }

                if let Some(added) = arguments.get("add_labels").and_then(Value::as_array) {
                    let added: Vec<String> = added.iter().filter_map(Value::as_str).map(String::from).collect();
                    let labels = group_issues::clean_labels(&issue.labels.iter().cloned().chain(added).collect::<Vec<_>>())?;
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
                    let target = if named == "this" { conversation_id } else { Uuid::parse_str(named).map_err(|_| ApiError::bad_request("owner_invalid", "owner is a conversation id, or \"this\"."))? };
                    group_issues::link_owner(state, owner, &issue, &actor, target).await?;
                    done.push("owner".to_string());
                }

                Ok(())
            }
            .await;

            if !done.is_empty() {
                group_issues::publish(state, owner, issue.id).await?;
            }

            match (outcome, done.is_empty()) {
                (Err(error), true) => Ok(ToolReply::text(&format!("Nothing was changed. {}", error.message()), true)),
                (Err(error), false) => Ok(ToolReply::text(&format!("Changed {} on #{number}, then stopped: {}", done.join(", "), error.message()), true)),
                (Ok(()), true) => Ok(ToolReply::invalid("update_issue needs at least one of status, add_labels, release_estimate, branch or owner.")),
                (Ok(()), false) => Ok(ToolReply::text(&format!("Changed {} on #{number}.", done.join(", ")), false)),
            }
        }
        _ => Ok(ToolReply::invalid("Unknown issue tool.")),
    }
}
