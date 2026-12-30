use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, ResetAnswer};
use crate::store::enum_text;
use axum::Json as AxumJson;
use axum::extract::State;
use axum::http::StatusCode;
use chrono::{DateTime, Duration, Utc};
use mycelium_proto::api::{UseResetRequest, UseResetResponse};
use mycelium_proto::conversation::{AgentId, LoginInfo, ResetCredits, UsageWindow};
use mycelium_proto::link::ControlToNode;
use sqlx::types::Json;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

const HISTORY_DAYS: i64 = 400;
const SHORTEST_SPAN_MINUTES: i64 = 10;
const FALL_THAT_MEANS_A_RESET: f64 = 0.5;
const PROJECTION_HISTORY_DAYS: i32 = 8;

type Point = (DateTime<Utc>, Vec<UsageWindow>);

pub async fn cache(tx: &mut Transaction<'_, Postgres>, node_id: Uuid, login: &mut LoginInfo) -> ApiResult<()> {
    let account = login.account.as_deref().unwrap_or_default();

    if let Some(read_at) = login.usage_read_at.filter(|_| !login.windows.is_empty()) {
        sqlx::query("insert into login_usage_history (node_id, agent, account, read_at, windows) values ($1, $2, $3, $4, $5) on conflict do nothing")
            .bind(node_id)
            .bind(enum_text(&login.agent))
            .bind(account)
            .bind(read_at)
            .bind(Json(&login.windows))
            .execute(&mut **tx)
            .await?;
    }

    let latest = sqlx::query_as::<_, (DateTime<Utc>, Json<Vec<UsageWindow>>)>("select read_at, windows from login_usage_history where node_id = $1 and agent = $2 and account = $3 order by read_at desc limit 1")
        .bind(node_id)
        .bind(enum_text(&login.agent))
        .bind(account)
        .fetch_optional(&mut **tx)
        .await?;

    if let Some((read_at, windows)) = latest {
        if login.windows.is_empty() || login.usage_read_at.is_none_or(|incoming| incoming < read_at) {
            login.usage_left = windows.0.iter().map(|window| window.used_percent).reduce(f64::max).map(|used| (100.0 - used).round().clamp(0.0, 100.0) as u8);
            login.windows = windows.0;
            login.usage_read_at = Some(read_at);
        }

        sqlx::query("delete from login_usage_history where node_id = $1 and agent = $2 and account = $3 and source = 'mycelium' and read_at < now() - make_interval(days => $4::int) and read_at < $5")
            .bind(node_id)
            .bind(enum_text(&login.agent))
            .bind(account)
            .bind(HISTORY_DAYS as i32)
            .bind(read_at)
            .execute(&mut **tx)
            .await?;
    }

    Ok(())
}

pub async fn project_windows(state: &AppState, node_ids: &[Uuid]) -> ApiResult<Vec<(Uuid, String, String, Vec<Point>)>> {
    let rows = sqlx::query_as::<_, (Uuid, String, String, DateTime<Utc>, Json<Vec<UsageWindow>>)>("select node_id, agent, account, read_at, windows from login_usage_history where node_id = any($1) and read_at > now() - make_interval(days => $2) order by read_at").bind(node_ids).bind(PROJECTION_HISTORY_DAYS).fetch_all(&state.pool).await?;
    let mut grouped: Vec<(Uuid, String, String, Vec<Point>)> = Vec::new();

    for (node_id, agent, account, read_at, windows) in rows {
        match grouped.iter_mut().find(|group| group.0 == node_id && group.1 == agent && group.2 == account) {
            Some(group) => group.3.push((read_at, windows.0)),
            None => grouped.push((node_id, agent, account, vec![(read_at, windows.0)])),
        }
    }

    Ok(grouped)
}

pub fn with_projections(windows: Vec<UsageWindow>, history: &[Point]) -> Vec<UsageWindow> {
    windows
        .into_iter()
        .map(|window| {
            let (rate_per_hour, runs_out_at) = project(&window, history);

            UsageWindow { rate_per_hour, runs_out_at, ..window }
        })
        .collect()
}

fn project(window: &UsageWindow, history: &[Point]) -> (Option<f64>, Option<DateTime<Utc>>) {
    let points: Vec<(DateTime<Utc>, f64)> = history.iter().filter_map(|(at, windows)| windows.iter().find(|candidate| candidate.name == window.name).map(|found| (*at, found.used_percent))).collect();
    let cycle_start = points.windows(2).rposition(|pair| pair[1].1 < pair[0].1 - FALL_THAT_MEANS_A_RESET).map_or(0, |index| index + 1);
    let cycle = &points[cycle_start..];
    let (Some(first), Some(last)) = (cycle.first(), cycle.last()) else {
        return (None, None);
    };

    if last.0 - first.0 < Duration::minutes(SHORTEST_SPAN_MINUTES) {
        return (None, None);
    }

    let hours = (last.0 - first.0).num_seconds() as f64 / 3600.0;
    let rate = (last.1 - first.1) / hours;

    if rate <= 0.0 {
        return (None, None);
    }

    let hours_left = (100.0 - last.1).max(0.0) / rate;
    let runs_out_at = last.0 + Duration::seconds((hours_left * 3600.0) as i64);
    let before_reset = window.resets_at.is_none_or(|resets_at| runs_out_at < resets_at);

    (Some(rate), before_reset.then_some(runs_out_at))
}

pub async fn windows_of(state: &AppState, node_id: Uuid, agent: AgentId, account: Option<&str>) -> ApiResult<Vec<UsageWindow>> {
    let windows = sqlx::query_scalar::<_, Json<Vec<UsageWindow>>>(
        "select usage_windows from logins where node_id = $1 and agent = $2 and ($3::text is null or coalesce(account, '') = $3)
         order by managed, jsonb_array_length(usage_windows) > 0 desc limit 1",
    )
    .bind(node_id)
    .bind(enum_text(&agent))
    .bind(account)
    .fetch_optional(&state.pool)
    .await?;

    let now = Utc::now();

    Ok(windows.map(|windows| windows.0.into_iter().filter(|window| window.resets_at.is_none_or(|reset| reset > now)).collect()).unwrap_or_default())
}

pub async fn shows_room(state: &AppState, node_id: Uuid, conversation_id: Uuid, limit: &str) -> ApiResult<bool> {
    let reading = sqlx::query_as::<_, (Json<Vec<UsageWindow>>, Option<i16>, Option<bool>)>(
        "select l.usage_windows, l.usage_left, l.out_of_credits from logins l join conversations c on c.agent = l.agent and (c.account is null or c.account = l.account)
         where l.node_id = $1 and c.id = $2 order by l.managed, jsonb_array_length(l.usage_windows) > 0 desc limit 1",
    )
    .bind(node_id)
    .bind(conversation_id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((Json(windows), usage_left, out_of_credits)) = reading else {
        return Ok(false);
    };

    if limit == "credits" {
        return Ok(out_of_credits == Some(false));
    }

    if windows.is_empty() {
        return Ok(usage_left.is_some_and(|left| left > 0));
    }

    let now = Utc::now();
    let current: Vec<&UsageWindow> = windows.iter().filter(|window| window.resets_at.is_none_or(|reset| reset > now)).collect();

    Ok(match current.iter().find(|window| window.name == limit) {
        Some(window) => window.used_percent < 100.0,
        None => !current.is_empty() && current.iter().all(|window| window.used_percent < 100.0),
    })
}

const RESET_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

pub async fn use_reset(State(state): State<AppState>, user: AuthUser, AxumJson(request): AxumJson<UseResetRequest>) -> ApiResult<AxumJson<UseResetResponse>> {
    let account = request.account.as_deref().map(str::trim).filter(|account| !account.is_empty()).map(str::to_string);

    if request.agent == AgentId::Claude {
        let credit_id = request.credit_id.as_deref().and_then(|id| id.parse::<Uuid>().ok());
        let already = sqlx::query_scalar::<_, bool>("select exists (select 1 from manual_resets where owner = $1 and agent = 'claude' and account = $2 and used_key = $3)")
            .bind(user.id)
            .bind(account.as_deref().unwrap_or_default())
            .bind(&request.idempotency_key)
            .fetch_one(&state.pool)
            .await?;

        if already {
            return Ok(AxumJson(UseResetResponse { outcome: "marked".into() }));
        }

        let marked = sqlx::query(
            "update manual_resets set used_at = now(), used_key = $4
             where id = (select id from manual_resets where owner = $1 and agent = 'claude' and account = $2 and used_at is null and expires_at > now() and ($3::uuid is null or id = $3) order by expires_at, created_at limit 1 for update skip locked)",
        )
        .bind(user.id)
        .bind(account.as_deref().unwrap_or_default())
        .bind(credit_id)
        .bind(&request.idempotency_key)
        .execute(&state.pool)
        .await?;

        if marked.rows_affected() == 0 {
            return Ok(AxumJson(UseResetResponse { outcome: "noCredit".into() }));
        }

        let summaries = crate::store::node_summaries(&state, None).await?;
        crate::store::publish_summaries(&state, summaries, Some(user.id)).await?;

        return Ok(AxumJson(UseResetResponse { outcome: "marked".into() }));
    }

    let holders = sqlx::query_as::<_, (Uuid, Option<Json<ResetCredits>>)>(
        "select l.node_id, l.reset_credits from logins l join nodes n on n.id = l.node_id where l.agent = $1 and coalesce(l.account, '') = coalesce($2, '') and l.state = 'signed_in' and n.revoked_at is null",
    )
    .bind(enum_text(&request.agent))
    .bind(&account)
    .fetch_all(&state.pool)
    .await?;
    let with_credits: Vec<Uuid> = holders.into_iter().filter(|(_, credits)| credits.as_ref().is_some_and(|credits| credits.0.available_count > 0)).map(|(node_id, _)| node_id).collect();

    if with_credits.is_empty() {
        return Err(ApiError::conflict("no_reset", "This account has no banked resets."));
    }

    let Some(node_id) = with_credits.into_iter().find(|node_id| state.hub.is_online(*node_id)) else {
        return Err(crate::nodes::node_offline());
    };

    let asked = state.ask_node::<ResetAnswer>(node_id, RESET_TIMEOUT, |request_id| ControlToNode::UseReset { request_id, agent: request.agent, account: account.clone(), idempotency_key: request.idempotency_key.clone() }).await;

    let Some(answer) = asked else {
        return Err(ApiError::new(StatusCode::GATEWAY_TIMEOUT, "reset_timeout", "Codex did not answer. Check the account's usage before trying again."));
    };

    match answer.outcome {
        Some(outcome) => Ok(AxumJson(UseResetResponse { outcome })),
        None => Err(ApiError::conflict("reset_failed", answer.error.unwrap_or_else(|| "Codex could not use the reset.".into()))),
    }
}
