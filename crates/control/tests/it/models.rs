use crate::api_access::insert_token;
use crate::common::Server;
use crate::continue_elsewhere::{node_with_accounts, with_usage};
use mycelium_proto::conversation::{AgentId, LoginInfo, UsageWindow};
use serde_json::{Value, json};
use uuid::Uuid;

fn spent(account: &str) -> LoginInfo {
    let five_hour = UsageWindow { name: "five_hour".into(), used_percent: 100.0, resets_at: Some(chrono::Utc::now() + chrono::Duration::hours(2)), rate_per_hour: None, runs_out_at: None };

    LoginInfo { agent: AgentId::Claude, windows: vec![five_hour], usage_read_at: Some(chrono::Utc::now()), ..with_usage(account, 0) }
}

async fn models(server: &Server) -> Vec<Value> {
    let (status, listed) = server.user.json(server.user.get("/api/v1/models")).await;
    assert_eq!(status, 200, "{listed}");

    listed.as_array().unwrap().clone()
}

fn entry<'a>(models: &'a [Value], id: &str) -> &'a Value {
    models.iter().find(|model| model["id"] == id).unwrap_or_else(|| panic!("no {id} in {models:?}"))
}

#[tokio::test]
async fn models_list_every_signed_in_account_and_provider_with_why_one_cannot_run() {
    let server = Server::start().await;
    let link = node_with_accounts(&server, "v0.11.0", vec![with_usage("sam@example.com", 60), spent("work@example.org")]).await;
    sqlx::query("insert into harness_models (node_id, agent, account, models) values ($1, 'claude', 'sam@example.com', $2)").bind(link.id).bind(json!([{"id": "opus", "name": "Opus 5.5"}, {"id": "sonnet", "name": "Sonnet 5.5"}])).execute(&server.pool).await.unwrap();
    let desk = sqlx::query_scalar::<_, Uuid>("insert into nodes (name, hostname, os, arch, token_hash, created_by) values ('orion', 'orion', 'linux', 'x86_64', 'orion', (select id from users limit 1)) returning id").fetch_one(&server.pool).await.unwrap();
    sqlx::query("insert into logins (node_id, agent, account, method, state) values ($1, 'codex', 'alex@example.com', 'oauth', 'signed_in')").bind(desk).execute(&server.pool).await.unwrap();
    let provider = sqlx::query_scalar::<_, Uuid>("insert into model_providers (owner, kind, name, models) values ((select id from users limit 1), 'openai_compatible', 'SubQ', '{savant}') returning id").fetch_one(&server.pool).await.unwrap();

    let listed = models(&server).await;

    assert_eq!(listed[0], json!({"id": "any_model", "kind": "any_model", "label": "Any model", "any_model": true, "available": true}));
    assert_eq!(
        entry(&listed, "agent:claude:sam@example.com:opus"),
        &json!({"id": "agent:claude:sam@example.com:opus", "kind": "agent", "label": "Opus 5.5 (Claude Code, sam@example.com)", "agent": "claude", "account": "sam@example.com", "model": "opus", "available": true})
    );
    let work = entry(&listed, "agent:claude:work@example.org");
    assert_eq!((work["available"].clone(), work["reason"].clone()), (json!(false), json!("limited")));
    assert!(work["resets_at"].is_string(), "{work}");
    assert_eq!(entry(&listed, "agent:codex:alex@example.com")["reason"], "offline");
    assert_eq!(
        entry(&listed, &format!("provider:{provider}:savant")),
        &json!({"id": format!("provider:{provider}:savant"), "kind": "provider", "label": "savant (SubQ)", "provider_id": provider, "model": "savant", "available": true})
    );
}

#[tokio::test]
async fn any_model_says_why_nothing_can_run_and_when_usage_returns() {
    let server = Server::start().await;
    let _link = node_with_accounts(&server, "v0.11.0", vec![spent("work@example.org")]).await;

    let listed = models(&server).await;

    assert_eq!((listed[0]["available"].clone(), listed[0]["reason"].clone()), (json!(false), json!("limited")));
    assert_eq!(listed[0]["resets_at"], entry(&listed, "agent:claude:work@example.org")["resets_at"]);
}

#[tokio::test]
async fn the_models_list_needs_the_models_read_scope() {
    let server = Server::start().await;
    let (_, allowed) = insert_token(&server, Some(&["models:read"]), None).await;
    let (_, other) = insert_token(&server, Some(&["conversations:read"]), None).await;
    let anonymous = reqwest::Client::new();
    let status = |token: String| {
        let request = anonymous.get(format!("{}/api/v1/models", server.base)).bearer_auth(token);

        async move { request.send().await.unwrap().status().as_u16() }
    };

    assert_eq!((status(allowed).await, status(other).await), (200, 403));
}
