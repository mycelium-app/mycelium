use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::group_issues::{self, Actor, NewIssue};
use crate::secrets::Sealed;
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, Duration, Utc};
use futures_util::future::join_all;
use mycelium_proto::api::{ClientErrorReporting, CreateErrorReportRouteRequest, ERROR_REPORTING_PARTS, ErrorReportRoute, ErrorReportingPart, ErrorReportingSettings, GlitchtipProject, IssueStatus, SetErrorReportingDsnRequest, UpdateErrorReportingRequest};
use mycelium_proto::link::ControlToNode;
use mycelium_proto::stream::StreamMessage;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use subtle::ConstantTimeEq;
use uuid::Uuid;

const GLITCHTIP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const HELD_FOR_HOURS: i64 = 24;
const RECHECK_TICKS: u32 = 60;
const REPORTED_LABEL: &str = "error report";
const SERIOUS_LEVELS: [&str; 2] = ["error", "fatal"];
const CLIENT_PARTS: [&str; 3] = ["web", "desktop", "android"];
pub const MAX_TUNNEL_BYTES: usize = 1024 * 1024;

#[derive(sqlx::FromRow)]
struct SettingsRow {
    address: String,
    api_token: Option<Sealed>,
    users_a_day: i32,
    events_a_day: i32,
}

#[derive(sqlx::FromRow)]
struct RouteRow {
    id: Uuid,
    owner: Uuid,
    glitchtip_project: String,
    project_id: Uuid,
    project_name: String,
    group_id: Option<Uuid>,
    secret: Sealed,
}

const ROUTE_SELECT: &str = "select r.id, r.owner, r.glitchtip_project, r.project_id, p.name as project_name, p.group_id, r.secret
     from error_report_routes r join projects p on p.id = r.project_id";

struct Glitchtip {
    address: String,
    token: Sealed,
    http: reqwest::Client,
}

#[derive(Deserialize)]
struct GlitchtipProjectRow {
    id: String,
    slug: String,
    name: String,
    organization: GlitchtipOrganisation,
}

#[derive(Deserialize)]
struct GlitchtipOrganisation {
    slug: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GlitchtipIssue {
    title: String,
    #[serde(default)]
    culprit: String,
    level: String,
    permalink: String,
    #[serde(default)]
    first_seen: Option<DateTime<Utc>>,
    #[serde(default)]
    last_seen: Option<DateTime<Utc>>,
    #[serde(default)]
    last_release: Option<GlitchtipRelease>,
}

#[derive(Deserialize)]
struct GlitchtipRelease {
    version: String,
}

#[derive(Deserialize)]
struct GlitchtipEvent {
    date_received: Option<DateTime<Utc>>,
    #[serde(default)]
    tags: Vec<GlitchtipTag>,
}

#[derive(Deserialize)]
struct GlitchtipTag {
    key: String,
    value: String,
}

#[derive(Deserialize)]
pub struct ClientQuery {
    part: String,
}

impl Glitchtip {
    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> ApiResult<T> {
        let response = crate::traces::send(self.http.get(format!("{}/api/0/{path}", self.address)).bearer_auth(&*self.token).timeout(GLITCHTIP_TIMEOUT))
            .await
            .map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "glitchtip_unreachable", format!("Mycelium could not reach GlitchTip at {}. Check the address and try again.", self.address)))?;

        if matches!(response.status().as_u16(), 401 | 403) {
            return Err(ApiError::bad_request("glitchtip_token_rejected", "GlitchTip refused the API token. Create a token with the project:read and event:read scopes, then enter it again."));
        }

        if !response.status().is_success() {
            return Err(ApiError::new(StatusCode::BAD_GATEWAY, "glitchtip_failed", format!("GlitchTip answered {} to {path}.", response.status().as_u16())));
        }

        response.json::<T>().await.map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "glitchtip_failed", format!("GlitchTip sent an answer to {path} that Mycelium could not read.")))
    }

    async fn projects(&self) -> ApiResult<Vec<GlitchtipProjectRow>> {
        self.get("projects/").await
    }

    async fn last_report(&self, project: &GlitchtipProjectRow) -> Option<DateTime<Utc>> {
        let issues: Vec<GlitchtipIssue> = self.get(&format!("projects/{}/{}/issues/?sort=date&limit=1", project.organization.slug, project.slug)).await.ok()?;

        issues.into_iter().filter_map(|issue| issue.last_seen).max()
    }

    async fn issue(&self, id: &str) -> ApiResult<GlitchtipIssue> {
        self.get(&format!("issues/{id}/")).await
    }

    async fn day_counts(&self, id: &str, now: DateTime<Utc>) -> ApiResult<(usize, usize)> {
        let events: Vec<GlitchtipEvent> = self.get(&format!("issues/{id}/events/?limit=100")).await?;
        let recent: Vec<&GlitchtipEvent> = events.iter().filter(|event| event.date_received.is_some_and(|at| at > now - Duration::hours(24))).collect();
        let users: HashSet<&str> = recent.iter().flat_map(|event| event.tags.iter()).filter(|tag| tag.key == "user.id").map(|tag| tag.value.as_str()).collect();

        Ok((users.len(), recent.len()))
    }
}

async fn settings_row(state: &AppState) -> ApiResult<SettingsRow> {
    Ok(sqlx::query_as::<_, SettingsRow>("select address, api_token, users_a_day, events_a_day from error_reporting").fetch_one(&state.pool).await?)
}

fn glitchtip(row: &SettingsRow) -> ApiResult<Option<Glitchtip>> {
    let Some(token) = row.api_token.clone().filter(|token| !token.is_empty()) else {
        return Ok(None);
    };

    if row.address.is_empty() {
        return Ok(None);
    }

    let http = crate::outbound::client().map_err(ApiError::internal)?;

    Ok(Some(Glitchtip { address: row.address.clone(), token, http }))
}

fn dsn_project(dsn: &str) -> Option<String> {
    dsn.trim_end_matches('/').rsplit('/').next().map(str::to_string)
}

async fn dsn_of(state: &AppState, part: &str) -> ApiResult<Option<String>> {
    let dsn = sqlx::query_scalar::<_, Sealed>("select dsn from error_reporting_parts where part = $1").bind(part).fetch_optional(&state.pool).await?;

    Ok(dsn.map(Sealed::into_string))
}

fn webhook_url(state: &AppState, route: &RouteRow) -> String {
    format!("{}/hooks/glitchtip/{}/{}", state.config.public_url, route.id, &*route.secret)
}

async fn routes(state: &AppState) -> ApiResult<Vec<RouteRow>> {
    Ok(sqlx::query_as::<_, RouteRow>(sqlx::AssertSqlSafe(format!("{ROUTE_SELECT} order by r.created_at"))).fetch_all(&state.pool).await?)
}

pub async fn read(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<ErrorReportingSettings>> {
    user.require_operator(&state)?;

    let row = settings_row(&state).await?;
    let dsns = sqlx::query_as::<_, (String, Sealed)>("select part, dsn from error_reporting_parts").fetch_all(&state.pool).await?;
    let glitchtip = glitchtip(&row)?;
    let projects = match &glitchtip {
        Some(glitchtip) => glitchtip.projects().await.unwrap_or_default(),
        None => Vec::new(),
    };
    let parts = join_all(ERROR_REPORTING_PARTS.iter().map(|part| {
        let dsn = dsns.iter().find(|(name, _)| name == part).map(|(_, dsn)| dsn.to_string());
        let project = dsn.as_deref().and_then(dsn_project).and_then(|id| projects.iter().find(|project| project.id == id));
        let glitchtip = glitchtip.as_ref();

        async move {
            let last_report_at = match (glitchtip, project) {
                (Some(glitchtip), Some(project)) => glitchtip.last_report(project).await,
                _ => None,
            };

            ErrorReportingPart { part: part.to_string(), has_dsn: dsn.is_some(), project: project.map(|project| project.name.clone()), last_report_at }
        }
    }))
    .await;
    let routes = routes(&state)
        .await?
        .into_iter()
        .map(|route| ErrorReportRoute {
            id: route.id,
            webhook_url: webhook_url(&state, &route),
            glitchtip_project: route.glitchtip_project,
            project_id: route.project_id,
            project_name: route.project_name,
        })
        .collect();

    Ok(Json(ErrorReportingSettings { address: row.address, has_api_token: row.api_token.is_some(), users_a_day: row.users_a_day, events_a_day: row.events_a_day, parts, routes }))
}

pub async fn update(State(state): State<AppState>, user: AuthUser, Json(request): Json<UpdateErrorReportingRequest>) -> ApiResult<StatusCode> {
    user.require_operator(&state)?;

    let address = request.address.as_deref().map(|address| address.trim().trim_end_matches('/').to_string());

    if let Some(address) = address.as_deref().filter(|address| !address.is_empty())
        && !(address.starts_with("https://") || address.starts_with("http://"))
    {
        return Err(ApiError::bad_request("glitchtip_address_invalid", "Enter the GlitchTip address, starting with https://, like https://glitchtip.example.com."));
    }

    if request.users_a_day.is_some_and(|users| users < 1) || request.events_a_day.is_some_and(|events| events < 1) {
        return Err(ApiError::bad_request("error_limit_invalid", "Users a day and events a day must be 1 or more."));
    }

    let api_token = request.api_token.as_deref().map(str::trim).map(|token| (!token.is_empty()).then(|| Sealed::from(token)));

    sqlx::query(
        "update error_reporting set address = coalesce($1, address), api_token = case when $2 then $3 else api_token end,
         users_a_day = coalesce($4, users_a_day), events_a_day = coalesce($5, events_a_day), updated_at = now()",
    )
    .bind(address)
    .bind(api_token.is_some())
    .bind(api_token.flatten())
    .bind(request.users_a_day)
    .bind(request.events_a_day)
    .execute(&state.pool)
    .await?;
    state.publish(None, StreamMessage::ErrorReportingChanged);

    Ok(StatusCode::NO_CONTENT)
}

pub async fn set_dsn(State(state): State<AppState>, user: AuthUser, Path(part): Path<String>, Json(request): Json<SetErrorReportingDsnRequest>) -> ApiResult<StatusCode> {
    user.require_operator(&state)?;
    known_part(&part)?;

    let dsn = request.dsn.trim();

    if dsn.parse::<sentry::types::Dsn>().is_err() {
        return Err(ApiError::bad_request("dsn_invalid", "Enter the DSN from the GlitchTip project's settings, like https://0123abcd@glitchtip.example.com/1."));
    }

    sqlx::query("insert into error_reporting_parts (part, dsn) values ($1, $2) on conflict (part) do update set dsn = excluded.dsn, updated_at = now()").bind(&part).bind(Sealed::from(dsn)).execute(&state.pool).await?;
    apply(&state, &part).await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove_dsn(State(state): State<AppState>, user: AuthUser, Path(part): Path<String>) -> ApiResult<StatusCode> {
    user.require_operator(&state)?;
    known_part(&part)?;

    sqlx::query("delete from error_reporting_parts where part = $1").bind(&part).execute(&state.pool).await?;
    apply(&state, &part).await?;

    Ok(StatusCode::NO_CONTENT)
}

fn known_part(part: &str) -> ApiResult<()> {
    if !ERROR_REPORTING_PARTS.contains(&part) {
        return Err(ApiError::not_found("That part"));
    }

    Ok(())
}

async fn apply(state: &AppState, part: &str) -> ApiResult<()> {
    match part {
        "server" => bind_server(state).await?,
        "node" => {
            let message = node_message(state).await?;

            let nodes = sqlx::query_scalar::<_, Uuid>("select id from nodes where revoked_at is null").fetch_all(&state.pool).await?;

            for node_id in nodes {
                state.hub.send(node_id, message.clone());
            }
        }
        _ => {}
    }

    state.publish(None, StreamMessage::ErrorReportingChanged);

    Ok(())
}

pub async fn bind_server(state: &AppState) -> ApiResult<()> {
    let dsn = dsn_of(state, "server").await?;

    mycelium_reporting::bind(dsn.map(|dsn| mycelium_reporting::Reporting { dsn, release: crate::node_updates::control_version(), environment: state.config.environment.clone() }).as_ref());

    Ok(())
}

async fn node_message(state: &AppState) -> ApiResult<ControlToNode> {
    Ok(ControlToNode::ErrorReporting { dsn: dsn_of(state, "node").await?, environment: state.config.environment.clone() })
}

pub async fn push_to(state: &AppState, node_id: Uuid) -> ApiResult<()> {
    let message = node_message(state).await?;

    state.hub.send(node_id, message);

    Ok(())
}

pub async fn client(State(state): State<AppState>, user: AuthUser, Query(query): Query<ClientQuery>) -> ApiResult<Json<ClientErrorReporting>> {
    if !CLIENT_PARTS.contains(&query.part.as_str()) {
        return Err(ApiError::not_found("That part"));
    }

    let pseudonym: String = crate::state::hash_token(&format!("{}/{}", state.config.public_url, user.id)).iter().take(8).map(|byte| format!("{byte:02x}")).collect();

    Ok(Json(ClientErrorReporting { dsn: dsn_of(&state, &query.part).await?, environment: state.config.environment.clone(), user: pseudonym }))
}

pub async fn tunnel(State(state): State<AppState>, body: axum::body::Bytes) -> ApiResult<StatusCode> {
    let refused = || ApiError::bad_request("not_mycelium_s_envelope", "Send only error reports for Mycelium's web app.");
    let header = body.split(|byte| *byte == b'\n').next().unwrap_or_default();
    let dsn = serde_json::from_slice::<Value>(header).ok().and_then(|header| header["dsn"].as_str().map(str::to_string)).ok_or_else(refused)?;
    let web = dsn_of(&state, "web").await?.ok_or_else(refused)?;

    if dsn.trim_end_matches('/') != web.trim_end_matches('/') {
        return Err(refused());
    }

    let mut target = url::Url::parse(&web).map_err(|_| refused())?;
    let project = dsn_project(&web).ok_or_else(refused)?;
    let base = target.path().trim_end_matches('/').trim_end_matches(project.as_str()).to_string();

    target.set_username("").map_err(|_| refused())?;
    target.set_path(&format!("{base}api/{project}/envelope/"));

    let http = crate::outbound::client().map_err(ApiError::internal)?;
    let response = http.post(target).header("content-type", "application/x-sentry-envelope").body(body).send().await.map_err(ApiError::internal)?;

    Ok(StatusCode::from_u16(response.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY))
}

pub async fn glitchtip_projects(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<GlitchtipProject>>> {
    user.require_operator(&state)?;

    let row = settings_row(&state).await?;
    let Some(glitchtip) = glitchtip(&row)? else {
        return Err(ApiError::bad_request("glitchtip_not_set_up", "Enter the GlitchTip address and an API token first."));
    };
    let projects = glitchtip.projects().await?;

    Ok(Json(projects.into_iter().map(|project| GlitchtipProject { slug: project.slug, name: project.name }).collect()))
}

pub async fn create_route(State(state): State<AppState>, user: AuthUser, Json(request): Json<CreateErrorReportRouteRequest>) -> ApiResult<Json<ErrorReportRoute>> {
    user.require_operator(&state)?;

    let project = crate::projects::find_owned(&state, request.project_id, user.id).await?;

    if project.group_id.is_none() {
        return Err(ApiError::bad_request("project_without_group", "Put this project in a group first: issues belong to a group."));
    }

    let id = sqlx::query_scalar::<_, Uuid>("insert into error_report_routes (owner, glitchtip_project, project_id, secret) values ($1, $2, $3, $4) on conflict (glitchtip_project) do nothing returning id")
        .bind(user.id)
        .bind(request.glitchtip_project.trim())
        .bind(request.project_id)
        .bind(Sealed::from(crate::state::new_token()))
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(|| ApiError::conflict("glitchtip_project_mapped", "That GlitchTip project already opens issues in a Mycelium project. Remove that row first."))?;
    let route = find_route(&state, id).await?.ok_or_else(|| ApiError::not_found("That GlitchTip project"))?;

    state.publish(None, StreamMessage::ErrorReportingChanged);

    Ok(Json(ErrorReportRoute {
        id: route.id,
        webhook_url: webhook_url(&state, &route),
        glitchtip_project: route.glitchtip_project,
        project_id: route.project_id,
        project_name: route.project_name,
    }))
}

pub async fn remove_route(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    user.require_operator(&state)?;

    sqlx::query("delete from error_report_routes where id = $1").bind(id).execute(&state.pool).await?;
    state.publish(None, StreamMessage::ErrorReportingChanged);

    Ok(StatusCode::NO_CONTENT)
}

async fn find_route(state: &AppState, id: Uuid) -> ApiResult<Option<RouteRow>> {
    Ok(sqlx::query_as::<_, RouteRow>(sqlx::AssertSqlSafe(format!("{ROUTE_SELECT} where r.id = $1"))).bind(id).fetch_optional(&state.pool).await?)
}

pub async fn webhook(State(state): State<AppState>, Path((id, secret)): Path<(Uuid, String)>, Json(payload): Json<Value>) -> ApiResult<StatusCode> {
    let Some(route) = find_route(&state, id).await? else {
        tracing::warn!(route = %id, "refused a GlitchTip hook for a route that does not exist");

        return Err(ApiError::unauthorised());
    };

    if !bool::from(secret.as_bytes().ct_eq(route.secret.as_bytes())) {
        tracing::warn!(route = %id, glitchtip_project = %route.glitchtip_project, "refused a GlitchTip hook with the wrong secret");

        return Err(ApiError::unauthorised());
    }

    let issue_ids: Vec<String> = payload["attachments"].as_array().into_iter().flatten().filter_map(|attachment| attachment["title_link"].as_str()).filter_map(issue_id_in).collect();
    let mut failed = 0;

    for issue_id in &issue_ids {
        if let Err(error) = consider(&state, &route, issue_id, true).await {
            failed += 1;
            let cause = error.into_cause();
            tracing::warn!(route = %route.id, issue = %issue_id, "could not turn a GlitchTip alert into an issue: {}", cause);
        }
    }

    tracing::info!(route = %route.id, glitchtip_project = %route.glitchtip_project, issues = ?issue_ids, failed, "received a GlitchTip hook");

    Ok(StatusCode::NO_CONTENT)
}

fn issue_id_in(link: &str) -> Option<String> {
    let id = link.trim_end_matches('/').rsplit('/').next()?;

    id.chars().all(|c| c.is_ascii_digit()).then(|| id.to_string())
}

async fn consider(state: &AppState, route: &RouteRow, issue_id: &str, alerted: bool) -> ApiResult<()> {
    let row = settings_row(state).await?;
    let Some(glitchtip) = glitchtip(&row)? else {
        return Err(ApiError::bad_request("glitchtip_not_set_up", "Enter the GlitchTip address and an API token first."));
    };
    let issue = glitchtip.issue(issue_id).await?;
    let now = Utc::now();
    let serious = SERIOUS_LEVELS.contains(&issue.level.as_str());
    let reached = if serious {
        true
    } else {
        let (users, events) = glitchtip.day_counts(issue_id, now).await?;

        users >= row.users_a_day as usize || events >= row.events_a_day as usize
    };

    if !reached {
        if alerted {
            sqlx::query(
                "insert into error_report_issues (route_id, glitchtip_issue, held_until) values ($1, $2, $3)
                 on conflict (route_id, glitchtip_issue) do update set held_until = excluded.held_until, updated_at = now()",
            )
            .bind(route.id)
            .bind(issue_id)
            .bind(now + Duration::hours(HELD_FOR_HOURS))
            .execute(&state.pool)
            .await?;
        }

        return Ok(());
    }

    report(state, route, issue_id, &issue).await
}

async fn report(state: &AppState, route: &RouteRow, issue_id: &str, issue: &GlitchtipIssue) -> ApiResult<()> {
    let Some(group_id) = route.group_id else {
        return Err(ApiError::bad_request("project_without_group", "Put this project in a group first: issues belong to a group."));
    };
    let actor = Actor::Service { name: "GlitchTip".to_string() };
    let existing = sqlx::query_scalar::<_, Option<Uuid>>("select group_issue_id from error_report_issues where route_id = $1 and glitchtip_issue = $2").bind(route.id).bind(issue_id).fetch_optional(&state.pool).await?.flatten();
    let linked = match existing {
        Some(id) => group_issues::find(state, route.owner, id).await.ok(),
        None => None,
    };
    let release = issue.last_release.as_ref().map_or_else(|| "no release".to_string(), |release| format!("release {}", release.version));
    let issue_row = match linked {
        Some(found) if !found.open && issue.last_seen.zip(found.closed_at).is_none_or(|(seen, closed)| seen <= closed) => return Ok(()),
        Some(found) => {
            group_issues::set_open(state, route.owner, &found, &actor, true).await?;
            group_issues::comment(state, route.owner, &found, &actor, &format!("GlitchTip reported this error again, in {release}: [{}]({}).", issue.title, issue.permalink)).await?;

            found
        }
        None => {
            let first_seen = issue.first_seen.map_or_else(String::new, |at| format!("\n- First seen: {} UTC", at.format("%-d %b %Y, %H:%M")));
            let body = format!(
                "GlitchTip reported {} {} in {}.\n\n- GlitchTip issue: [{}]({})\n- Where: {}\n- Last seen in {release}{first_seen}\n\nRead the stack trace and events through the GlitchTip integration, fix the cause with a test that fails first, and ship it in the project's next release.",
                if issue.level.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" },
                issue.level,
                route.project_name,
                issue.title,
                issue.permalink,
                if issue.culprit.is_empty() { "unknown" } else { &issue.culprit },
            );
            let title: String = if issue.title.starts_with("Error: ") { issue.title.clone() } else { format!("Error: {}", issue.title) }.chars().take(200).collect();
            let created = group_issues::open(
                state,
                route.owner,
                group_id,
                &actor,
                NewIssue { title, body, labels: vec![REPORTED_LABEL.to_string()], project_id: Some(route.project_id), type_id: None, status: IssueStatus::Reported, owner_conversation_id: None, release_estimate: None },
            )
            .await?;

            group_issues::publish(state, route.owner, created.id).await?;
            created
        }
    };

    sqlx::query(
        "insert into error_report_issues (route_id, glitchtip_issue, group_issue_id, held_until) values ($1, $2, $3, null)
         on conflict (route_id, glitchtip_issue) do update set group_issue_id = excluded.group_issue_id, held_until = null, updated_at = now()",
    )
    .bind(route.id)
    .bind(issue_id)
    .bind(issue_row.id)
    .execute(&state.pool)
    .await?;

    Ok(())
}

pub async fn recheck_regularly(state: AppState) {
    crate::boot::run_while_ready(&state, "check the held GlitchTip errors against the limits", state.config.scheduler_tick * RECHECK_TICKS, || recheck(&state)).await;
}

async fn recheck(state: &AppState) -> ApiResult<()> {
    let held = sqlx::query_as::<_, (Uuid, String)>("select route_id, glitchtip_issue from error_report_issues where group_issue_id is null and held_until > now()").fetch_all(&state.pool).await?;

    for (route_id, issue_id) in held {
        let Some(route) = find_route(state, route_id).await? else {
            continue;
        };

        if let Err(error) = consider(state, &route, &issue_id, false).await {
            let cause = error.into_cause();
            tracing::warn!(route = %route_id, issue = %issue_id, "could not check a held GlitchTip error: {}", cause);
        }
    }

    Ok(())
}
