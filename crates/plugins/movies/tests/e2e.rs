//! End-to-end tests against a canned local TMDB: list sync, faceted browse,
//! character hop, progress, configurable lists, lookup, and on-demand import.

use std::sync::Arc;

use axum::routing::get;
use axum::{Json, Router};
use lapidary_core::registry::Registry;
use lapidary_core::{query, state, store, sync};
use lapidary_plugin_movies::MoviesPlugin;
use serde_json::{json, Value};
use sqlx::PgPool;

fn dune_item() -> Value {
    json!({
        "id": 438631, "title": "Dune", "overview": "Desert planet politics",
        "release_date": "2021-09-15", "genre_ids": [878], "poster_path": "/dune.jpg"
    })
}

async fn fake_tmdb() -> String {
    let empty = || async { Json(json!({ "results": [] })) };
    let app = Router::new()
        .route(
            "/genre/movie/list",
            get(|| async { Json(json!({ "genres": [{"id": 878, "name": "Science Fiction"}] })) }),
        )
        .route(
            "/genre/tv/list",
            get(|| async { Json(json!({ "genres": [{"id": 18, "name": "Drama"}] })) }),
        )
        .route("/movie/popular", get(|| async { Json(json!({ "results": [dune_item()] })) }))
        .route(
            "/movie/top_rated",
            get(|| async {
                Json(json!({ "results": [{
                    "id": 278, "title": "The Shawshank Redemption", "overview": "Hope in prison",
                    "release_date": "1994-09-23", "genre_ids": [], "poster_path": "/shawshank.jpg"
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
        .route("/tv/top_rated", get(empty))
        .route(
            "/movie/438631",
            get(|| async {
                Json(json!({
                    "id": 438631, "title": "Dune", "overview": "Desert planet politics",
                    "release_date": "2021-09-15", "poster_path": "/dune.jpg",
                    "backdrop_path": "/dune-back.jpg", "original_language": "en",
                    "genres": [{ "id": 878, "name": "Science Fiction" }],
                    "vote_average": 7.812, "runtime": 155
                }))
            }),
        )
        .route(
            "/tv/4815",
            get(|| async {
                Json(json!({
                    "id": 4815, "name": "Lost", "overview": "Plane crash island mysteries",
                    "first_air_date": "2004-09-22", "poster_path": "/lost.jpg",
                    "backdrop_path": "/lost-back.jpg", "original_language": "en",
                    "genres": [{ "id": 18, "name": "Drama" }],
                    "vote_average": 8.0, "number_of_seasons": 2, "number_of_episodes": 8
                }))
            }),
        )
        .route(
            "/tv/4815/season/1",
            get(|| async {
                Json(json!({ "episodes": [
                    { "id": 900001, "name": "Pilot, Part 1", "episode_number": 1,
                      "air_date": "2004-09-22", "overview": "The crash.",
                      "still_path": "/lost-s1e1.jpg" },
                    { "id": 900002, "name": "Pilot, Part 2", "episode_number": 2,
                      "air_date": "2004-09-29", "overview": "More crash.",
                      "still_path": "" }
                ] }))
            }),
        )
        .route(
            "/tv/4815/season/2",
            get(|| async {
                Json(json!({ "episodes": [
                    { "id": 900003, "name": "Man of Science, Man of Faith",
                      "episode_number": 1, "air_date": "2005-09-21",
                      "overview": "The hatch.", "still_path": "" }
                ] }))
            }),
        )
        .route(
            "/movie/278",
            get(|| async {
                Json(json!({
                    "id": 278, "title": "The Shawshank Redemption", "overview": "Hope in prison",
                    "release_date": "1994-09-23", "poster_path": "/shawshank.jpg",
                    "genres": [], "vote_average": 8.7, "runtime": 142,
                    "original_language": "en"
                }))
            }),
        )
        .route(
            "/movie/438631/credits",
            get(|| async {
                Json(json!({ "cast": [{
                    "id": 1190668, "name": "Timothee Chalamet",
                    "character": "Paul Atreides", "credit_id": "cr-paul",
                    "profile_path": "/timothee.jpg"
                }] }))
            }),
        )
        .route(
            "/movie/438631/videos",
            get(|| async {
                Json(json!({ "results": [
                    { "site": "Vimeo", "type": "Trailer", "key": "nope" },
                    { "site": "YouTube", "type": "Trailer", "key": "n9xhJrPXop4" }
                ] }))
            }),
        )
        .route(
            "/tv/4815/aggregate_credits",
            get(|| async {
                Json(json!({ "cast": [{
                    "id": 24045, "name": "Michael Emerson",
                    "roles": [{ "character": "Ben Linus", "credit_id": "cr-ben" }],
                    "profile_path": "/emerson.jpg"
                }] }))
            }),
        )
        .route("/tv/4815/videos", get(empty))
        .route("/movie/278/credits", get(|| async { Json(json!({ "cast": [] })) }))
        .route("/movie/278/videos", get(empty))
        .route(
            "/search/multi",
            get(|| async {
                Json(json!({ "results": [
                    { "media_type": "person", "id": 1, "name": "Keanu Reeves" },
                    { "media_type": "movie", "id": 603, "title": "The Matrix",
                      "release_date": "1999-03-30" }
                ] }))
            }),
        )
        .route(
            "/movie/603",
            get(|| async {
                Json(json!({
                    "id": 603, "title": "The Matrix", "overview": "Simulated reality rebellion",
                    "release_date": "1999-03-30",
                    "genres": [{ "id": 878, "name": "Science Fiction" }],
                    "poster_path": "/matrix.jpg"
                }))
            }),
        )
        .route(
            "/movie/603/credits",
            get(|| async {
                Json(json!({ "cast": [{
                    "id": 6384, "name": "Keanu Reeves",
                    "character": "Neo", "credit_id": "cr-neo", "profile_path": "/keanu.jpg"
                }] }))
            }),
        )
        .route(
            "/movie/603/videos",
            get(|| async {
                Json(json!({ "results": [
                    { "site": "YouTube", "type": "Trailer", "key": "vKQi3bBA1y8" }
                ] }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn titles(response: &query::SearchResponse) -> Vec<&str> {
    response.items.iter().map(|h| h.fields["title"].as_str().unwrap()).collect()
}

async fn instance_with(pool: &PgPool, config: Value) -> (Registry, uuid::Uuid) {
    let mut registry = Registry::new();
    registry.register(pool, Arc::new(MoviesPlugin)).await.unwrap();
    let inst = registry.create_instance(pool, "movies", "my-movies", &config).await.unwrap();
    (registry, inst)
}

async fn synced_instance(pool: &PgPool) -> (Registry, uuid::Uuid) {
    let base = fake_tmdb().await;
    let (registry, inst) = instance_with(pool, json!({
        "api_key": "test-key", "pages": 1, "base_url": base
    }))
    .await;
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
    assert_eq!(dune.fields["poster"], "https://image.tmdb.org/t/p/w342/dune.jpg");
    assert_eq!(dune.fields["backdrop"], "https://image.tmdb.org/t/p/w780/dune-back.jpg");
    assert_eq!(dune.fields["trailer"], "https://www.youtube.com/watch?v=n9xhJrPXop4");
    assert_eq!(dune.fields["rating"], 7.8, "community rating rounded to one decimal");
    assert_eq!(dune.fields["runtime"], 155);

    let lost_extent = store::get_by_external_id(&pool, inst, "tmdb:tv:4815", false)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(lost_extent.fields["seasons"], 2, "shows carry their extent");
    assert_eq!(lost_extent.fields["episodes"], 8);

    // Episodes imported per season, linked part-of the show, trackable.
    let pilot = store::get_by_external_id(&pool, inst, "tmdb:episode:900001", false)
        .await
        .unwrap()
        .expect("episode imported");
    assert_eq!(pilot.fields["season"], 1);
    assert_eq!(pilot.fields["episode"], 1);
    assert_eq!(pilot.fields["title"], "Pilot, Part 1");
    let related = store::related(&pool, pilot.id).await.unwrap();
    assert!(related.iter().any(|r| r.edge_kind == "part-of" && r.fields["title"] == "Lost"));

    let episode_config = manifest.kinds.iter().find(|k| k.id == "episode").unwrap().state.clone();
    let watched = state::StateInput { status: Some("watched".into()), ..Default::default() };
    state::set_state(&pool, &episode_config, user, pilot.id, &watched).await.unwrap();
    assert_eq!(
        state::get_state(&pool, user, pilot.id).await.unwrap().unwrap().status.as_deref(),
        Some("watched")
    );
    // Clearing with the empty-string sentinel un-watches it.
    let cleared = state::StateInput { status: Some(String::new()), ..Default::default() };
    state::set_state(&pool, &episode_config, user, pilot.id, &cleared).await.unwrap();
    assert_eq!(state::get_state(&pool, user, pilot.id).await.unwrap().unwrap().status, None);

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

    // Browsing primary kinds only: cast and characters stay out.
    let primary: Vec<String> =
        manifest.kinds.iter().filter(|k| k.primary).map(|k| k.id.clone()).collect();
    assert_eq!(primary, vec!["movie", "show"]);
    let request = query::SearchRequest {
        instance_id: Some(inst),
        kinds: primary,
        ..Default::default()
    };
    let response = query::search(&pool, Some(&manifest), user, &request).await.unwrap();
    assert_eq!(response.total, 2);
    assert!(response.items.iter().all(|h| h.kind == "movie" || h.kind == "show"));

    // Relation filter: titles by actor crosses title-character-person.
    let emerson = store::get_by_external_id(&pool, inst, "tmdb:person:24045", false)
        .await
        .unwrap()
        .unwrap();
    let request = query::SearchRequest {
        instance_id: Some(inst),
        kinds: vec!["movie".into(), "show".into()],
        related_to: Some(emerson.id),
        ..Default::default()
    };
    let response = query::search(&pool, Some(&manifest), user, &request).await.unwrap();
    assert_eq!(titles(&response), vec!["Lost"], "two-hop actor filter finds only his show");

    // Character search and hop: find Ben Linus, hop to show and actor.
    let request = query::SearchRequest { q: Some("ben linus".into()), ..Default::default() };
    let response = query::search(&pool, None, user, &request).await.unwrap();
    let ben = &response.items[0];
    assert_eq!(ben.kind, "character");
    let related = store::related(&pool, ben.id).await.unwrap();
    let show = related.iter().find(|r| r.edge_kind == "appears-in-show").expect("show edge");
    assert_eq!(show.fields["title"], "Lost");
    let actor = related.iter().find(|r| r.edge_kind == "played-by").expect("actor edge");
    assert_eq!(actor.fields["name"], "Michael Emerson");
    assert_eq!(actor.fields["photo"], "https://image.tmdb.org/t/p/w342/emerson.jpg");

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

#[sqlx::test(migrations = "../../../migrations")]
async fn configurable_lists(pool: PgPool) {
    let base = fake_tmdb().await;
    let (registry, inst) = instance_with(&pool, json!({
        "api_key": "test-key", "pages": 1, "base_url": base,
        "lists": ["popular", "top_rated"]
    }))
    .await;
    let plugin = registry.get("movies").unwrap().clone();
    let run = sync::run_sync(&pool, plugin, inst).await.unwrap();
    assert_eq!(run.status, "succeeded", "{:?}", run.error);
    assert!(
        store::get_by_external_id(&pool, inst, "tmdb:movie:278", false).await.unwrap().is_some(),
        "top_rated title imported alongside popular"
    );

    // Unknown list fails the run with a clear error.
    let (registry, inst) = instance_with(&pool, json!({
        "api_key": "test-key", "base_url": fake_tmdb().await, "lists": ["hidden-gems"]
    }))
    .await;
    let plugin = registry.get("movies").unwrap().clone();
    let run = sync::run_sync(&pool, plugin, inst).await.unwrap();
    assert_eq!(run.status, "failed");
    assert!(run.error.unwrap().contains("hidden-gems"));
}

#[sqlx::test(migrations = "../../../migrations")]
async fn lookup_and_on_demand_import(pool: PgPool) {
    let (registry, inst) = synced_instance(&pool).await;
    let plugin = registry.get("movies").unwrap().clone();

    // Lookup filters out non-title results.
    let candidates = sync::run_lookup(&pool, plugin.clone(), inst, "matrix").await.unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].reference, "movie:603");
    assert_eq!(candidates[0].subtitle.as_deref(), Some("1999"));

    // Import brings the title, its cast, edges, poster, and trailer.
    let imported = sync::run_import(&pool, plugin.clone(), inst, "movie:603").await.unwrap();
    assert_eq!(imported.fields["title"], "The Matrix");
    assert_eq!(imported.fields["genres"], json!(["Science Fiction"]));
    assert_eq!(imported.fields["trailer"], "https://www.youtube.com/watch?v=vKQi3bBA1y8");
    let related = store::related(&pool, imported.id).await.unwrap();
    let neo = related.iter().find(|r| r.kind == "character").expect("character imported");
    assert_eq!(neo.fields["name"], "Neo");
    assert_eq!(
        neo.fields["photo"], "https://image.tmdb.org/t/p/w342/keanu.jpg",
        "characters wear their actor's face"
    );

    // A subsequent full list sync (which never lists The Matrix) must not
    // sweep the pinned import, even with the tightest tombstone policy.
    sqlx::query("update tracker_instances set tombstone_after_generations = 1 where id = $1")
        .bind(inst)
        .execute(&pool)
        .await
        .unwrap();
    let run = sync::run_sync(&pool, plugin, inst).await.unwrap();
    assert_eq!(run.status, "succeeded", "{:?}", run.error);
    assert!(
        store::get_by_external_id(&pool, inst, "tmdb:movie:603", false).await.unwrap().is_some(),
        "pinned import survives the sweep"
    );
}
