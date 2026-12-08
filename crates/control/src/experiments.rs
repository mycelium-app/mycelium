use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::state::AppState;
use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Serialize, Deserialize, Default, Clone, Copy)]
#[serde(default)]
pub struct Experiments {
    pub workflows: bool,
    pub instructions: bool,
    pub details: bool,
    pub subagents: bool,
    pub walkthrough: bool,
    pub move_chats: bool,
    pub groups: bool,
    pub continue_elsewhere: bool,
    pub assistants: bool,
    pub memory_banks: bool,
    pub chat_across_groups: bool,
    pub kubernetes_nodes: bool,
    pub tasks_and_workflows: bool,
    pub history: bool,
}

impl Experiments {
    pub fn graduated(kubernetes_nodes: bool, tasks_and_workflows: bool, history: bool) -> Self {
        Self {
            workflows: true,
            instructions: true,
            details: true,
            subagents: true,
            walkthrough: true,
            move_chats: true,
            groups: true,
            continue_elsewhere: true,
            assistants: true,
            memory_banks: true,
            chat_across_groups: true,
            kubernetes_nodes,
            tasks_and_workflows,
            history,
        }
    }
}

pub async fn of(state: &AppState, owner: Uuid) -> ApiResult<Experiments> {
    let settings = sqlx::query_as::<_, (bool, bool, bool)>("select experiment_kubernetes_nodes, experiment_tasks_and_workflows, experiment_history from user_settings where owner = $1").bind(owner).fetch_optional(&state.pool).await?;
    let (kubernetes_nodes, tasks_and_workflows, history) = settings.unwrap_or((false, false, false));

    Ok(Experiments::graduated(kubernetes_nodes, tasks_and_workflows, history))
}

pub async fn get(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Experiments>> {
    Ok(Json(of(&state, user.id).await?))
}

pub async fn save(State(state): State<AppState>, user: AuthUser, Json(request): Json<Experiments>) -> ApiResult<Json<Experiments>> {
    user.require_full_access()?;
    sqlx::query("insert into user_settings (owner, experiment_kubernetes_nodes, experiment_tasks_and_workflows, experiment_history) values ($1, $2, $3, $4) on conflict (owner) do update set experiment_kubernetes_nodes = excluded.experiment_kubernetes_nodes, experiment_tasks_and_workflows = excluded.experiment_tasks_and_workflows, experiment_history = excluded.experiment_history")
        .bind(user.id)
        .bind(request.kubernetes_nodes)
        .bind(request.tasks_and_workflows)
        .bind(request.history)
        .execute(&state.pool)
        .await?;

    Ok(Json(Experiments::graduated(request.kubernetes_nodes, request.tasks_and_workflows, request.history)))
}
