//! Integration tests for entity/edge storage against a real Postgres.

use lapidary_core::{schema, store};
use lapidary_plugin_api::manifest::{Field, FieldType, Kind, Manifest, SearchWeight, StateConfig};
use lapidary_plugin_api::{EntityIn, SearchDoc};
use serde_json::json;
use sqlx::PgPool;

fn new_entity(kind: &str, external_id: &str, title: &str) -> EntityIn {
    EntityIn {
        kind: kind.into(),
        external_id: external_id.into(),
        fields: json!({ "title": title }),
        search: SearchDoc {
            high: title.into(),
            ..Default::default()
        },
    }
}

async fn instance(pool: &PgPool) -> uuid::Uuid {
    store::create_instance(pool, "test-plugin", "test", &json!({}))
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn upsert_is_idempotent_by_identity(pool: PgPool) {
    let inst = instance(&pool).await;
    let a = store::upsert_entity(&pool, inst, 1, &new_entity("show", "x:1", "Lost"), false).await.unwrap();
    let b = store::upsert_entity(&pool, inst, 2, &new_entity("show", "x:1", "Lost (2004)"), false)
        .await
        .unwrap();
    assert_eq!(a, b, "same identity must update in place");

    let rows = store::list_by_kind(&pool, inst, "show").await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].fields["title"], "Lost (2004)");
}

#[sqlx::test(migrations = "../../migrations")]
async fn edges_link_and_query_by_kind(pool: PgPool) {
    let inst = instance(&pool).await;
    let show = store::upsert_entity(&pool, inst, 1, &new_entity("show", "x:1", "Lost"), false).await.unwrap();
    store::upsert_entity(&pool, inst, 1, &new_entity("character", "x:c1", "Ben Linus"), false)
        .await
        .unwrap();

    let linked = store::link(&pool, inst, "x:c1", "appears-in", "x:1").await.unwrap();
    assert!(linked);
    // Idempotent relink still reports success.
    assert!(store::link(&pool, inst, "x:c1", "appears-in", "x:1").await.unwrap());
    // Missing endpoint links nothing.
    assert!(!store::link(&pool, inst, "x:nope", "appears-in", "x:1").await.unwrap());

    let related = store::related(&pool, show).await.unwrap();
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].edge_kind, "appears-in");
    assert!(!related[0].outgoing, "character points at show");
    assert_eq!(related[0].external_id, "x:c1");
}

#[sqlx::test(migrations = "../../migrations")]
async fn generated_columns_materialize_and_filter(pool: PgPool) {
    let manifest = Manifest {
        id: "movies".into(),
        name: "Movies".into(),
        attribution: None,
        views: vec![],
        kinds: vec![Kind {
            id: "movie".into(),
            fields: vec![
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
            state: StateConfig::default(),
            primary: true,
        }],
        relations: vec![],
        config: vec![],
    };
    schema::materialize_indexes(&pool, &manifest).await.unwrap();
    // Idempotent re-run.
    schema::materialize_indexes(&pool, &manifest).await.unwrap();

    let inst = instance(&pool).await;
    let mut entity = new_entity("movie", "x:1", "Dune");
    entity.fields = json!({ "title": "Dune", "year": 2021, "genres": ["sci-fi"] });
    store::upsert_entity(&pool, inst, 1, &entity, false).await.unwrap();

    let (count,): (i64,) =
        sqlx::query_as("select count(*) from entities where movies_year >= 2020")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn tombstoned_entities_hidden_and_revived(pool: PgPool) {
    let inst = instance(&pool).await;
    store::upsert_entity(&pool, inst, 1, &new_entity("show", "x:1", "Lost"), false).await.unwrap();
    store::upsert_entity(&pool, inst, 2, &new_entity("show", "x:2", "Severance"), false)
        .await
        .unwrap();

    // x:1 last seen in generation 1; sweeping at minimum 2 tombstones it.
    let swept = store::tombstone_stale(&pool, inst, 2).await.unwrap();
    assert_eq!(swept, 1);

    assert!(
        store::get_by_external_id(&pool, inst, "x:1", false).await.unwrap().is_none(),
        "tombstoned entity excluded by default"
    );
    assert!(
        store::get_by_external_id(&pool, inst, "x:1", true).await.unwrap().is_some(),
        "tombstoned entity visible when included"
    );
    assert_eq!(store::list_by_kind(&pool, inst, "show").await.unwrap().len(), 1);

    // Re-import revives the tombstone.
    store::upsert_entity(&pool, inst, 3, &new_entity("show", "x:1", "Lost"), false).await.unwrap();
    assert!(
        store::get_by_external_id(&pool, inst, "x:1", false).await.unwrap().is_some(),
        "re-upsert clears tombstone"
    );
}
