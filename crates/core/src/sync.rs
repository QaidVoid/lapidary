//! The sync engine: runs plugin sync functions against a Postgres-backed ctx
//! with batched transactional writes, checkpointed cursors, a rate-limited
//! HTTP client, generation-based deletion detection, and run records.
//!
//! Sync can never touch tracking state: nothing in this module references the
//! state tables, and the ctx exposes no path to them.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use lapidary_plugin_api::sync::{CtxError, EntityIn, HttpRequest, HttpResponse, SyncCtx, Tracker};
use serde_json::Value;
use sqlx::PgPool;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::registry::Registry;
use crate::{search, store};

/// Entities buffered before a transactional flush.
const BATCH_SIZE: usize = 200;

/// HTTP client that serializes requests with a minimum interval between them.
pub struct RateLimitedClient {
    client: reqwest::Client,
    min_interval: Duration,
    next_allowed: Mutex<tokio::time::Instant>,
}

impl RateLimitedClient {
    pub fn new(min_interval: Duration) -> Self {
        Self {
            client: reqwest::Client::new(),
            min_interval,
            next_allowed: Mutex::new(tokio::time::Instant::now()),
        }
    }

    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, CtxError> {
        {
            let mut next = self.next_allowed.lock().await;
            let now = tokio::time::Instant::now();
            if *next > now {
                tokio::time::sleep_until(*next).await;
            }
            *next = (*next).max(now) + self.min_interval;
        }
        let method: reqwest::Method = request
            .method
            .parse()
            .map_err(|_| CtxError::Http(format!("bad method `{}`", request.method)))?;
        let mut builder = self.client.request(method, &request.url);
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        let response = builder
            .send()
            .await
            .map_err(|e| CtxError::Http(e.to_string()))?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
            .collect();
        let body = response
            .text()
            .await
            .map_err(|e| CtxError::Http(e.to_string()))?;
        Ok(HttpResponse { status, headers, body })
    }
}

/// The Postgres-backed [`SyncCtx`] handed to plugin sync functions.
pub struct PgSyncCtx {
    pool: PgPool,
    instance_id: Uuid,
    generation: i64,
    manifest: lapidary_plugin_api::Manifest,
    config: Value,
    cursor: Option<Value>,
    http: RateLimitedClient,
    buffer: Vec<EntityIn>,
    /// Set for on-demand imports: upserts are marked pinned, exempting them
    /// from generation sweeps.
    pin_upserts: bool,
    upserted: i64,
    linked: i64,
}

impl PgSyncCtx {
    /// Flushes the entity buffer in one transaction: rows and their tsvector
    /// documents land atomically.
    async fn flush(&mut self) -> Result<(), CtxError> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| CtxError::Storage(e.to_string()))?;
        let pinned = self.pin_upserts;
        for entity in self.buffer.drain(..) {
            store::upsert_entity(&mut *tx, self.instance_id, self.generation, &entity, pinned)
                .await
                .map_err(|e| CtxError::Storage(e.to_string()))?;
            self.upserted += 1;
        }
        tx.commit().await.map_err(|e| CtxError::Storage(e.to_string()))?;
        Ok(())
    }
}

#[async_trait]
impl SyncCtx for PgSyncCtx {
    async fn upsert(&mut self, mut entity: EntityIn) -> Result<(), CtxError> {
        // Plugins may leave the search doc empty; the framework builds it from
        // the manifest's search-weight hints.
        if search::is_empty(&entity.search) {
            if let Some(kind) = self.manifest.kinds.iter().find(|k| k.id == entity.kind) {
                entity.search = search::doc_for(kind, &entity.fields);
            }
        }
        self.buffer.push(entity);
        if self.buffer.len() >= BATCH_SIZE {
            self.flush().await?;
        }
        Ok(())
    }

    async fn link(&mut self, from: &str, edge_kind: &str, to: &str) -> Result<(), CtxError> {
        self.flush().await?;
        let linked = store::link(&self.pool, self.instance_id, from, edge_kind, to)
            .await
            .map_err(|e| CtxError::Storage(e.to_string()))?;
        if !linked {
            return Err(CtxError::UnknownEntity(format!("{from} -> {to}")));
        }
        self.linked += 1;
        Ok(())
    }

    async fn checkpoint(&mut self, cursor: Value) -> Result<(), CtxError> {
        self.flush().await?;
        // A null cursor clears checkpoint state: full-reimport plugins call
        // this at the end of a completed pass so the next run counts as a
        // full sync (which is what enables the tombstone sweep).
        let stored = if cursor.is_null() { None } else { Some(&cursor) };
        sqlx::query("update tracker_instances set sync_cursor = $2 where id = $1")
            .bind(self.instance_id)
            .bind(stored)
            .execute(&self.pool)
            .await
            .map_err(|e| CtxError::Storage(e.to_string()))?;
        self.cursor = if cursor.is_null() { None } else { Some(cursor) };
        Ok(())
    }

    fn cursor(&self) -> Option<Value> {
        self.cursor.clone()
    }

    async fn http(&mut self, request: HttpRequest) -> Result<HttpResponse, CtxError> {
        self.http.request(request).await
    }

    fn log(&self, message: &str) {
        tracing::info!(instance = %self.instance_id, "{message}");
    }

    fn config(&self) -> Value {
        self.config.clone()
    }
}

/// Outcome of one sync run.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct SyncRun {
    pub id: Uuid,
    pub instance_id: Uuid,
    pub status: String,
    pub error: Option<String>,
    pub entities_upserted: i64,
    pub edges_linked: i64,
    pub entities_tombstoned: i64,
    pub started_at: chrono::DateTime<chrono::Utc>,
    pub finished_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Runs one sync for an instance: advances the generation, executes the
/// plugin, sweeps tombstones after full syncs, and records the run. Failed
/// runs keep everything committed up to the last checkpoint or batch flush.
pub async fn run_sync(
    pool: &PgPool,
    plugin: Arc<dyn Tracker>,
    instance_id: Uuid,
) -> Result<SyncRun, sqlx::Error> {
    let (cursor, generation, tombstone_after): (Option<Value>, i64, i32) = sqlx::query_as(
        r#"
        update tracker_instances
        set current_generation = current_generation + 1
        where id = $1
        returning sync_cursor, current_generation, tombstone_after_generations
        "#,
    )
    .bind(instance_id)
    .fetch_one(pool)
    .await?;
    let full_sync = cursor.is_none();

    let (run_id,): (Uuid,) =
        sqlx::query_as("insert into sync_runs (instance_id) values ($1) returning id")
            .bind(instance_id)
            .fetch_one(pool)
            .await?;

    let config = Registry::load_config(pool, instance_id)
        .await
        .map(|c| c)
        .unwrap_or(Value::Null);

    let mut ctx = PgSyncCtx {
        pool: pool.clone(),
        instance_id,
        generation,
        manifest: plugin.manifest(),
        config,
        cursor,
        http: RateLimitedClient::new(Duration::from_millis(250)),
        buffer: Vec::new(),
        pin_upserts: false,
        upserted: 0,
        linked: 0,
    };

    let result = plugin.sync(&mut ctx).await;
    let final_flush = if result.is_ok() { ctx.flush().await } else { Ok(()) };

    let mut tombstoned = 0u64;
    let (status, error) = match (result, final_flush) {
        (Ok(()), Ok(())) => {
            if full_sync {
                let minimum = generation - i64::from(tombstone_after) + 1;
                tombstoned = store::tombstone_stale(pool, instance_id, minimum).await?;
            }
            ("succeeded", None)
        }
        (Err(e), _) => ("failed", Some(e.to_string())),
        (_, Err(e)) => ("failed", Some(e.to_string())),
    };

    sqlx::query_as(
        r#"
        update sync_runs
        set finished_at = now(), status = $2, error = $3,
            entities_upserted = $4, edges_linked = $5, entities_tombstoned = $6
        where id = $1
        returning id, instance_id, status, error, entities_upserted, edges_linked,
                  entities_tombstoned, started_at, finished_at
        "#,
    )
    .bind(run_id)
    .bind(status)
    .bind(error)
    .bind(ctx.upserted)
    .bind(ctx.linked)
    .bind(tombstoned as i64)
    .fetch_one(pool)
    .await
}

/// Builds a ctx for on-demand operations: current generation (no bump), no
/// run record, optional pinning of upserts.
async fn on_demand_ctx(
    pool: &PgPool,
    plugin: &Arc<dyn Tracker>,
    instance_id: Uuid,
    pin_upserts: bool,
) -> Result<PgSyncCtx, sqlx::Error> {
    let (generation,): (i64,) =
        sqlx::query_as("select current_generation from tracker_instances where id = $1")
            .bind(instance_id)
            .fetch_one(pool)
            .await?;
    let config = Registry::load_config(pool, instance_id).await.unwrap_or(Value::Null);
    Ok(PgSyncCtx {
        pool: pool.clone(),
        instance_id,
        generation,
        manifest: plugin.manifest(),
        config,
        cursor: None,
        http: RateLimitedClient::new(Duration::from_millis(250)),
        buffer: Vec::new(),
        pin_upserts,
        upserted: 0,
        linked: 0,
    })
}

/// Runs a plugin's upstream lookup for an instance.
pub async fn run_lookup(
    pool: &PgPool,
    plugin: Arc<dyn Tracker>,
    instance_id: Uuid,
    query: &str,
) -> Result<Vec<lapidary_plugin_api::Candidate>, OnDemandError> {
    if !plugin.supports_lookup() {
        return Err(OnDemandError::Unsupported);
    }
    let mut ctx = on_demand_ctx(pool, &plugin, instance_id, false).await?;
    plugin.lookup(query, &mut ctx).await.map_err(|e| OnDemandError::Plugin(e.to_string()))
}

/// Imports one entity by candidate reference; upserts are pinned so sweeps
/// never remove them. Returns the imported root entity.
pub async fn run_import(
    pool: &PgPool,
    plugin: Arc<dyn Tracker>,
    instance_id: Uuid,
    reference: &str,
) -> Result<store::Entity, OnDemandError> {
    if !plugin.supports_lookup() {
        return Err(OnDemandError::Unsupported);
    }
    let mut ctx = on_demand_ctx(pool, &plugin, instance_id, true).await?;
    let external_id = plugin
        .import_one(reference, &mut ctx)
        .await
        .map_err(|e| OnDemandError::Plugin(e.to_string()))?;
    ctx.flush().await.map_err(|e| OnDemandError::Plugin(e.to_string()))?;
    store::get_by_external_id(pool, instance_id, &external_id, false)
        .await?
        .ok_or_else(|| OnDemandError::Plugin(format!("import produced no entity `{external_id}`")))
}

/// On-demand lookup/import failures.
#[derive(Debug, thiserror::Error)]
pub enum OnDemandError {
    #[error("plugin does not support lookup/import")]
    Unsupported,
    #[error("{0}")]
    Plugin(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Recent runs for an instance, newest first.
pub async fn list_runs(pool: &PgPool, instance_id: Uuid) -> Result<Vec<SyncRun>, sqlx::Error> {
    sqlx::query_as(
        r#"
        select id, instance_id, status, error, entities_upserted, edges_linked,
               entities_tombstoned, started_at, finished_at
        from sync_runs where instance_id = $1
        order by started_at desc limit 50
        "#,
    )
    .bind(instance_id)
    .fetch_all(pool)
    .await
}

/// Instances due for a scheduled sync: interval elapsed since the last run
/// started (or never run), and nothing currently running.
pub async fn due_instances(pool: &PgPool) -> Result<Vec<(Uuid, String)>, sqlx::Error> {
    sqlx::query_as(
        r#"
        select i.id, i.plugin_id
        from tracker_instances i
        where not exists (
            select 1 from sync_runs r
            where r.instance_id = i.id and r.status = 'running'
        )
        and coalesce(
            (select max(r.started_at) from sync_runs r where r.instance_id = i.id)
                + make_interval(secs => i.sync_interval_seconds),
            '-infinity'
        ) <= now()
        "#,
    )
    .fetch_all(pool)
    .await
}
