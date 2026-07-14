//! Steel host integration tests: manifest extraction, load validation,
//! sync execution over the real ctx, and error isolation.

use std::io::Write;
use std::sync::Arc;

use lapidary_core::{store, sync};
use lapidary_steel_host::{SteelHostError, SteelTracker};
use serde_json::json;
use sqlx::PgPool;

fn write_plugin(name: &str, source: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("lapidary-{}-{name}.scm", std::process::id()));
    let mut file = std::fs::File::create(&path).unwrap();
    file.write_all(source.as_bytes()).unwrap();
    path
}

const VALID_PLUGIN: &str = r#"
(define-tracker
  (hash 'id "scmtest"
        'name "Steel Test"
        'kinds (list (hash 'id "note"
                           'fields (list (hash 'id "title" 'type "text" 'search "high"))
                           'state (hash 'tags #true 'notes #true))))
  (lambda (ctx)
    (upsert! (hash 'kind "note"
                   'external_id "n:1"
                   'fields (hash 'title (hash-ref (config) 'greeting))))
    (checkpoint! (hash 'page 2))
    (log "steel sync done")))
"#;

#[test]
fn loads_manifest_from_define_tracker() {
    let path = write_plugin("valid", VALID_PLUGIN);
    let tracker = SteelTracker::load(&path).unwrap();
    let manifest = lapidary_plugin_api::Tracker::manifest(&tracker);
    assert_eq!(manifest.id, "scmtest");
    assert_eq!(manifest.kinds[0].fields[0].id, "title");
    assert!(manifest.kinds[0].state.tags);
}

#[test]
fn invalid_manifest_rejected_at_load() {
    let path = write_plugin(
        "badtype",
        r#"
(define-tracker
  (hash 'id "bad"
        'name "Bad"
        'kinds (list (hash 'id "thing"
                           'fields (list (hash 'id "x" 'type "sparkles"))))))
"#,
    );
    let Err(err) = SteelTracker::load(&path) else {
        panic!("expected load failure");
    };
    let SteelHostError::InvalidManifest(message) = err else {
        panic!("expected InvalidManifest, got {err}");
    };
    assert!(message.contains("sparkles") || message.contains("variant"), "{message}");
}

#[test]
fn missing_manifest_rejected_at_load() {
    let path = write_plugin("nomanifest", "(define x 1)");
    assert!(matches!(
        SteelTracker::load(&path),
        Err(SteelHostError::InvalidManifest(_))
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn steel_sync_runs_against_real_ctx(pool: PgPool) {
    let path = write_plugin("sync", VALID_PLUGIN);
    let tracker = Arc::new(SteelTracker::load(&path).unwrap());
    let inst = store::create_instance(&pool, "scmtest", "scm", &json!({})).await.unwrap();
    sqlx::query("update tracker_instances set config = $2 where id = $1")
        .bind(inst)
        .bind(json!({ "greeting": "hello from steel" }))
        .execute(&pool)
        .await
        .unwrap();

    let run = sync::run_sync(&pool, tracker, inst).await.unwrap();
    assert_eq!(run.status, "succeeded", "{:?}", run.error);
    assert_eq!(run.entities_upserted, 1);

    let entity = store::get_by_external_id(&pool, inst, "n:1", false).await.unwrap().unwrap();
    assert_eq!(entity.fields["title"], "hello from steel");
    // The framework built the search doc from the manifest's weight hints.
    let (matches,): (i64,) = sqlx::query_as(
        "select count(*) from entities where search @@ plainto_tsquery('english', 'steel')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(matches, 1);

    let (cursor,): (serde_json::Value,) =
        sqlx::query_as("select sync_cursor from tracker_instances where id = $1")
            .bind(inst)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(cursor, json!({ "page": 2 }));
}

#[sqlx::test(migrations = "../../migrations")]
async fn steel_error_isolated_and_partial_work_kept(pool: PgPool) {
    let path = write_plugin(
        "boom",
        r#"
(define-tracker
  (hash 'id "boom"
        'name "Boom"
        'kinds (list (hash 'id "thing" 'fields (list))))
  (lambda (ctx)
    (upsert! (hash 'kind "thing" 'external_id "t:1" 'fields (hash)))
    (checkpoint! (hash 'done 1))
    (error "kaboom")))
"#,
    );
    let tracker = Arc::new(SteelTracker::load(&path).unwrap());
    let inst = store::create_instance(&pool, "boom", "boom", &json!({})).await.unwrap();

    let run = sync::run_sync(&pool, tracker, inst).await.unwrap();
    assert_eq!(run.status, "failed");
    assert!(run.error.as_deref().unwrap_or_default().contains("kaboom"), "{:?}", run.error);
    // Checkpointed work survives the failure; the daemon is unaffected.
    assert!(store::get_by_external_id(&pool, inst, "t:1", false).await.unwrap().is_some());
}
