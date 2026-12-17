use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use uuid::Uuid;

pub struct Claim {
    pool: sqlx::PgPool,
    scope: Uuid,
    client_id: Uuid,
    finished: bool,
}

pub enum Entry {
    Fresh(Option<Claim>),
    Repeat(Option<Uuid>),
    InFlight,
}

pub async fn enter(state: &AppState, scope: Uuid, client_id: Option<Uuid>) -> ApiResult<Entry> {
    let Some(client_id) = client_id else {
        return Ok(Entry::Fresh(None));
    };

    let claimed = sqlx::query(
        "insert into client_requests (scope, client_id, settled) values ($1, $2, false)
         on conflict (scope, client_id) do update set created_at = now()
         where not client_requests.settled and client_requests.created_at < now() - make_interval(secs => $3)",
    )
    .bind(scope)
    .bind(client_id)
    .bind(crate::config::ABANDONED_CLAIM.as_secs_f64())
    .execute(&state.pool)
    .await?;

    if claimed.rows_affected() == 1 {
        return Ok(Entry::Fresh(Some(Claim { pool: state.pool.clone(), scope, client_id, finished: false })));
    }

    let earlier = sqlx::query_as::<_, (bool, Option<Uuid>)>("select settled, result_id from client_requests where scope = $1 and client_id = $2").bind(scope).bind(client_id).fetch_one(&state.pool).await?;

    match earlier {
        (true, result_id) => Ok(Entry::Repeat(result_id)),
        (false, _) => Ok(Entry::InFlight),
    }
}

pub fn in_flight() -> ApiError {
    ApiError::conflict("request_in_flight", "That request is still being handled. Try again in a moment.")
}

pub async fn settle<T>(claim: Option<Claim>, outcome: ApiResult<T>, result_id: impl FnOnce(&T) -> Option<Uuid>) -> ApiResult<T> {
    let Some(mut claim) = claim else {
        return outcome;
    };

    match &outcome {
        Ok(value) => {
            sqlx::query("update client_requests set result_id = $3, settled = true where scope = $1 and client_id = $2").bind(claim.scope).bind(claim.client_id).bind(result_id(value)).execute(&claim.pool).await?;
        }
        Err(_) => {
            sqlx::query("delete from client_requests where scope = $1 and client_id = $2").bind(claim.scope).bind(claim.client_id).execute(&claim.pool).await?;
        }
    }

    claim.finished = true;

    outcome
}

impl Drop for Claim {
    fn drop(&mut self) {
        if self.finished {
            return;
        }

        let pool = self.pool.clone();
        let (scope, client_id) = (self.scope, self.client_id);

        tokio::spawn(async move {
            let released = sqlx::query("delete from client_requests where scope = $1 and client_id = $2 and not settled").bind(scope).bind(client_id).execute(&pool).await;

            if let Err(error) = released {
                tracing::warn!("could not release the claim on a request that failed: {error}");
            }
        });
    }
}
