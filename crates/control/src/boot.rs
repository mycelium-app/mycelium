use crate::config::{BACKGROUND_ACQUIRE_PATIENCE, BACKGROUND_POOL_DIVISOR, Config};
use crate::error::ApiResult;
use crate::forge_cache::ForgeCache;
use crate::rate_limit::RateLimiter;
use crate::state::{AppState, Hub, Readiness};
use crate::versions::LatestVersions;
use anyhow::Result;
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use mycelium_proto::api::ErrorBody;
use sqlx::migrate::Migrator;
use sqlx::postgres::PgPoolOptions;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;

const MIGRATION_LOCK_KEY: i64 = 7461001;
const VERSION: &str = match option_env!("MYCELIUM_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
const RETRY_INTERVAL: Duration = Duration::from_secs(5);
static MIGRATOR: Migrator = sqlx::migrate!();

pub fn new_state(config: Config) -> Result<AppState> {
    let requests_share = config.database_pool_size.saturating_sub(background_share(&config)).max(1);
    let pool = PgPoolOptions::new().max_connections(requests_share).acquire_timeout(config.database_acquire_timeout).connect_lazy(&config.database_url)?;
    let (stream, _) = broadcast::channel(config.stream_capacity);
    let forge_cache = Arc::new(ForgeCache::new(config.forge_cache_ttl));
    let http_public = crate::outbound::public_client(&config.public_fetch)?;

    Ok(AppState {
        pool,
        config: Arc::new(config),
        hub: Arc::new(Hub::default()),
        stream,
        rate_limiter: Arc::new(RateLimiter::default()),
        latest: Arc::new(LatestVersions::default()),
        readiness: Arc::new(Mutex::new(Readiness::Migrating)),
        http: crate::outbound::client()?,
        http_public,
        forge_cache,
        apps_refreshes: Arc::default(),
        issue_replies: Arc::default(),
        database_waits: Arc::default(),
    })
}

fn background_share(config: &Config) -> u32 {
    (config.database_pool_size / BACKGROUND_POOL_DIVISOR).max(1)
}

pub fn background_state(state: &AppState) -> Result<AppState> {
    let config = &state.config;
    let pool = PgPoolOptions::new().max_connections(background_share(config)).acquire_timeout(config.database_acquire_timeout * BACKGROUND_ACQUIRE_PATIENCE).connect_lazy(&config.database_url)?;

    Ok(AppState { pool, ..state.clone() })
}

fn set_readiness(state: &AppState, readiness: Readiness) {
    if let Ok(mut current) = state.readiness.lock() {
        *current = readiness;
    }
}

pub async fn migrate_until_ready(state: AppState) {
    let mut reported = false;

    loop {
        match crate::secrets::load(&state.config) {
            Ok(ring) => {
                crate::secrets::install(ring);

                break;
            }
            Err(cause) => {
                if !reported {
                    tracing::error!("the secret key could not be loaded, the control plane stays up and reports not ready: {cause:#}");
                    reported = true;
                }

                set_readiness(&state, Readiness::Failed);
                tokio::time::sleep(RETRY_INTERVAL).await;
            }
        }
    }

    if state.config.skip_migrations {
        set_readiness(&state, Readiness::Ready);

        return;
    }

    reported = false;

    loop {
        match apply_migrations(&state).await {
            Ok(()) => {
                if let Err(cause) = crate::imports::repair_activity_dates(&state).await {
                    tracing::error!("could not restore the activity dates of imported conversations: {cause:#}");
                }

                if let Err(cause) = crate::imports::repair_import_usage(&state).await {
                    tracing::error!("could not fill in the usage of imported conversations: {cause:#}");
                }

                if let Err(cause) = crate::imports::end_interrupted(&state).await {
                    tracing::error!("could not end the imports that were running when the control plane stopped: {cause:#}");
                }

                if let Err(cause) = crate::chats::end_interrupted(&state).await {
                    tracing::error!("could not end the chats that were replying when the control plane stopped: {cause:?}");
                }

                tokio::spawn(crate::artefacts_move::end_interrupted(state.clone()));
                tokio::spawn(crate::memories_move::end_interrupted(state.clone()));
                tokio::spawn(crate::artefacts_app::resume(state.clone()));
                tokio::spawn(crate::memories_link::resume(state.clone()));

                if let Err(cause) = crate::error_reporting::bind_server(&state).await {
                    let cause = cause.into_cause();
                    tracing::error!("could not start reporting errors to GlitchTip: {}", cause);
                }

                set_readiness(&state, Readiness::Ready);

                return;
            }
            Err(cause) => {
                let message = format!("{cause:#}");

                if !reported {
                    tracing::error!("migrations failed, the control plane stays up and reports not ready: {message}");
                    reported = true;
                }

                set_readiness(&state, Readiness::Failed);
                tokio::time::sleep(RETRY_INTERVAL).await;
            }
        }
    }
}

async fn apply_migrations(state: &AppState) -> Result<()> {
    let mut connection = state.pool.acquire().await?;

    sqlx::query("select pg_advisory_lock($1)").bind(MIGRATION_LOCK_KEY).execute(&mut *connection).await?;

    let migrated = match MIGRATOR.run_direct(None, &mut *connection, false).await {
        Ok(()) => crate::secrets::reseal(&mut connection, &crate::secrets::installed_ring()?).await.map(|_| ()),
        Err(error) => Err(error.into()),
    };
    let unlocked = sqlx::query("select pg_advisory_unlock($1)").bind(MIGRATION_LOCK_KEY).execute(&mut *connection).await;

    migrated?;
    unlocked?;

    Ok(())
}

pub fn is_ready(state: &AppState) -> bool {
    state.readiness.lock().is_ok_and(|current| *current == Readiness::Ready)
}

pub async fn run_while_ready<Tick, Ticked>(state: &AppState, name: &str, period: Duration, mut tick: Tick)
where
    Tick: FnMut() -> Ticked,
    Ticked: Future<Output = ApiResult<()>>,
{
    let mut failed_last_tick = false;

    loop {
        if !is_ready(state) {
            tokio::time::sleep(period.min(RETRY_INTERVAL)).await;

            continue;
        }

        let ticked = tick().await;
        let ticked_failed = ticked.is_err();

        if let Err(failure) = ticked {
            let cause = failure.into_cause();

            match failed_last_tick {
                true => tracing::error!(pool_in_use = %crate::database_waits::pool_in_use(state), database_waits = %crate::database_waits::recent(state), "could not {name}: {cause}"),
                false => tracing::warn!("could not {name}, trying again on the next tick: {cause}"),
            }
        }

        failed_last_tick = ticked_failed;

        tokio::time::sleep(period).await;
    }
}

pub async fn healthz() -> &'static str {
    "ok"
}

pub async fn version() -> Json<serde_json::Value> {
    Json(serde_json::json!({"version": VERSION}))
}

pub async fn readyz(State(state): State<AppState>) -> Response {
    let readiness = state.readiness.lock().map(|current| current.clone()).unwrap_or(Readiness::Migrating);

    let not_ready = |error: &str, message: String| (StatusCode::SERVICE_UNAVAILABLE, Json(ErrorBody { error: error.into(), message })).into_response();

    match readiness {
        Readiness::Migrating => not_ready("migrating", "The database is still being prepared.".into()),
        Readiness::Failed => not_ready("migrations_failed", "Migrations have not been applied.".into()),
        Readiness::Ready => match sqlx::query("select 1").execute(&state.pool).await {
            Ok(_) => Json(serde_json::json!({"status": "ready"})).into_response(),
            Err(cause) => {
                tracing::warn!("the readiness probe could not reach the database: {cause}");

                not_ready("database_unreachable", "The database is not reachable.".into())
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{ApiError, errors_reported_by};

    fn reported_while_ticking(failures: &[bool]) -> Vec<String> {
        let period = Duration::from_secs(30);

        errors_reported_by(|| {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();

            runtime.block_on(async {
                let config = Config::from_lookup(&|name| match name {
                    "MYCELIUM_PUBLIC_URL" => Some("http://localhost".into()),
                    "MYCELIUM_DEV_LOGIN" => Some("sam@example.com".into()),
                    "MYCELIUM_DATABASE_URL" => Some("postgres://127.0.0.1:1/none".into()),
                    _ => None,
                })
                .unwrap();
                let state = new_state(config).unwrap();
                let mut ticks = failures.iter().copied();
                set_readiness(&state, Readiness::Ready);

                let running = run_while_ready(&state, "run the due schedules", period, || {
                    let fails = ticks.next().unwrap_or(false);

                    async move {
                        match fails {
                            true => Err(ApiError::internal("pool timed out while waiting for an open connection")),
                            false => Ok(()),
                        }
                    }
                });
                let _ = tokio::time::timeout(period * (failures.len() as u32 + 1), running).await;
            });
        })
    }

    #[test]
    fn a_tick_that_fails_once_and_succeeds_on_the_next_is_not_reported() {
        let reported = reported_while_ticking(&[false, true, false, true, false]);

        assert!(reported.is_empty(), "{reported:?}");
    }

    #[test]
    fn a_tick_that_fails_again_on_the_retry_is_reported_with_the_underlying_error() {
        let reported = reported_while_ticking(&[true, true, false]);

        assert_eq!(reported, ["could not run the due schedules: pool timed out while waiting for an open connection"]);
    }
}
