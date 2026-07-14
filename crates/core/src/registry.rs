//! Plugin registry and tracker-instance management.
//!
//! Registration validates the manifest and materializes its index hints.
//! Instance creation validates config against the manifest's config schema and
//! diverts secret fields to their own table.

use std::collections::HashMap;
use std::sync::Arc;

use lapidary_plugin_api::Tracker;
use lapidary_plugin_api::manifest::{Manifest, ManifestError};
use serde_json::{Map, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{schema, store};

/// Registered plugins by id.
#[derive(Default)]
pub struct Registry {
    plugins: HashMap<String, Arc<dyn Tracker>>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates the plugin's manifest, materializes its indexes, and makes it
    /// available for instance creation.
    pub async fn register(
        &mut self,
        pool: &PgPool,
        plugin: Arc<dyn Tracker>,
    ) -> Result<(), RegistryError> {
        let manifest = plugin.manifest();
        manifest.validate()?;
        schema::materialize_indexes(pool, &manifest).await?;
        self.plugins.insert(manifest.id.clone(), plugin);
        Ok(())
    }

    pub fn get(&self, plugin_id: &str) -> Option<&Arc<dyn Tracker>> {
        self.plugins.get(plugin_id)
    }

    pub fn manifests(&self) -> Vec<Manifest> {
        self.plugins.values().map(|p| p.manifest()).collect()
    }

    /// Creates (or reconfigures) a named instance of a registered plugin.
    /// Config is validated against the manifest's config schema; secret fields
    /// are stored separately and never appear in `tracker_instances.config`.
    pub async fn create_instance(
        &self,
        pool: &PgPool,
        plugin_id: &str,
        name: &str,
        config: &Value,
    ) -> Result<Uuid, RegistryError> {
        let plugin = self
            .plugins
            .get(plugin_id)
            .ok_or_else(|| RegistryError::UnknownPlugin(plugin_id.to_string()))?;
        let manifest = plugin.manifest();

        // Secrets already stored for this instance name satisfy required
        // secret fields, so reconfiguration never has to re-enter them.
        let stored_secrets: Option<(Value,)> = sqlx::query_as(
            r#"
            select s.secrets from instance_secrets s
            join tracker_instances i on i.id = s.instance_id
            where i.name = $1
            "#,
        )
        .bind(name)
        .fetch_optional(pool)
        .await?;
        let stored_secrets = stored_secrets.map(|(v,)| v).unwrap_or(Value::Null);

        let given = config.as_object().cloned().unwrap_or_default();
        let mut public = Map::new();
        let mut secrets = Map::new();
        for field in &manifest.config {
            match given.get(&field.id) {
                Some(value) => {
                    let bucket = if field.secret { &mut secrets } else { &mut public };
                    bucket.insert(field.id.clone(), value.clone());
                }
                None if field.required => {
                    let covered = field.secret && !stored_secrets[&field.id].is_null();
                    if !covered {
                        return Err(RegistryError::MissingConfig(field.id.clone()));
                    }
                }
                None => {}
            }
        }
        if let Some(unknown) = given.keys().find(|k| !manifest.config.iter().any(|f| &f.id == *k)) {
            return Err(RegistryError::UnknownConfig(unknown.clone()));
        }

        let id = store::create_instance(pool, plugin_id, name, &Value::Object(public)).await?;
        sqlx::query(
            r#"
            insert into instance_secrets (instance_id, secrets) values ($1, $2)
            on conflict (instance_id) do update
                set secrets = instance_secrets.secrets || excluded.secrets
            "#,
        )
        .bind(id)
        .bind(Value::Object(secrets))
        .execute(pool)
        .await?;
        Ok(id)
    }

    /// Loads an instance's full config (public plus secrets) for sync use.
    pub async fn load_config(pool: &PgPool, instance_id: Uuid) -> Result<Value, RegistryError> {
        let (config,): (Value,) = sqlx::query_as(
            r#"
            select i.config || coalesce(s.secrets, '{}'::jsonb)
            from tracker_instances i
            left join instance_secrets s on s.instance_id = i.id
            where i.id = $1
            "#,
        )
        .bind(instance_id)
        .fetch_one(pool)
        .await?;
        Ok(config)
    }
}

/// Registration and instance-management failures.
#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("invalid manifest: {0}")]
    Manifest(#[from] ManifestError),
    #[error("schema error: {0}")]
    Schema(#[from] schema::SchemaError),
    #[error("unknown plugin `{0}`")]
    UnknownPlugin(String),
    #[error("missing required config field `{0}`")]
    MissingConfig(String),
    #[error("unknown config field `{0}`")]
    UnknownConfig(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}
