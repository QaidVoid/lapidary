//! HTTP API: instance listing, manual sync triggers, and run records.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use lapidary_core::registry::Registry;
use lapidary_core::{store, sync};
use sqlx::PgPool;
use uuid::Uuid;

/// Shared state for all handlers.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub registry: Arc<Registry>,
}

/// Builds the API router.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/instances", get(list_instances))
        .route("/api/instances/{id}/sync", post(trigger_sync))
        .route("/api/instances/{id}/runs", get(list_runs))
        .with_state(state)
}

type ApiError = (StatusCode, String);

fn internal(err: impl std::fmt::Display) -> ApiError {
    (StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
}

async fn list_instances(
    State(state): State<AppState>,
) -> Result<Json<Vec<store::Instance>>, ApiError> {
    Ok(Json(store::list_instances(&state.pool).await.map_err(internal)?))
}

async fn trigger_sync(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let instances = store::list_instances(&state.pool).await.map_err(internal)?;
    let instance = instances
        .into_iter()
        .find(|i| i.id == id)
        .ok_or((StatusCode::NOT_FOUND, "unknown instance".into()))?;
    let plugin = state
        .registry
        .get(&instance.plugin_id)
        .ok_or((StatusCode::CONFLICT, "plugin not registered".into()))?
        .clone();
    let pool = state.pool.clone();
    tokio::spawn(async move {
        if let Err(e) = sync::run_sync(&pool, plugin, id).await {
            tracing::error!(instance = %id, "sync failed to record: {e}");
        }
    });
    Ok(StatusCode::ACCEPTED)
}

async fn list_runs(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<sync::SyncRun>>, ApiError> {
    Ok(Json(sync::list_runs(&state.pool, id).await.map_err(internal)?))
}

/// Scheduler loop: every 30 seconds, launches syncs for due instances.
pub async fn scheduler(state: AppState) {
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        let due = match sync::due_instances(&state.pool).await {
            Ok(due) => due,
            Err(e) => {
                tracing::error!("scheduler query failed: {e}");
                continue;
            }
        };
        for (instance_id, plugin_id) in due {
            let Some(plugin) = state.registry.get(&plugin_id).cloned() else {
                tracing::warn!(%instance_id, %plugin_id, "instance references unregistered plugin");
                continue;
            };
            let pool = state.pool.clone();
            tokio::spawn(async move {
                if let Err(e) = sync::run_sync(&pool, plugin, instance_id).await {
                    tracing::error!(instance = %instance_id, "sync failed to record: {e}");
                }
            });
        }
    }
}
