use crate::memories_contract::{By, Copied, Place};
use crate::secrets::Sealed;
use crate::store::text_without_nul;
use chrono::{DateTime, Utc};
use serde_json::Value;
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
            .execute(&mut *transaction)
            .await?;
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

    async fn stop_using(connection: &mut PgConnection, owner: Uuid) -> sqlx::Result<()> {
        sqlx::query("update memories_connections set in_use_since = null where owner = $1").bind(owner).execute(connection).await?;

        Ok(())
    }

    async fn delete_copy(connection: &mut PgConnection, owner: Uuid) -> sqlx::Result<()> {
        sqlx::query("delete from memories_copy where owner = $1").bind(owner).execute(connection).await?;

        Ok(())
    }
}
