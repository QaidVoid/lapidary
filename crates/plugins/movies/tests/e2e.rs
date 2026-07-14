//! End-to-end test: sync against a canned local TMDB, then exercise import,
//! faceted browse, character search and hop, and progress tracking.

use std::sync::Arc;

use axum::routing::get;
use axum::{Json, Router};
use lapidary_core::registry::Registry;
use lapidary_core::{query, state, store, sync};
use lapidary_plugin_movies::MoviesPlugin;
use serde_json::json;
use sqlx::PgPool;

async fn fake_tmdb() -> String {
    let app = Router::new()
        .route(
            "/genre/movie/list",
            get(|| async { Json(json!({ "genres": [{"id": 878, "name": "Science Fiction"}] })) }),
        )
        .route(
            "/genre/tv/list",
            get(|| async { Json(json!({ "genres": [{"id": 18, "name": "Drama"}] })) }),
        )
        .route(
            "/movie/popular",
            get(|| async {
                Json(json!({ "results": [{
                    "id": 438631, "title": "Dune", "overview": "Desert planet politics",
                    "release_date": "2021-09-15", "genre_ids": [878], "poster_path": "/dune.jpg"
                }] }))
            }),
        )
        .route(
            "/tv/popular",
            get(|| async {
                Json(json!({ "results": [{
                    "id": 4815, "name": "Lost", "overview": "Plane crash island mysteries",
                    "first_air_date": "2004-09-22", "genre_ids": [18], "poster_path": "/lost.jpg"
                }] }))
            }),
        )
        .route(
            "/movie/438631/credits",
            get(|| async {
                Json(json!({ "cast": [{
                    "id": 1190668, "name": "Timothee Chalamet",
                    "character": "Paul Atreides", "credit_id": "cr-paul"
                }] }))
            }),
        )
        .route(
            "/tv/4815/aggregate_credits",
            get(|| async {
                Json(json!({ "cast": [{
                    "id": 24045, "name": "Michael Emerson",
                    "roles": [{ "character": "Ben Linus", "credit_id": "cr-ben" }]
                }] }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

async fn synced_instance(pool: &PgPool) -> (Registry, uuid::Uuid) {
    let base = fake_tmdb().await;
    let mut registry = Registry::new();
    registry.register(pool, Arc::new(MoviesPlugin)).await.unwrap();
    let inst = registry
        .create_instance(pool, "movies", "my-movies", &json!({
            "api_key": "test-key", "pages": 1, "base_url": base
        }))
        .await
        .unwrap();
    let plugin = registry.get("movies").unwrap().clone();
    let run = sync::run_sync(pool, plugin, inst).await.unwrap();
    assert_eq!(run.status, "succeeded", "{:?}", run.error);
    (registry, inst)
}

#[sqlx::test(migrations = "../../../migrations")]
async fn import_facets_hop_and_progress(pool: PgPool) {
    let (registry, inst) = synced_instance(&pool).await;
    let manifest = registry.get("movies").unwrap().manifest();
    let user = state::user_by_name(&pool, "default").await.unwrap().unwrap();

    // Import: movie, show, people, characters all present with fields.
    let dune = store::get_by_external_id(&pool, inst, "tmdb:movie:438631", false)
        .await
        .unwrap()
        .expect("movie imported");
    assert_eq!(dune.fields["year"], 2021);
    assert_eq!(dune.fields["genres"], json!(["Science Fiction"]));

    // Faceted browse on year and genres.
    let request = query::SearchRequest {
        instance_id: Some(inst),
        filters: vec![query::FieldFilter {
            field: "year".into(),
            op: query::FilterOp::Gte,
            value: json!(2000),
        }],
        facets: vec!["genres".into()],
        ..Default::default()
    };
    let response = query::search(&pool, Some(&manifest), user, &request).await.unwrap();
    assert_eq!(response.total, 2, "movie and show pass the year filter");
    assert!(response.facets["genres"].iter().any(|f| f.value == "Drama"));

    // Character search and hop: find Ben Linus, hop to show and actor.
    let request = query::SearchRequest {
        q: Some("ben linus".into()),
        ..Default::default()
    };
    let response = query::search(&pool, None, user, &request).await.unwrap();
    let ben = &response.items[0];
    assert_eq!(ben.kind, "character");
    let related = store::related(&pool, ben.id).await.unwrap();
    let show = related.iter().find(|r| r.edge_kind == "appears-in-show").expect("show edge");
    assert_eq!(show.fields["title"], "Lost");
    let actor = related.iter().find(|r| r.edge_kind == "played-by").expect("actor edge");
    assert_eq!(actor.fields["name"], "Michael Emerson");

    // Progress tracking on the show.
    let lost = store::get_by_external_id(&pool, inst, "tmdb:tv:4815", false)
        .await
        .unwrap()
        .unwrap();
    let config = manifest.kinds.iter().find(|k| k.id == "show").unwrap().state.clone();
    let input = state::StateInput {
        status: Some("watching".into()),
        progress: Some(json!({ "season": 2, "episode": 5 })),
        ..Default::default()
    };
    let row = state::set_state(&pool, &config, user, lost.id, &input).await.unwrap();
    assert_eq!(row.progress, Some(json!({ "season": 2, "episode": 5 })));
}

#[sqlx::test(migrations = "../../../migrations")]
async fn full_reimport_sweeps_and_preserves_state(pool: PgPool) {
    let (registry, inst) = synced_instance(&pool).await;
    let user = state::user_by_name(&pool, "default").await.unwrap().unwrap();
    let manifest = registry.get("movies").unwrap().manifest();

    // Track the movie, then plant a stale entity from a bygone generation.
    let dune = store::get_by_external_id(&pool, inst, "tmdb:movie:438631", false)
        .await
        .unwrap()
        .unwrap();
    let config = manifest.kinds.iter().find(|k| k.id == "movie").unwrap().state.clone();
    let input = state::StateInput { status: Some("completed".into()), ..Default::default() };
    state::set_state(&pool, &config, user, dune.id, &input).await.unwrap();

    sqlx::query("update tracker_instances set tombstone_after_generations = 1 where id = $1")
        .bind(inst)
        .execute(&pool)
        .await
        .unwrap();
    let stale = lapidary_plugin_api::EntityIn {
        kind: "movie".into(),
        external_id: "tmdb:movie:999".into(),
        fields: json!({ "title": "Gone" }),
        search: Default::default(),
    };
    store::upsert_entity(&pool, inst, 0, &stale, false).await.unwrap();

    // The cursor was cleared at end of pass, so this run is a full sync.
    let plugin = registry.get("movies").unwrap().clone();
    let run = sync::run_sync(&pool, plugin, inst).await.unwrap();
    assert_eq!(run.status, "succeeded", "{:?}", run.error);
    assert!(run.entities_tombstoned >= 1, "stale entity swept");

    assert!(
        store::get_by_external_id(&pool, inst, "tmdb:movie:999", false).await.unwrap().is_none()
    );
    let row = state::get_state(&pool, user, dune.id).await.unwrap().unwrap();
    assert_eq!(row.status.as_deref(), Some("completed"), "state survives reimport");
}
