//! HTTP API: instance listing, manual sync triggers, and run records.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use lapidary_core::registry::Registry;
use lapidary_core::{query, state, store, sync};
use lapidary_plugin_api::manifest::StateConfig;
use sqlx::PgPool;
use uuid::Uuid;

/// Shared state for all handlers.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub registry: Arc<Registry>,
}

/// Builds the API router. Serves the built web UI from `ui_dist` when it
/// exists, with an index.html fallback for client-side routes.
pub fn router(state: AppState, ui_dist: &str) -> Router {
    let serve_ui = tower_http::services::ServeDir::new(ui_dist)
        .fallback(tower_http::services::ServeFile::new(format!("{ui_dist}/index.html")));
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/manifests", get(list_manifests))
        .route("/api/stats", get(stats))
        .route("/api/instances", get(list_instances).post(create_instance))
        .route("/api/instances/{id}/sync", post(trigger_sync))
        .route("/api/instances/{id}/runs", get(list_runs))
        .route("/api/instances/{id}/lookup", get(lookup))
        .route("/api/instances/{id}/import", post(import_one))
        .route("/api/search", post(search))
        .route("/api/entities/{id}", get(entity_detail).delete(delete_entity))
        .route("/api/entities/{id}/state", put(put_state))
        .route("/api/entities/{id}/tags/{tag}", put(put_tag).delete(delete_tag))
        .fallback_service(serve_ui)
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

#[derive(serde::Serialize)]
struct ManifestInfo {
    #[serde(flatten)]
    manifest: lapidary_plugin_api::Manifest,
    /// Whether the plugin offers on-demand lookup/import.
    lookup: bool,
}

async fn list_manifests(State(state): State<AppState>) -> Json<Vec<ManifestInfo>> {
    let infos = state
        .registry
        .manifests()
        .into_iter()
        .map(|manifest| {
            let lookup = state
                .registry
                .get(&manifest.id)
                .is_some_and(|p| p.supports_lookup());
            ManifestInfo { manifest, lookup }
        })
        .collect();
    Json(infos)
}

/// Resolves an instance row and its registered plugin.
async fn instance_plugin(
    state: &AppState,
    id: Uuid,
) -> Result<(store::Instance, Arc<dyn lapidary_plugin_api::Tracker>), ApiError> {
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
    Ok((instance, plugin))
}

#[derive(serde::Deserialize)]
struct LookupQuery {
    q: String,
}

fn on_demand_error(err: sync::OnDemandError) -> ApiError {
    match err {
        sync::OnDemandError::Unsupported => {
            (StatusCode::CONFLICT, "plugin does not support lookup/import".into())
        }
        sync::OnDemandError::Database(e) => internal(e),
        sync::OnDemandError::Plugin(message) => (StatusCode::BAD_GATEWAY, message),
    }
}

async fn lookup(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    axum::extract::Query(query): axum::extract::Query<LookupQuery>,
) -> Result<Json<Vec<lapidary_plugin_api::Candidate>>, ApiError> {
    let (_, plugin) = instance_plugin(&state, id).await?;
    let candidates = sync::run_lookup(&state.pool, plugin, id, &query.q)
        .await
        .map_err(on_demand_error)?;
    Ok(Json(candidates))
}

#[derive(serde::Deserialize)]
struct ImportBody {
    reference: String,
}

async fn import_one(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(body): Json<ImportBody>,
) -> Result<Json<store::Entity>, ApiError> {
    let (_, plugin) = instance_plugin(&state, id).await?;
    let entity = sync::run_import(&state.pool, plugin, id, &body.reference)
        .await
        .map_err(on_demand_error)?;
    Ok(Json(entity))
}

#[derive(serde::Deserialize)]
struct CreateInstance {
    plugin_id: String,
    name: String,
    #[serde(default)]
    config: serde_json::Value,
}

async fn create_instance(
    State(app): State<AppState>,
    Json(body): Json<CreateInstance>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let id = app
        .registry
        .create_instance(&app.pool, &body.plugin_id, &body.name, &body.config)
        .await
        .map_err(|e| match e {
            lapidary_core::registry::RegistryError::Database(e) => internal(e),
            other => (StatusCode::UNPROCESSABLE_ENTITY, other.to_string()),
        })?;
    Ok((StatusCode::CREATED, Json(serde_json::json!({ "id": id }))))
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

/// Resolves the requesting user from the X-Lapidary-User header, defaulting
/// to the bootstrap `default` user.
async fn resolve_user(pool: &PgPool, headers: &HeaderMap) -> Result<Uuid, ApiError> {
    let username = headers
        .get("x-lapidary-user")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("default");
    state::user_by_name(pool, username)
        .await
        .map_err(internal)?
        .ok_or((StatusCode::UNAUTHORIZED, format!("unknown user `{username}`")))
}

/// Resolves an entity plus its kind's state config from the manifest.
async fn entity_state_config(
    state: &AppState,
    entity_id: Uuid,
) -> Result<(store::Entity, StateConfig), ApiError> {
    let entity = store::get_entity(&state.pool, entity_id)
        .await
        .map_err(internal)?
        .ok_or((StatusCode::NOT_FOUND, "unknown entity".into()))?;
    let instances = store::list_instances(&state.pool).await.map_err(internal)?;
    let plugin_id = instances
        .iter()
        .find(|i| i.id == entity.instance_id)
        .map(|i| i.plugin_id.clone())
        .ok_or((StatusCode::NOT_FOUND, "unknown instance".into()))?;
    let manifest = state
        .registry
        .get(&plugin_id)
        .map(|p| p.manifest())
        .ok_or((StatusCode::CONFLICT, "plugin not registered".into()))?;
    let config = manifest
        .kinds
        .iter()
        .find(|k| k.id == entity.kind)
        .map(|k| k.state.clone())
        .unwrap_or_default();
    Ok((entity, config))
}

fn state_error(err: state::StateError) -> ApiError {
    match err {
        state::StateError::Database(e) => internal(e),
        other => (StatusCode::UNPROCESSABLE_ENTITY, other.to_string()),
    }
}

async fn put_state(
    State(app): State<AppState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(input): Json<state::StateInput>,
) -> Result<Json<state::EntityState>, ApiError> {
    let user = resolve_user(&app.pool, &headers).await?;
    let (_, config) = entity_state_config(&app, id).await?;
    let row = state::set_state(&app.pool, &config, user, id, &input)
        .await
        .map_err(state_error)?;
    Ok(Json(row))
}

async fn put_tag(
    State(app): State<AppState>,
    Path((id, tag)): Path<(Uuid, String)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let user = resolve_user(&app.pool, &headers).await?;
    let (_, config) = entity_state_config(&app, id).await?;
    state::add_tag(&app.pool, &config, user, id, &tag).await.map_err(state_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_tag(
    State(app): State<AppState>,
    Path((id, tag)): Path<(Uuid, String)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let user = resolve_user(&app.pool, &headers).await?;
    state::remove_tag(&app.pool, user, id, &tag).await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn stats(
    State(app): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<state::InstanceStats>>, ApiError> {
    let user = resolve_user(&app.pool, &headers).await?;
    Ok(Json(state::stats(&app.pool, user).await.map_err(internal)?))
}

async fn search(
    State(app): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<query::SearchRequest>,
) -> Result<Json<query::SearchResponse>, ApiError> {
    let user = resolve_user(&app.pool, &headers).await?;
    let manifest = match request.instance_id {
        Some(instance_id) => {
            let instances = store::list_instances(&app.pool).await.map_err(internal)?;
            instances
                .iter()
                .find(|i| i.id == instance_id)
                .and_then(|i| app.registry.get(&i.plugin_id))
                .map(|p| p.manifest())
        }
        None => None,
    };
    let response = query::search(&app.pool, manifest.as_ref(), user, &request)
        .await
        .map_err(|e| match e {
            query::QueryError::Database(e) => internal(e),
            other => (StatusCode::UNPROCESSABLE_ENTITY, other.to_string()),
        })?;
    Ok(Json(response))
}

#[derive(serde::Serialize)]
struct EntityDetail {
    entity: store::Entity,
    state: Option<state::EntityState>,
    tags: Vec<String>,
    related: Vec<store::RelatedEntity>,
}

async fn entity_detail(
    State(app): State<AppState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Json<EntityDetail>, ApiError> {
    let user = resolve_user(&app.pool, &headers).await?;
    let entity = store::get_entity(&app.pool, id)
        .await
        .map_err(internal)?
        .ok_or((StatusCode::NOT_FOUND, "unknown entity".into()))?;
    let related = store::related(&app.pool, id).await.map_err(internal)?;
    let state_row = state::get_state(&app.pool, user, id).await.map_err(internal)?;
    let tags = state::tags(&app.pool, user, id).await.map_err(internal)?;
    Ok(Json(EntityDetail { entity, state: state_row, tags, related }))
}

async fn delete_entity(
    State(app): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    match store::hard_delete_entity(&app.pool, id).await {
        Ok(true) => Ok(StatusCode::NO_CONTENT),
        Ok(false) => Err((StatusCode::NOT_FOUND, "unknown entity".into())),
        Err(store::DeleteError::Referenced) => Err((
            StatusCode::CONFLICT,
            "entity has tracking state; clear it first".into(),
        )),
        Err(store::DeleteError::Database(e)) => Err(internal(e)),
    }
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
