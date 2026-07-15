//! Tracking state: the six shared primitives plus custom scalar fields,
//! validated against the entity kind's manifest state config.
//!
//! State is keyed by (user, entity) and lives apart from catalog data; nothing
//! in the sync engine can reach these tables.

use chrono::{DateTime, Utc};
use lapidary_plugin_api::manifest::{CustomStateType, ProgressKind, StateConfig};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::PgPool;
use uuid::Uuid;

/// A state write. Omitted fields are left unchanged; explicit nulls clear.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StateInput {
    pub status: Option<String>,
    pub rating: Option<f64>,
    pub progress: Option<Value>,
    pub notes: Option<String>,
    #[serde(default)]
    pub custom: Map<String, Value>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// A stored state row.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct EntityState {
    pub user_id: Uuid,
    pub entity_id: Uuid,
    pub status: Option<String>,
    pub rating: Option<f64>,
    pub progress: Option<Value>,
    pub notes: Option<String>,
    pub custom: Value,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

/// Validates `input` against the kind's state config.
pub fn validate(config: &StateConfig, input: &StateInput) -> Result<(), StateError> {
    if let Some(status) = &input.status {
        // Empty string is the "clear status" sentinel.
        if !status.is_empty() {
            if config.status.is_empty() {
                return Err(StateError::NotEnabled("status"));
            }
            if !config.status.contains(status) {
                return Err(StateError::InvalidStatus(status.clone()));
            }
        }
    }
    if let Some(rating) = input.rating {
        let Some((min, max)) = config.rating else {
            return Err(StateError::NotEnabled("rating"));
        };
        if rating < f64::from(min) || rating > f64::from(max) {
            return Err(StateError::RatingOutOfRange { rating, min, max });
        }
    }
    if let Some(progress) = &input.progress {
        match config.progress {
            ProgressKind::None => return Err(StateError::NotEnabled("progress")),
            ProgressKind::Number => {
                if !progress.is_number() {
                    return Err(StateError::InvalidProgress { expected: "a number" });
                }
            }
            ProgressKind::SeasonEpisode => {
                let ok = progress.as_object().is_some_and(|o| {
                    o.len() == 2
                        && o.get("season").is_some_and(Value::is_number)
                        && o.get("episode").is_some_and(Value::is_number)
                });
                if !ok {
                    return Err(StateError::InvalidProgress {
                        expected: "an object with numeric season and episode",
                    });
                }
            }
        }
    }
    if input.notes.is_some() && !config.notes {
        return Err(StateError::NotEnabled("notes"));
    }
    for (key, value) in &input.custom {
        let Some(field) = config.custom.iter().find(|f| &f.id == key) else {
            return Err(StateError::UnknownCustomField(key.clone()));
        };
        if value.is_null() {
            continue;
        }
        let ok = match field.field_type {
            CustomStateType::Number => value.is_number(),
            CustomStateType::Bool => value.is_boolean(),
            CustomStateType::Date | CustomStateType::Text => value.is_string(),
            CustomStateType::Enum => value
                .as_str()
                .is_some_and(|v| field.values.iter().any(|allowed| allowed == v)),
        };
        if !ok {
            return Err(StateError::InvalidCustomValue { field: key.clone(), value: value.clone() });
        }
    }
    Ok(())
}

/// Validates and upserts a user's state on an entity. Provided fields are
/// written; omitted primitives keep their current values; custom fields merge
/// per key (null clears a key).
pub async fn set_state(
    pool: &PgPool,
    config: &StateConfig,
    user_id: Uuid,
    entity_id: Uuid,
    input: &StateInput,
) -> Result<EntityState, StateError> {
    validate(config, input)?;
    let row = sqlx::query_as(
        r#"
        insert into entity_state
            (user_id, entity_id, status, rating, progress, notes, custom, started_at, finished_at)
        values ($1, $2, $3, $4, $5, $6, coalesce($7, '{}'::jsonb), $8, $9)
        on conflict (user_id, entity_id) do update set
            status = case when $3 = '' then null
                          else coalesce($3, entity_state.status) end,
            rating = coalesce($4, entity_state.rating),
            progress = coalesce($5, entity_state.progress),
            notes = coalesce($6, entity_state.notes),
            custom = jsonb_strip_nulls(entity_state.custom || coalesce($7, '{}'::jsonb)),
            started_at = coalesce($8, entity_state.started_at),
            finished_at = coalesce($9, entity_state.finished_at),
            updated_at = now()
        returning user_id, entity_id, status, rating::float8 as rating, progress, notes,
                  custom, started_at, finished_at, updated_at
        "#,
    )
    .bind(user_id)
    .bind(entity_id)
    .bind(&input.status)
    .bind(input.rating)
    .bind(&input.progress)
    .bind(&input.notes)
    .bind(Value::Object(input.custom.clone()))
    .bind(input.started_at)
    .bind(input.finished_at)
    .fetch_one(pool)
    .await?;
    Ok(row)
}

/// Fetches a user's state on an entity, tombstoned or not.
pub async fn get_state(
    pool: &PgPool,
    user_id: Uuid,
    entity_id: Uuid,
) -> Result<Option<EntityState>, sqlx::Error> {
    sqlx::query_as(
        r#"
        select user_id, entity_id, status, rating::float8 as rating, progress, notes,
               custom, started_at, finished_at, updated_at
        from entity_state where user_id = $1 and entity_id = $2
        "#,
    )
    .bind(user_id)
    .bind(entity_id)
    .fetch_optional(pool)
    .await
}

/// Adds a tag. Requires the kind to enable the tags primitive.
pub async fn add_tag(
    pool: &PgPool,
    config: &StateConfig,
    user_id: Uuid,
    entity_id: Uuid,
    tag: &str,
) -> Result<(), StateError> {
    if !config.tags {
        return Err(StateError::NotEnabled("tags"));
    }
    sqlx::query(
        "insert into entity_tags (user_id, entity_id, tag) values ($1, $2, $3) \
         on conflict do nothing",
    )
    .bind(user_id)
    .bind(entity_id)
    .bind(tag)
    .execute(pool)
    .await?;
    Ok(())
}

/// Removes a tag.
pub async fn remove_tag(
    pool: &PgPool,
    user_id: Uuid,
    entity_id: Uuid,
    tag: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("delete from entity_tags where user_id = $1 and entity_id = $2 and tag = $3")
        .bind(user_id)
        .bind(entity_id)
        .bind(tag)
        .execute(pool)
        .await?;
    Ok(())
}

/// Lists a user's tags on an entity.
pub async fn tags(pool: &PgPool, user_id: Uuid, entity_id: Uuid) -> Result<Vec<String>, sqlx::Error> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "select tag from entity_tags where user_id = $1 and entity_id = $2 order by tag",
    )
    .bind(user_id)
    .bind(entity_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|(t,)| t).collect())
}

/// Per-instance tracking stats for one user.
#[derive(Debug, Clone, Serialize)]
pub struct InstanceStats {
    pub instance_id: Uuid,
    pub name: String,
    /// The user's tracked-entity counts by status.
    pub statuses: std::collections::BTreeMap<String, i64>,
    /// Catalog totals by kind (tombstoned excluded).
    pub kinds: std::collections::BTreeMap<String, i64>,
}

/// Counts the user's tracked entities by status and the catalog by kind,
/// per instance.
pub async fn stats(pool: &PgPool, user_id: Uuid) -> Result<Vec<InstanceStats>, sqlx::Error> {
    let mut by_instance: std::collections::BTreeMap<Uuid, InstanceStats> =
        sqlx::query_as::<_, (Uuid, String)>("select id, name from tracker_instances order by name")
            .fetch_all(pool)
            .await?
            .into_iter()
            .map(|(instance_id, name)| {
                (instance_id, InstanceStats {
                    instance_id,
                    name,
                    statuses: Default::default(),
                    kinds: Default::default(),
                })
            })
            .collect();

    let status_rows: Vec<(Uuid, String, i64)> = sqlx::query_as(
        r#"
        select e.instance_id, s.status, count(*)
        from entity_state s join entities e on e.id = s.entity_id
        where s.user_id = $1 and s.status is not null
        group by 1, 2
        "#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    for (instance_id, status, count) in status_rows {
        if let Some(entry) = by_instance.get_mut(&instance_id) {
            entry.statuses.insert(status, count);
        }
    }

    let kind_rows: Vec<(Uuid, String, i64)> = sqlx::query_as(
        "select instance_id, kind, count(*) from entities \
         where tombstoned_at is null group by 1, 2",
    )
    .fetch_all(pool)
    .await?;
    for (instance_id, kind, count) in kind_rows {
        if let Some(entry) = by_instance.get_mut(&instance_id) {
            entry.kinds.insert(kind, count);
        }
    }

    Ok(by_instance.into_values().collect())
}

/// Resolves a username to its user id.
pub async fn user_by_name(pool: &PgPool, username: &str) -> Result<Option<Uuid>, sqlx::Error> {
    let row: Option<(Uuid,)> = sqlx::query_as("select id from users where username = $1")
        .bind(username)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|(id,)| id))
}

/// State validation and storage failures.
#[derive(Debug, thiserror::Error)]
pub enum StateError {
    #[error("the `{0}` primitive is not enabled for this kind")]
    NotEnabled(&'static str),
    #[error("invalid status `{0}`")]
    InvalidStatus(String),
    #[error("rating {rating} outside scale {min}..{max}")]
    RatingOutOfRange { rating: f64, min: i32, max: i32 },
    #[error("progress must be {expected}")]
    InvalidProgress { expected: &'static str },
    #[error("unknown custom state field `{0}`")]
    UnknownCustomField(String),
    #[error("invalid value for custom state field `{field}`: {value}")]
    InvalidCustomValue { field: String, value: Value },
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}
