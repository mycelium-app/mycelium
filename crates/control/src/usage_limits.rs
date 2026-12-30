use crate::account_usage::{shows_room, windows_of};
use crate::auth::AuthUser;
use crate::boot::run_while_ready;
use crate::error::{ApiError, ApiResult};
use crate::nodes::node_offline;
use crate::prompts::{continue_unless_queued, retry_failed};
use crate::state::AppState;
use crate::store::{CONVERSATION_COLUMNS, ConversationRow, TURN_HAS_ENDED, find_owned, parse_enum};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use mycelium_proto::api::{OnUsageLimit, ResumeRequest, UsageLimitSetting};
use mycelium_proto::conversation::{AgentId, EventKind, UsageWindow};
use mycelium_proto::stream::StreamMessage;
use serde_json::{Value, json};
use uuid::Uuid;

pub const RESUME_DELAY_SECONDS: i64 = 60;
pub const AUTOMATIC_RESUME_CAP: i32 = 3;
const UNKNOWN_RESET_SECONDS: i64 = 60 * 60;
const SPENT_PERCENT: f64 = 100.0;
const DUE_BATCH: i64 = 20;
const LIMIT_REPLY_LENGTH: usize = 400;
const CONTINUE_TEXT: &str = "The usage limit has reset. Continue from where you stopped.";

#[derive(Debug, Clone, PartialEq)]
pub struct UsageLimit {
    pub window: String,
    pub resets_at: Option<DateTime<Utc>>,
}

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

pub fn detect(message: &str, now: DateTime<Utc>, fallback_zone: Tz) -> Option<UsageLimit> {
    let lower = message.to_lowercase();
    let window = window_of(&lower)?;
    let resets_at = reset_of(&lower, now, fallback_zone);

    Some(UsageLimit { window: window.into(), resets_at })
}

const REFUSAL_PREFIXES: [&str; 2] = ["internal error: ", "api error: "];
const REFUSALS_BY_OPENING: [&str; 3] = ["your workspace is out of credits", "this workspace is out of credits", "you're out of vibe allowance"];
const REFUSALS_NAMING_A_LIMIT: [&str; 2] = ["you've hit your ", "you've reached your "];
const LIMITS_REPORTED_AS_REACHED: [&str; 8] = ["claude ai usage", "claude usage", "usage", "session", "5-hour", "weekly", "opus weekly", "opus"];
const LONGEST_LIMIT_NAME_IN_WORDS: usize = 3;

pub fn is_refusal(text: &str) -> bool {
    let lower = text.to_lowercase().replace('\u{2019}', "'");
    let sentence = REFUSAL_PREFIXES.iter().find_map(|prefix| lower.strip_prefix(prefix)).unwrap_or(&lower);
    let ends_or_goes_on_as_a_refusal = |rest: &str| rest.trim().is_empty() || rest.starts_with(['.', '|']) || rest.starts_with(" for ") || rest.trim_start().starts_with(['·', '∙']);

    if REFUSALS_BY_OPENING.iter().any(|opening| sentence.starts_with(opening)) {
        return true;
    }

    if let Some((name, rest)) = REFUSALS_NAMING_A_LIMIT.iter().find_map(|opening| sentence.strip_prefix(opening)).and_then(|named| named.split_once("limit")) {
        return name.split_whitespace().count() <= LONGEST_LIMIT_NAME_IN_WORDS && ends_or_goes_on_as_a_refusal(rest);
    }

    sentence.split_once(" limit reached").is_some_and(|(name, rest)| LIMITS_REPORTED_AS_REACHED.contains(&name) && ends_or_goes_on_as_a_refusal(rest))
}

pub fn refusal_in_reply(reply: &str) -> Option<&str> {
    let reply = reply.trim();
    let last_line = reply.lines().next_back()?.trim();
    let joined_to_earlier_text = last_line.char_indices().filter(|(_, character)| ['.', '!', '?', ':', ')'].contains(character)).map(|(index, character)| &last_line[index + character.len_utf8()..]);

    [reply, last_line].into_iter().chain(joined_to_earlier_text).find(|text| text.chars().count() <= LIMIT_REPLY_LENGTH && is_refusal(text))
}

fn window_of(lower: &str) -> Option<&'static str> {
    if lower.contains("workspace is out of credits") {
        return Some("credits");
    }

    if lower.contains("session limit") || lower.contains("5-hour limit") || lower.contains("five-hour limit") {
        return Some("five_hour");
    }

    if lower.contains("opus limit") {
        return Some("seven_day_opus");
    }

    if lower.contains("weekly limit") || lower.contains("7-day limit") || lower.contains("seven-day limit") {
        return Some("seven_day");
    }

    if lower.contains("hit your usage limit") || lower.contains("usage limit reached") || lower.contains("hit your limit") || lower.contains("out of vibe allowance") {
        return Some("usage");
    }

    None
}

fn reset_of(lower: &str, now: DateTime<Utc>, fallback_zone: Tz) -> Option<DateTime<Utc>> {
    if let Some(epoch) = lower.split_once("usage limit reached|").and_then(|(_, rest)| rest.trim().parse::<i64>().ok()) {
        return DateTime::from_timestamp(epoch, 0);
    }

    let after = lower.split_once("resets").map(|(_, rest)| rest)?;
    let zone = zone_in(after).unwrap_or(fallback_zone);
    let words: Vec<&str> = after.split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')' || c == '·' || c == '∙').filter(|word| !word.is_empty() && *word != "at" && *word != "on").collect();
    let time_index = words.iter().position(|word| time_of(word).is_some())?;
    let time = time_of(words[time_index])?;
    let date = time_index.checked_sub(2).and_then(|start| date_of(words[start], words[start + 1]));
    let today = now.with_timezone(&zone).date_naive();

    match date {
        Some((month, day)) => (0..=1).find_map(|years| zoned(zone, NaiveDate::from_ymd_opt(today.year() + years, month, day)?, time).filter(|candidate| *candidate > now)),
        None => (0..=1).find_map(|days| zoned(zone, today + Duration::days(days), time).filter(|candidate| *candidate > now)),
    }
}

fn zone_in(text: &str) -> Option<Tz> {
    let inside = text.split_once('(')?.1.split_once(')')?.0.trim();

    inside.split('/').map(|part| part.split('_').map(capitalised).collect::<Vec<_>>().join("_")).collect::<Vec<_>>().join("/").parse().ok().or_else(|| inside.to_uppercase().parse().ok())
}

fn capitalised(word: &str) -> String {
    let mut characters = word.chars();

    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

fn time_of(word: &str) -> Option<NaiveTime> {
    let (digits, evening) = match (word.strip_suffix("am"), word.strip_suffix("pm")) {
        (Some(digits), _) => (digits, Some(false)),
        (_, Some(digits)) => (digits, Some(true)),
        _ => (word, None),
    };
    let (hour, minute) = digits.split_once(':').map_or((digits, "0"), |parts| parts);
    let hour: u32 = hour.parse().ok()?;
    let minute: u32 = minute.parse().ok()?;

    if evening.is_none() && !digits.contains(':') {
        return None;
    }

    let hour = match evening {
        Some(evening) if (1..=12).contains(&hour) => hour % 12 + if evening { 12 } else { 0 },
        Some(_) => return None,
        None => hour,
    };

    NaiveTime::from_hms_opt(hour, minute, 0)
}

fn date_of(month: &str, day: &str) -> Option<(u32, u32)> {
    let month = MONTHS.iter().position(|name| month.starts_with(name))? as u32 + 1;
    let day = day.trim_end_matches(|c: char| c.is_alphabetic()).parse().ok()?;

    Some((month, day))
}

fn zoned(zone: Tz, date: NaiveDate, time: NaiveTime) -> Option<DateTime<Utc>> {
    zone.from_local_datetime(&date.and_time(time)).earliest().map(|instant| instant.with_timezone(&Utc))
}

pub struct Detected {
    pub payload: Value,
    pub resume_at: Option<DateTime<Utc>>,
    pub resumes_on_another_account: bool,
    pub account: Option<String>,
    pub account_has_room: bool,
}

pub fn limiting_reset(windows: &[UsageWindow], name: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    if windows.is_empty() {
        return None;
    }

    let spent = windows.iter().find(|window| window.name == name).or_else(|| windows.iter().filter(|window| window.used_percent >= SPENT_PERCENT).max_by(|a, b| a.used_percent.total_cmp(&b.used_percent)));

    Some(spent.and_then(|window| window.resets_at).filter(|at| *at > now).unwrap_or(now + Duration::seconds(UNKNOWN_RESET_SECONDS)))
}

#[derive(sqlx::FromRow)]
struct LimitedConversation {
    agent: String,
    account: Option<String>,
    limit_resumes: i32,
    side_chat: bool,
    time_zone: Option<String>,
    on_usage_limit: String,
}

pub async fn inspect(state: &AppState, node_id: Uuid, conversation_id: Uuid, message: &str) -> ApiResult<Option<Detected>> {
    let row = sqlx::query_as::<_, LimitedConversation>(
        "select c.agent, c.account, c.limit_resumes, c.parent_id is not null as side_chat, u.time_zone, coalesce(s.on_usage_limit, 'resume') as on_usage_limit
         from conversations c join users u on u.id = c.owner left join user_settings s on s.owner = c.owner where c.id = $1",
    )
    .bind(conversation_id)
    .fetch_optional(&state.pool)
    .await?;

    let Some(LimitedConversation { agent, account, limit_resumes: resumes, side_chat, time_zone, on_usage_limit }) = row else {
        return Ok(None);
    };
    let now = Utc::now();
    let zone = time_zone.and_then(|name| name.parse().ok()).unwrap_or(Tz::UTC);

    let Some(mut limit) = detect(message, now, zone) else {
        return Ok(None);
    };

    if limit.resets_at.is_none() && limit.window != "credits" {
        let windows = windows_of(state, node_id, parse_enum(&agent)?, account.as_deref()).await?;
        limit.resets_at = limiting_reset(&windows, &limit.window, now);
    }

    let resumes_on_another_account = on_usage_limit == "resume" && resumes < AUTOMATIC_RESUME_CAP;
    let automatic = resumes_on_another_account && !side_chat;
    let resume_at = limit.resets_at.filter(|_| automatic).map(|at| at + Duration::seconds(RESUME_DELAY_SECONDS));

    Ok(Some(Detected { payload: json!({"message": message, "usage_limit": {"window": limit.window, "resets_at": limit.resets_at}}), resume_at, resumes_on_another_account, account, account_has_room: false }))
}

pub async fn inspect_reply(state: &AppState, node_id: Uuid, conversation_id: Uuid) -> ApiResult<Option<(String, Detected)>> {
    let reply = sqlx::query_scalar::<_, Option<String>>(
        "with last_text as (
             select max(seq) as text_seq from events where conversation_id = $1 and kind = 'acp_update' and payload->'update'->>'sessionUpdate' = 'agent_message_chunk'
         )
         select string_agg(payload->'update'->'content'->>'text', '' order by seq) from events, last_text
         where conversation_id = $1 and kind = 'acp_update' and payload->'update'->>'sessionUpdate' = 'agent_message_chunk'
           and last_text.text_seq > coalesce((select max(seq) from events where conversation_id = $1 and kind = 'user_message'), 0)
           and events.seq > coalesce((select max(seq) from events where conversation_id = $1 and seq < last_text.text_seq
               and (kind in ('user_message', 'turn_end') or (kind = 'acp_update' and payload->'update'->>'sessionUpdate' in ('tool_call', 'tool_call_update')))), 0)",
    )
    .bind(conversation_id)
    .fetch_optional(&state.pool)
    .await?
    .flatten();
    let Some(message) = reply.as_deref().and_then(refusal_in_reply) else {
        return Ok(None);
    };
    let Some(limit) = inspect(state, node_id, conversation_id, message).await? else {
        return Ok(None);
    };
    let window = limit.payload["usage_limit"]["window"].as_str().unwrap_or_default();
    let account_has_room = shows_room(state, node_id, conversation_id, window).await?;

    Ok(Some((message.to_string(), Detected { account_has_room, ..limit })))
}

pub async fn inspect_reply_after_turn(state: &AppState, node_id: Uuid, conversation_id: Uuid) -> ApiResult<Option<(String, Detected)>> {
    let replied_after_turn = sqlx::query_scalar::<_, bool>(sqlx::AssertSqlSafe(format!(
        "select {TURN_HAS_ENDED} and exists (
             select 1 from events where conversation_id = $1 and kind = 'acp_update' and payload->'update'->>'sessionUpdate' = 'agent_message_chunk'
               and seq > coalesce((select max(seq) from events where conversation_id = $1 and kind in ('turn_end', 'error')), 0))",
    )))
    .bind(conversation_id)
    .fetch_one(&state.pool)
    .await?;

    if !replied_after_turn {
        return Ok(None);
    }

    inspect_reply(state, node_id, conversation_id).await
}

pub async fn inspect_refused_review(state: &AppState, node_id: Uuid, conversation_id: Uuid) -> ApiResult<Option<(String, Detected)>> {
    let refusals = sqlx::query_scalar::<_, sqlx::types::Json<Value>>(
        "select payload->'update' from events
         where conversation_id = $1 and kind = 'acp_update' and payload->'update'->>'toolCallId' like 'guardian_assessment:%' and payload->'update'->>'status' = 'failed'
           and seq > coalesce((select max(seq) from events where conversation_id = $1 and kind = 'user_message'), 0)
         order by seq",
    )
    .bind(conversation_id)
    .fetch_all(&state.pool)
    .await?;
    let mut texts = Vec::new();

    for refusal in &refusals {
        texts_in(&refusal.0, &mut texts);
    }

    for text in texts {
        if let Some(limit) = inspect(state, node_id, conversation_id, &text).await? {
            return Ok(Some((text, limit)));
        }
    }

    Ok(None)
}

fn texts_in(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::String(text) => found.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| texts_in(item, found)),
        Value::Object(fields) => fields.values().for_each(|field| texts_in(field, found)),
        _ => {}
    }
}

pub async fn inspect_workflow_line(state: &AppState, node_id: Uuid, conversation_id: Uuid, line: &Value) -> ApiResult<Option<Value>> {
    if !matches!(line["type"].as_str(), Some("failed" | "result")) {
        return Ok(None);
    }

    let failure = ["message", "reason"].iter().find_map(|field| line[*field].as_str()).map(str::trim).filter(|text| text.chars().count() <= LIMIT_REPLY_LENGTH);
    let text = failure.or_else(|| line["result"].as_str().and_then(refusal_in_reply));
    let Some(text) = text else {
        return Ok(None);
    };
    let Some(limit) = inspect(state, node_id, conversation_id, text).await? else {
        return Ok(None);
    };

    if let Some(at) = limit.resume_at {
        schedule(state, conversation_id, at).await?;
    }

    Ok(Some(limit.payload["usage_limit"].clone()))
}

pub async fn schedule(state: &AppState, conversation_id: Uuid, at: DateTime<Utc>) -> ApiResult<()> {
    schedule_where(state, conversation_id, at, "true").await
}

pub async fn schedule_while_failed(state: &AppState, conversation_id: Uuid, at: DateTime<Utc>) -> ApiResult<()> {
    schedule_where(state, conversation_id, at, "status = 'failed'").await
}

async fn schedule_where(state: &AppState, conversation_id: Uuid, at: DateTime<Utc>, condition: &'static str) -> ApiResult<()> {
    let row = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!("update conversations set resume_at = $2 where id = $1 and resume_at is distinct from $2 and {condition} returning {CONVERSATION_COLUMNS}")))
        .bind(conversation_id)
        .bind(at)
        .fetch_optional(&state.pool)
        .await?;

    if let Some(row) = row {
        state.publish(Some(row.owner), StreamMessage::Conversation(row.to_proto()?));
    }

    Ok(())
}

pub async fn resume(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, request: Option<Json<ResumeRequest>>) -> ApiResult<StatusCode> {
    let row = find_owned(&state.pool, id, user.id).await?;

    let limit = latest_limit(&state, id).await?;

    if row.status != "failed" && limit.is_none() {
        return Err(ApiError::conflict("not_failed", "This conversation has not stopped, so there is nothing to resume."));
    }

    let chosen = request.and_then(|Json(request)| request.at);
    let at = match chosen {
        Some(at) => at,
        None => limit.flatten().map(|at| at + Duration::seconds(RESUME_DELAY_SECONDS)).ok_or_else(|| ApiError::conflict("no_reset_time", "Mycelium does not know when the limit resets. Choose a time to resume."))?,
    };

    schedule(&state, id, at.max(Utc::now())).await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn cancel_resume(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    find_owned(&state.pool, id, user.id).await?;
    let row = sqlx::query_as::<_, ConversationRow>(sqlx::AssertSqlSafe(format!("update conversations set resume_at = null where id = $1 and resume_at is not null returning {CONVERSATION_COLUMNS}")))
        .bind(id)
        .fetch_optional(&state.pool)
        .await?;

    if let Some(row) = row {
        state.publish(Some(row.owner), StreamMessage::Conversation(row.to_proto()?));
    }

    Ok(StatusCode::NO_CONTENT)
}

const CONTINUE_WORDS: &str = "Continue from where you stopped.";

pub async fn held_until(state: &AppState, row: &ConversationRow, origin: Option<&str>) -> ApiResult<Option<Option<DateTime<Utc>>>> {
    let Ok(agent) = parse_enum::<AgentId>(&row.agent) else {
        return Ok(None);
    };
    let now = Utc::now();
    let current = crate::routing::candidates(state, row.owner, agent, Some(row.node_id)).await?.into_iter().find(|candidate| row.account.as_ref() == Some(&candidate.account));

    if let Some(current) = current {
        return Ok(current.usage.limited.then_some(current.usage.frees_at));
    }

    if row.status != "failed" {
        return Ok(None);
    }

    let failure = sqlx::query_as::<_, (Value, Option<Value>)>(
        "select failure.payload, (select moved.payload->'from' from events moved where moved.conversation_id = $1 and moved.kind = 'continued' and moved.seq > failure.seq and moved.payload ? 'from' order by moved.seq limit 1)
         from events failure where failure.conversation_id = $1 and failure.kind = 'error' order by failure.seq desc limit 1",
    )
    .bind(row.id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((failure, moved_from)) = failure else {
        return Ok(None);
    };
    let Some(limit) = failure.get("usage_limit") else {
        return Ok(None);
    };

    if moved_from.is_some_and(|from| from["agent"].as_str() != Some(row.agent.as_str()) || from["account"].as_str() != row.account.as_deref()) {
        return Ok(None);
    }

    let resets_at = limit["resets_at"].as_str().and_then(|at| at.parse::<DateTime<Utc>>().ok());

    Ok(match resets_at {
        Some(at) => (at > now).then_some(Some(at)),
        None => matches!(origin, Some(crate::watches::EVENT_ORIGIN | crate::watches::NOTICE_ORIGIN)).then_some(None),
    })
}

pub async fn resume_once_free(state: &AppState, row: &ConversationRow, until: Option<DateTime<Utc>>) -> ApiResult<()> {
    if row.resume_at.is_none() {
        let at = until.unwrap_or_else(|| Utc::now() + Duration::seconds(UNKNOWN_RESET_SECONDS));

        schedule(state, row.id, at + Duration::seconds(RESUME_DELAY_SECONDS)).await?;

        let zone = crate::wellness::zone_of(state, row.owner, None).await?;
        let account = row.account.as_deref().unwrap_or("This conversation's account");
        let message = format!("{account} is at its usage limit until {}. Messages in the queue go then.", at.with_timezone(&zone).format("%-d %b %H:%M %Z"));
        crate::link::record(state, row.node_id, row.id, None, EventKind::SessionNotice, json!({"setting": "usage_limit", "message": message}), None).await?;
    }

    Ok(())
}

#[derive(sqlx::FromRow)]
struct SentMessage {
    event: i64,
    payload: Value,
}

pub(crate) async fn requeue_unanswered(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, id: Uuid) -> ApiResult<usize> {
    let (worked, said) = sqlx::query_as::<_, (bool, Option<String>)>(
        "with last_message as (select coalesce(max(seq), 0) as seq from events where conversation_id = $1 and kind = 'user_message')
         select coalesce(bool_or(payload->'update'->>'sessionUpdate' = 'tool_call'), false),
                string_agg(payload->'update'->'content'->>'text', '' order by events.seq) filter (where payload->'update'->>'sessionUpdate' = 'agent_message_chunk')
         from events, last_message where conversation_id = $1 and kind = 'acp_update' and events.seq > last_message.seq",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    let answered = said.unwrap_or_default().lines().map(str::trim).any(|line| !line.is_empty() && !is_refusal(line));

    if worked || answered {
        return Ok(0);
    }

    let unanswered = sqlx::query_as::<_, SentMessage>(
        "with last_message as (select coalesce(max(seq), 0) as seq from events where conversation_id = $1 and kind = 'user_message'),
              answered as (select coalesce(max(events.seq), 0) as seq from events, last_message where conversation_id = $1 and events.seq < last_message.seq
                  and (kind in ('turn_end', 'error') or (kind = 'acp_update' and payload->'update'->>'sessionUpdate' in ('tool_call', 'agent_message_chunk'))))
         select id as event, payload from events, answered where conversation_id = $1 and kind = 'user_message' and events.seq > answered.seq
           and not exists (select 1 from queued_prompts q where q.conversation_id = $1 and q.returned_event = coalesce((events.payload->>'redelivery_of')::bigint, events.id))
         order by events.seq",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    let returned: Vec<SentMessage> = unanswered.into_iter().filter(|message| message.payload["origin"] != crate::goals::GOAL_ORIGIN && !message.payload["text"].as_str().is_some_and(|text| text.ends_with(CONTINUE_WORDS))).collect();
    let first = sqlx::query_scalar::<_, i32>("select coalesce(min(position), 1) from queued_prompts where conversation_id = $1").bind(id).fetch_one(&mut **tx).await? - returned.len() as i32;

    for (position, message) in (first..).zip(&returned) {
        let shown = message.payload["redelivery_of"].as_i64().unwrap_or(message.event);

        sqlx::query("insert into queued_prompts (conversation_id, position, text, attachments, origin, returned_event) values ($1, $2, $3, $4, $5, $6)")
            .bind(id)
            .bind(position)
            .bind(message.payload["text"].as_str().unwrap_or_default())
            .bind(message.payload.get("attachments").cloned().unwrap_or_else(|| json!([])))
            .bind(message.payload["origin"].as_str())
            .bind(shown)
            .execute(&mut **tx)
            .await?;
    }

    Ok(returned.len())
}

async fn latest_limit(state: &AppState, conversation_id: Uuid) -> ApiResult<Option<Option<DateTime<Utc>>>> {
    let payload = sqlx::query_scalar::<_, Value>("select payload from events where conversation_id = $1 and kind in ('error', 'workflow') and payload ? 'usage_limit' order by seq desc limit 1").bind(conversation_id).fetch_optional(&state.pool).await?;

    Ok(payload.map(|payload| payload["usage_limit"]["resets_at"].as_str().and_then(|at| at.parse().ok())))
}

pub async fn get_setting(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<UsageLimitSetting>> {
    let stored = sqlx::query_scalar::<_, String>("select on_usage_limit from user_settings where owner = $1").bind(user.id).fetch_optional(&state.pool).await?;
    let on_usage_limit = match stored {
        Some(text) => parse_enum(&text)?,
        None => OnUsageLimit::Resume,
    };

    Ok(Json(UsageLimitSetting { on_usage_limit }))
}

pub async fn save_setting(State(state): State<AppState>, user: AuthUser, Json(request): Json<UsageLimitSetting>) -> ApiResult<Json<UsageLimitSetting>> {
    sqlx::query("insert into user_settings (owner, on_usage_limit) values ($1, $2) on conflict (owner) do update set on_usage_limit = excluded.on_usage_limit")
        .bind(user.id)
        .bind(crate::store::enum_text(&request.on_usage_limit))
        .execute(&state.pool)
        .await?;

    Ok(Json(request))
}

pub async fn resume_regularly(state: AppState) {
    run_while_ready(&state, "resume the conversations that reached a usage limit", state.config.scheduler_tick, || resume_due(&state)).await;
}

async fn resume_due(state: &AppState) -> ApiResult<()> {
    let due = sqlx::query_as::<_, (Uuid, Uuid)>(sqlx::AssertSqlSafe(format!(
        "update conversations set resume_at = null, limit_resumes = limit_resumes + 1 where id in (
             select id from conversations where resume_at <= now() order by resume_at limit {DUE_BATCH} for update skip locked
         ) returning id, owner",
    )))
    .fetch_all(&state.pool)
    .await?;

    for (id, owner) in due {
        let resumed = resume_one(state, owner, id).await;

        if let Err(cause) = resumed {
            let cause = cause.into_cause();
            tracing::warn!("could not resume {id} after its usage limit, trying again in a minute: {}", cause);
            sqlx::query("update conversations set resume_at = now() + make_interval(secs => $2), limit_resumes = limit_resumes - 1 where id = $1").bind(id).bind(RESUME_DELAY_SECONDS as f64).execute(&state.pool).await?;
        }
    }

    Ok(())
}

async fn resume_one(state: &AppState, owner: Uuid, id: Uuid) -> ApiResult<()> {
    let row = find_owned(&state.pool, id, owner).await?;

    if !state.hub.is_online(row.node_id) {
        return Err(node_offline());
    }

    crate::routing::rebalance(state, owner, id, None).await?;
    let messages_waiting = retry_failed(state, owner, id).await?;

    if crate::goals::resumed(state, owner, id).await? || messages_waiting {
        return Ok(());
    }

    let stopped_at_limit = row.status == "failed"
        || sqlx::query_scalar::<_, bool>("select exists (select 1 from events where conversation_id = $1 and kind in ('error', 'workflow') and payload ? 'usage_limit' and seq > coalesce((select max(seq) from events where conversation_id = $1 and kind = 'user_message'), 0))").bind(id).fetch_one(&state.pool).await?;

    if !stopped_at_limit {
        return crate::prompts::pump(state, id, false).await;
    }

    continue_unless_queued(state, owner, id, CONTINUE_TEXT).await
}
