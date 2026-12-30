use crate::api_access::EXPORT_SCOPE;
use crate::artefacts_app::{follow_again, refused, stored_connection, sync_groups};
use crate::artefacts_client::{ArtefactsError, host_of};
use crate::artefacts_live::{self, Closed};
use crate::device::insert_scoped_token;
use crate::error::{ApiError, ApiResult};
use crate::instructions;
use crate::state::{AppState, MovedTo, new_token};
use axum::http::StatusCode;
use mycelium_proto::stream::StreamMessage;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::time::Instant;
use uuid::Uuid;

const TOKEN_LABEL: &str = "Artefacts move";
const POLL_INTERVAL: Duration = Duration::from_secs(1);
const CANCEL_CHECK_INTERVAL: Duration = Duration::from_millis(200);
const STALLED_AFTER: Duration = Duration::from_secs(300);
const UNREACHABLE_PATIENCE: Duration = Duration::from_secs(30);
const FIRST_INSTRUCTIONS_WITHIN: Duration = Duration::from_secs(60);
const NO_INSTRUCTIONS: &str = "Artefacts did not send the instructions within 60 seconds. Nothing changed in Mycelium. Try again.";
const RESTARTED_HERE: &str = "Mycelium restarted during the import. Nothing changed. Try again.";
const RESTARTED_THERE: &str = "Artefacts restarted during the import. Nothing changed in Mycelium. Try again.";
const STALLED: &str = "The import made no progress for 5 minutes. Nothing changed in Mycelium. Try again.";

pub fn start(state: AppState, owner: Uuid) {
    let cancel = state.hub.track_move(MovedTo::Artefacts, owner);

    tokio::spawn(run(state, owner, cancel));
}

async fn run(state: AppState, owner: Uuid, cancel: Arc<AtomicBool>) {
    let imported = tokio::select! {
        imported = import(&state, owner) => Some(imported),
        () = cancelled(&cancel) => None,
    };
    let ended = match imported {
        _ if cancel.load(Ordering::Relaxed) => abandon(&state, owner, "cancelled", None).await,
        Some(Ok(())) => {
            let switched = switch(&state, owner).await;

            match switched {
                Ok(()) => Ok(()),
                Err(error) => abandon(&state, owner, "failed", Some(error.message())).await,
            }
        }
        Some(Err(error)) => abandon(&state, owner, "failed", Some(error.message())).await,
        None => abandon(&state, owner, "cancelled", None).await,
    };

    if let Err(error) = ended {
        tracing::error!("could not end the move to Artefacts: {}", error.into_cause());
    }
}

pub(crate) async fn cancelled(cancel: &AtomicBool) {
    while !cancel.load(Ordering::Relaxed) {
        tokio::time::sleep(CANCEL_CHECK_INTERVAL).await;
    }
}

fn import_failed(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, "artefacts_import_failed", message)
}

async fn import(state: &AppState, owner: Uuid) -> ApiResult<()> {
    let connected = stored_connection(state, owner).await?.and_then(|stored| Some((stored.client(state)?, stored.network_token?)));
    let (client, network_token) = connected.ok_or_else(|| import_failed("Artefacts is not connected. Connect it and try again."))?;
    let secret = new_token();
    let mut connection = state.pool.acquire().await?;

    insert_scoped_token(&mut connection, Uuid::new_v4(), owner, TOKEN_LABEL, &host_of(&client.origin), &secret, EXPORT_SCOPE).await?;
    drop(connection);

    let started = client.start_import(&format!("myc_client_{secret}")).await;

    if let Err(error) = started {
        return Err(refused(state, owner, error).await);
    }

    let mut kinds = None;
    let mut reached = None;
    let mut changed_at = Instant::now();
    let mut unreachable_since: Option<Instant> = None;

    loop {
        tokio::time::sleep(POLL_INTERVAL).await;

        let polled = client.import_status().await;
        let status = match polled {
            Ok(status) => status,
            Err(error @ ArtefactsError::Unreachable(_)) => {
                if unreachable_since.get_or_insert_with(Instant::now).elapsed() < UNREACHABLE_PATIENCE {
                    continue;
                }

                return Err(refused(state, owner, error).await);
            }
            Err(error) => return Err(refused(state, owner, error).await),
        };
        unreachable_since = None;

        if status.kinds.is_some() && status.kinds != kinds {
            kinds = status.kinds;
            changed_at = Instant::now();
            sqlx::query("update artefacts_connections set move_progress = $2 where owner = $1").bind(owner).bind(sqlx::types::Json(&kinds)).execute(&state.pool).await?;
            state.publish(Some(owner), StreamMessage::ArtefactsAppChanged);
        }

        if let Some(error) = status.error {
            return Err(import_failed(error));
        }

        match status.state.as_str() {
            "done" => break,
            "signed_out" => return Err(import_failed(RESTARTED_THERE)),
            _ => {}
        }

        if reached.as_ref() != Some(&status.state) {
            reached = Some(status.state);
            changed_at = Instant::now();
        }

        if changed_at.elapsed() >= STALLED_AFTER {
            return Err(import_failed(STALLED));
        }
    }

    sync_groups(state, owner).await?;
    artefacts_live::read_swarm(state, owner, &client).await?;

    let received = tokio::time::timeout(FIRST_INSTRUCTIONS_WITHIN, artefacts_live::first_message(&client.origin, &network_token)).await;

    match received {
        Ok(Ok(message)) => artefacts_live::keep(state, owner, message).await,
        Ok(Err(Closed::Revoked)) => Err(refused(state, owner, ArtefactsError::Disconnected(host_of(&client.origin))).await),
        _ => Err(import_failed(NO_INSTRUCTIONS)),
    }
}

async fn delete_export_token(state: &AppState, owner: Uuid) -> ApiResult<()> {
    sqlx::query("delete from client_tokens where user_id = $1 and label = $2 and scopes = $3")
        .bind(owner)
        .bind(TOKEN_LABEL)
        .bind(vec![EXPORT_SCOPE.to_string()])
        .execute(&state.pool)
        .await?;

    Ok(())
}

async fn switch(state: &AppState, owner: Uuid) -> ApiResult<()> {
    delete_export_token(state, owner).await?;

    let mut tx = state.pool.begin().await?;
    sqlx::query("select pg_advisory_xact_lock(artefact_changes_key($1))").bind(owner).execute(&mut *tx).await?;
    let origin = sqlx::query_scalar::<_, Option<String>>("update artefacts_connections set in_use_since = coalesce(in_use_since, now()), move_state = 'done', move_error = null where owner = $1 returning origin")
        .bind(owner)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query("insert into moved_to_artefacts (owner, host) values ($1, $2) on conflict (owner) do update set host = excluded.host")
        .bind(owner)
        .bind(host_of(origin.as_deref().unwrap_or_default()))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    follow_again(state, owner);

    let switched = instructions::source_changed(state, owner).await;

    if let Err(error) = switched {
        tracing::warn!("could not send the instructions from Artefacts to the nodes: {}", error.into_cause());
    }

    state.publish(Some(owner), StreamMessage::ArtefactsAppChanged);

    Ok(())
}

async fn abandon(state: &AppState, owner: Uuid, move_state: &str, move_error: Option<&str>) -> ApiResult<()> {
    let client = stored_connection(state, owner).await?.and_then(|stored| stored.client(state));

    if let Some(client) = client {
        let stopped = client.stop_import().await;

        if let Err(error) = stopped {
            tracing::warn!("could not stop the import in Artefacts: {}", ApiError::from(error).message());
        }
    }

    delete_export_token(state, owner).await?;

    let mut tx = state.pool.begin().await?;
    sqlx::query("select pg_advisory_xact_lock(artefact_changes_key($1))").bind(owner).execute(&mut *tx).await?;
    let (origin, in_use) = sqlx::query_as::<_, (Option<String>, bool)>("update artefacts_connections set move_state = $2, move_error = $3 where owner = $1 returning origin, in_use_since is not null")
        .bind(owner)
        .bind(move_state)
        .bind(move_error)
        .fetch_one(&mut *tx)
        .await?;

    if in_use {
        sqlx::query("insert into moved_to_artefacts (owner, host) values ($1, $2) on conflict (owner) do nothing")
            .bind(owner)
            .bind(host_of(origin.as_deref().unwrap_or_default()))
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query("delete from moved_to_artefacts where owner = $1").bind(owner).execute(&mut *tx).await?;
    }

    tx.commit().await?;
    state.publish(Some(owner), StreamMessage::ArtefactsAppChanged);

    Ok(())
}

pub async fn end_interrupted(state: AppState) {
    let owners = match sqlx::query_scalar::<_, Uuid>("select owner from artefacts_connections where move_state = 'moving'").fetch_all(&state.pool).await {
        Ok(owners) => owners,
        Err(cause) => {
            tracing::error!("could not find the moves to Artefacts that were running when the control plane stopped: {cause}");

            return;
        }
    };

    for owner in owners {
        let ended = abandon(&state, owner, "failed", Some(RESTARTED_HERE)).await;

        if let Err(error) = ended {
            tracing::error!("could not end a move to Artefacts that was running when the control plane stopped: {}", error.into_cause());
        }
    }
}
