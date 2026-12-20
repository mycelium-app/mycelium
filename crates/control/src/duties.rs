use crate::account_usage;
use crate::assistants::{self, StartOverrides};
use crate::auth::AuthUser;
use crate::boot::run_while_ready;
use crate::chats::CHAT_AGENT;
use crate::error::{ApiError, ApiResult};
use crate::goals::{FIVE_HOUR_WINDOW, WEEKLY_WINDOW};
use crate::state::AppState;
use crate::store::parse_enum;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use mycelium_proto::api::PromptRequest;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub const DUTY_ORIGIN: &str = "duty";
const DUE_BATCH: i64 = 20;
const QUOTA_RECHECK_SECONDS: i64 = 60;
const DUTY_COLUMNS: &str = "text, role, state, paused, sleep_until, wake_reason, reason, wake_every_seconds, five_hour_limit, weekly_limit, daily_token_cap, wake_on";

#[derive(sqlx::FromRow)]
struct Duty {
    text: String,
    role: Option<String>,
    state: String,
    paused: bool,
    sleep_until: Option<DateTime<Utc>>,
    wake_reason: Option<String>,
    reason: Option<String>,
    wake_every_seconds: i32,
    five_hour_limit: f64,
    weekly_limit: f64,
    daily_token_cap: i64,
    wake_on: Vec<String>,
}

#[derive(Deserialize)]
pub struct PutDutyRequest {
    text: String,
    role: Option<String>,
    wake_every_seconds: Option<i32>,
    five_hour_limit: Option<f64>,
    weekly_limit: Option<f64>,
    daily_token_cap: Option<i64>,
    wake_on: Option<Vec<String>>,
}

async fn load(state: &AppState, assistant_id: Uuid) -> ApiResult<Option<Duty>> {
    let duty = sqlx::query_as::<_, Duty>(sqlx::AssertSqlSafe(format!("select {DUTY_COLUMNS} from duties where assistant_id = $1"))).bind(assistant_id).fetch_optional(&state.pool).await?;

    Ok(duty)
}

async fn tokens_today(state: &AppState, assistant_id: Uuid) -> ApiResult<i64> {
    let tokens = sqlx::query_scalar::<_, i64>(
        "select coalesce(sum(u.input_tokens + u.output_tokens + u.cache_read_tokens + u.cache_write_tokens), 0)::bigint
         from usage_turns u join conversations c on c.id = u.conversation_id
         where c.assistant_id = $1 and u.day = (now() at time zone 'utc')::date",
    )
    .bind(assistant_id)
    .fetch_one(&state.pool)
    .await?;

    Ok(tokens)
}

async fn shown(state: &AppState, assistant_id: Uuid) -> ApiResult<Value> {
    let Some(duty) = load(state, assistant_id).await? else {
        return Ok(Value::Null);
    };

    Ok(json!({
        "text": duty.text,
        "role": duty.role,
        "state": duty.state,
        "paused": duty.paused,
        "sleep_until": duty.sleep_until,
        "wake_reason": duty.wake_reason,
        "reason": duty.reason,
        "wake_every_seconds": duty.wake_every_seconds,
        "five_hour_limit": duty.five_hour_limit,
        "weekly_limit": duty.weekly_limit,
        "daily_token_cap": duty.daily_token_cap,
        "wake_on": duty.wake_on,
        "tokens_today": tokens_today(state, assistant_id).await?,
    }))
}

pub async fn get(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    assistants::find_owned(&state, id, user.id).await?;

    Ok(Json(shown(&state, id).await?))
}

pub async fn put(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<PutDutyRequest>) -> ApiResult<Json<Value>> {
    assistants::find_owned(&state, id, user.id).await?;
    let text = request.text.trim();

    if text.is_empty() {
        return Err(ApiError::bad_request("duty_text_required", "Enter the duty this agent works on."));
    }

    sqlx::query(
        "insert into duties (assistant_id, text, role, sleep_until, wake_reason, wake_every_seconds, five_hour_limit, weekly_limit, daily_token_cap, wake_on)
         values ($1, $2, $3, now(), 'started', coalesce($4, 7200), coalesce($5, 50), coalesce($6, 70), coalesce($7, 3000000), coalesce($8, '{}'))
         on conflict (assistant_id) do update set text = excluded.text, role = excluded.role,
             wake_every_seconds = coalesce($4, duties.wake_every_seconds), five_hour_limit = coalesce($5, duties.five_hour_limit),
             weekly_limit = coalesce($6, duties.weekly_limit), daily_token_cap = coalesce($7, duties.daily_token_cap),
             wake_on = coalesce($8, duties.wake_on), updated_at = now()",
    )
    .bind(id)
    .bind(text)
    .bind(request.role)
    .bind(request.wake_every_seconds)
    .bind(request.five_hour_limit)
    .bind(request.weekly_limit)
    .bind(request.daily_token_cap)
    .bind(request.wake_on)
    .execute(&state.pool)
    .await?;

    Ok(Json(shown(&state, id).await?))
}

pub async fn delete(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    assistants::find_owned(&state, id, user.id).await?;
    sqlx::query("delete from duties where assistant_id = $1").bind(id).execute(&state.pool).await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn run(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    assistants::find_owned(&state, id, user.id).await?;
    let Some(duty) = load(&state, id).await? else {
        return Err(ApiError::not_found("duty"));
    };

    if duty.state == "working" {
        return Err(ApiError::conflict("round_running", "A round is running. Wait for it to end, or interrupt it, then run the duty again."));
    }

    sqlx::query("update duties set state = 'sleeping', sleep_until = now(), wake_reason = 'run_now', reason = null, updated_at = now() where assistant_id = $1").bind(id).execute(&state.pool).await?;

    Ok(Json(shown(&state, id).await?))
}

pub async fn pause(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    assistants::find_owned(&state, id, user.id).await?;
    sqlx::query(
        "update duties set paused = true, state = case when state = 'working' then state else 'paused' end,
             sleep_until = case when state = 'working' then sleep_until else null end, updated_at = now()
         where assistant_id = $1",
    )
    .bind(id)
    .execute(&state.pool)
    .await?;

    Ok(Json(shown(&state, id).await?))
}

pub async fn resume(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    assistants::find_owned(&state, id, user.id).await?;
    sqlx::query(
        "update duties set paused = false, state = case when state = 'paused' then 'sleeping' else state end,
             sleep_until = case when state = 'paused' then now() else sleep_until end,
             wake_reason = case when state = 'paused' then 'resumed' else wake_reason end, updated_at = now()
         where assistant_id = $1",
    )
    .bind(id)
    .execute(&state.pool)
    .await?;

    Ok(Json(shown(&state, id).await?))
}

pub async fn round_ended(state: &AppState, conversation_id: Uuid) -> ApiResult<()> {
    sqlx::query(
        "update duties d set state = case when d.paused then 'paused' else 'sleeping' end,
             sleep_until = case when d.paused then null else now() + make_interval(secs => d.wake_every_seconds) end,
             wake_reason = case when d.paused then null else 'timer' end, round_started_at = null, updated_at = now()
         from assistants a
         where a.id = d.assistant_id and a.conversation_id = $1 and d.state = 'working'",
    )
    .bind(conversation_id)
    .execute(&state.pool)
    .await?;

    Ok(())
}

pub async fn run_regularly(state: AppState) {
    run_while_ready(&state, "start the due duty rounds", state.config.scheduler_tick, || start_due(&state)).await;
}

async fn start_due(state: &AppState) -> ApiResult<()> {
    let due = sqlx::query_as::<_, (Uuid, Option<String>)>(sqlx::AssertSqlSafe(format!(
        "update duties set state = 'working', round_started_at = now(), updated_at = now()
         where assistant_id in (
             select assistant_id from duties
             where state in ('sleeping', 'waiting_for_quota') and (not paused or wake_reason = 'run_now') and sleep_until <= now()
             order by sleep_until limit {DUE_BATCH} for update skip locked)
         returning assistant_id, wake_reason",
    )))
    .fetch_all(&state.pool)
    .await?;

    for (assistant_id, wake_reason) in due {
        if let Err(error) = start_round(state, assistant_id, wake_reason.as_deref()).await {
            let cause = error.into_cause();
            tracing::warn!("could not start a round of the duty of assistant {assistant_id}: {cause}");
            sqlx::query("update duties set state = 'sleeping', reason = $2, sleep_until = now() + make_interval(secs => wake_every_seconds), round_started_at = null where assistant_id = $1")
                .bind(assistant_id)
                .bind(cause.to_string())
                .execute(&state.pool)
                .await?;
        }
    }

    Ok(())
}

async fn start_round(state: &AppState, assistant_id: Uuid, wake_reason: Option<&str>) -> ApiResult<()> {
    let Some(duty) = load(state, assistant_id).await? else {
        return Ok(());
    };

    if let Some(reason) = quota_shut(state, assistant_id, &duty).await? {
        sqlx::query("update duties set state = 'waiting_for_quota', reason = $2, sleep_until = now() + make_interval(secs => $3), round_started_at = null, updated_at = now() where assistant_id = $1")
            .bind(assistant_id)
            .bind(reason)
            .bind(QUOTA_RECHECK_SECONDS as f64)
            .execute(&state.pool)
            .await?;

        return Ok(());
    }

    sqlx::query("update duties set reason = null where assistant_id = $1").bind(assistant_id).execute(&state.pool).await?;
    let owner = sqlx::query_scalar::<_, Uuid>("select owner from assistants where id = $1").bind(assistant_id).fetch_one(&state.pool).await?;
    let why = match wake_reason {
        Some("started") => "Duty started",
        Some("run_now") => "Run now",
        Some("resumed") => "Duty resumed",
        _ => "Woken by its timer",
    };
    let text = format!("A round of your duty. {why}.\n\nDuty: {}\n\nWork on it for this round, then end your turn. The next round starts on its own.", duty.text);

    assistants::wake(state, owner, assistant_id, PromptRequest { text, origin: Some(DUTY_ORIGIN.to_string()), ..Default::default() }, &StartOverrides::default()).await?;

    Ok(())
}

async fn quota_shut(state: &AppState, assistant_id: Uuid, duty: &Duty) -> ApiResult<Option<String>> {
    let used_today = tokens_today(state, assistant_id).await?;

    if used_today >= duty.daily_token_cap {
        return Ok(Some(format!("{} tokens used today, over this duty's daily cap of {}.", grouped(used_today), grouped(duty.daily_token_cap))));
    }

    let session = sqlx::query_as::<_, (Uuid, String, Option<String>)>("select c.node_id, c.agent, c.account from assistants a join conversations c on c.id = a.conversation_id where a.id = $1")
        .bind(assistant_id)
        .fetch_optional(&state.pool)
        .await?;
    let Some((node_id, agent, account)) = session.filter(|(_, agent, _)| agent != CHAT_AGENT) else {
        return Ok(None);
    };
    let windows = account_usage::windows_of(state, node_id, parse_enum(&agent)?, account.as_deref()).await?;
    let limits = [("5-hour", FIVE_HOUR_WINDOW, duty.five_hour_limit), ("Weekly", WEEKLY_WINDOW, duty.weekly_limit)];

    for (label, name, limit) in limits {
        if let Some(window) = windows.iter().find(|window| window.name == name)
            && window.used_percent >= limit
        {
            return Ok(Some(format!("{label} window at {}%, over this duty's limit of {}%.", window.used_percent.round(), limit.round())));
        }
    }

    Ok(None)
}

fn grouped(number: i64) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();

    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }

        grouped.push(digit);
    }

    grouped
}
