//! Entity and edge storage: idempotent upserts keyed by external identity,
//! relation queries, and tombstoning.

use chrono::{DateTime, Utc};
use lapidary_plugin_api::EntityIn;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

/// A stored entity row.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct Entity {
    pub id: Uuid,
    pub instance_id: Uuid,
    pub kind: String,
    pub external_id: String,
    pub fields: Value,
    pub pinned: bool,
    pub tombstoned_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

/// A related entity together with the edge that connects it.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct RelatedEntity {
    pub edge_kind: String,
    /// True when the queried entity is the edge source.
    pub outgoing: bool,
    pub id: Uuid,
    pub kind: String,
    pub external_id: String,
    pub fields: Value,
}

/// Upserts an entity by (instance, external_id). Re-upserting an existing
/// entity updates its fields and search document and clears any tombstone.
/// Returns the entity id.
pub async fn upsert_entity<'e, E: sqlx::PgExecutor<'e>>(
    executor: E,
    instance_id: Uuid,
    generation: i64,
    entity: &EntityIn,
    pinned: bool,
) -> Result<Uuid, sqlx::Error> {
    let (id,): (Uuid,) = sqlx::query_as(
        r#"
        insert into entities
            (instance_id, kind, external_id, fields, search, last_seen_generation, pinned)
        values (
            $1, $2, $3, $4,
            -- Titles are indexed with both english (stemming) and simple (no
            -- stopwords dropped): otherwise titles like "From" or "It" are
            -- unsearchable.
            setweight(to_tsvector('english', $5), 'A')
                || setweight(to_tsvector('simple', $5), 'A')
                || setweight(to_tsvector('english', $6), 'B')
                || setweight(to_tsvector('english', $7), 'C'),
            $8, $9
        )
        on conflict (instance_id, external_id) do update set
            kind = excluded.kind,
            fields = excluded.fields,
            search = excluded.search,
            last_seen_generation = excluded.last_seen_generation,
            pinned = entities.pinned or excluded.pinned,
            tombstoned_at = null,
            updated_at = now()
        returning id
        "#,
    )
    .bind(instance_id)
    .bind(&entity.kind)
    .bind(&entity.external_id)
    .bind(&entity.fields)
    .bind(&entity.search.high)
    .bind(&entity.search.medium)
    .bind(&entity.search.low)
    .bind(generation)
    .bind(pinned)
    .fetch_one(executor)
    .await?;
    Ok(id)
}

/// Links two entities of one instance by their external ids. Idempotent.
/// Returns false if either endpoint does not exist.
pub async fn link<'e, E: sqlx::PgExecutor<'e>>(
    executor: E,
    instance_id: Uuid,
    from_external: &str,
    edge_kind: &str,
    to_external: &str,
) -> Result<bool, sqlx::Error> {
    let (endpoints_exist,): (bool,) = sqlx::query_as(
        r#"
        with f as (select id from entities where instance_id = $1 and external_id = $3),
             t as (select id from entities where instance_id = $1 and external_id = $4),
             ins as (
                 insert into edges (from_entity, kind, to_entity)
                 select f.id, $2, t.id from f, t
                 on conflict do nothing
             )
        select exists(select 1 from f) and exists(select 1 from t)
        "#,
    )
    .bind(instance_id)
    .bind(edge_kind)
    .bind(from_external)
    .bind(to_external)
    .fetch_one(executor)
    .await?;
    Ok(endpoints_exist)
}

/// Fetches an entity by external identity. Tombstoned entities are returned
/// only when `include_tombstoned` is set.
pub async fn get_by_external_id(
    pool: &PgPool,
    instance_id: Uuid,
    external_id: &str,
    include_tombstoned: bool,
) -> Result<Option<Entity>, sqlx::Error> {
    sqlx::query_as(
        r#"
        select id, instance_id, kind, external_id, fields, pinned, tombstoned_at, updated_at
        from entities
        where instance_id = $1 and external_id = $2
          and (tombstoned_at is null or $3)
        "#,
    )
    .bind(instance_id)
    .bind(external_id)
    .bind(include_tombstoned)
    .fetch_optional(pool)
    .await
}

/// Lists an instance's entities of one kind, excluding tombstoned ones.
pub async fn list_by_kind(
    pool: &PgPool,
    instance_id: Uuid,
    kind: &str,
) -> Result<Vec<Entity>, sqlx::Error> {
    sqlx::query_as(
        r#"
        select id, instance_id, kind, external_id, fields, pinned, tombstoned_at, updated_at
        from entities
        where instance_id = $1 and kind = $2 and tombstoned_at is null
        order by updated_at desc
        "#,
    )
    .bind(instance_id)
    .bind(kind)
    .fetch_all(pool)
    .await
}

/// Returns entities related to `entity_id` in either edge direction,
/// excluding tombstoned neighbors, ordered by edge kind.
pub async fn related(pool: &PgPool, entity_id: Uuid) -> Result<Vec<RelatedEntity>, sqlx::Error> {
    sqlx::query_as(
        r#"
        select e.kind as edge_kind, true as outgoing,
               n.id, n.kind, n.external_id, n.fields
        from edges e join entities n on n.id = e.to_entity
        where e.from_entity = $1 and n.tombstoned_at is null
        union all
        select e.kind as edge_kind, false as outgoing,
               n.id, n.kind, n.external_id, n.fields
        from edges e join entities n on n.id = e.from_entity
        where e.to_entity = $1 and n.tombstoned_at is null
        order by edge_kind
        "#,
    )
    .bind(entity_id)
    .fetch_all(pool)
    .await
}

/// Fetches an entity by id, tombstoned or not.
pub async fn get_entity(pool: &PgPool, id: Uuid) -> Result<Option<Entity>, sqlx::Error> {
    sqlx::query_as(
        r#"
        select id, instance_id, kind, external_id, fields, pinned, tombstoned_at, updated_at
        from entities where id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// Hard-deletes an entity. Fails with `Referenced` while any tracking state
/// points at it (enforced by RESTRICT foreign keys).
pub async fn hard_delete_entity(pool: &PgPool, id: Uuid) -> Result<bool, DeleteError> {
    let result = sqlx::query("delete from entities where id = $1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| match e.as_database_error().and_then(|d| d.code()) {
            // 23503 = foreign_key_violation
            Some(code) if code == "23503" => DeleteError::Referenced,
            _ => DeleteError::Database(e),
        })?;
    Ok(result.rows_affected() > 0)
}

/// Hard-delete failures.
#[derive(Debug, thiserror::Error)]
pub enum DeleteError {
    #[error("entity is referenced by tracking state")]
    Referenced,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Tombstones every non-tombstoned, non-pinned entity of an instance whose
/// last_seen_generation is older than `minimum_generation`. Pinned entities
/// (imported on demand) are never swept. Returns the number tombstoned.
pub async fn tombstone_stale(
    pool: &PgPool,
    instance_id: Uuid,
    minimum_generation: i64,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(
        r#"
        update entities
        set tombstoned_at = now(), updated_at = now()
        where instance_id = $1 and last_seen_generation < $2
          and tombstoned_at is null and pinned = false
        "#,
    )
    .bind(instance_id)
    .bind(minimum_generation)
    .execute(pool)
    .await?;
    Ok(result.rows_affected())
}

/// A tracker instance row (public config only; secrets live elsewhere).
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct Instance {
    pub id: Uuid,
    pub plugin_id: String,
    pub name: String,
    pub config: Value,
    pub created_at: DateTime<Utc>,
}

/// Lists all tracker instances.
pub async fn list_instances(pool: &PgPool) -> Result<Vec<Instance>, sqlx::Error> {
    sqlx::query_as(
        "select id, plugin_id, name, config, created_at from tracker_instances order by name",
    )
    .fetch_all(pool)
    .await
}

/// Registers a tracker instance (or returns the existing one by name).
pub async fn create_instance(
    pool: &PgPool,
    plugin_id: &str,
    name: &str,
    config: &Value,
) -> Result<Uuid, sqlx::Error> {
    let (id,): (Uuid,) = sqlx::query_as(
        r#"
        insert into tracker_instances (plugin_id, name, config)
        values ($1, $2, $3)
        on conflict (name) do update set config = excluded.config
        returning id
        "#,
    )
    .bind(plugin_id)
    .bind(name)
    .bind(config)
    .fetch_one(pool)
    .await?;
    Ok(id)
}
