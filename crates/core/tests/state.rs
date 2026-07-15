//! Tracking-state integration tests.

use lapidary_core::state::{self, StateError, StateInput};
use lapidary_core::store::{self, DeleteError};
use lapidary_plugin_api::manifest::{CustomStateField, CustomStateType, ProgressKind, StateConfig};
use lapidary_plugin_api::{EntityIn, SearchDoc};
use serde_json::{json, Map};
use sqlx::PgPool;
use uuid::Uuid;

fn viewing_config() -> StateConfig {
    StateConfig {
        status: vec!["plan-to-watch".into(), "watching".into(), "completed".into()],
        rating: Some((1, 10)),
        progress: ProgressKind::SeasonEpisode,
        notes: true,
        tags: true,
        custom: vec![
            CustomStateField {
                id: "rewatch_count".into(),
                field_type: CustomStateType::Number,
                values: vec![],
            },
            CustomStateField {
                id: "watched_where".into(),
                field_type: CustomStateType::Enum,
                values: vec!["cinema".into(), "home".into()],
            },
        ],
    }
}

async fn setup(pool: &PgPool) -> (Uuid, Uuid) {
    let inst = store::create_instance(pool, "movies", "test", &json!({})).await.unwrap();
    let entity = EntityIn {
        kind: "show".into(),
        external_id: "tmdb:4815".into(),
        fields: json!({ "title": "Lost" }),
        search: SearchDoc::default(),
    };
    let entity_id = store::upsert_entity(pool, inst, 1, &entity, false).await.unwrap();
    let user = state::user_by_name(pool, "default").await.unwrap().unwrap();
    (entity_id, user)
}

fn custom(fields: serde_json::Value) -> Map<String, serde_json::Value> {
    fields.as_object().cloned().unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn primitive_validation(pool: PgPool) {
    let (entity, user) = setup(&pool).await;
    let config = viewing_config();

    let bad_status = StateInput { status: Some("binging".into()), ..Default::default() };
    assert!(matches!(
        state::set_state(&pool, &config, user, entity, &bad_status).await,
        Err(StateError::InvalidStatus(_))
    ));

    let bad_rating = StateInput { rating: Some(11.0), ..Default::default() };
    assert!(matches!(
        state::set_state(&pool, &config, user, entity, &bad_rating).await,
        Err(StateError::RatingOutOfRange { .. })
    ));

    let disabled = StateConfig::default();
    let any_status = StateInput { status: Some("watching".into()), ..Default::default() };
    assert!(matches!(
        state::set_state(&pool, &disabled, user, entity, &any_status).await,
        Err(StateError::NotEnabled("status"))
    ));

    let bad_shape = StateInput { progress: Some(json!(42)), ..Default::default() };
    assert!(matches!(
        state::set_state(&pool, &config, user, entity, &bad_shape).await,
        Err(StateError::InvalidProgress { .. })
    ));

    let ok = StateInput {
        status: Some("watching".into()),
        rating: Some(8.0),
        progress: Some(json!({ "season": 2, "episode": 5 })),
        ..Default::default()
    };
    let row = state::set_state(&pool, &config, user, entity, &ok).await.unwrap();
    assert_eq!(row.status.as_deref(), Some("watching"));
    assert_eq!(row.progress, Some(json!({ "season": 2, "episode": 5 })));
}

#[sqlx::test(migrations = "../../migrations")]
async fn custom_fields_scalars_only(pool: PgPool) {
    let (entity, user) = setup(&pool).await;
    let config = viewing_config();

    let unknown = StateInput { custom: custom(json!({ "wat": 1 })), ..Default::default() };
    assert!(matches!(
        state::set_state(&pool, &config, user, entity, &unknown).await,
        Err(StateError::UnknownCustomField(_))
    ));

    let wrong_type =
        StateInput { custom: custom(json!({ "rewatch_count": "three" })), ..Default::default() };
    assert!(matches!(
        state::set_state(&pool, &config, user, entity, &wrong_type).await,
        Err(StateError::InvalidCustomValue { .. })
    ));

    let nested =
        StateInput { custom: custom(json!({ "rewatch_count": [1, 2] })), ..Default::default() };
    assert!(matches!(
        state::set_state(&pool, &config, user, entity, &nested).await,
        Err(StateError::InvalidCustomValue { .. })
    ));

    let bad_enum =
        StateInput { custom: custom(json!({ "watched_where": "plane" })), ..Default::default() };
    assert!(matches!(
        state::set_state(&pool, &config, user, entity, &bad_enum).await,
        Err(StateError::InvalidCustomValue { .. })
    ));

    let ok = StateInput {
        custom: custom(json!({ "rewatch_count": 3, "watched_where": "cinema" })),
        ..Default::default()
    };
    let row = state::set_state(&pool, &config, user, entity, &ok).await.unwrap();
    assert_eq!(row.custom["rewatch_count"], 3);

    // Merging: updating one key keeps the other; null clears.
    let merge = StateInput {
        custom: custom(json!({ "watched_where": serde_json::Value::Null })),
        ..Default::default()
    };
    let row = state::set_state(&pool, &config, user, entity, &merge).await.unwrap();
    assert_eq!(row.custom["rewatch_count"], 3);
    assert!(row.custom.get("watched_where").is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn state_survives_reimport_and_tombstone(pool: PgPool) {
    let (entity, user) = setup(&pool).await;
    let config = viewing_config();

    let input = StateInput { status: Some("completed".into()), ..Default::default() };
    state::set_state(&pool, &config, user, entity, &input).await.unwrap();
    state::add_tag(&pool, &config, user, entity, "favorite").await.unwrap();

    // Re-import the same entity (fresh fields, later generation).
    let inst = store::list_instances(&pool).await.unwrap()[0].id;
    let reimported = EntityIn {
        kind: "show".into(),
        external_id: "tmdb:4815".into(),
        fields: json!({ "title": "Lost (2004)" }),
        search: SearchDoc::default(),
    };
    let same_id = store::upsert_entity(&pool, inst, 9, &reimported, false).await.unwrap();
    assert_eq!(same_id, entity);

    let row = state::get_state(&pool, user, entity).await.unwrap().unwrap();
    assert_eq!(row.status.as_deref(), Some("completed"));
    assert_eq!(state::tags(&pool, user, entity).await.unwrap(), vec!["favorite"]);

    // Tombstoning does not disturb state either.
    store::tombstone_stale(&pool, inst, 99).await.unwrap();
    let row = state::get_state(&pool, user, entity).await.unwrap().unwrap();
    assert_eq!(row.status.as_deref(), Some("completed"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn hard_delete_guarded_by_state(pool: PgPool) {
    let (entity, user) = setup(&pool).await;
    let config = viewing_config();

    let input = StateInput { status: Some("watching".into()), ..Default::default() };
    state::set_state(&pool, &config, user, entity, &input).await.unwrap();

    assert!(matches!(
        store::hard_delete_entity(&pool, entity).await,
        Err(DeleteError::Referenced)
    ));

    // Without state, deletion goes through.
    let inst = store::list_instances(&pool).await.unwrap()[0].id;
    let loose = EntityIn {
        kind: "show".into(),
        external_id: "tmdb:9999".into(),
        fields: json!({}),
        search: SearchDoc::default(),
    };
    let loose_id = store::upsert_entity(&pool, inst, 1, &loose, false).await.unwrap();
    assert!(store::hard_delete_entity(&pool, loose_id).await.unwrap());
}

#[sqlx::test(migrations = "../../migrations")]
async fn stats_count_statuses_and_kinds(pool: PgPool) {
    let (entity, user) = setup(&pool).await;
    let config = viewing_config();
    let input = StateInput { status: Some("watching".into()), ..Default::default() };
    state::set_state(&pool, &config, user, entity, &input).await.unwrap();

    let stats = state::stats(&pool, user).await.unwrap();
    assert_eq!(stats.len(), 1);
    assert_eq!(stats[0].statuses.get("watching"), Some(&1));
    assert_eq!(stats[0].kinds.get("show"), Some(&1));
}
