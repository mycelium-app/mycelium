use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use mycelium_proto::api::{CreateIssueViewRequest, IssueView, UpdateIssueViewRequest};
use mycelium_proto::stream::StreamMessage;
use uuid::Uuid;

const LONGEST_NAME: usize = 40;
const LONGEST_QUERY: usize = 500;
const BUILT_IN_PREFIX: &str = "builtin:";
const COLUMNS: &str = "id, name, query, position";

#[derive(sqlx::FromRow)]
struct ViewRow {
    id: Uuid,
    name: String,
    query: String,
    position: i32,
}

impl ViewRow {
    fn to_proto(self) -> IssueView {
        IssueView { id: self.id, name: self.name, query: self.query, position: self.position }
    }
}

fn clean_name(name: &str) -> ApiResult<String> {
    let name = name.trim();

    if name.is_empty() {
        return Err(ApiError::bad_request("view_name_required", "Enter a name for the view."));
    }

    if name.chars().count() > LONGEST_NAME || name.contains('\n') {
        return Err(ApiError::bad_request("view_name_invalid", format!("A view name must be one line of {LONGEST_NAME} characters or fewer.")));
    }

    Ok(name.to_string())
}

fn clean_query(query: &str) -> ApiResult<String> {
    let query = query.trim();

    if query.chars().count() > LONGEST_QUERY || query.contains('\n') {
        return Err(ApiError::bad_request("view_query_invalid", format!("A view's filter must be one line of {LONGEST_QUERY} characters or fewer.")));
    }

    Ok(query.to_string())
}

fn name_taken(cause: &sqlx::Error) -> bool {
    matches!(cause, sqlx::Error::Database(database) if database.is_unique_violation())
}

fn saved_view_id(id: &str) -> ApiResult<Uuid> {
    if id.starts_with(BUILT_IN_PREFIX) {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "built_in_view", "Built-in views can't be renamed, updated or deleted. Save the filter as your own view instead."));
    }

    Uuid::parse_str(id).map_err(|_| ApiError::not_found("That view"))
}

async fn owned(state: &AppState, owner: Uuid, id: &str) -> ApiResult<IssueView> {
    let id = saved_view_id(id)?;
    let row = sqlx::query_as::<_, ViewRow>(sqlx::AssertSqlSafe(format!("select {COLUMNS} from issue_views where id = $1 and owner = $2"))).bind(id).bind(owner).fetch_optional(&state.pool).await?;

    row.map(ViewRow::to_proto).ok_or_else(|| ApiError::not_found("That view"))
}

async fn of(state: &AppState, owner: Uuid) -> ApiResult<Vec<IssueView>> {
    let rows = sqlx::query_as::<_, ViewRow>(sqlx::AssertSqlSafe(format!("select {COLUMNS} from issue_views where owner = $1 order by position, created_at"))).bind(owner).fetch_all(&state.pool).await?;

    Ok(rows.into_iter().map(ViewRow::to_proto).collect())
}

async fn publish(state: &AppState, owner: Uuid) -> ApiResult<()> {
    let views = of(state, owner).await?;

    state.publish(Some(owner), StreamMessage::IssueViews { views });

    Ok(())
}

pub async fn list(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<IssueView>>> {
    Ok(Json(of(&state, user.id).await?))
}

pub async fn create(State(state): State<AppState>, user: AuthUser, Json(request): Json<CreateIssueViewRequest>) -> ApiResult<(StatusCode, Json<IssueView>)> {
    let name = clean_name(&request.name)?;
    let query = clean_query(&request.query)?;
    let inserted = sqlx::query_as::<_, ViewRow>(sqlx::AssertSqlSafe(format!(
        "insert into issue_views (owner, name, query, position) values ($1, $2, $3, coalesce($4, (select max(position) + 1 from issue_views where owner = $1), 0)) returning {COLUMNS}"
    )))
    .bind(user.id)
    .bind(&name)
    .bind(&query)
    .bind(request.position)
    .fetch_one(&state.pool)
    .await;

    match inserted {
        Ok(row) => {
            publish(&state, user.id).await?;

            Ok((StatusCode::CREATED, Json(row.to_proto())))
        }
        Err(cause) if name_taken(&cause) => Err(ApiError::conflict("view_exists", format!("You already have a view called {name}. Choose another name."))),
        Err(cause) => Err(cause.into()),
    }
}

pub async fn update(State(state): State<AppState>, user: AuthUser, Path(id): Path<String>, Json(request): Json<UpdateIssueViewRequest>) -> ApiResult<Json<IssueView>> {
    let found = owned(&state, user.id, &id).await?;
    let name = request.name.as_deref().map(clean_name).transpose()?.unwrap_or(found.name);
    let query = request.query.as_deref().map(clean_query).transpose()?.unwrap_or(found.query);
    let updated = sqlx::query_as::<_, ViewRow>(sqlx::AssertSqlSafe(format!("update issue_views set name = $2, query = $3 where id = $1 returning {COLUMNS}"))).bind(found.id).bind(&name).bind(&query).fetch_one(&state.pool).await;

    match updated {
        Ok(row) => {
            publish(&state, user.id).await?;

            Ok(Json(row.to_proto()))
        }
        Err(cause) if name_taken(&cause) => Err(ApiError::conflict("view_exists", format!("You already have a view called {name}. Choose another name."))),
        Err(cause) => Err(cause.into()),
    }
}

pub async fn delete(State(state): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let found = owned(&state, user.id, &id).await?;

    sqlx::query("delete from issue_views where id = $1").bind(found.id).execute(&state.pool).await?;
    publish(&state, user.id).await?;

    Ok(StatusCode::NO_CONTENT)
}
