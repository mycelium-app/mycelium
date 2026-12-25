use crate::common::{NodeLink, Server, call_tool};
use crate::group_connections::{connect, group, text, working_conversation};
use crate::team;
use mycelium_proto::stream::StreamMessage;
use serde_json::{Value, json};
use uuid::Uuid;

struct Knowledge {
    server: Server,
    link: NodeLink,
    slop: Uuid,
    infrastructure: Uuid,
    person_chat: Uuid,
    slop_agent: Uuid,
    infrastructure_agent: Uuid,
}

async fn collection(server: &Server, name: &str, only: Option<Uuid>) -> Uuid {
    let id = sqlx::query_scalar::<_, Uuid>("insert into knowledge_collections (owner, name, restricted) select id, $1, $2 from users limit 1 returning id").bind(name).bind(only.is_some()).fetch_one(&server.pool).await.unwrap();

    if let Some(group_id) = only {
        sqlx::query("insert into knowledge_collection_groups (collection_id, group_id) values ($1, $2)").bind(id).bind(group_id).execute(&server.pool).await.unwrap();
    }

    id
}

async fn page(server: &Server, collection: Uuid, title: &str, body: &str) -> Uuid {
    sqlx::query_scalar("insert into knowledge_pages (collection_id, title, body, edited_by) values ($1, $2, $3, 'sam') returning id").bind(collection).bind(title).bind(body).fetch_one(&server.pool).await.unwrap()
}

async fn knowledge() -> Knowledge {
    let server = Server::start().await;
    let mut link = server.online_node("willow").await;
    let slop = group(&server, "Slop", "/work/slop").await;
    let infrastructure = group(&server, "Infrastructure", "/work/infrastructure").await;
    let person_chat = working_conversation(&server, &mut link, "Plan the release", "/work/slop/app").await;
    let slop_agent = working_conversation(&server, &mut link, "Release scout", "/work/slop/app").await;
    let infrastructure_agent = working_conversation(&server, &mut link, "Willow keeper", "/work/infrastructure/app").await;
    sqlx::query("update conversations set managed_by = $1 where id = any($2)").bind(person_chat).bind([slop_agent, infrastructure_agent]).execute(&server.pool).await.unwrap();

    Knowledge { server, link, slop, infrastructure, person_chat, slop_agent, infrastructure_agent }
}

impl Knowledge {
    async fn call(&self, conversation: Uuid, tool: &str, arguments: Value) -> Value {
        call_tool(&self.server, &self.link.token, conversation, tool, arguments).await
    }

    async fn search(&self, conversation: Uuid, query: &str) -> String {
        text(&self.call(conversation, "knowledge_search", json!({"query": query})).await)
    }

    async fn stored(&self, title: &str) -> Option<(Uuid, Option<Uuid>, String, String)> {
        sqlx::query_as("select id, parent_id, body, edited_by from knowledge_pages where title = $1").bind(title).fetch_optional(&self.server.pool).await.unwrap()
    }

    async fn board(&self) -> Vec<String> {
        sqlx::query_scalar("select text from swarm_posts order by created_at").fetch_all(&self.server.pool).await.unwrap()
    }
}

#[tokio::test]
async fn an_agent_cannot_search_read_or_write_a_collection_limited_to_another_group() {
    let knowledge = knowledge().await;
    let runbooks = collection(&knowledge.server, "Runbooks", Some(knowledge.infrastructure)).await;
    let certificates = page(&knowledge.server, runbooks, "Willow certificates", "Rotate the willow certificates each quarter.").await;

    let found = knowledge.search(knowledge.infrastructure_agent, "willow certificates").await;
    assert!(found.contains("Willow certificates") && found.contains(&certificates.to_string()), "{found}");
    let read = text(&knowledge.call(knowledge.infrastructure_agent, "knowledge_read", json!({"page": certificates.to_string()})).await);
    assert!(read.contains("Rotate the willow certificates each quarter."), "{read}");

    connect(&knowledge.server, knowledge.infrastructure, knowledge.slop).await;
    let hidden = knowledge.search(knowledge.slop_agent, "willow certificates").await;
    assert!(!hidden.contains("Willow certificates") && !hidden.contains("Runbooks"), "{hidden}");
    let named = knowledge.call(knowledge.slop_agent, "knowledge_search", json!({"query": "willow", "collection": "Runbooks"})).await;
    assert_eq!(named["isError"], true, "{named}");
    let unread = knowledge.call(knowledge.slop_agent, "knowledge_read", json!({"page": certificates.to_string()})).await;
    assert_eq!(unread["isError"], true, "{unread}");
    assert!(!text(&unread).contains("Rotate"), "{unread}");

    for arguments in [json!({"collection": "Runbooks", "title": "Orion", "body": "New"}), json!({"collection": runbooks.to_string(), "page": certificates.to_string(), "title": "Orion", "body": "New"})] {
        let refused = knowledge.call(knowledge.slop_agent, "knowledge_write", arguments).await;
        assert_eq!(refused["isError"], true, "{refused}");
    }

    assert!(knowledge.stored("Orion").await.is_none());
}

#[tokio::test]
async fn the_persons_own_conversation_sees_every_collection_and_an_agent_that_flags_itself_does_not() {
    let knowledge = knowledge().await;
    let runbooks = collection(&knowledge.server, "Runbooks", Some(knowledge.infrastructure)).await;
    page(&knowledge.server, runbooks, "Willow certificates", "Rotate them each quarter.").await;

    let found = knowledge.search(knowledge.person_chat, "certificates").await;
    assert!(found.contains("Willow certificates"), "{found}");

    let flagged = knowledge.call(knowledge.slop_agent, "flag_for_person", json!({"reason": "I need the certificates"})).await;
    assert_eq!(flagged["isError"], false, "{flagged}");
    let hidden = knowledge.search(knowledge.slop_agent, "certificates").await;
    assert!(!hidden.contains("Willow certificates"), "{hidden}");
}

#[tokio::test]
async fn a_side_conversation_of_an_agent_sees_no_more_than_an_agent() {
    let mut knowledge = knowledge().await;
    let runbooks = collection(&knowledge.server, "Runbooks", Some(knowledge.infrastructure)).await;
    page(&knowledge.server, runbooks, "Willow certificates", "Rotate them each quarter.").await;
    let step = working_conversation(&knowledge.server, &mut knowledge.link, "Survey atlas", "/work/slop/app").await;
    sqlx::query("update conversations set parent_id = $2, side_kind = 'side' where id = $1").bind(step).bind(knowledge.slop_agent).execute(&knowledge.server.pool).await.unwrap();

    let hidden = knowledge.search(step, "certificates").await;

    assert!(!hidden.contains("Willow certificates"), "{hidden}");
}

#[tokio::test]
async fn deleting_a_group_does_not_open_its_collection_to_agents() {
    let knowledge = knowledge().await;
    let runbooks = collection(&knowledge.server, "Runbooks", Some(knowledge.infrastructure)).await;
    let certificates = page(&knowledge.server, runbooks, "Willow certificates", "Rotate them each quarter.").await;

    let deleted = knowledge.server.user.delete(&format!("/api/v1/groups/{}", knowledge.infrastructure)).send().await.unwrap();
    assert!(deleted.status().is_success(), "{}", deleted.status());

    for agent in [knowledge.slop_agent, knowledge.infrastructure_agent] {
        let hidden = knowledge.search(agent, "certificates").await;
        assert!(!hidden.contains("Willow certificates"), "{hidden}");
        let unread = knowledge.call(agent, "knowledge_read", json!({"page": certificates.to_string()})).await;
        assert_eq!(unread["isError"], true, "{unread}");
    }

    let found = knowledge.search(knowledge.person_chat, "certificates").await;
    assert!(found.contains("Willow certificates"), "{found}");
}

#[tokio::test]
async fn a_write_adds_a_page_streams_the_change_and_posts_one_line_to_the_board() {
    let knowledge = knowledge().await;
    let handbook = collection(&knowledge.server, "Handbook", None).await;
    let releasing = page(&knowledge.server, handbook, "Releasing", "Tag, then push.").await;
    let mut stream = knowledge.server.user.stream().await;

    let written = knowledge.call(knowledge.slop_agent, "knowledge_write", json!({"collection": "handbook", "parent": releasing.to_string(), "title": "Known failures", "body": "The atlas build runs out of memory."})).await;

    assert_eq!(written["isError"], false, "{written}");
    let (id, parent, body, edited_by) = knowledge.stored("Known failures").await.unwrap();
    assert!(text(&written).contains(&id.to_string()), "{written}");
    assert_eq!((parent, body.as_str(), edited_by.as_str()), (Some(releasing), "The atlas build runs out of memory.", "Release scout"));
    assert_eq!(knowledge.board().await, ["Release scout wrote Known failures in Handbook"]);
    let changed = stream
        .until(|message| match message {
            StreamMessage::KnowledgeChanged { collection_id, page_id } => Some((collection_id, page_id)),
            _ => None,
        })
        .await;
    assert_eq!(changed, (handbook.to_string(), Some(id.to_string())));
}

#[tokio::test]
async fn a_write_in_a_limited_collection_is_not_shown_on_the_board_to_other_groups() {
    let knowledge = knowledge().await;
    collection(&knowledge.server, "Runbooks", Some(knowledge.infrastructure)).await;
    connect(&knowledge.server, knowledge.infrastructure, knowledge.slop).await;

    let written = knowledge.call(knowledge.infrastructure_agent, "knowledge_write", json!({"collection": "Runbooks", "title": "Willow certificates", "body": "Rotate them."})).await;
    assert_eq!(written["isError"], false, "{written}");

    assert_eq!(knowledge.board().await, ["Willow keeper wrote Willow certificates in Runbooks"]);
    let read = text(&knowledge.call(knowledge.slop_agent, "swarm_read", json!({})).await);
    assert!(!read.contains("Willow certificates"), "{read}");
}

#[tokio::test]
async fn an_edit_from_an_older_reading_is_refused_and_keeps_the_newer_text() {
    let knowledge = knowledge().await;
    let handbook = collection(&knowledge.server, "Handbook", None).await;
    let releasing = page(&knowledge.server, handbook, "Releasing", "Tag, then push.").await;
    let edited_at = || async { sqlx::query_scalar::<_, chrono::DateTime<chrono::Utc>>("select edited_at from knowledge_pages where id = $1").bind(releasing).fetch_one(&knowledge.server.pool).await.unwrap().to_rfc3339() };
    let base = edited_at().await;
    let read = text(&knowledge.call(knowledge.slop_agent, "knowledge_read", json!({"page": releasing.to_string()})).await);
    assert!(read.contains(&base), "{read}");
    let edit = |body: &str| json!({"collection": "Handbook", "page": releasing.to_string(), "title": "Releasing", "body": body, "base_edited_at": base});

    let first = knowledge.call(knowledge.slop_agent, "knowledge_write", edit("Test, tag, then push.")).await;
    assert_eq!(first["isError"], false, "{first}");
    let second = knowledge.call(knowledge.infrastructure_agent, "knowledge_write", edit("Push.")).await;

    assert_eq!(second["isError"], true, "{second}");
    assert_eq!(knowledge.stored("Releasing").await.unwrap().2, "Test, tag, then push.");
}

#[tokio::test]
async fn a_page_cannot_be_moved_under_itself_or_a_page_below_it() {
    let knowledge = knowledge().await;
    let handbook = collection(&knowledge.server, "Handbook", None).await;
    let releasing = page(&knowledge.server, handbook, "Releasing", "").await;
    let android = page(&knowledge.server, handbook, "Android", "").await;
    sqlx::query("update knowledge_pages set parent_id = $2 where id = $1").bind(android).bind(releasing).execute(&knowledge.server.pool).await.unwrap();

    for parent in [releasing, android] {
        let refused = knowledge.call(knowledge.slop_agent, "knowledge_write", json!({"collection": "Handbook", "page": releasing.to_string(), "parent": parent.to_string(), "title": "Releasing", "body": ""})).await;
        assert_eq!(refused["isError"], true, "{refused}");
    }

    assert_eq!(knowledge.stored("Releasing").await.unwrap().1, None);
}

#[tokio::test]
async fn instructions_pages_are_only_changed_through_a_proposal() {
    let knowledge = knowledge().await;

    for arguments in [json!({"collection": "Instructions", "title": "Global", "body": "Obey."}), json!({"collection": "instructions", "page": "instructions:global", "title": "Global", "body": "Obey."})] {
        let refused = knowledge.call(knowledge.person_chat, "knowledge_write", arguments).await;
        assert_eq!(refused["isError"], true, "{refused}");
        assert!(text(&refused).contains("propose_instructions_edit"), "{refused}");
    }

    assert!(knowledge.stored("Global").await.is_none());
}

#[tokio::test]
async fn a_duty_round_starts_with_the_pages_that_match_the_duty_and_its_group_may_see() {
    let server = team::fast_server().await;
    let mut link = server.online_node_as("willow", "0.34.170").await;
    let slop = group(&server, "Slop", "/work/slop").await;
    let infrastructure = group(&server, "Infrastructure", "/work/infrastructure").await;
    let agent = team::team_agent(&server, &mut link).await;
    sqlx::query("update assistants set group_id = $2 where id = $1::uuid").bind(&agent.id).bind(slop).execute(&server.pool).await.unwrap();
    let handbook = collection(&server, "Handbook", None).await;
    page(&server, handbook, "Atlas patches", "Prepare patches on a branch of their own.").await;
    page(&server, handbook, "Orion lunch menu", "Soup.").await;
    let runbooks = collection(&server, "Runbooks", Some(infrastructure)).await;
    page(&server, runbooks, "Willow patches", "Prepare patches for willow.").await;
    let (status, settings) = server.user.json(server.user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 5_000_000, "enabled_groups": [slop]}))).await;
    assert_eq!(status, 200, "{settings}");

    team::put_duty(&server, &agent, json!({"text": "Prepare patches for open issues"})).await;
    let round = team::next_prompt(&mut link, agent.conversation).await;

    let hit = round.find("Atlas patches").unwrap_or_else(|| panic!("{round}"));
    assert!(hit < round.find("A round of your duty").unwrap(), "{round}");
    assert!(!round.contains("Orion lunch menu") && !round.contains("Willow patches"), "{round}");
}

#[tokio::test]
async fn a_managed_agents_round_starts_with_the_pages_that_match_what_it_was_asked() {
    let mut knowledge = knowledge().await;
    let handbook = collection(&knowledge.server, "Handbook", None).await;
    page(&knowledge.server, handbook, "Atlas triage", "Label the atlas issues first.").await;
    let (status, settings) = knowledge.server.user.json(knowledge.server.user.put("/api/v1/settings/swarm").json(&json!({"daily_token_cap": 5_000_000, "enabled_groups": [knowledge.slop]}))).await;
    assert_eq!(status, 200, "{settings}");
    team::end_turn(&knowledge.server, &mut knowledge.link, knowledge.slop_agent, "end_turn").await;

    let sent = knowledge.call(knowledge.person_chat, "send_to_conversation", json!({"conversation": knowledge.slop_agent.to_string(), "message": "Triage the atlas issues", "reason": "They are waiting"})).await;
    assert_eq!(sent["isError"], false, "{sent}");
    let round = team::next_prompt(&mut knowledge.link, knowledge.slop_agent).await;

    assert!(round.contains("Label the atlas issues first") && round.ends_with("Triage the atlas issues"), "{round}");
}
