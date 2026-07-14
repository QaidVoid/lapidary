//! Materializes manifest index hints as Postgres generated columns.
//!
//! Fields marked `facet` or `sort` get a generated column extracted from the
//! entity jsonb document plus a btree index; text-list facets get a GIN index
//! on the jsonb array instead. Column names are prefixed with the plugin id,
//! so plugins cannot collide. All DDL is idempotent (IF NOT EXISTS).

use lapidary_plugin_api::manifest::{FieldType, Manifest};
use sqlx::PgPool;

/// Ensures generated columns and indexes exist for every facet/sort field in
/// the manifest. Safe to run on every plugin registration.
pub async fn materialize_indexes(pool: &PgPool, manifest: &Manifest) -> Result<(), SchemaError> {
    for kind in &manifest.kinds {
        for field in &kind.fields {
            if !(field.facet || field.sort) {
                continue;
            }
            let column = column_name(&manifest.id, &field.id)?;
            match field.field_type {
                FieldType::TextList => {
                    // Array facets: GIN index on the jsonb array, no column.
                    let index = format!("entities_{column}_gin_idx");
                    sqlx::query(&format!(
                        "create index if not exists {index} on entities \
                         using gin ((fields -> '{field}'))",
                        field = field.id
                    ))
                    .execute(pool)
                    .await?;
                }
                other => {
                    // Dates stay ISO-8601 text: the text cast is immutable and
                    // sorts correctly, unlike text-to-timestamptz.
                    let sql_type = match other {
                        FieldType::Number => "numeric",
                        FieldType::Bool => "boolean",
                        FieldType::Text | FieldType::Date | FieldType::Image => "text",
                        FieldType::TextList => unreachable!(),
                    };
                    let cast = if sql_type == "text" {
                        String::new()
                    } else {
                        format!("::{sql_type}")
                    };
                    sqlx::query(&format!(
                        "alter table entities add column if not exists {column} {sql_type} \
                         generated always as ((fields ->> '{field}'){cast}) stored",
                        field = field.id
                    ))
                    .execute(pool)
                    .await?;
                    sqlx::query(&format!(
                        "create index if not exists entities_{column}_idx on entities ({column})"
                    ))
                    .execute(pool)
                    .await?;
                }
            }
        }
    }
    Ok(())
}

/// Builds the prefixed column name, rejecting anything that is not a safe SQL
/// identifier since these values are interpolated into DDL.
pub fn column_name(plugin_id: &str, field_id: &str) -> Result<String, SchemaError> {
    for part in [plugin_id, field_id] {
        if part.is_empty()
            || !part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        {
            return Err(SchemaError::UnsafeIdentifier(part.to_string()));
        }
    }
    Ok(format!(
        "{}_{}",
        plugin_id.replace('-', "_"),
        field_id.replace('-', "_")
    ))
}

/// Schema materialization failures.
#[derive(Debug, thiserror::Error)]
pub enum SchemaError {
    #[error("identifier `{0}` is not a safe lowercase identifier")]
    UnsafeIdentifier(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}
