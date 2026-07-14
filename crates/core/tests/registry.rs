//! Registry integration tests: registration, config validation, secret split.

use std::sync::Arc;

use async_trait::async_trait;
use lapidary_core::registry::{Registry, RegistryError};
use lapidary_plugin_api::manifest::*;
use lapidary_plugin_api::sync::{SyncCtx, SyncError};
use lapidary_plugin_api::Tracker;
use serde_json::{json, Value};
use sqlx::PgPool;

struct FakePlugin;

#[async_trait]
impl Tracker for FakePlugin {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "fake".into(),
            name: "Fake".into(),
            attribution: None,
            views: vec![],
            kinds: vec![Kind { id: "thing".into(), fields: vec![], state: StateConfig::default(), primary: true }],
            relations: vec![],
            config: vec![
                ConfigField {
                    id: "token".into(),
                    field_type: FieldType::Text,
                    secret: true,
                    required: true,
                },
                ConfigField {
                    id: "repos".into(),
                    field_type: FieldType::TextList,
                    secret: false,
                    required: false,
                },
            ],
        }
    }

    async fn sync(&self, _ctx: &mut dyn SyncCtx) -> Result<(), SyncError> {
        Ok(())
    }
}

async fn registry(pool: &PgPool) -> Registry {
    let mut registry = Registry::new();
    registry.register(pool, Arc::new(FakePlugin)).await.unwrap();
    registry
}

#[sqlx::test(migrations = "../../migrations")]
async fn missing_required_config_rejected(pool: PgPool) {
    let registry = registry(&pool).await;
    let err = registry
        .create_instance(&pool, "fake", "mine", &json!({}))
        .await
        .unwrap_err();
    assert!(matches!(err, RegistryError::MissingConfig(f) if f == "token"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn unknown_config_field_rejected(pool: PgPool) {
    let registry = registry(&pool).await;
    let err = registry
        .create_instance(&pool, "fake", "mine", &json!({ "token": "t", "wat": 1 }))
        .await
        .unwrap_err();
    assert!(matches!(err, RegistryError::UnknownConfig(f) if f == "wat"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn secrets_split_from_public_config(pool: PgPool) {
    let registry = registry(&pool).await;
    let id = registry
        .create_instance(&pool, "fake", "mine", &json!({ "token": "hush", "repos": ["a/b"] }))
        .await
        .unwrap();

    let (public,): (Value,) =
        sqlx::query_as("select config from tracker_instances where id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(public.get("token").is_none(), "secret must not be in public config");
    assert_eq!(public["repos"], json!(["a/b"]));

    let full = Registry::load_config(&pool, id).await.unwrap();
    assert_eq!(full["token"], "hush", "sync-time config merges secrets back in");
    assert_eq!(full["repos"], json!(["a/b"]));
}

#[sqlx::test(migrations = "../../migrations")]
async fn reconfiguration_preserves_omitted_secrets(pool: PgPool) {
    let registry = registry(&pool).await;
    let id = registry
        .create_instance(&pool, "fake", "mine", &json!({ "token": "hush", "repos": ["a/b"] }))
        .await
        .unwrap();

    // Reconfigure public config only; the required secret is already stored.
    let same = registry
        .create_instance(&pool, "fake", "mine", &json!({ "repos": ["a/b", "c/d"] }))
        .await
        .unwrap();
    assert_eq!(same, id);

    let full = Registry::load_config(&pool, id).await.unwrap();
    assert_eq!(full["token"], "hush", "omitted secret survives reconfiguration");
    assert_eq!(full["repos"], json!(["a/b", "c/d"]));
}
