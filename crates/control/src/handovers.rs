use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::state::AppState;
use axum::Json;
use axum::extract::State;
use serde_json::{Value, json};
use uuid::Uuid;

pub struct Handover {
    pub result_id: Uuid,
    pub from_node_id: Uuid,
    pub from_offline_node: bool,
    pub from_ready_copy: bool,
    pub ready_ms: u64,
    pub running_ms: u64,
    pub copied_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub async fn record(state: &AppState, conversation_id: Uuid, to_node_id: Uuid, handover: &Handover) -> ApiResult<()> {
    sqlx::query("insert into handovers (conversation_id, from_node_id, to_node_id, from_offline_node, from_ready_copy, ready_ms, running_ms, copied_at) values ($1, $2, $3, $4, $5, $6, $7, coalesce($8, now()))")
        .bind(conversation_id)
        .bind(handover.from_node_id)
        .bind(to_node_id)
        .bind(handover.from_offline_node)
        .bind(handover.from_ready_copy)
        .bind(handover.ready_ms.min(i32::MAX as u64) as i32)
        .bind(handover.running_ms.min(i32::MAX as u64) as i32)
        .bind(handover.copied_at)
        .execute(&state.pool)
        .await?;

    Ok(())
}

pub async fn timings(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    let (count, from_ready_copies, ready_p50, ready_p90, running_p50, running_p90) = sqlx::query_as::<_, (i64, i64, Option<f64>, Option<f64>, Option<f64>, Option<f64>)>(
        "select count(*), count(*) filter (where h.from_ready_copy),
                percentile_cont(0.5) within group (order by h.ready_ms), percentile_cont(0.9) within group (order by h.ready_ms),
                percentile_cont(0.5) within group (order by h.running_ms), percentile_cont(0.9) within group (order by h.running_ms)
         from handovers h join conversations c on c.id = h.conversation_id
         where c.owner = $1 and h.moved_at > now() - interval '30 days'",
    )
    .bind(user.id)
    .fetch_one(&state.pool)
    .await?;
    let rounded = |value: Option<f64>| value.map(|value| value.round() as i64);

    Ok(Json(json!({"count": count, "from_ready_copies": from_ready_copies, "ready_p50_ms": rounded(ready_p50), "ready_p90_ms": rounded(ready_p90), "running_p50_ms": rounded(running_p50), "running_p90_ms": rounded(running_p90)})))
}
