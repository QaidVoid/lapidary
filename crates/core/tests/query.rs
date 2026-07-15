//! Query engine integration tests.

use lapidary_core::{query, schema, search, state, store};
use lapidary_plugin_api::manifest::*;
use lapidary_plugin_api::EntityIn;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

fn movies_manifest() -> Manifest {
    Manifest {
        id: "movies".into(),
        name: "Movies".into(),
        attribution: None,
        views: vec![],
        kinds: vec![Kind {
            id: "movie".into(),
            fields: vec![
                Field {
                    id: "title".into(),
                    field_type: FieldType::Text,
                    facet: false,
                    sort: false,
                    search: SearchWeight::High,
                },
                Field {
                    id: "synopsis".into(),
                    field_type: FieldType::Text,
                    facet: false,
                    sort: false,
                    search: SearchWeight::Low,
                },
                Field {
                    id: "year".into(),
                    field_type: FieldType::Number,
                    facet: true,
                    sort: true,
                    search: SearchWeight::None,
                },
                Field {
                    id: "genres".into(),
                    field_type: FieldType::TextList,
                    facet: true,
                    sort: false,
                    search: SearchWeight::None,
                },
            ],
            state: StateConfig {
                status: vec!["watching".into(), "completed".into()],
                tags: true,
                ..Default::default()
            },
            primary: true,
        }],
        relations: vec![],
        config: vec![],
    }
}

async fn movie(pool: &PgPool, inst: Uuid, manifest: &Manifest, ext: &str, fields: Value) -> Uuid {
    let kind = &manifest.kinds[0];
    let entity = EntityIn {
        kind: "movie".into(),
        external_id: ext.into(),
        search: search::doc_for(kind, &fields),
        fields,
    };
    store::upsert_entity(pool, inst, 1, &entity, false).await.unwrap()
}

async fn setup(pool: &PgPool) -> (Uuid, Manifest, Uuid) {
    let manifest = movies_manifest();
    schema::materialize_indexes(pool, &manifest).await.unwrap();
    let inst = store::create_instance(pool, "movies", "test", &json!({})).await.unwrap();
    let user = state::user_by_name(pool, "default").await.unwrap().unwrap();

    movie(pool, inst, &manifest, "m:1", json!({
        "title": "Dune", "synopsis": "Desert planet politics", "year": 2021,
        "genres": ["sci-fi", "drama"]
    })).await;
    movie(pool, inst, &manifest, "m:2", json!({
        "title": "Arrival", "synopsis": "Linguist meets dune-free aliens with a dune mention twice dune",
        "year": 2016, "genres": ["sci-fi"]
    })).await;
    movie(pool, inst, &manifest, "m:3", json!({
        "title": "Paddington", "synopsis": "A bear in London", "year": 2014,
        "genres": ["family"]
    })).await;

    (inst, manifest, user)
}

fn titles(response: &query::SearchResponse) -> Vec<&str> {
    response.items.iter().map(|h| h.fields["title"].as_str().unwrap()).collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn title_match_outranks_synopsis_match(pool: PgPool) {
    let (_, _, user) = setup(&pool).await;
    let request = query::SearchRequest { q: Some("dune".into()), ..Default::default() };
    let response = query::search(&pool, None, user, &request).await.unwrap();
    assert_eq!(titles(&response), vec!["Dune", "Arrival"], "title weight beats repeated synopsis hits");
}

#[sqlx::test(migrations = "../../migrations")]
async fn combined_filter_sort_facets(pool: PgPool) {
    let (inst, manifest, user) = setup(&pool).await;
    let request = query::SearchRequest {
        instance_id: Some(inst),
        kind: Some("movie".into()),
        filters: vec![
            query::FieldFilter {
                field: "year".into(),
                op: query::FilterOp::Gte,
                value: json!(2015),
            },
            query::FieldFilter {
                field: "genres".into(),
                op: query::FilterOp::Contains,
                value: json!("sci-fi"),
            },
        ],
        sort: Some(query::Sort { field: "year".into(), desc: true }),
        facets: vec!["genres".into(), "year".into()],
        ..Default::default()
    };
    let response = query::search(&pool, Some(&manifest), user, &request).await.unwrap();
    assert_eq!(titles(&response), vec!["Dune", "Arrival"]);
    assert_eq!(response.total, 2);

    let genre_counts = &response.facets["genres"];
    assert_eq!(genre_counts[0].value, "sci-fi");
    assert_eq!(genre_counts[0].count, 2);
    assert!(genre_counts.iter().any(|f| f.value == "drama" && f.count == 1));
    assert!(
        !genre_counts.iter().any(|f| f.value == "family"),
        "facet counts respect the active filters"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn stopword_titles_are_searchable(pool: PgPool) {
    let (inst, manifest, user) = setup(&pool).await;
    movie(&pool, inst, &manifest, "m:4", json!({
        "title": "From", "synopsis": "A nightmarish town traps all who enter",
        "year": 2022, "genres": ["mystery"]
    })).await;

    // "from" is an english stopword; the simple-config index must catch it.
    let request = query::SearchRequest { q: Some("from".into()), ..Default::default() };
    let response = query::search(&pool, None, user, &request).await.unwrap();
    assert_eq!(titles(&response), vec!["From"]);

    // Stemmed matching still works alongside.
    let request = query::SearchRequest { q: Some("nightmarish towns".into()), ..Default::default() };
    let response = query::search(&pool, None, user, &request).await.unwrap();
    assert_eq!(titles(&response), vec!["From"]);

    // Prefixes match: type-ahead behavior.
    let request = query::SearchRequest { q: Some("fro".into()), ..Default::default() };
    let response = query::search(&pool, None, user, &request).await.unwrap();
    assert_eq!(titles(&response), vec!["From"]);

    let request = query::SearchRequest { q: Some("padding".into()), ..Default::default() };
    let response = query::search(&pool, None, user, &request).await.unwrap();
    assert_eq!(titles(&response), vec!["Paddington"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn complex_filters(pool: PgPool) {
    let (inst, manifest, user) = setup(&pool).await;

    // ne excludes.
    let request = query::SearchRequest {
        instance_id: Some(inst),
        filters: vec![query::FieldFilter {
            field: "year".into(),
            op: query::FilterOp::Ne,
            value: json!(2021),
        }],
        ..Default::default()
    };
    let response = query::search(&pool, Some(&manifest), user, &request).await.unwrap();
    assert!(!titles(&response).contains(&"Dune"));
    assert_eq!(response.total, 2);

    // AND range plus OR-group of genres.
    let request = query::SearchRequest {
        instance_id: Some(inst),
        filters: vec![query::FieldFilter {
            field: "year".into(),
            op: query::FilterOp::Gt,
            value: json!(2015),
        }],
        any_filters: vec![
            query::FieldFilter {
                field: "genres".into(),
                op: query::FilterOp::Contains,
                value: json!("drama"),
            },
            query::FieldFilter {
                field: "genres".into(),
                op: query::FilterOp::Contains,
                value: json!("family"),
            },
        ],
        ..Default::default()
    };
    let response = query::search(&pool, Some(&manifest), user, &request).await.unwrap();
    assert_eq!(titles(&response), vec!["Dune"], "only Dune is post-2015 drama-or-family");
}

#[sqlx::test(migrations = "../../migrations")]
async fn in_operator_and_facet_sibling_visibility(pool: PgPool) {
    let (inst, manifest, user) = setup(&pool).await;

    // in over a text list: OR within the field.
    let request = query::SearchRequest {
        instance_id: Some(inst),
        filters: vec![query::FieldFilter {
            field: "genres".into(),
            op: query::FilterOp::In,
            value: json!(["drama", "family"]),
        }],
        ..Default::default()
    };
    let response = query::search(&pool, Some(&manifest), user, &request).await.unwrap();
    let mut got = titles(&response);
    got.sort();
    assert_eq!(got, vec!["Dune", "Paddington"]);

    // in over a scalar.
    let request = query::SearchRequest {
        instance_id: Some(inst),
        filters: vec![query::FieldFilter {
            field: "year".into(),
            op: query::FilterOp::In,
            value: json!([2016, 2014]),
        }],
        ..Default::default()
    };
    let response = query::search(&pool, Some(&manifest), user, &request).await.unwrap();
    let mut got = titles(&response);
    got.sort();
    assert_eq!(got, vec!["Arrival", "Paddington"]);

    // Facet counts for a field ignore that field's own filter.
    let request = query::SearchRequest {
        instance_id: Some(inst),
        filters: vec![query::FieldFilter {
            field: "genres".into(),
            op: query::FilterOp::In,
            value: json!(["sci-fi"]),
        }],
        facets: vec!["genres".into()],
        ..Default::default()
    };
    let response = query::search(&pool, Some(&manifest), user, &request).await.unwrap();
    assert_eq!(response.total, 2, "results honor the genre filter");
    let genre_values: Vec<&str> =
        response.facets["genres"].iter().map(|f| f.value.as_str()).collect();
    assert!(genre_values.contains(&"family"), "siblings stay visible: {genre_values:?}");
    assert!(genre_values.contains(&"drama"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn filters_without_scope_rejected(pool: PgPool) {
    let (_, _, user) = setup(&pool).await;
    let request = query::SearchRequest {
        filters: vec![query::FieldFilter {
            field: "year".into(),
            op: query::FilterOp::Gte,
            value: json!(2015),
        }],
        ..Default::default()
    };
    assert!(matches!(
        query::search(&pool, None, user, &request).await,
        Err(query::QueryError::ScopeRequired)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn cross_tracker_state_query(pool: PgPool) {
    let (inst, manifest, user) = setup(&pool).await;
    // A second tracker with its own watched entity.
    let other = store::create_instance(&pool, "other", "other", &json!({})).await.unwrap();
    let show = EntityIn {
        kind: "show".into(),
        external_id: "s:1".into(),
        fields: json!({ "title": "Severance" }),
        search: Default::default(),
    };
    let show_id = store::upsert_entity(&pool, other, 1, &show, false).await.unwrap();

    let config = manifest.kinds[0].state.clone();
    let dune = store::get_by_external_id(&pool, inst, "m:1", false).await.unwrap().unwrap();
    let input = state::StateInput { status: Some("watching".into()), ..Default::default() };
    state::set_state(&pool, &config, user, dune.id, &input).await.unwrap();
    state::set_state(&pool, &config, user, show_id, &input).await.unwrap();
    state::add_tag(&pool, &config, user, dune.id, "favorite").await.unwrap();

    // Everything watching, across trackers.
    let request = query::SearchRequest {
        state: query::StateFilter { status: Some("watching".into()), ..Default::default() },
        ..Default::default()
    };
    let response = query::search(&pool, None, user, &request).await.unwrap();
    let mut got = titles(&response);
    got.sort();
    assert_eq!(got, vec!["Dune", "Severance"]);
    assert!(
        response.items.iter().all(|h| h.status.as_deref() == Some("watching")),
        "state-aware hits carry the user's status"
    );

    // State rides along on plain, unfiltered browses too.
    let request = query::SearchRequest { q: Some("dune".into()), ..Default::default() };
    let response = query::search(&pool, None, user, &request).await.unwrap();
    let dune_hit = response.items.iter().find(|h| h.fields["title"] == "Dune").unwrap();
    assert_eq!(dune_hit.status.as_deref(), Some("watching"));
    let arrival = response.items.iter().find(|h| h.fields["title"] == "Arrival").unwrap();
    assert_eq!(arrival.status, None, "untracked hits carry no status");

    // Narrowed by tag.
    let request = query::SearchRequest {
        state: query::StateFilter {
            status: Some("watching".into()),
            tags: vec!["favorite".into()],
            ..Default::default()
        },
        ..Default::default()
    };
    let response = query::search(&pool, None, user, &request).await.unwrap();
    assert_eq!(titles(&response), vec!["Dune"]);
}
