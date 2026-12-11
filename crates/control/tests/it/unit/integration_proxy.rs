use axum::http::Method;
use mycelium_control::test_support::chat_tool_servers::ApiSurface;
use uuid::Uuid;
use mycelium_control::test_support::integration_proxy::*;

const OUTLINE: ApiSurface = ApiSurface { path: "/api/", post_reads: &["list", "info", "search", "search_titles", "drafts", "viewed", "archived", "deleted", "documents"] };

#[test]
fn outline_post_endpoints_that_only_read_count_as_reads() {
    assert!(is_read(&OUTLINE, &Method::POST, "documents.list"));
    assert!(is_read(&OUTLINE, &Method::POST, "documents.search"));
    assert!(is_read(&OUTLINE, &Method::POST, "collections.documents"));
    assert!(!is_read(&OUTLINE, &Method::POST, "documents.create"));
    assert!(!is_read(&OUTLINE, &Method::DELETE, "documents.info"));
    assert!(is_read(&OUTLINE, &Method::GET, "anything"));
}

#[test]
fn only_proxy_paths_name_a_server() {
    let id = Uuid::new_v4();

    assert_eq!(server_of(&format!("/api/v1/integrations/{id}/proxy/documents.list")), Some(id));
    assert_eq!(server_of(&format!("/api/v1/chat-tool-servers/{id}")), None);
}

#[test]
fn dot_segments_are_refused_however_they_are_written() {
    assert!(climbs_out("../auth.info"));
    assert!(climbs_out("documents.list/../../auth.info"));
    assert!(climbs_out("%2e%2e/auth.info"));
    assert!(climbs_out("a%2F..%2Fb"));
    assert!(!climbs_out("documents.list"));
    assert!(!climbs_out("files/a..b"));
}
