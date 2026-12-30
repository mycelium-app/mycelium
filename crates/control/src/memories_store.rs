use crate::memories_contract::{By, Copied, Place};
use crate::secrets::Sealed;
use crate::store::text_without_nul;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(sqlx::FromRow)]
pub(crate) struct StoredMemories {
    pub node_id: Option<Uuid>,
    pub node_name: Option<String>,
    pub token: Option<Sealed>,
    pub state: String,
    pub error: Option<String>,
    pub off_since: Option<DateTime<Utc>>,
    pub in_use_since: Option<DateTime<Utc>>,
    pub move_state: String,
    pub move_error: Option<String>,
    pub created_at: DateTime<Utc>,
}

const LEARNED_COLUMNS: &str = "id, conversation_id, project_name, text, runtime_group, every_group, approved, state, learned_at, decided_at";
const LISTED_CARDS: i64 = 200;

#[derive(sqlx::FromRow)]
pub(crate) struct InUse {
    pub rules: Option<Json<Value>>,
    pub group_places: Json<Value>,
}

pub(crate) struct NewMemory {
    pub id: Uuid,
    pub owner: Uuid,
    pub created_by: String,
    pub conversation_id: Uuid,
    pub model: Option<String>,
    pub agent: Option<String>,
    pub node_id: Uuid,
    pub node_name: String,
    pub account: Option<String>,
    pub project_id: Option<Uuid>,
    pub project_name: Option<String>,
    pub message_seq: Option<i64>,
    pub tool_call_id: Option<String>,
    pub text: String,
    pub group_id: Option<Uuid>,
    pub runtime_group: Option<Uuid>,
    pub every_group: bool,
}

#[derive(sqlx::FromRow)]
pub(crate) struct LearnedMemory {
    pub id: Uuid,
    pub conversation_id: Option<Uuid>,
    pub project_name: Option<String>,
    pub text: String,
    pub runtime_group: Option<Uuid>,
    pub every_group: bool,
    pub approved: bool,
    pub state: String,
    pub learned_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
}

pub(crate) struct Limit {
    pub copied: Vec<String>,
    pub stayed: Vec<String>,
    pub banks: Option<Vec<Uuid>>,
}

pub(crate) fn source_in_use(limit: Option<&Limit>) -> String {
    let array = |values: Vec<String>| format!("'{{{}}}'", values.join(","));
    let copied = limit.map(|limit| format!("where held.scopes && {}::text[]", array(limit.copied.clone()))).unwrap_or_default();
    let stayed = limit.map(|limit| format!("and m.scopes && {}::text[]", array(limit.stayed.clone()))).unwrap_or_default();
    let banks = limit.and_then(|limit| limit.banks.as_ref()).map(|banks| format!("and m.bank_id = any({}::uuid[])", array(banks.iter().map(Uuid::to_string).collect()))).unwrap_or_default();

    format!(
        "(select * from (
             select c.owner, c.id, c.text,
                    array[case when c.group_id is null then 'global' else 'place:' || c.group_id::text end] as scopes,
                    case when l.id is not null then l.created_by when o.id is not null then o.created_by else '' end as created_by,
                    case when l.id is not null then l.conversation_id when o.id is not null then o.conversation_id else c.chat end as conversation_id,
                    case when l.id is not null then l.model else o.model end as model,
                    case when l.id is not null then l.agent else o.agent end as agent,
                    case when l.id is not null then l.node_id else o.node_id end as node_id,
                    case when l.id is not null then l.node_name else o.node_name end as node_name,
                    case when l.id is not null then l.account else o.account end as account,
                    case when l.id is not null then l.project_id else o.project_id end as project_id,
                    case when l.id is not null then l.project_name when o.id is not null then o.project_name else c.subject end as project_name,
                    case when l.id is not null then l.message_seq else o.message_seq end as message_seq,
                    case when l.id is not null then l.tool_call_id else o.tool_call_id end as tool_call_id,
                    null::uuid as bank_id, c.learned_at as created_at, greatest(c.learned_at, c.checked_at) as updated_at
             from memories_copy c
             left join lateral (select * from memories_learned x where x.owner = c.owner and (x.id = c.id or x.saved_as = c.id) order by x.learned_at limit 1) l on true
             left join memories o on o.id = c.original and o.owner = c.owner
             union all
             select w.owner, w.id, w.text,
                    array[case when w.every_group then 'global' else 'place:' || w.runtime_group::text end],
                    w.created_by, w.conversation_id, w.model, w.agent, w.node_id, w.node_name, w.account, w.project_id, w.project_name, w.message_seq, w.tool_call_id,
                    null::uuid, w.learned_at, w.learned_at
             from memories_learned w
             where w.state = 'waiting' and not exists (select 1 from memories_copy c where c.owner = w.owner and (c.id = w.id or c.id = w.saved_as))
         ) held {copied}
         union all
         select m.owner, m.id, m.text, m.scopes, m.created_by, m.conversation_id, m.model, m.agent, m.node_id, m.node_name, m.account, m.project_id, m.project_name, m.message_seq, m.tool_call_id, m.bank_id, m.created_at, m.updated_at
         from memories m
         where (m.bank_id is null and exists (select 1 from memories_stayed s where s.memory_id = m.id) {stayed})
            or (m.bank_id is not null {banks}
                and (exists (select 1 from memories_stayed s where s.memory_id = m.id) or exists (select 1 from memory_banks b where b.id = m.bank_id and b.model_class <> 'cloud'))))"
    )
}

pub(crate) struct MemoriesRepository<'a>(pub &'a PgPool);

impl MemoriesRepository<'_> {
    pub async fn begin(&self, owner: Uuid, node_id: Uuid, token: Sealed) -> sqlx::Result<bool> {
        let mut transaction = self.0.begin().await?;
        let begun = sqlx::query(
            "insert into memories_connections (owner, node_id, token, state) values ($1, $2, $3, 'waiting')
             on conflict (owner) do update set node_id = excluded.node_id, token = excluded.token, state = 'waiting', error = null, connected_at = null, off_since = null, rules = null, created_at = now()
             where memories_connections.in_use_since is null",
        )
        .bind(owner)
        .bind(node_id)
        .bind(token)
        .execute(&mut *transaction)
        .await?;

        if begun.rows_affected() == 0 {
            return Ok(false);
        }

        Self::delete_copy(&mut transaction, owner).await?;
        transaction.commit().await?;

        Ok(true)
    }

    pub async fn read(&self, owner: Uuid) -> sqlx::Result<Option<StoredMemories>> {
        sqlx::query_as::<_, StoredMemories>(
            "select c.node_id, n.name as node_name, c.token, c.state, c.error, c.off_since, c.in_use_since, c.move_state, c.move_error, c.created_at
             from memories_connections c left join nodes n on n.id = c.node_id where c.owner = $1",
        )
        .bind(owner)
        .fetch_optional(self.0)
        .await
    }

    pub async fn owners_with_token(&self, node_id: Option<Uuid>) -> sqlx::Result<Vec<Uuid>> {
        sqlx::query_scalar::<_, Uuid>("select owner from memories_connections where token is not null and ($1::uuid is null or node_id = $1)").bind(node_id).fetch_all(self.0).await
    }

    pub async fn connected(&self, owner: Uuid, created_at: DateTime<Utc>) -> sqlx::Result<bool> {
        let changed = sqlx::query(
            "update memories_connections set state = 'connected', connected_at = coalesce(connected_at, now()), off_since = null, error = null
             where owner = $1 and created_at = $2 and token is not null and (state <> 'connected' or off_since is not null or error is not null)",
        )
        .bind(owner)
        .bind(created_at)
        .execute(self.0)
        .await?;

        Ok(changed.rows_affected() > 0)
    }

    pub async fn went_off(&self, owner: Uuid, created_at: DateTime<Utc>) -> sqlx::Result<bool> {
        let changed = sqlx::query("update memories_connections set off_since = now() where owner = $1 and created_at = $2 and token is not null and off_since is null").bind(owner).bind(created_at).execute(self.0).await?;

        Ok(changed.rows_affected() > 0)
    }

    pub async fn keep_rules(&self, owner: Uuid, created_at: DateTime<Utc>, rules: &Value) -> sqlx::Result<()> {
        sqlx::query("update memories_connections set rules = $3 where owner = $1 and created_at = $2 and token is not null").bind(owner).bind(created_at).bind(rules).execute(self.0).await?;

        Ok(())
    }

    pub async fn keep_copy(&self, owner: Uuid, created_at: DateTime<Utc>, replace: bool, memories: &BTreeMap<Uuid, Option<Copied>>) -> sqlx::Result<bool> {
        let mut transaction = self.0.begin().await?;
        let held = sqlx::query_scalar::<_, Uuid>("select owner from memories_connections where owner = $1 and created_at = $2 and token is not null for update")
            .bind(owner)
            .bind(created_at)
            .fetch_optional(&mut *transaction)
            .await?;

        if held.is_none() {
            return Ok(false);
        }

        if replace {
            Self::delete_copy(&mut transaction, owner).await?;
        }

        for (id, memory) in memories {
            let Some(memory) = memory else {
                sqlx::query("delete from memories_copy where owner = $1 and id = $2").bind(owner).bind(id).execute(&mut *transaction).await?;

                continue;
            };
            Self::insert_copy(&mut transaction, owner, *id, memory).await?;
        }

        transaction.commit().await?;

        Ok(true)
    }

    pub async fn forget(&self, owner: Uuid, created_at: Option<DateTime<Utc>>, error: Option<&str>) -> sqlx::Result<bool> {
        let mut transaction = self.0.begin().await?;
        let held = sqlx::query_scalar::<_, Option<DateTime<Utc>>>("select in_use_since from memories_connections where owner = $1 and ($2::timestamptz is null or (created_at = $2 and token is not null)) for update")
            .bind(owner)
            .bind(created_at)
            .fetch_optional(&mut *transaction)
            .await?;
        let Some(in_use_since) = held else {
            return Ok(false);
        };

        sqlx::query("update memories_connections set token = null, state = 'idle', error = $2, connected_at = null, off_since = null, rules = null where owner = $1").bind(owner).bind(error).execute(&mut *transaction).await?;
        Self::delete_copy(&mut transaction, owner).await?;

        if in_use_since.is_some() {
            Self::stop_using(&mut transaction, owner).await?;
        }

        transaction.commit().await?;

        Ok(true)
    }

    async fn insert_copy(connection: &mut PgConnection, owner: Uuid, id: Uuid, memory: &Copied) -> sqlx::Result<()> {
        let group_id = match memory.filed.place {
            Place::EveryGroup => None,
            Place::Group(group_id) => Some(group_id),
        };
        let chat = match memory.learned.by {
            By::Person => None,
            By::Agent(chat) => Some(chat),
        };

        sqlx::query(
            "insert into memories_copy (owner, id, original, text, group_id, subject, heading, chat, learned_at, checked_at) values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
             on conflict (owner, id) do update set original = excluded.original, text = excluded.text, group_id = excluded.group_id, subject = excluded.subject, heading = excluded.heading, chat = excluded.chat, learned_at = excluded.learned_at, checked_at = excluded.checked_at",
        )
        .bind(owner)
        .bind(id)
        .bind(memory.original)
        .bind(text_without_nul(&memory.text))
        .bind(group_id)
        .bind(text_without_nul(&memory.filed.subject))
        .bind(text_without_nul(&memory.filed.heading))
        .bind(chat)
        .bind(memory.learned.at.0)
        .bind(memory.checked_at.map(|checked_at| checked_at.0))
        .execute(connection)
        .await?;

        Ok(())
    }

    pub async fn in_use(&self, owner: Uuid) -> sqlx::Result<Option<InUse>> {
        sqlx::query_as::<_, InUse>("select rules, group_places from memories_connections where owner = $1 and in_use_since is not null").bind(owner).fetch_optional(self.0).await
    }

    pub async fn copied_among(&self, owner: Uuid, ids: &[Uuid]) -> sqlx::Result<Vec<Uuid>> {
        sqlx::query_scalar::<_, Uuid>("select id from memories_copy where owner = $1 and id = any($2)").bind(owner).bind(ids).fetch_all(self.0).await
    }

    pub async fn moved_from(&self, owner: Uuid, originals: &[Uuid]) -> sqlx::Result<Vec<Uuid>> {
        sqlx::query_scalar::<_, Uuid>("select id from memories_copy where owner = $1 and original = any($2)").bind(owner).bind(originals).fetch_all(self.0).await
    }

    pub async fn learn(&self, memory: &NewMemory) -> sqlx::Result<()> {
        sqlx::query(
            "insert into memories_learned (id, owner, created_by, conversation_id, model, agent, node_id, node_name, account, project_id, project_name, message_seq, tool_call_id, text, group_id, runtime_group, every_group, state, learned_at)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, 'waiting', now())",
        )
        .bind(memory.id)
        .bind(memory.owner)
        .bind(&memory.created_by)
        .bind(memory.conversation_id)
        .bind(&memory.model)
        .bind(&memory.agent)
        .bind(memory.node_id)
        .bind(&memory.node_name)
        .bind(&memory.account)
        .bind(memory.project_id)
        .bind(&memory.project_name)
        .bind(memory.message_seq)
        .bind(&memory.tool_call_id)
        .bind(text_without_nul(&memory.text))
        .bind(memory.group_id)
        .bind(memory.runtime_group)
        .bind(memory.every_group)
        .execute(self.0)
        .await?;

        Ok(())
    }

    pub async fn learned(&self, owner: Uuid, id: Uuid) -> sqlx::Result<Option<LearnedMemory>> {
        sqlx::query_as::<_, LearnedMemory>(sqlx::AssertSqlSafe(format!("select {LEARNED_COLUMNS} from memories_learned where owner = $1 and id = $2"))).bind(owner).bind(id).fetch_optional(self.0).await
    }

    pub async fn waiting(&self, owner: Uuid) -> sqlx::Result<Vec<Uuid>> {
        sqlx::query_scalar::<_, Uuid>("select id from memories_learned where owner = $1 and state = 'waiting' order by learned_at, id").bind(owner).fetch_all(self.0).await
    }

    pub async fn saved(&self, owner: Uuid, id: Uuid, memory: &Copied) -> sqlx::Result<()> {
        let mut transaction = self.0.begin().await?;
        let held = sqlx::query_scalar::<_, Uuid>("select owner from memories_connections where owner = $1 and token is not null for update").bind(owner).fetch_optional(&mut *transaction).await?;

        if held.is_some() {
            Self::insert_copy(&mut transaction, owner, memory.id, memory).await?;
        }

        sqlx::query("update memories_learned set state = 'saved', saved_as = nullif($3, id), reason = null where owner = $1 and id = $2").bind(owner).bind(id).bind(memory.id).execute(&mut *transaction).await?;
        transaction.commit().await?;

        Ok(())
    }

    pub async fn ask(&self, owner: Uuid, id: Uuid) -> sqlx::Result<bool> {
        let changed = sqlx::query("update memories_learned set state = 'asking', decided_at = null where owner = $1 and id = $2 and state = 'waiting'").bind(owner).bind(id).execute(self.0).await?;

        Ok(changed.rows_affected() > 0)
    }

    pub async fn refuse(&self, owner: Uuid, id: Uuid, reason: &str) -> sqlx::Result<()> {
        sqlx::query("update memories_learned set state = 'refused', reason = $3 where owner = $1 and id = $2 and state = 'waiting'").bind(owner).bind(id).bind(text_without_nul(reason)).execute(self.0).await?;

        Ok(())
    }

    pub async fn unlearn(&self, owner: Uuid, id: Uuid) -> sqlx::Result<()> {
        sqlx::query("delete from memories_learned where owner = $1 and id = $2 and state = 'waiting'").bind(owner).bind(id).execute(self.0).await?;

        Ok(())
    }

    pub async fn cards(&self, owner: Uuid) -> sqlx::Result<Vec<LearnedMemory>> {
        sqlx::query_as::<_, LearnedMemory>(sqlx::AssertSqlSafe(format!(
            "select {LEARNED_COLUMNS} from memories_learned where owner = $1 and conversation_id is not null and (state in ('asking', 'declined') or approved) order by learned_at desc limit {LISTED_CARDS}"
        )))
        .bind(owner)
        .fetch_all(self.0)
        .await
    }

    pub async fn approve(&self, owner: Uuid, id: Uuid) -> sqlx::Result<Option<LearnedMemory>> {
        sqlx::query_as::<_, LearnedMemory>(sqlx::AssertSqlSafe(format!("update memories_learned set state = 'waiting', approved = true, decided_at = now() where owner = $1 and id = $2 and state = 'asking' returning {LEARNED_COLUMNS}")))
            .bind(owner)
            .bind(id)
            .fetch_optional(self.0)
            .await
    }

    pub async fn decline(&self, owner: Uuid, id: Uuid) -> sqlx::Result<Option<LearnedMemory>> {
        sqlx::query_as::<_, LearnedMemory>(sqlx::AssertSqlSafe(format!("update memories_learned set state = 'declined', decided_at = now() where owner = $1 and id = $2 and state = 'asking' returning {LEARNED_COLUMNS}")))
            .bind(owner)
            .bind(id)
            .fetch_optional(self.0)
            .await
    }

    async fn stop_using(connection: &mut PgConnection, owner: Uuid) -> sqlx::Result<()> {
        sqlx::query("update memories_connections set in_use_since = null where owner = $1").bind(owner).execute(connection).await?;

        Ok(())
    }

    async fn delete_copy(connection: &mut PgConnection, owner: Uuid) -> sqlx::Result<()> {
        sqlx::query("delete from memories_copy where owner = $1").bind(owner).execute(connection).await?;

        Ok(())
    }
}
