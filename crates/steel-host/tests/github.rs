//! End-to-end tests for the Steel GitHub tracker: incremental cursor sync,
//! upstream-owned lifecycle vs user state, and the tombstone flow. Also the
//! contract parity proof: the plugin runs through the same run_sync path as
//! Rust plugins and exercises the full ctx surface from scheme.

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use lapidary_core::registry::Registry;
use lapidary_core::{state, store, sync};
use lapidary_steel_host::SteelTracker;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

type Prs = Arc<Mutex<Vec<Value>>>;

fn pr(number: i64, title: &str, state: &str, merged_at: Option<&str>, updated_at: &str) -> Value {
    json!({
        "number": number,
        "title": title,
        "body": format!("body of {title}"),
        "state": state,
        "merged_at": merged_at,
        "user": { "login": "qaidvoid" },
        "updated_at": updated_at,
        "html_url": format!("https://github.com/qaidvoid/lapidary/pull/{number}"),
    })
}

async fn fake_github(prs: Prs) -> String {
    async fn pulls(State(prs): State<Prs>) -> Json<Value> {
        let mut items = prs.lock().unwrap().clone();
        // GitHub returns updated-descending.
        items.sort_by(|a, b| b["updated_at"].as_str().cmp(&a["updated_at"].as_str()));
        Json(Value::Array(items))
    }
    let app = Router::new()
        .route("/repos/qaidvoid/lapidary/pulls", get(pulls))
        .with_state(prs);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn plugin_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/github.scm")
}

async fn setup(pool: &PgPool, prs: Prs) -> (Registry, Uuid) {
    let base = fake_github(prs).await;
    let tracker = Arc::new(SteelTracker::load(&plugin_path()).unwrap());
    let mut registry = Registry::new();
    registry.register(pool, tracker).await.unwrap();
    let inst = registry
        .create_instance(pool, "github", "my-github", &json!({
            "token": "gh-secret",
            "repos": ["qaidvoid/lapidary"],
            "base_url": base,
        }))
        .await
        .unwrap();
    (registry, inst)
}

async fn run(pool: &PgPool, registry: &Registry, inst: Uuid) -> sync::SyncRun {
    let plugin = registry.get("github").unwrap().clone();
    let run = sync::run_sync(pool, plugin, inst).await.unwrap();
    assert_eq!(run.status, "succeeded", "{:?}", run.error);
    run
}

#[sqlx::test(migrations = "../../migrations")]
async fn incremental_sync_and_upstream_lifecycle(pool: PgPool) {
    let prs: Prs = Arc::new(Mutex::new(vec![
        pr(1, "Add steel host", "open", None, "2026-01-02T00:00:00Z"),
        pr(2, "Fix typo", "open", None, "2026-01-01T00:00:00Z"),
    ]));
    let (registry, inst) = setup(&pool, prs.clone()).await;

    let first = run(&pool, &registry, inst).await;
    assert_eq!(first.entities_upserted, 3, "repo plus two PRs");
    assert_eq!(first.edges_linked, 2);

    let pr1 = store::get_by_external_id(&pool, inst, "gh:qaidvoid/lapidary:pr:1", false)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pr1.fields["state"], "open");
    let related = store::related(&pool, pr1.id).await.unwrap();
    assert_eq!(related[0].edge_kind, "belongs-to");
    assert_eq!(related[0].fields["name"], "qaidvoid/lapidary");

    // Cursor advanced to the newest updated_at.
    let (cursor,): (Value,) =
        sqlx::query_as("select sync_cursor from tracker_instances where id = $1")
            .bind(inst)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(cursor, json!({ "since": "2026-01-02T00:00:00Z" }));

    // The user tags PR 1 and sets custom priority state.
    let user = state::user_by_name(&pool, "default").await.unwrap().unwrap();
    let manifest = registry.get("github").unwrap().manifest();
    let config = manifest.kinds.iter().find(|k| k.id == "pr").unwrap().state.clone();
    state::add_tag(&pool, &config, user, pr1.id, "needs-my-review").await.unwrap();
    let mut custom = serde_json::Map::new();
    custom.insert("priority".into(), json!("now"));
    let input = state::StateInput { custom, ..Default::default() };
    state::set_state(&pool, &config, user, pr1.id, &input).await.unwrap();

    // Upstream merges PR 1; PR 2 is untouched.
    prs.lock().unwrap()[0] = pr(1, "Add steel host", "closed", Some("2026-01-03T00:00:00Z"), "2026-01-03T00:00:00Z");

    let second = run(&pool, &registry, inst).await;
    assert_eq!(
        second.entities_upserted, 2,
        "incremental: repo plus the one changed PR, untouched PR not re-fetched"
    );

    let pr1 = store::get_entity(&pool, pr1.id).await.unwrap().unwrap();
    assert_eq!(pr1.fields["state"], "merged", "lifecycle is catalog data");
    assert_eq!(
        state::tags(&pool, user, pr1.id).await.unwrap(),
        vec!["needs-my-review"],
        "user state untouched by sync"
    );
    let row = state::get_state(&pool, user, pr1.id).await.unwrap().unwrap();
    assert_eq!(row.custom["priority"], "now");
}

#[sqlx::test(migrations = "../../migrations")]
async fn deleted_pr_tombstoned_on_full_sync(pool: PgPool) {
    let prs: Prs = Arc::new(Mutex::new(vec![
        pr(1, "Keeper", "open", None, "2026-01-02T00:00:00Z"),
        pr(2, "Doomed", "open", None, "2026-01-01T00:00:00Z"),
    ]));
    let (registry, inst) = setup(&pool, prs.clone()).await;
    run(&pool, &registry, inst).await;

    // PR 2 is force-deleted upstream; an admin full resync (cleared cursor)
    // with a one-generation tombstone policy sweeps it.
    prs.lock().unwrap().retain(|p| p["number"] != 2);
    sqlx::query(
        "update tracker_instances set sync_cursor = null, tombstone_after_generations = 1 \
         where id = $1",
    )
    .bind(inst)
    .execute(&pool)
    .await
    .unwrap();

    let sweep = run(&pool, &registry, inst).await;
    assert!(sweep.entities_tombstoned >= 1);
    assert!(
        store::get_by_external_id(&pool, inst, "gh:qaidvoid/lapidary:pr:2", false)
            .await
            .unwrap()
            .is_none(),
        "deleted PR excluded from default queries"
    );
    assert!(
        store::get_by_external_id(&pool, inst, "gh:qaidvoid/lapidary:pr:1", false)
            .await
            .unwrap()
            .is_some()
    );
}
