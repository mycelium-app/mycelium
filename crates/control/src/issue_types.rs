use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use mycelium_proto::api::{CreateIssueTypeRequest, IssueType, IssueTypeOrderRequest, UpdateIssueTypeRequest};
use mycelium_proto::stream::StreamMessage;
use serde::Deserialize;
use uuid::Uuid;

const LONGEST_NAME: usize = 32;
pub const COLOURS: [&str; 5] = ["blue", "violet", "amber", "rose", "green"];
const COLUMNS: &str = "t.id, t.group_id, t.name, t.colour, t.position";

#[derive(sqlx::FromRow)]
struct TypeRow {
    id: Uuid,
    group_id: Uuid,
    name: String,
    colour: String,
    position: i32,
}

impl TypeRow {
    fn to_proto(self) -> IssueType {
        IssueType { id: self.id, group_id: self.group_id, name: self.name, colour: self.colour, position: self.position }
    }
}

#[derive(Deserialize)]
pub struct ListQuery {
    group_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct DeleteQuery {
    move_to: Option<Uuid>,
}

fn clean_name(name: &str) -> ApiResult<String> {
    let name = name.trim();

    if name.is_empty() {
        return Err(ApiError::bad_request("type_name_required", "Enter a name for the type."));
    }

    if name.chars().count() > LONGEST_NAME || name.contains(['\n', ',']) {
        return Err(ApiError::bad_request("type_name_invalid", format!("A type name must be one line of {LONGEST_NAME} characters or fewer, without commas.")));
    }

    Ok(name.to_string())
}

fn clean_colour(colour: &str) -> ApiResult<String> {
    COLOURS.iter().find(|known| known.eq_ignore_ascii_case(colour.trim())).map(|known| known.to_string()).ok_or_else(|| ApiError::bad_request("type_colour_invalid", format!("Choose a colour: {}.", COLOURS.join(", "))))
}

fn name_taken(cause: &sqlx::Error) -> bool {
    matches!(cause, sqlx::Error::Database(database) if database.is_unique_violation())
}

pub async fn in_group(state: &AppState, group_id: Uuid) -> ApiResult<Vec<IssueType>> {
    let rows = sqlx::query_as::<_, TypeRow>(sqlx::AssertSqlSafe(format!("select {COLUMNS} from group_issue_types t where t.group_id = $1 order by t.position, t.created_at"))).bind(group_id).fetch_all(&state.pool).await?;

    Ok(rows.into_iter().map(TypeRow::to_proto).collect())
}

pub async fn named(state: &AppState, group_id: Uuid, name: &str) -> ApiResult<Option<IssueType>> {
    Ok(in_group(state, group_id).await?.into_iter().find(|found| found.name.eq_ignore_ascii_case(name.trim())))
}

pub async fn chosen_or_default(state: &AppState, group_id: Uuid, type_id: Option<Uuid>) -> ApiResult<IssueType> {
    let types = in_group(state, group_id).await?;

    match type_id {
        Some(type_id) => types.into_iter().find(|found| found.id == type_id).ok_or_else(|| ApiError::bad_request("type_invalid", "Choose a type from the issue's group.")),
        None => {
            let task = types.iter().position(|found| found.name.eq_ignore_ascii_case("Task")).unwrap_or(0);

            types.into_iter().nth(task).ok_or_else(|| ApiError::bad_request("type_required", "Add a type to the group first, in Labels and types."))
        }
    }
}

async fn owned(state: &AppState, owner: Uuid, id: Uuid) -> ApiResult<IssueType> {
    let row = sqlx::query_as::<_, TypeRow>(sqlx::AssertSqlSafe(format!("select {COLUMNS} from group_issue_types t join groups g on g.id = t.group_id where t.id = $1 and g.owner = $2"))).bind(id).bind(owner).fetch_optional(&state.pool).await?;

    row.map(TypeRow::to_proto).ok_or_else(|| ApiError::not_found("That type"))
}

async fn publish(state: &AppState, owner: Uuid, group_id: Uuid) -> ApiResult<Vec<IssueType>> {
    let types = in_group(state, group_id).await?;

    state.publish(Some(owner), StreamMessage::IssueTypes { group_id, types: types.clone() });

    Ok(types)
}

pub async fn list(State(state): State<AppState>, user: AuthUser, Query(query): Query<ListQuery>) -> ApiResult<Json<Vec<IssueType>>> {
    let rows = sqlx::query_as::<_, TypeRow>(sqlx::AssertSqlSafe(format!("select {COLUMNS} from group_issue_types t join groups g on g.id = t.group_id where g.owner = $1 and ($2::uuid is null or t.group_id = $2) order by t.group_id, t.position, t.created_at")))
        .bind(user.id)
        .bind(query.group_id)
        .fetch_all(&state.pool)
        .await?;

    Ok(Json(rows.into_iter().map(TypeRow::to_proto).collect()))
}

pub async fn create(State(state): State<AppState>, user: AuthUser, Json(request): Json<CreateIssueTypeRequest>) -> ApiResult<(StatusCode, Json<IssueType>)> {
    let group = crate::groups::find_owned(&state, request.group_id, user.id).await?;
    let name = clean_name(&request.name)?;
    let colour = clean_colour(&request.colour)?;
    let inserted = sqlx::query_as::<_, TypeRow>(sqlx::AssertSqlSafe(format!(
        "insert into group_issue_types as t (group_id, name, colour, position) values ($1, $2, $3, coalesce((select max(position) + 1 from group_issue_types where group_id = $1), 0)) returning {COLUMNS}"
    )))
    .bind(group.id)
    .bind(&name)
    .bind(&colour)
    .fetch_one(&state.pool)
    .await;

    match inserted {
        Ok(row) => {
            publish(&state, user.id, group.id).await?;

            Ok((StatusCode::CREATED, Json(row.to_proto())))
        }
        Err(cause) if name_taken(&cause) => Err(ApiError::new(StatusCode::CONFLICT, "type_exists", format!("{} already has a type called {name}.", group.name))),
        Err(cause) => Err(cause.into()),
    }
}

pub async fn update(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Json(request): Json<UpdateIssueTypeRequest>) -> ApiResult<Json<IssueType>> {
    let found = owned(&state, user.id, id).await?;
    let name = request.name.as_deref().map(clean_name).transpose()?.unwrap_or(found.name);
    let colour = request.colour.as_deref().map(clean_colour).transpose()?.unwrap_or(found.colour);
    let updated = sqlx::query_as::<_, TypeRow>(sqlx::AssertSqlSafe(format!("update group_issue_types t set name = $2, colour = $3 where t.id = $1 returning {COLUMNS}"))).bind(id).bind(&name).bind(&colour).fetch_one(&state.pool).await;

    match updated {
        Ok(row) => {
            publish(&state, user.id, found.group_id).await?;

            Ok(Json(row.to_proto()))
        }
        Err(cause) if name_taken(&cause) => Err(ApiError::new(StatusCode::CONFLICT, "type_exists", format!("This group already has a type called {name}."))),
        Err(cause) => Err(cause.into()),
    }
}

pub async fn delete(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, Query(query): Query<DeleteQuery>) -> ApiResult<StatusCode> {
    let found = owned(&state, user.id, id).await?;
    let types = in_group(&state, found.group_id).await?;

    if types.len() == 1 {
        return Err(ApiError::bad_request("last_type", "A group needs at least one type. Add another type before you delete this one."));
    }

    let moved: Vec<Uuid> = sqlx::query_scalar("select id from group_issues where type_id = $1").bind(id).fetch_all(&state.pool).await?;

    if !moved.is_empty() {
        let Some(target) = query.move_to.filter(|target| *target != id && types.iter().any(|kept| kept.id == *target)) else {
            return Err(ApiError::bad_request("move_to_required", "Choose the type its issues move to."));
        };

        let mut transaction = state.pool.begin().await?;
        sqlx::query("update group_issues set type_id = $2 where type_id = $1").bind(id).bind(target).execute(&mut *transaction).await?;
        sqlx::query("delete from group_issue_types where id = $1").bind(id).execute(&mut *transaction).await?;
        transaction.commit().await?;
    } else {
        sqlx::query("delete from group_issue_types where id = $1").bind(id).execute(&state.pool).await?;
    }

    publish(&state, user.id, found.group_id).await?;

    for issue_id in moved {
        crate::group_issues::publish(&state, user.id, issue_id).await?;
    }

    Ok(StatusCode::NO_CONTENT)
}

pub async fn reorder(State(state): State<AppState>, user: AuthUser, Json(request): Json<IssueTypeOrderRequest>) -> ApiResult<Json<Vec<IssueType>>> {
    crate::groups::find_owned(&state, request.group_id, user.id).await?;
    let mut known: Vec<Uuid> = in_group(&state, request.group_id).await?.into_iter().map(|found| found.id).collect();
    let mut asked = request.ids.clone();

    known.sort();
    asked.sort();

    if known != asked {
        return Err(ApiError::bad_request("type_order_invalid", "Give every type of the group once, in the new order."));
    }

    sqlx::query("update group_issue_types t set position = o.position from unnest($1::uuid[]) with ordinality as o(id, position) where t.id = o.id")
        .bind(&request.ids)
        .execute(&state.pool)
        .await?;

    Ok(Json(publish(&state, user.id, request.group_id).await?))
}
