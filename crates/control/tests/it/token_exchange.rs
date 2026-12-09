use crate::common::Server;
use axum::routing::get;
use axum::{Json, Router};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value, json};
use tokio::net::TcpListener;

const ISSUER_KEY: &str = include_str!("fixtures/issuer-ed25519.pem");
const ISSUER_PUBLIC_KEY: &str = "QzMUR8MXVzZ9uvsTDUHdsul10YrlN4hCPW_iUTiWTeY";

async fn start_issuer() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let discovery = json!({"issuer": issuer, "jwks_uri": format!("{issuer}/jwks")});
    let keys = json!({"keys": [{"kty": "OKP", "crv": "Ed25519", "alg": "EdDSA", "kid": "platform-1", "x": ISSUER_PUBLIC_KEY}]});
    let app = Router::new().route("/.well-known/openid-configuration", get(move || async move { Json(discovery.clone()) })).route("/jwks", get(move || async move { Json(keys.clone()) }));

    tokio::spawn(async move { axum::serve(listener, app).await });

    issuer
}

fn signed(claims: Value) -> String {
    let mut header = Header::new(Algorithm::EdDSA);
    header.kid = Some("platform-1".into());

    jsonwebtoken::encode(&header, &claims, &EncodingKey::from_ed_pem(ISSUER_KEY.as_bytes()).unwrap()).unwrap()
}

fn platform_token(issuer: &str, subject: &str, email: Option<&str>, verified: bool) -> String {
    let mut claims = json!({"iss": issuer, "sub": subject, "aud": "chats", "azp": "chats", "exp": chrono::Utc::now().timestamp() + 600});

    if let Some(email) = email {
        claims["email"] = json!(email);
        claims["email_verified"] = json!(verified);
    }

    signed(claims)
}

async fn chats_server() -> (Server, String) {
    let issuer = start_issuer().await;
    let accepted = issuer.clone();
    let server = Server::start_with(move |config| config.token_exchange = mycelium_control::TokenExchangeConfig { issuers: vec![accepted], client_ids: vec!["chats".into()] }).await;

    (server, issuer)
}

async fn exchange(server: &Server, token: &str) -> (u16, Value) {
    let client = server.anonymous();

    client.json(client.post("/auth/token-exchange").json(&json!({"access_token": token}))).await
}

#[tokio::test]
async fn a_verified_email_links_the_sign_in_and_later_exchanges_match_on_issuer_and_subject() {
    let (server, issuer) = chats_server().await;

    let (linked, first) = exchange(&server, &platform_token(&issuer, "platform-sam", Some("dev@example.com"), true)).await;
    let (known, again) = exchange(&server, &platform_token(&issuer, "platform-sam", None, false)).await;
    let bearer = again["access_token"].as_str().unwrap();
    let listed = reqwest::Client::new().get(format!("{}/api/v1/conversations", server.base)).bearer_auth(bearer).send().await.unwrap().status();

    assert_eq!((linked, known, listed.as_u16()), (200, 200, 200), "{first} {again}");
    assert!(bearer.starts_with("myc_client_"));
    assert_eq!(again["scopes"], json!(["models:read", "conversations:read", "conversations:write", "tools:read", "tools:call"]));
    assert!(again["expires_in"].as_i64().unwrap() > 500);
}

#[tokio::test]
async fn an_unverified_email_or_an_unknown_subject_is_refused() {
    let (server, issuer) = chats_server().await;

    let (unverified, refused) = exchange(&server, &platform_token(&issuer, "platform-sam", Some("dev@example.com"), false)).await;
    let (unknown, _) = exchange(&server, &platform_token(&issuer, "platform-alex", Some("alex@example.org"), true)).await;
    let (bare, _) = exchange(&server, &platform_token(&issuer, "platform-orion", None, false)).await;

    assert_eq!((unverified, unknown, bare), (403, 403, 403), "{refused}");
    assert_eq!(refused["message"], json!("No Mycelium user is linked to this sign-in. Sign in to Mycelium with the same verified email address first."));
}

#[tokio::test]
async fn a_token_for_another_client_or_from_an_issuer_not_accepted_is_refused() {
    let (server, issuer) = chats_server().await;
    let other_issuer = start_issuer().await;
    let other_client = signed(json!({"iss": issuer, "sub": "platform-sam", "aud": "calendar", "azp": "calendar", "email": "dev@example.com", "email_verified": true, "exp": chrono::Utc::now().timestamp() + 600}));

    let (wrong_client, _) = exchange(&server, &other_client).await;
    let (wrong_issuer, _) = exchange(&server, &platform_token(&other_issuer, "platform-sam", Some("dev@example.com"), true)).await;
    let (expired, _) = exchange(&server, &signed(json!({"iss": issuer, "sub": "platform-sam", "aud": "chats", "email": "dev@example.com", "email_verified": true, "exp": chrono::Utc::now().timestamp() - 600}))).await;

    assert_eq!((wrong_client, wrong_issuer, expired), (401, 401, 401));
}
