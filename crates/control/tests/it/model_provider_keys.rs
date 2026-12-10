use crate::common::{Server, serve};
use axum::Json;
use axum::Router;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use serde_json::{Value, json};

const FIRST_KEY: &str = "sk-subq-first-0123456789abcd";
const SECOND_KEY: &str = "sk-subq-second-0123456789wxyz";

fn fake_subq() -> Router {
    async fn models(headers: HeaderMap) -> Result<Json<Value>, StatusCode> {
        let bearer = headers.get("authorization").and_then(|value| value.to_str().ok()).map(str::to_string);

        match bearer.as_deref() {
            None => Ok(Json(json!({"data": []}))),
            Some(value) if value == format!("Bearer {FIRST_KEY}") => Ok(Json(json!({"data": [{"id": "savant"}]}))),
            Some(value) if value == format!("Bearer {SECOND_KEY}") => Ok(Json(json!({"data": [{"id": "savant"}, {"id": "savant-mini"}]}))),
            Some(_) => Err(StatusCode::UNAUTHORIZED),
        }
    }

    Router::new().route("/v1/models", get(models))
}

async fn keyless_provider(server: &Server) -> String {
    let base = serve(fake_subq()).await;
    let (status, provider) = server.user.json(server.user.post("/api/v1/model-providers").json(&json!({"kind": "openai_compatible", "name": "SubQ", "base_url": format!("{base}/v1")}))).await;
    assert_eq!(status, 201, "{provider}");
    assert_eq!(provider["key_hint"], Value::Null);

    format!("/api/v1/model-providers/{}", provider["id"].as_str().unwrap())
}

#[tokio::test]
async fn a_key_added_to_a_provider_is_kept_out_of_responses_and_its_models_are_refreshed() {
    let server = Server::start().await;
    let path = keyless_provider(&server).await;

    let (status, added) = server.user.json(server.user.patch(&path).json(&json!({"api_key": FIRST_KEY}))).await;
    let (_, listed) = server.user.json(server.user.get("/api/v1/model-providers")).await;

    assert_eq!(status, 200, "{added}");
    assert_eq!(added["key_hint"], "••••abcd");
    assert_eq!(added["models"], json!(["savant"]));
    assert_eq!(added["default_model"], "savant");
    assert!(!added.to_string().contains(FIRST_KEY));
    assert!(!listed.to_string().contains(FIRST_KEY));
}

#[tokio::test]
async fn replacing_a_key_stores_the_new_one_and_lists_the_models_it_reaches() {
    let server = Server::start().await;
    let path = keyless_provider(&server).await;
    server.user.json(server.user.patch(&path).json(&json!({"api_key": FIRST_KEY}))).await;

    let (status, replaced) = server.user.json(server.user.patch(&path).json(&json!({"api_key": SECOND_KEY}))).await;
    let (_, listed) = server.user.json(server.user.get("/api/v1/model-providers")).await;

    assert_eq!(status, 200, "{replaced}");
    assert_eq!(replaced["key_hint"], "••••wxyz");
    assert_eq!(replaced["models"], json!(["savant", "savant-mini"]));
    assert!(!listed.to_string().contains(SECOND_KEY));
    assert!(!listed.to_string().contains(FIRST_KEY));
}

#[tokio::test]
async fn a_key_the_provider_refuses_is_not_stored_and_a_blank_key_is_asked_for() {
    let server = Server::start().await;
    let path = keyless_provider(&server).await;
    server.user.json(server.user.patch(&path).json(&json!({"api_key": FIRST_KEY}))).await;

    let (refused_status, refused) = server.user.json(server.user.patch(&path).json(&json!({"api_key": "sk-subq-wrong-0000"}))).await;
    let (blank_status, blank) = server.user.json(server.user.patch(&path).json(&json!({"api_key": "  "}))).await;
    let (_, listed) = server.user.json(server.user.get("/api/v1/model-providers")).await;

    assert_eq!(refused_status, 400, "{refused}");
    assert!(!refused.to_string().contains("sk-subq-wrong-0000"));
    assert_eq!((blank_status, blank["message"].clone()), (400, json!("Enter an API key.")));
    assert_eq!(listed[0]["key_hint"], "••••abcd");
    assert_eq!(listed[0]["models"], json!(["savant"]));
}
