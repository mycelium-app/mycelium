use crate::artefacts_app;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::Json;
use axum::extract::State;
use serde::Serialize;
use uuid::Uuid;

const ROLE_PAGES: &str = "select p.id, p.title, c.name || '/' || coalesce(above.title || '/', '') || p.title as path, p.body
    from knowledge_pages p join knowledge_collections c on c.id = p.collection_id left join knowledge_pages above on above.id = p.parent_id";

const COPIED_ROLE_PAGES: &str = "select (page ->> 'id')::uuid as id, page ->> 'title' as title, 'Swarm/Team/' || (page ->> 'title') as path, page ->> 'text' as body
    from artefacts_copies k
    cross join jsonb_array_elements(k.swarm) page
    join knowledge_pages team on team.id = (page ->> 'parentId')::uuid and team.builtin_key = 'team'
    join knowledge_collections c on c.id = team.collection_id and c.owner = k.owner
    where k.owner = $1
    order by (page ->> 'position')::bigint, lower(page ->> 'title')";

#[derive(sqlx::FromRow)]
pub struct RolePage {
    pub id: Uuid,
    pub title: String,
    pub path: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Role {
    pub page_id: Uuid,
    pub name: String,
    pub path: String,
    pub description: String,
    pub duty: String,
    pub wake_on: Option<Vec<String>>,
    pub wake_every_seconds: Option<i32>,
    pub five_hour_limit: Option<f64>,
    pub weekly_limit: Option<f64>,
    pub daily_token_cap: Option<i64>,
    pub branch_prefix: Option<String>,
    pub comment_write_up: Option<bool>,
    pub post_digest: Option<bool>,
}

pub async fn list(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<Role>>> {
    let pages = pages_of(&state, user.id).await?;
    let copying = sqlx::query_scalar::<_, bool>("select exists (select 1 from team_role_copies where owner = $1)").bind(user.id).fetch_one(&state.pool).await?;

    if copying && pages.is_empty() {
        return Err(ApiError::conflict("roles_copying", "Mycelium is still copying your roles from Outline and tries again every five minutes. If this stays, check the Outline integration in Settings, Integrations, or delete it to start from the base roles."));
    }

    Ok(Json(pages.iter().map(parse).collect()))
}

pub async fn pages_of(state: &AppState, owner: Uuid) -> ApiResult<Vec<RolePage>> {
    if artefacts_app::in_use(state, owner).await?.is_some() {
        let copied = sqlx::query_as::<_, RolePage>(COPIED_ROLE_PAGES).bind(owner).fetch_all(&state.pool).await?;

        return Ok(copied);
    }

    let pages = sqlx::query_as::<_, RolePage>(sqlx::AssertSqlSafe(format!("{ROLE_PAGES} where c.owner = $1 and above.builtin_key = 'team' order by p.position, p.created_at, p.id"))).bind(owner).fetch_all(&state.pool).await?;

    Ok(pages)
}

pub async fn page_of_duty(state: &AppState, holder_id: Uuid) -> ApiResult<Option<RolePage>> {
    let held = sqlx::query_as::<_, (Uuid, Uuid)>("select owner, role_page_id from duties where holder_id = $1 and role_page_id is not null").bind(holder_id).fetch_optional(&state.pool).await?;

    if let Some((owner, page_id)) = held
        && artefacts_app::in_use(state, owner).await?.is_some()
    {
        return Ok(pages_of(state, owner).await?.into_iter().find(|page| page.id == page_id));
    }

    let page = sqlx::query_as::<_, RolePage>(sqlx::AssertSqlSafe(format!("{ROLE_PAGES} join duties d on d.role_page_id = p.id where d.holder_id = $1"))).bind(holder_id).fetch_optional(&state.pool).await?;

    Ok(page)
}

fn parse(page: &RolePage) -> Role {
    let mut description = Vec::new();
    let mut sections: Vec<(String, Vec<&str>)> = Vec::new();

    for line in page.body.lines() {
        match line.trim().strip_prefix("## ") {
            Some(heading) => sections.push((heading.trim().to_lowercase(), Vec::new())),
            None => match sections.last_mut() {
                Some((_, lines)) => lines.push(line),
                None => description.push(line),
            },
        }
    }

    let section = |wanted: &str| sections.iter().find(|(heading, _)| heading == wanted).map(|(_, lines)| lines.join("\n").trim().to_string()).unwrap_or_default();
    let defaults: Vec<(String, String)> = section("defaults")
        .lines()
        .filter_map(|line| line.trim().trim_start_matches(['-', '*']).trim().split_once(':').map(|(key, value)| (key.trim().to_lowercase(), value.trim().to_string())))
        .collect();
    let default = |wanted: &str| defaults.iter().find(|(key, _)| key == wanted).map(|(_, value)| value.as_str());

    Role {
        page_id: page.id,
        name: page.title.clone(),
        path: page.path.clone(),
        description: description.join(" ").split_whitespace().collect::<Vec<_>>().join(" "),
        duty: section("duty"),
        wake_on: default("wake on").map(wake_kinds),
        wake_every_seconds: default("every").and_then(seconds),
        five_hour_limit: default("five-hour limit").and_then(percent),
        weekly_limit: default("weekly limit").and_then(percent),
        daily_token_cap: default("tokens a day").and_then(tokens),
        branch_prefix: default("branch prefix").map(|prefix| format!("{}/", prefix.trim_end_matches('/'))),
        comment_write_up: default("comment write-up").and_then(yes_or_no),
        post_digest: default("daily digest").and_then(yes_or_no),
    }
}

fn wake_kinds(listed: &str) -> Vec<String> {
    listed
        .split(',')
        .filter_map(|word| match word.trim().to_lowercase().as_str() {
            "issue" | "issues" | "new issue" => Some("issue"),
            "push" | "push to main" => Some("push"),
            "ci" | "ci failure" | "ci_failure" => Some("ci_failure"),
            "dependency" | "dependency release" | "dependency_release" => Some("dependency_release"),
            _ => None,
        })
        .map(str::to_string)
        .collect()
}

fn seconds(given: &str) -> Option<i32> {
    let (number, unit) = given.trim().split_once(' ').unwrap_or((given.trim(), "h"));
    let number: f64 = number.parse().ok()?;
    let unit_seconds = match unit.trim() {
        "h" | "hour" | "hours" => 3600.0,
        "min" | "minute" | "minutes" => 60.0,
        _ => return None,
    };

    Some((number * unit_seconds) as i32)
}

fn percent(given: &str) -> Option<f64> {
    given.trim().trim_end_matches('%').trim().parse().ok()
}

fn tokens(given: &str) -> Option<i64> {
    let given = given.trim().to_uppercase();
    let (number, scale) = match given.strip_suffix('M') {
        Some(number) => (number, 1_000_000.0),
        None => match given.strip_suffix('K') {
            Some(number) => (number, 1_000.0),
            None => (given.as_str(), 1.0),
        },
    };

    number.trim().parse::<f64>().ok().map(|count| (count * scale) as i64)
}

fn yes_or_no(given: &str) -> Option<bool> {
    match given.trim().to_lowercase().as_str() {
        "yes" | "on" | "true" => Some(true),
        "no" | "off" | "false" => Some(false),
        _ => None,
    }
}
