//! Sync engine integration tests.

use std::sync::Arc;

use async_trait::async_trait;
use lapidary_core::{store, sync};
use lapidary_plugin_api::manifest::{Kind, Manifest, StateConfig};
use lapidary_plugin_api::sync::{EntityIn, HttpRequest, SyncCtx, SyncError};
use lapidary_plugin_api::Tracker;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

fn entity(external_id: &str) -> EntityIn {
    EntityIn {
        kind: "thing".into(),
        external_id: external_id.into(),
        fields: json!({}),
        search: Default::default(),
    }
}

fn manifest() -> Manifest {
    Manifest {
        id: "scripted".into(),
        name: "Scripted".into(),
        attribution: None,
        views: vec![],
        kinds: vec![Kind { id: "thing".into(), fields: vec![], state: StateConfig::default(), primary: true }],
        relations: vec![],
        config: vec![],
    }
}

async fn instance(pool: &PgPool) -> Uuid {
    store::create_instance(pool, "scripted", "test", &json!({})).await.unwrap()
}

async fn set_tombstone_after(pool: &PgPool, inst: Uuid, generations: i32) {
    sqlx::query("update tracker_instances set tombstone_after_generations = $2 where id = $1")
        .bind(inst)
        .bind(generations)
        .execute(pool)
        .await
        .unwrap();
}

/// Upserts each named entity, then optionally checkpoints.
struct Upserts {
    ids: Vec<&'static str>,
    checkpoint: Option<Value>,
}

#[async_trait]
impl Tracker for Upserts {
    fn manifest(&self) -> Manifest {
        manifest()
    }
    async fn sync(&self, ctx: &mut dyn SyncCtx) -> Result<(), SyncError> {
        for id in &self.ids {
            ctx.upsert(entity(id)).await?;
        }
        if let Some(cursor) = &self.checkpoint {
            ctx.checkpoint(cursor.clone()).await?;
        }
        Ok(())
    }
}

/// Upserts `a`, checkpoints, upserts `b`, then fails.
struct FailsAfterCheckpoint;

#[async_trait]
impl Tracker for FailsAfterCheckpoint {
    fn manifest(&self) -> Manifest {
        manifest()
    }
    async fn sync(&self, ctx: &mut dyn SyncCtx) -> Result<(), SyncError> {
        ctx.upsert(entity("a")).await?;
        ctx.checkpoint(json!({ "page": 1 })).await?;
        ctx.upsert(entity("b")).await?;
        Err(SyncError("boom".into()))
    }
}

/// Asserts the provided cursor matches, does nothing else.
struct AssertCursorIs(Value);

#[async_trait]
impl Tracker for AssertCursorIs {
    fn manifest(&self) -> Manifest {
        manifest()
    }
    async fn sync(&self, ctx: &mut dyn SyncCtx) -> Result<(), SyncError> {
        assert_eq!(ctx.cursor(), Some(self.0.clone()));
        Ok(())
    }
}

/// Fetches a URL through ctx.http and asserts on the response.
struct HttpProbe(String);

#[async_trait]
impl Tracker for HttpProbe {
    fn manifest(&self) -> Manifest {
        manifest()
    }
    async fn sync(&self, ctx: &mut dyn SyncCtx) -> Result<(), SyncError> {
        let response = ctx
            .http(HttpRequest {
                method: "GET".into(),
                url: self.0.clone(),
                headers: vec![],
                body: None,
            })
            .await?;
        assert_eq!(response.status, 200);
        assert_eq!(response.body, "hello");
        Ok(())
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn failed_run_keeps_checkpointed_work_only(pool: PgPool) {
    let inst = instance(&pool).await;

    let run = sync::run_sync(&pool, Arc::new(FailsAfterCheckpoint), inst).await.unwrap();
    assert_eq!(run.status, "failed");
    assert_eq!(run.error.as_deref(), Some("boom"));

    assert!(
        store::get_by_external_id(&pool, inst, "a", false).await.unwrap().is_some(),
        "work before the checkpoint is committed"
    );
    assert!(
        store::get_by_external_id(&pool, inst, "b", false).await.unwrap().is_none(),
        "unflushed buffer after the checkpoint is discarded"
    );

    // The next run resumes from the persisted cursor.
    let run = sync::run_sync(&pool, Arc::new(AssertCursorIs(json!({ "page": 1 }))), inst)
        .await
        .unwrap();
    assert_eq!(run.status, "succeeded", "{:?}", run.error);
}

#[sqlx::test(migrations = "../../migrations")]
async fn full_sync_sweeps_stale_entities(pool: PgPool) {
    let inst = instance(&pool).await;
    set_tombstone_after(&pool, inst, 1).await;

    let first = Upserts { ids: vec!["old", "kept"], checkpoint: None };
    sync::run_sync(&pool, Arc::new(first), inst).await.unwrap();

    // Second full sync (no cursor was ever set) only sees "kept".
    let second = Upserts { ids: vec!["kept"], checkpoint: None };
    let run = sync::run_sync(&pool, Arc::new(second), inst).await.unwrap();
    assert_eq!(run.entities_tombstoned, 1);
    assert!(store::get_by_external_id(&pool, inst, "old", false).await.unwrap().is_none());
    assert!(store::get_by_external_id(&pool, inst, "kept", false).await.unwrap().is_some());
}

#[sqlx::test(migrations = "../../migrations")]
async fn incremental_sync_never_sweeps(pool: PgPool) {
    let inst = instance(&pool).await;
    set_tombstone_after(&pool, inst, 1).await;

    let first = Upserts { ids: vec!["quiet-pr"], checkpoint: Some(json!({ "since": "t0" })) };
    sync::run_sync(&pool, Arc::new(first), inst).await.unwrap();

    // Incremental run touches nothing; the untouched entity must survive.
    let second = Upserts { ids: vec![], checkpoint: Some(json!({ "since": "t1" })) };
    let run = sync::run_sync(&pool, Arc::new(second), inst).await.unwrap();
    assert_eq!(run.entities_tombstoned, 0);
    assert!(store::get_by_external_id(&pool, inst, "quiet-pr", false).await.unwrap().is_some());
}

#[sqlx::test(migrations = "../../migrations")]
async fn ctx_http_round_trips(pool: PgPool) {
    // One-shot local HTTP server.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut buf = [0u8; 1024];
        let _ = socket.read(&mut buf).await;
        socket
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello")
            .await
            .unwrap();
    });

    let inst = instance(&pool).await;
    let plugin = HttpProbe(format!("http://{addr}/"));
    let run = sync::run_sync(&pool, Arc::new(plugin), inst).await.unwrap();
    assert_eq!(run.status, "succeeded", "{:?}", run.error);
}

/// Supports on-demand import of a single fixed entity.
struct WithImport;

#[async_trait]
impl Tracker for WithImport {
    fn manifest(&self) -> Manifest {
        manifest()
    }
    async fn sync(&self, ctx: &mut dyn SyncCtx) -> Result<(), SyncError> {
        ctx.upsert(entity("listed")).await?;
        Ok(())
    }
    fn supports_lookup(&self) -> bool {
        true
    }
    async fn lookup(
        &self,
        query: &str,
        _ctx: &mut dyn SyncCtx,
    ) -> Result<Vec<lapidary_plugin_api::Candidate>, SyncError> {
        Ok(vec![lapidary_plugin_api::Candidate {
            reference: format!("ref:{query}"),
            kind: "thing".into(),
            title: query.to_owned(),
            subtitle: None,
        }])
    }
    async fn import_one(
        &self,
        reference: &str,
        ctx: &mut dyn SyncCtx,
    ) -> Result<String, SyncError> {
        let external_id = reference.replace("ref:", "imported:");
        ctx.upsert(entity(&external_id)).await?;
        Ok(external_id)
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn on_demand_import_pinned_and_sweep_exempt(pool: PgPool) {
    let inst = instance(&pool).await;
    set_tombstone_after(&pool, inst, 1).await;
    let plugin: Arc<dyn Tracker> = Arc::new(WithImport);

    let candidates = sync::run_lookup(&pool, plugin.clone(), inst, "obscure").await.unwrap();
    assert_eq!(candidates[0].reference, "ref:obscure");

    let imported = sync::run_import(&pool, plugin.clone(), inst, "ref:obscure").await.unwrap();
    assert_eq!(imported.external_id, "imported:obscure");

    // A full list sync that never sees the import must not sweep it.
    let run = sync::run_sync(&pool, plugin.clone(), inst).await.unwrap();
    assert_eq!(run.status, "succeeded");
    assert_eq!(run.entities_tombstoned, 0, "pinned import exempt from sweep");
    assert!(
        store::get_by_external_id(&pool, inst, "imported:obscure", false)
            .await
            .unwrap()
            .is_some()
    );

    // Unsupported plugins are rejected cleanly.
    let plain: Arc<dyn Tracker> = Arc::new(Upserts { ids: vec![], checkpoint: None });
    assert!(matches!(
        sync::run_lookup(&pool, plain, inst, "x").await,
        Err(sync::OnDemandError::Unsupported)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn scheduler_due_tracking(pool: PgPool) {
    let inst = instance(&pool).await;
    let due = sync::due_instances(&pool).await.unwrap();
    assert!(due.iter().any(|(id, _)| *id == inst), "never-run instance is due");

    let noop = Upserts { ids: vec![], checkpoint: None };
    sync::run_sync(&pool, Arc::new(noop), inst).await.unwrap();

    let due = sync::due_instances(&pool).await.unwrap();
    assert!(!due.iter().any(|(id, _)| *id == inst), "freshly synced instance is not due");
}
