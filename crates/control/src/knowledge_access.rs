use crate::error::ApiResult;
use crate::state::AppState;
use uuid::Uuid;

pub const VISIBLE: &str = "($2::boolean or not c.restricted or exists (select 1 from knowledge_collection_groups g where g.collection_id = c.id and g.group_id = $3))";

pub const ROLE_PAGE: &str = "(exists (select 1 from duties d where d.role_page_id = p.id) or exists (select 1 from knowledge_pages team where team.id = p.parent_id and team.builtin_key = 'team'))";

#[derive(Clone, Copy)]
pub struct Reader {
    pub sees_all: bool,
    pub group_id: Option<Uuid>,
}

pub async fn reader_of(state: &AppState, conversation_id: Uuid) -> ApiResult<Reader> {
    let sees_all = sqlx::query_scalar::<_, bool>(
        "with recursive line as (
             select id, parent_id, managed_by, assistant_id, left_swarm_at from conversations where id = $1
             union
             select p.id, p.parent_id, p.managed_by, p.assistant_id, p.left_swarm_at from conversations p join line on p.id = line.parent_id)
         select not exists (select 1 from line where assistant_id is not null
             or (left_swarm_at is null and (managed_by is not null or exists (select 1 from swarm_agents s where s.conversation_id = line.id))))",
    )
    .bind(conversation_id)
    .fetch_one(&state.pool)
    .await?;

    Ok(Reader { sees_all, group_id: crate::group_connections::group_of(state, conversation_id).await? })
}
