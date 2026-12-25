use crate::common;
use crate::common::{Server, create_database, eventually};
use serde_json::json;
use sqlx::Connection;
use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};

#[tokio::test]
async fn readyz_is_200_once_migrations_have_run() {
    let server = Server::start().await;
    let anonymous = server.anonymous();

    let (health, _) = anonymous.json(anonymous.get("/healthz")).await;
    let (ready, body) = anonymous.json(anonymous.get("/readyz")).await;

    assert_eq!(health, 200);
    assert_eq!(ready, 200);
    assert_eq!(body["status"], "ready");
}

#[tokio::test]
async fn readyz_is_503_and_healthz_stays_200_when_the_database_is_unreachable_at_boot() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_port = listener.local_addr().unwrap().port();
    drop(listener);

    let directory = tempfile::tempdir().unwrap();
    let address = {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}", address.port());
        let config = mycelium_control::Config {
            database_url: format!("postgres://postgres:pw@127.0.0.1:{closed_port}/mycelium"),
            listen: address,
            public_url: base,
            extra_origins: Vec::new(),
            data_dir: directory.path().to_path_buf(),
            secret_key: Some(crate::common::TEST_SECRET_KEY.into()),
            previous_secret_keys: Vec::new(),
            oidc: None,
            token_exchange: Default::default(),
            dev_login: Some("dev@example.com".into()),
            allowed_emails: Vec::new(),
            operators: Vec::new(),
            web_dir: directory.path().to_path_buf(),
            editor_dir: std::path::PathBuf::from("/nonexistent/editor"),
            artifact_domain: None,
            artifact_host_token: None,
            typst_binary: "typst".into(),
            ffmpeg_binary: "ffmpeg".into(),
            prometheus_url: None,
            browser_url: None,
            skip_migrations: false,
            trusted_proxies: Vec::new(),
        device_code_lifetime: mycelium_control::DEVICE_CODE_LIFETIME,
        release_url: "http://127.0.0.1:1/latest".into(),
        npm_registry_url: "http://127.0.0.1:1".into(),
        pypi_url: "http://127.0.0.1:1".into(),
        crates_io_url: "http://127.0.0.1:1".into(),
        opencode_release_url: "http://127.0.0.1:1".into(),
        huggingface_url: "http://127.0.0.1:1".into(),
        local_speech_url: None,
        nyt_games_url: "http://127.0.0.1:1".into(),
        exchange_rates_url: "http://127.0.0.1:1".into(),
        releases_url: "http://127.0.0.1:1".into(),
        version_check_interval: mycelium_control::VERSION_CHECK_INTERVAL,
        agent_update_retry: mycelium_control::AGENT_UPDATE_RETRY,
        update_hook_url: None,
        mcp_keep_alive: mycelium_control::MCP_KEEP_ALIVE,
        update_hook_token: None,
        scheduler_tick: mycelium_control::SCHEDULER_TICK,
        forge_watch_interval: mycelium_control::FORGE_WATCH_INTERVAL,
        dependency_check_interval: mycelium_control::DEPENDENCY_CHECK_INTERVAL,
        duty_digest_interval: mycelium_control::DUTY_DIGEST_INTERVAL,
        forge_sync_interval: mycelium_control::FORGE_SYNC_INTERVAL,
        github_api_url: "http://127.0.0.1:1".into(),
            forge_cache_ttl: mycelium_control::FORGE_CACHE_TTL,
            steer_timeout: mycelium_control::STEER_TIMEOUT,
            stop_deadline: mycelium_control::STOP_DEADLINE,
            lost_session_grace: mycelium_control::LOST_SESSION_GRACE,
            tools_listing_grace: mycelium_control::TOOLS_LISTING_GRACE,
            client_tool_timeout: mycelium_control::CLIENT_TOOL_TIMEOUT,
            database_pool_size: 30,
            database_acquire_timeout: std::time::Duration::from_secs(30),
            stream_recheck_interval: mycelium_control::STREAM_RECHECK_INTERVAL,
            stream_heartbeat_interval: mycelium_control::STREAM_HEARTBEAT_INTERVAL,
            stream_capacity: mycelium_control::STREAM_CAPACITY,
            environment: "test".into(),
            trace_kept_in_full: mycelium_control::TRACE_KEPT_IN_FULL,
            git_timeout: mycelium_control::GIT_TIMEOUT,
            clock: chrono::Utc::now,
            public_fetch: Default::default(),
        };

        tokio::spawn(mycelium_control::run(config, listener));

        address
    };

    let http = reqwest::Client::new();
    let base = format!("http://{address}");

    let health = http.get(format!("{base}/healthz")).send().await.unwrap();
    assert_eq!(health.status(), 200);

    let unready = eventually("readyz to report the failure", || async {
        let response = http.get(format!("{base}/readyz")).send().await.unwrap();
        let status = response.status();
        let body: serde_json::Value = response.json().await.unwrap();

        (body["error"] == "migrations_failed").then_some((status, body))
    })
    .await;

    assert_eq!(unready.0, 503);
    assert_eq!(unready.1["message"], "Migrations have not been applied.");
    assert_eq!(http.get(format!("{base}/healthz")).send().await.unwrap().status(), 200);
}

#[tokio::test]
async fn readyz_turns_503_when_the_database_connection_is_cut() {
    let real = create_database().await;
    let real_address = real.split('@').nth(1).unwrap().split('/').next().unwrap().to_string();
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_port = proxy.local_addr().unwrap().port();
    let through_proxy = real.replacen(&real_address, &format!("127.0.0.1:{proxy_port}"), 1);
    let (cut, mut cut_signal) = tokio::sync::watch::channel(false);

    tokio::spawn(async move {
        loop {
            tokio::select! {
                accepted = proxy.accept() => {
                    let Ok((mut inbound, _)) = accepted else {
                        break;
                    };
                    let upstream = real_address.clone();
                    let mut signal = cut_signal.clone();

                    tokio::spawn(async move {
                        let Ok(mut outbound) = TcpStream::connect(upstream).await else {
                            return;
                        };

                        tokio::select! {
                            _ = copy_bidirectional(&mut inbound, &mut outbound) => {}
                            _ = signal.changed() => {}
                        }
                    });
                }
                _ = cut_signal.changed() => break,
            }
        }
    });

    let server = Server::start_on(through_proxy, |_| {}).await;
    let anonymous = server.anonymous();

    let (before, _) = anonymous.json(anonymous.get("/readyz")).await;
    assert_eq!(before, 200);

    cut.send(true).unwrap();

    let (status, body) = eventually("readyz to notice the cut", || async {
        let (status, body) = anonymous.json(anonymous.get("/readyz")).await;

        (status == 503).then_some((status, body))
    })
    .await;

    assert_eq!(status, 503);
    assert_eq!(body["error"], "database_unreachable");
    assert_eq!(body["message"], "The database is not reachable.");
    assert_eq!(anonymous.json(anonymous.get("/healthz")).await.0, 200);
}

#[tokio::test]
async fn a_failed_migration_keeps_the_process_up_and_reports_the_error() {
    let database_url = create_database().await;
    let mut connection = sqlx::PgConnection::connect(&database_url).await.unwrap();
    sqlx::query("create table users (already_here int)").execute(&mut connection).await.unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let config = mycelium_control::Config {
        database_url,
        listen: address,
        public_url: format!("http://{address}"),
        extra_origins: Vec::new(),
        data_dir: directory.path().to_path_buf(),
        secret_key: Some(crate::common::TEST_SECRET_KEY.into()),
        previous_secret_keys: Vec::new(),
        oidc: None,
        token_exchange: Default::default(),
        dev_login: Some("dev@example.com".into()),
        allowed_emails: Vec::new(),
        operators: Vec::new(),
        web_dir: directory.path().to_path_buf(),
        editor_dir: std::path::PathBuf::from("/nonexistent/editor"),
        artifact_domain: None,
        artifact_host_token: None,
        typst_binary: "typst".into(),
        ffmpeg_binary: "ffmpeg".into(),
        prometheus_url: None,
        browser_url: None,
        skip_migrations: false,
        trusted_proxies: Vec::new(),
        device_code_lifetime: mycelium_control::DEVICE_CODE_LIFETIME,
        release_url: "http://127.0.0.1:1/latest".into(),
        exchange_rates_url: "http://127.0.0.1:1".into(),
        releases_url: "http://127.0.0.1:1".into(),
        npm_registry_url: "http://127.0.0.1:1".into(),
        pypi_url: "http://127.0.0.1:1".into(),
        crates_io_url: "http://127.0.0.1:1".into(),
        opencode_release_url: "http://127.0.0.1:1".into(),
        huggingface_url: "http://127.0.0.1:1".into(),
        local_speech_url: None,
        nyt_games_url: "http://127.0.0.1:1".into(),
        version_check_interval: mycelium_control::VERSION_CHECK_INTERVAL,
        agent_update_retry: mycelium_control::AGENT_UPDATE_RETRY,
        update_hook_url: None,
        mcp_keep_alive: mycelium_control::MCP_KEEP_ALIVE,
        update_hook_token: None,
        scheduler_tick: mycelium_control::SCHEDULER_TICK,
        forge_watch_interval: mycelium_control::FORGE_WATCH_INTERVAL,
        dependency_check_interval: mycelium_control::DEPENDENCY_CHECK_INTERVAL,
        duty_digest_interval: mycelium_control::DUTY_DIGEST_INTERVAL,
        forge_sync_interval: mycelium_control::FORGE_SYNC_INTERVAL,
        github_api_url: "http://127.0.0.1:1".into(),
            forge_cache_ttl: mycelium_control::FORGE_CACHE_TTL,
            steer_timeout: mycelium_control::STEER_TIMEOUT,
            stop_deadline: mycelium_control::STOP_DEADLINE,
            lost_session_grace: mycelium_control::LOST_SESSION_GRACE,
            tools_listing_grace: mycelium_control::TOOLS_LISTING_GRACE,
            client_tool_timeout: mycelium_control::CLIENT_TOOL_TIMEOUT,
            database_pool_size: 30,
            database_acquire_timeout: std::time::Duration::from_secs(30),
            stream_recheck_interval: mycelium_control::STREAM_RECHECK_INTERVAL,
            stream_heartbeat_interval: mycelium_control::STREAM_HEARTBEAT_INTERVAL,
            stream_capacity: mycelium_control::STREAM_CAPACITY,
            environment: "test".into(),
            trace_kept_in_full: mycelium_control::TRACE_KEPT_IN_FULL,
            git_timeout: mycelium_control::GIT_TIMEOUT,
            clock: chrono::Utc::now,
            public_fetch: Default::default(),
    };

    tokio::spawn(mycelium_control::run(config, listener));

    let http = reqwest::Client::new();
    let body = eventually("the migration failure", || async {
        let response = http.get(format!("http://{address}/readyz")).send().await.unwrap();
        let body: serde_json::Value = response.json().await.unwrap();

        (body["error"] == "migrations_failed").then_some(body)
    })
    .await;

    assert_eq!(body["message"], "Migrations have not been applied.");
    assert!(!body.to_string().contains("users"), "{body}");
    assert_eq!(http.get(format!("http://{address}/healthz")).send().await.unwrap().status(), 200);
}

#[tokio::test]
async fn readiness_waits_for_startup_recovery_before_accepting_new_work() {
    let server = Server::start().await;
    let provider_base = common::serve(axum::Router::new().route("/v1/models", axum::routing::get(|| async { axum::Json(json!({"data": [{"id": "local"}]})) }))).await;
    let (created, provider) = server.user.json(server.user.post("/api/v1/model-providers").json(&json!({"kind": "openai_compatible", "name": "Local", "base_url": format!("{provider_base}/v1")}))).await;
    assert_eq!(created, 201);
    let (created, chat) = server.user.json(server.user.post("/api/v1/chats").json(&json!({"provider_id": provider["id"]}))).await;
    assert_eq!(created, 201);
    let mut blocked = server.pool.begin().await.unwrap();
    sqlx::query("lock table boot_repairs in access exclusive mode").execute(&mut *blocked).await.unwrap();
    let (started, address) = tokio::sync::oneshot::channel();
    let database_url = server.database_url.clone();
    let restart = tokio::spawn(async move {
        Server::start_on(database_url, |config| {
            config.database_pool_size = 5;
            config.database_url.push_str("?application_name=startup_recovery_test");
            started.send(config.public_url.clone()).unwrap();
        }).await
    });
    let base = address.await.unwrap();
    eventually("startup recovery to wait for its database lock", || async {
        let waiting: bool = sqlx::query_scalar("select exists(select 1 from pg_stat_activity where datname = current_database() and application_name = 'startup_recovery_test' and wait_event_type = 'Lock' and query like 'insert into boot_repairs%')").fetch_one(&server.pool).await.unwrap();

        waiting.then_some(())
    }).await;
    let http = reqwest::Client::new();
    let status = http.get(format!("{base}/readyz")).send().await.unwrap().status();
    let mut during_startup = server.user.clone();
    during_startup.base = base;
    let id = chat["id"].as_str().unwrap();
    let (prompt_status, _) = during_startup.json(during_startup.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "Hello"}))).await;
    blocked.commit().await.unwrap();
    let restarted = restart.await.unwrap();

    assert_eq!(status, 503);
    assert_eq!(prompt_status, 503);
    assert!(server.events(id.parse().unwrap()).await.is_empty());
    assert_eq!(restarted.anonymous().json(restarted.anonymous().get("/readyz")).await.0, 200);
}

#[tokio::test]
async fn a_migrated_test_database_has_every_migration_before_a_control_plane_starts() {
    let database_url = common::create_migrated_database().await;
    let mut connection = sqlx::PgConnection::connect(&database_url).await.unwrap();

    let applied = sqlx::query_scalar::<_, i64>("select count(*) from _sqlx_migrations where success").fetch_one(&mut connection).await.unwrap();

    assert_eq!(applied, sqlx::migrate!("./migrations").iter().count() as i64);
}

#[tokio::test]
async fn two_control_planes_booting_on_one_database_both_become_ready() {
    let first = Server::start().await;
    let second = Server::start_on(first.database_url.clone(), |_| {}).await;

    assert_eq!(second.anonymous().json(second.anonymous().get("/readyz")).await.0, 200);

    let applied = sqlx::query_scalar::<_, i64>("select count(*) from _sqlx_migrations").fetch_one(&first.pool).await.unwrap();
    let shipped = sqlx::migrate!("./migrations").iter().count();
    assert_eq!(applied, shipped as i64);
}

#[tokio::test]
async fn the_web_client_is_served_with_single_page_fallback_but_unknown_api_paths_are_json_404s() {
    let server = Server::start().await;
    std::fs::write(server.web_dir.join("index.html"), "<html>mycelium</html>").unwrap();
    std::fs::write(server.web_dir.join("app.js"), "console.log(1)").unwrap();
    let anonymous = server.anonymous();

    let route = anonymous.get("/approve?code=WDJB-MJHT").send().await.unwrap();
    assert_eq!(route.status(), 200);
    assert_eq!(route.text().await.unwrap(), "<html>mycelium</html>");

    let script = anonymous.get("/app.js").send().await.unwrap();
    assert_eq!(script.text().await.unwrap(), "console.log(1)");

    let (status, body) = anonymous.json(anonymous.get("/api/v1/nothing-here")).await;
    assert_eq!(status, 404);
    assert_eq!(body["error"], json!("unknown_route"));
    assert_eq!(body["message"], json!("This control plane does not offer that yet. Update it to the latest version of Mycelium, then try again."));
}

#[tokio::test]
async fn api_answers_are_compressed_for_clients_that_accept_it() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let owner = sqlx::query_scalar::<_, uuid::Uuid>("select id from users where email = 'dev@example.com'").fetch_one(&server.pool).await.unwrap();
    sqlx::query("insert into conversations (owner, node_id, agent, cwd, title, status) select $1, $2, 'claude', '/work/example-' || g, 'Fix the flaky sync test ' || g, 'review' from generate_series(1, 50) g").bind(owner).bind(link.id).execute(&server.pool).await.unwrap();
    let _ = &mut link;
    let user = &server.user;

    let plain = user.get("/api/v1/conversations?archived=false").send().await.unwrap();
    let plain_encoding = plain.headers().get("content-encoding").cloned();
    let plain_size = plain.bytes().await.unwrap().len();
    let gzipped = user.get("/api/v1/conversations?archived=false").header("accept-encoding", "gzip").send().await.unwrap();
    let gzipped_encoding = gzipped.headers().get("content-encoding").and_then(|value| value.to_str().ok()).map(str::to_string);
    let gzipped_size = gzipped.bytes().await.unwrap().len();

    assert_eq!(plain_encoding, None);
    assert_eq!(gzipped_encoding.as_deref(), Some("gzip"));
    assert!(gzipped_size * 4 < plain_size, "{gzipped_size} of {plain_size} bytes");
}

#[tokio::test]
async fn the_web_client_is_revalidated_on_every_load_so_a_release_replaces_it_at_once() {
    let server = Server::start().await;
    std::fs::write(server.web_dir.join("index.html"), "<html>mycelium</html>").unwrap();
    std::fs::write(server.web_dir.join("mycelium-web.js"), "console.log(1)").unwrap();
    let anonymous = server.anonymous();

    let page = anonymous.get("/").send().await.unwrap();
    let script = anonymous.get("/mycelium-web.js").send().await.unwrap();
    let route = anonymous.get("/approve?code=WDJB-MJHT").send().await.unwrap();

    for response in [page, script, route] {
        assert_eq!(response.headers().get("cache-control").and_then(|value| value.to_str().ok()), Some("no-cache"), "{}", response.url());
    }
}

#[tokio::test]
async fn creating_a_test_database_drops_the_ones_left_by_processes_that_have_exited() {
    let admin = std::env::var("MYCELIUM_TEST_DATABASE_URL").unwrap_or_default();
    if admin.is_empty() {
        return;
    }

    let mut connection = sqlx::PgConnection::connect(&admin).await.unwrap();
    sqlx::query("create database test_999999999_leftover").execute(&mut connection).await.unwrap();

    let fresh = create_database().await;

    let left: Vec<String> = sqlx::query_scalar("select datname from pg_database where datname in ('test_999999999_leftover', $1)").bind(fresh.rsplit('/').next().unwrap()).fetch_all(&mut connection).await.unwrap();
    assert_eq!(left, vec![fresh.rsplit('/').next().unwrap().to_string()]);
}

#[tokio::test]
async fn the_control_plane_reports_its_version_without_signing_in() {
    let server = Server::start().await;
    let anonymous = server.anonymous();

    let (status, body) = anonymous.json(anonymous.get("/api/v1/version")).await;

    assert_eq!(status, 200);
    assert!(body["version"].as_str().is_some_and(|version| !version.is_empty()));
}
