use crate::artefacts_app::{StoredConnection, refused, sync_groups};
use crate::artefacts_cards;
use crate::artefacts_client::{Access, ArtefactsError, ListedCollection, ListedGroup, PageNow, ToolAnswer, host_of};
use crate::artefacts_live;
use crate::artifacts::{content_from, media_type_of_path};
use crate::error::{ApiError, ApiResult};
use crate::mcp::knowledge::INSTRUCTIONS_REFUSAL;
use crate::secrets::Sealed;
use crate::signed_calls::{self, Call};
use crate::state::AppState;
use crate::swarm;
use crate::team_roles;
use aws_lc_rs::signature::Ed25519KeyPair;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};
use uuid::Uuid;

const GROUP_NOT_MATCHED: &str = "This chat's group is not matched";
const MOST_AGENT_CHARACTERS: usize = 200;
const CREATED_ARTEFACT: &str = "(artefact ";
const WAITING_SUGGESTION: &str = "(suggestion ";
const OPENING_LEVELS: [&str; 3] = ["view", "suggest", "edit"];

pub(crate) struct Signer {
    pub chat: Uuid,
    pub group: Option<Uuid>,
    pub agent: String,
}

fn field<'a>(arguments: &'a Value, name: &str) -> Option<&'a str> {
    arguments.get(name).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty())
}

pub(crate) fn refusal(tool: &str, arguments: &Value) -> Option<String> {
    if tool == "knowledge_read" {
        return field(arguments, "page").is_some_and(|page| page.starts_with("instructions:")).then(|| "Read an instructions page with get_instructions.".to_string());
    }

    if tool != "knowledge_write" {
        return None;
    }

    if field(arguments, "collection").is_none() || field(arguments, "title").is_none() || arguments.get("body").and_then(Value::as_str).is_none() {
        return Some("knowledge_write needs collection, title and body, strings.".to_string());
    }

    let page = field(arguments, "page");
    let parent = field(arguments, "parent");

    if [page, parent].into_iter().flatten().any(|id| id.starts_with("instructions:")) {
        return Some(INSTRUCTIONS_REFUSAL.to_string());
    }

    if [page, parent].into_iter().flatten().any(|id| Uuid::parse_str(id).is_err()) {
        return Some("Nothing was written. page and parent are page ids, from knowledge_search.".to_string());
    }

    if field(arguments, "base_edited_at").is_some_and(|base| DateTime::parse_from_rfc3339(base).is_err()) {
        return Some("Nothing was written. base_edited_at is the edited time knowledge_read gave, like 2026-12-24T09:00:00Z.".to_string());
    }

    (page.is_some() && parent.is_some()).then(|| "Nothing was written. Move a page in Artefacts. Leave out parent to change its text.".to_string())
}

pub(crate) fn mapped(tool: &str, arguments: Value, file: Option<&[u8]>, page: Option<&PageNow>) -> Result<(String, Value), String> {
    let mut fields: Map<String, Value> = arguments.as_object().cloned().unwrap_or_default();
    let mut name = tool.to_string();

    match tool {
        "create_artifact" | "update_artifact" => {
            let path = fields.remove("path").and_then(|path| path.as_str().map(|path| path.trim().to_string()));

            if let (Some(bytes), Some(path)) = (file, path) {
                let binary_kind = fields.get("kind").and_then(Value::as_str).is_some_and(|kind| kind.trim() == "file");

                match std::str::from_utf8(bytes) {
                    Ok(text) if !binary_kind => fields.insert("content".to_string(), json!(text)),
                    _ => fields.insert("content_base64".to_string(), json!(STANDARD.encode(bytes))),
                };

                if tool == "create_artifact" && fields.get("media_type").and_then(Value::as_str).is_none_or(|given| given.trim().is_empty()) {
                    fields.insert("media_type".to_string(), json!(media_type_of_path(&path)));
                }
            }
        }
        "design_set_artboard" => {
            fields.remove("path");

            if let Some(bytes) = file {
                fields.insert("html".to_string(), json!(String::from_utf8_lossy(bytes)));
            }
        }
        "read_artifact" => {
            fields.remove("save_to");
        }
        "request_artifact_access" => {
            name = "request_access".to_string();

            let mut request = Map::from_iter([("kind".to_string(), json!("artefact"))]);

            for (from, to) in [("artifact", "id"), ("permission", "access"), ("reason", "reason")] {
                if let Some(value) = fields.remove(from) {
                    request.insert(to.to_string(), value);
                }
            }

            fields = request;
        }
        "knowledge_write" => {
            let editing = field(&arguments, "page").is_some();
            let kept: &[&str] = if editing { &["page", "body", "reason"] } else { &["collection", "parent", "body", "reason"] };
            let mut written: Map<String, Value> = kept.iter().filter_map(|kept| fields.get(*kept).filter(|value| !value.is_null()).map(|value| (kept.to_string(), value.clone()))).collect();

            written.insert("title".to_string(), json!(field(&arguments, "title").unwrap_or_default().replace(['\r', '\n'], " ")));

            if editing {
                let Some(page) = page else {
                    return Err("Nothing was written. That page could not be read.".to_string());
                };

                if page.is_instructions {
                    return Err(INSTRUCTIONS_REFUSAL.to_string());
                }

                let base = field(&arguments, "base_edited_at").and_then(|base| DateTime::parse_from_rfc3339(base).ok());

                if base.is_some_and(|base| base.timestamp_millis() < page.edited_at.timestamp_millis()) {
                    return Err("Nothing was written. This page was changed after you opened it. Open it again to see the newer text, then make your change.".to_string());
                }

                written.insert("base_version".to_string(), json!(page.version));
            }

            fields = written;
        }
        _ => {}
    }

    Ok((name, Value::Object(fields)))
}

fn open_to_every_group(groups: Option<&[ListedGroup]>, access: Option<&Access>) -> bool {
    let (Some(groups), Some(access)) = (groups, access) else {
        return false;
    };

    !groups.is_empty() && groups.iter().all(|group| access.readers.iter().any(|held| held.reader.kind == "group" && held.reader.id == group.id && OPENING_LEVELS.contains(&held.level.as_str())))
}

pub(crate) fn suggestion_in(text: &str) -> Option<&str> {
    text.split_once(WAITING_SUGGESTION)?.1.split(')').next()
}

pub(crate) async fn send(state: &AppState, stored: &StoredConnection, owner: Uuid, signer: &Signer, tool: &str, arguments: &Value) -> ApiResult<ToolAnswer> {
    let (Some(client), Some(network_token)) = (stored.client(state), stored.network_token.as_deref()) else {
        return Err(ApiError::from(ArtefactsError::Disconnected(host_of(stored.origin.as_deref().unwrap_or_default()))));
    };
    let signing_key = sqlx::query_scalar::<_, Sealed>("select signing_key from artefacts_connections where owner = $1").bind(owner).fetch_one(&state.pool).await?;
    let pkcs8 = STANDARD.decode(&*signing_key).map_err(ApiError::internal)?;
    let pair = Ed25519KeyPair::from_pkcs8(&pkcs8).map_err(ApiError::internal)?;
    let audience = format!("{}/mcp", client.origin);
    let network = stored.network.to_string();
    let group = signer.group.map(|group| group.to_string());
    let chat = signer.chat.to_string();
    let agent: String = signer.agent.chars().take(MOST_AGENT_CHARACTERS).collect();
    let call = Call { network: &network, audience: &audience, group: group.as_deref(), chat: &chat, agent: &agent, tool, arguments };
    let mut matched_again = false;

    loop {
        let signature = signed_calls::sign(&pair, &call, Utc::now().timestamp(), &Uuid::new_v4().to_string());
        let answered = client.call_tool(&state.hub.mcp_sessions, stored.network, network_token, &signature, tool, arguments).await;
        let answer = match answered {
            Ok(answer) => answer,
            Err(error) => return Err(refused(state, owner, error).await),
        };

        if !matched_again && answer.is_error && answer.text.starts_with(GROUP_NOT_MATCHED) {
            sync_groups(state, owner).await?;
            matched_again = true;

            continue;
        }

        return Ok(answer);
    }
}

pub(crate) async fn call(state: &AppState, stored: &StoredConnection, owner: Uuid, conversation_id: Uuid, tool: &str, arguments: Value) -> ApiResult<ToolAnswer> {
    let refused_here = |text: String| ToolAnswer { text, first: String::new(), is_error: true };

    if let Some(message) = refusal(tool, &arguments) {
        return Ok(refused_here(message));
    }

    let file_field = match tool {
        "create_artifact" | "update_artifact" => Some("content"),
        "design_set_artboard" => Some("html"),
        _ => None,
    };
    let file = match file_field.filter(|_| field(&arguments, "path").is_some()) {
        Some(name) => content_from(state, owner, conversation_id, &arguments, name).await?,
        None => None,
    };
    let client = stored.client(state);
    let edited = field(&arguments, "page").filter(|_| tool == "knowledge_write").and_then(|page| Uuid::parse_str(page).ok());
    let page = match (edited, client.as_ref()) {
        (Some(id), Some(client)) => {
            let read = client.page(id).await;

            match read {
                Ok(page) => Some(page),
                Err(error) => return Err(refused(state, owner, error).await),
            }
        }
        _ => None,
    };
    let title = field(&arguments, "title").filter(|_| tool == "knowledge_write").map(|title| title.replace(['\r', '\n'], " "));
    let parent = field(&arguments, "parent").and_then(|parent| Uuid::parse_str(parent).ok());
    let given = field(&arguments, "collection").filter(|_| tool == "knowledge_write").map(str::to_string);
    let called = |collection: &ListedCollection, wanted: &str| collection.id.to_string().eq_ignore_ascii_case(wanted) || collection.name.to_lowercase() == wanted.to_lowercase();
    let mut collection_name = given.clone();

    if let (Some(page), Some(given), Some(client)) = (page.as_ref(), given.as_deref(), client.as_ref()) {
        let listed = client.collections().await;
        let collections = match listed {
            Ok(collections) => collections,
            Err(error) => return Err(refused(state, owner, error).await),
        };
        let own = collections.iter().find(|collection| collection.id == page.collection_id && called(collection, given));
        let Some(own) = own else {
            let other = collections.iter().find(|collection| called(collection, given));
            let message = match other {
                Some(other) => format!("Nothing was written. That page is not in {}.", other.name),
                None => format!("Nothing was written. No collection called {given} is open here."),
            };

            return Ok(refused_here(message));
        };

        collection_name = Some(own.name.clone());
    }

    let (name, sent) = match mapped(tool, arguments, file.as_deref(), page.as_ref()) {
        Ok(mapped) => mapped,
        Err(message) => return Ok(refused_here(message)),
    };
    let author = swarm::author_of(state, conversation_id).await?;
    let signer = Signer { chat: conversation_id, group: author.group_id, agent: author.name.clone() };
    let answer = send(state, stored, owner, &signer, &name, &sent).await?;

    if answer.is_error {
        return Ok(answer);
    }

    let role_suggestion = suggestion_in(&answer.text).zip(edited.filter(|_| tool == "knowledge_write"));

    if let Some((suggestion, page_id)) = role_suggestion
        && let Some(role) = team_roles::pages_of(state, owner).await?.into_iter().find(|role| role.id == page_id)
    {
        artefacts_live::expect_decision(state, suggestion, owner, conversation_id, &format!("{} role", role.title), true).await?;
    }

    let saved_title = title.filter(|_| !answer.text.contains(WAITING_SUGGESTION));

    if let (Some(title), Some(given), Some(client)) = (saved_title, given, client.as_ref()) {
        let mut inherited = edited.or(parent).map(|page| ("page", page));

        if edited.is_none() {
            let listed = client.collections().await.unwrap_or_default();
            let mut matching = listed.iter().filter(|collection| called(collection, &given));

            if let (Some(found), None) = (matching.next(), matching.next()) {
                collection_name = Some(found.name.clone());
                inherited = inherited.or(Some(("collection", found.id)));
            }
        }

        let access = match inherited {
            Some((kind, id)) => client.access(kind, id).await.ok(),
            None => None,
        };
        let groups = client.groups().await.ok();
        let post = format!("{} wrote {title} in {}", author.name, collection_name.unwrap_or(given));
        let mut author = author;

        if !open_to_every_group(groups.as_deref(), access.as_ref()) {
            author.group_id = None;
        }

        swarm::insert_post(state, owner, author, &post).await?;
    }

    let created = answer
        .first
        .split_once(CREATED_ARTEFACT)
        .filter(|_| tool == "create_artifact")
        .and_then(|(_, rest)| rest.split(',').next())
        .and_then(|id| Uuid::parse_str(id).ok());

    if let Some(id) = created {
        let published = artefacts_cards::changed(state, owner, stored, id).await;

        if let Err(error) = published {
            tracing::warn!("could not show the artefact made in Artefacts: {}", error.message());
        }
    }

    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "7d0f2a4e-1b7c-4d52-9d0a-3c9b1e4f5a61";

    fn page_at(edited_at: &str, is_instructions: bool) -> PageNow {
        PageNow { collection_id: Uuid::nil(), version: 4, edited_at: edited_at.parse().unwrap(), is_instructions }
    }

    fn sent(tool: &str, arguments: Value, file: Option<&[u8]>) -> (String, Value) {
        mapped(tool, arguments, file, None).unwrap()
    }

    #[test]
    fn a_page_is_open_to_every_group_only_when_each_group_can_open_it() {
        let (atlas, orion) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let groups = [ListedGroup { id: atlas }, ListedGroup { id: orion }];
        let access = |levels: &[(Uuid, &str)]| -> Access { serde_json::from_value(json!({"readers": levels.iter().map(|(id, level)| json!({"reader": {"kind": "group", "id": id}, "level": level})).collect::<Vec<Value>>()})).unwrap() };

        assert!(open_to_every_group(Some(&groups), Some(&access(&[(atlas, "view"), (orion, "edit")]))));
        assert!(!open_to_every_group(Some(&groups), Some(&access(&[(atlas, "edit")]))));
        assert!(!open_to_every_group(Some(&groups), Some(&access(&[(atlas, "edit"), (orion, "none")]))));
        assert!(!open_to_every_group(Some(&groups), Some(&access(&[(atlas, "edit"), (orion, "unknown")]))));
        assert!(!open_to_every_group(Some(&[]), Some(&access(&[]))));
    }

    #[test]
    fn a_failed_read_of_the_groups_or_the_access_hides_the_group() {
        let groups = [ListedGroup { id: Uuid::from_u128(1) }];
        let access = Access { readers: Vec::new() };

        assert!(!open_to_every_group(Some(&groups), None));
        assert!(!open_to_every_group(None, Some(&access)));
    }

    #[test]
    fn a_text_artefact_made_from_a_path_is_sent_as_content_and_never_with_the_path() {
        let (name, arguments) = sent("create_artifact", json!({"kind": "page", "title": "Atlas", "path": "atlas.html"}), Some(b"<p>Atlas</p>"));

        assert_eq!(name, "create_artifact");
        assert_eq!(arguments, json!({"kind": "page", "title": "Atlas", "content": "<p>Atlas</p>", "media_type": "application/octet-stream"}));
    }

    #[test]
    fn a_file_made_from_a_path_is_sent_as_base64_with_the_media_type_guessed_from_the_path() {
        let (_, arguments) = sent("create_artifact", json!({"kind": "file", "title": "Atlas", "path": "atlas.csv"}), Some(b"a,b"));

        assert_eq!(arguments, json!({"kind": "file", "title": "Atlas", "content_base64": "YSxi", "media_type": "text/csv"}));
    }

    #[test]
    fn a_media_type_the_agent_gives_is_kept() {
        let (_, arguments) = sent("create_artifact", json!({"kind": "file", "title": "Atlas", "path": "atlas.csv", "media_type": "application/pdf"}), Some(b"%PDF"));

        assert_eq!(arguments["media_type"], "application/pdf");
    }

    #[test]
    fn content_given_as_text_is_left_as_it_is() {
        let given = json!({"kind": "markdown", "title": "Atlas", "content": "# Atlas"});

        assert_eq!(sent("create_artifact", given.clone(), None).1, given);
    }

    #[test]
    fn an_update_from_a_path_sends_text_as_content_and_other_bytes_as_base64() {
        let (_, text) = sent("update_artifact", json!({"artifact": "a", "path": "atlas.md", "note": "n"}), Some(b"# Atlas"));
        let (_, bytes) = sent("update_artifact", json!({"artifact": "a", "path": "atlas.png"}), Some(&[0x89, 0x50, 0xff]));

        assert_eq!(text, json!({"artifact": "a", "note": "n", "content": "# Atlas"}));
        assert_eq!(bytes, json!({"artifact": "a", "content_base64": "iVD/"}));
    }

    #[test]
    fn an_artboard_path_becomes_html() {
        let (_, arguments) = sent("design_set_artboard", json!({"artifact": "a", "path": "board.html", "name": "Home"}), Some(b"<main></main>"));

        assert_eq!(arguments, json!({"artifact": "a", "name": "Home", "html": "<main></main>"}));
    }

    #[test]
    fn save_to_is_not_sent() {
        assert_eq!(sent("read_artifact", json!({"artifact": "a", "save_to": "atlas.html"}), None).1, json!({"artifact": "a"}));
    }

    #[test]
    fn finding_feedback_and_removal_are_sent_unchanged() {
        for (tool, arguments) in [("find_artifacts", json!({"query": "atlas"})), ("read_artifact_feedback", json!({"artifact": "a"})), ("design_remove_item", json!({"artifact": "a", "item": "a1"}))] {
            assert_eq!(sent(tool, arguments.clone(), None), (tool.to_string(), arguments));
        }
    }

    #[test]
    fn an_access_request_is_sent_as_a_request_for_an_artefact() {
        let (name, arguments) = sent("request_artifact_access", json!({"artifact": "a", "permission": "edit", "reason": "To fix it"}), None);

        assert_eq!(name, "request_access");
        assert_eq!(arguments, json!({"kind": "artefact", "id": "a", "access": "edit", "reason": "To fix it"}));
    }

    #[test]
    fn searching_and_reading_knowledge_are_sent_unchanged() {
        for (tool, arguments) in [("knowledge_search", json!({"query": "release", "collection": "Runbooks"})), ("knowledge_read", json!({"page": PAGE}))] {
            assert_eq!(refusal(tool, &arguments), None);
            assert_eq!(sent(tool, arguments.clone(), None), (tool.to_string(), arguments));
        }
    }

    #[test]
    fn a_new_page_is_sent_with_its_collection_parent_title_body_and_reason() {
        let given = json!({"collection": "Runbooks", "parent": PAGE, "title": "Atlas\nrunbook", "body": "Body", "reason": "Why", "base_edited_at": "2026-12-24T09:00:00Z"});

        assert_eq!(refusal("knowledge_write", &given), None);
        assert_eq!(sent("knowledge_write", given, None).1, json!({"collection": "Runbooks", "parent": PAGE, "title": "Atlas runbook", "body": "Body", "reason": "Why"}));
    }

    #[test]
    fn an_edit_is_sent_with_the_version_of_the_page_as_it_is_now() {
        let given = json!({"collection": "Runbooks", "page": PAGE, "title": "Atlas", "body": "Body", "base_edited_at": "2026-12-24T09:00:00.500Z"});
        let now = page_at("2026-12-24T09:00:00.500999Z", false);

        let (_, arguments) = mapped("knowledge_write", given, None, Some(&now)).unwrap();

        assert_eq!(arguments, json!({"page": PAGE, "title": "Atlas", "body": "Body", "base_version": 4}));
    }

    #[test]
    fn an_edit_based_on_an_older_time_is_refused() {
        let given = json!({"collection": "Runbooks", "page": PAGE, "title": "Atlas", "body": "Body", "base_edited_at": "2026-12-24T09:00:00Z"});

        let refused = mapped("knowledge_write", given, None, Some(&page_at("2026-12-24T09:00:00.001Z", false))).unwrap_err();

        assert!(refused.contains("changed after you opened it"), "{refused}");
    }

    #[test]
    fn an_instructions_page_is_refused_by_its_mark_and_by_its_id() {
        let marked = json!({"collection": "Runbooks", "page": PAGE, "title": "Atlas", "body": "Body"});
        let named = json!({"collection": "Runbooks", "page": "instructions:global", "title": "Atlas", "body": "Body"});

        assert_eq!(mapped("knowledge_write", marked, None, Some(&page_at("2026-12-24T09:00:00Z", true))).unwrap_err(), INSTRUCTIONS_REFUSAL);
        assert_eq!(refusal("knowledge_write", &named).as_deref(), Some(INSTRUCTIONS_REFUSAL));
        assert_eq!(refusal("knowledge_read", &json!({"page": "instructions:global"})).as_deref(), Some("Read an instructions page with get_instructions."));
    }

    #[test]
    fn a_parent_on_an_existing_page_is_refused() {
        let given = json!({"collection": "Runbooks", "page": PAGE, "parent": PAGE, "title": "Atlas", "body": "Body"});

        assert_eq!(refusal("knowledge_write", &given).as_deref(), Some("Nothing was written. Move a page in Artefacts. Leave out parent to change its text."));
    }
}
