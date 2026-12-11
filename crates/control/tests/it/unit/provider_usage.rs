use axum::Json;
use mycelium_control::test_support::provider_usage::*;
use axum::Router;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use serde_json::json;

#[tokio::test]
async fn key_spend_is_read_in_dollars_and_failed_or_invalid_readings_are_unknown() {
    async fn key(headers: HeaderMap) -> Result<Json<serde_json::Value>, StatusCode> {
        if headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            != Some("Bearer test-key")
        {
            return Err(StatusCode::UNAUTHORIZED);
        }

        Ok(Json(
            json!({"data":{"usage":12.3,"usage_daily":0.4,"usage_weekly":2.0,"usage_monthly":8.0,"limit_remaining":null,"limit":25.0,"limit_reset":"monthly"}}),
        ))
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/key", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route("/key", get(key))
                .route(
                    "/invalid",
                    get(|| async { Json(json!({"data":{"usage":-1.0}})) }),
                )
                .route(
                    "/negative",
                    get(|| async { Json(json!({"data":{"usage":1.0,"limit":-1.0}})) }),
                )
                .route(
                    "/exhausted",
                    get(|| async {
                        Json(json!({"data":{"usage":10.0,"limit_remaining":-0.1}}))
                    }),
                ),
        )
        .await
        .unwrap()
    });
    let http = mycelium_control::test_support::outbound::client().unwrap();
    let spend = fetch(&http, &address, "test-key").await.unwrap();
    assert_eq!(spend.total, 12.3);
    assert_eq!(spend.daily, Some(0.4));
    assert_eq!(spend.weekly, Some(2.0));
    assert_eq!(spend.monthly, Some(8.0));
    assert_eq!(spend.limit_remaining, None);
    assert_eq!(spend.limit, Some(25.0));
    assert_eq!(spend.limit_reset.as_deref(), Some("monthly"));
    assert!(fetch(&http, &address, "wrong-key").await.is_none());
    assert!(
        fetch(&http, &address.replace("/key", "/invalid"), "test-key")
            .await
            .is_none()
    );
    let exhausted = fetch(&http, &address.replace("/key", "/exhausted"), "test-key")
        .await
        .unwrap();
    assert_eq!(exhausted.limit_remaining, Some(-0.1));
    assert_eq!(exhausted.daily, None);
    assert_eq!(exhausted.limit, None);
    assert_eq!(exhausted.limit_reset, None);
    let negative = fetch(&http, &address.replace("/key", "/negative"), "test-key").await;
    assert!(negative.is_none());
    task.abort();
}
