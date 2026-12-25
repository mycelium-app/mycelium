use crate::state::AppState;
use sqlx::{Connection, PgConnection};
use std::time::{Duration, Instant};

const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
const KEPT_FOR: Duration = Duration::from_secs(60);
const WAITS: &str = "select coalesce(wait_event_type, 'CPU'), coalesce(wait_event, 'running'), count(*), max(extract(epoch from now() - query_start))::float8
    from pg_stat_activity
    where datname = current_database() and pid <> pg_backend_pid() and state <> 'idle' and backend_type = 'client backend' and now() - query_start > interval '1 second'
    group by 1, 2
    order by 3 desc, 4 desc";

#[derive(Clone)]
pub struct Sample {
    taken: Instant,
    waits: String,
}

pub async fn watch_regularly(state: AppState) {
    let mut connection: Option<PgConnection> = None;

    loop {
        tokio::time::sleep(SAMPLE_INTERVAL).await;

        if connection.is_none() {
            connection = PgConnection::connect(&state.config.database_url).await.ok();
        }

        let Some(open) = connection.as_mut() else {
            continue;
        };

        match sqlx::query_as::<_, (String, String, i64, f64)>(WAITS).fetch_all(&mut *open).await {
            Ok(rows) if rows.is_empty() => {}
            Ok(rows) => {
                let waits = rows.iter().map(|(kind, event, count, longest)| format!("{count} on {kind}/{event} (up to {longest:.0} s)")).collect::<Vec<_>>().join(", ");
                let fresh = state.database_waits.lock().map(|mut kept| kept.replace(Sample { taken: Instant::now(), waits: waits.clone() }).is_none_or(|earlier| earlier.taken.elapsed() > KEPT_FOR)).unwrap_or(false);

                if fresh {
                    tracing::warn!(database_waits = %waits, "database statements have run for over a second");
                }
            }
            Err(_) => connection = None,
        }
    }
}

pub fn pool_in_use(state: &AppState) -> String {
    let idle = state.pool.num_idle() as u32;

    format!("{} of {}", state.pool.size().saturating_sub(idle), state.pool.options().get_max_connections())
}

pub fn recent(state: &AppState) -> String {
    state.database_waits.lock().ok().and_then(|kept| kept.clone()).filter(|sample| sample.taken.elapsed() <= KEPT_FOR).map_or_else(|| "none".to_string(), |sample| sample.waits)
}
