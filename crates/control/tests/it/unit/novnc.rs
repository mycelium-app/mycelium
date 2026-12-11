use axum::extract::Path;
use axum::http::header;
use mycelium_control::test_support::novnc::*;

#[tokio::test]
async fn the_embed_page_can_only_be_framed_by_the_control_plane_itself() {
    let response = serve(Path("embed.html".to_string())).await;

    assert_eq!(response.headers()[header::CONTENT_SECURITY_POLICY], "frame-ancestors 'self'");
}
