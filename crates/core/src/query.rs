//! The query engine: full-text search combined with structured filters,
//! sorting, facet counts, and state-aware conditions.
//!
//! Field filters, sorts, and facets require an instance scope because they
//! resolve against that plugin's manifest; text search and state filters work
//! across all trackers.

use lapidary_plugin_api::manifest::{FieldType, Manifest};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, Postgres, QueryBuilder};
use uuid::Uuid;

use crate::schema;

/// A search request as accepted by the query API.
#[derive(Debug, Clone, Deserialize)]
pub struct SearchRequest {
    pub q: Option<String>,
    pub instance_id: Option<Uuid>,
    pub kind: Option<String>,
    /// Restrict to any of these kinds (e.g. a tracker's primary kinds).
    #[serde(default)]
    pub kinds: Vec<String>,
    /// Restrict to entities within two edge hops of this entity.
    #[serde(default)]
    pub related_to: Option<Uuid>,
    #[serde(default)]
    pub filters: Vec<FieldFilter>,
    /// One group of filters OR-ed together, AND-ed with everything else.
    #[serde(default)]
    pub any_filters: Vec<FieldFilter>,
    pub sort: Option<Sort>,
    #[serde(default)]
    pub facets: Vec<String>,
    #[serde(default)]
    pub state: StateFilter,
    #[serde(default = "default_limit")]
    pub limit: i64,
    #[serde(default)]
    pub offset: i64,
}

fn default_limit() -> i64 {
    50
}

impl Default for SearchRequest {
    fn default() -> Self {
        Self {
            q: None,
            instance_id: None,
            kind: None,
            kinds: vec![],
            related_to: None,
            filters: vec![],
            any_filters: vec![],
            sort: None,
            facets: vec![],
            state: StateFilter::default(),
            limit: default_limit(),
            offset: 0,
        }
    }
}

/// A filter on a manifest-declared facet/sort field.
#[derive(Debug, Clone, Deserialize)]
pub struct FieldFilter {
    pub field: String,
    pub op: FilterOp,
    pub value: Value,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FilterOp {
    Eq,
    Ne,
    Gt,
    Gte,
    Lt,
    Lte,
    /// Membership in a text-list field.
    Contains,
    /// Any-of a list of values: `= any` for scalars, overlap for text lists.
    In,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Sort {
    pub field: String,
    #[serde(default)]
    pub desc: bool,
}

/// Tracking-state conditions, applied for the requesting user.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StateFilter {
    pub status: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub custom: Vec<FieldFilter>,
}

impl StateFilter {
    fn is_empty(&self) -> bool {
        self.status.is_none() && self.tags.is_empty() && self.custom.is_empty()
    }
}

/// One search result. Status and progress are the requesting user's state,
/// populated when the query filters on state.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct SearchHit {
    pub id: Uuid,
    pub instance_id: Uuid,
    pub kind: String,
    pub external_id: String,
    pub fields: Value,
    pub rank: Option<f32>,
    pub status: Option<String>,
    pub rating: Option<f64>,
    pub progress: Option<Value>,
    #[serde(skip)]
    pub total: i64,
}

/// A facet value with its count.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct FacetCount {
    pub value: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchResponse {
    pub items: Vec<SearchHit>,
    pub total: i64,
    pub facets: std::collections::BTreeMap<String, Vec<FacetCount>>,
}

/// Executes a search. `manifest` must be the instance's plugin manifest when
/// `instance_id` is set; field filters, sorts, and facets are rejected without
/// that scope.
pub async fn search(
    pool: &PgPool,
    manifest: Option<&Manifest>,
    user_id: Uuid,
    request: &SearchRequest,
) -> Result<SearchResponse, QueryError> {
    let scope = match (&request.instance_id, manifest) {
        (Some(_), Some(m)) => Some(m),
        (Some(_), None) => return Err(QueryError::UnknownInstance),
        (None, _) => None,
    };
    if scope.is_none()
        && (!request.filters.is_empty()
            || !request.any_filters.is_empty()
            || request.sort.is_some()
            || !request.facets.is_empty())
    {
        return Err(QueryError::ScopeRequired);
    }

    let mut qb = QueryBuilder::new(
        "select e.id, e.instance_id, e.kind, e.external_id, e.fields, count(*) over() as total, \
         s.status, s.rating::float8 as rating, s.progress, ",
    );
    match request.q.as_deref().and_then(prefix_tsquery) {
        Some(tsquery) => {
            qb.push("ts_rank_cd(e.search, to_tsquery('english', ")
                .push_bind(tsquery.clone())
                .push(") || to_tsquery('simple', ")
                .push_bind(tsquery)
                .push(")) as rank");
        }
        None => {
            qb.push("null::float4 as rank");
        }
    }
    qb.push(" from entities e");
    push_conditions(&mut qb, user_id, request, scope)?;

    // Order: explicit sort, else rank for text queries, else recency.
    match (&request.sort, &request.q) {
        (Some(sort), _) => {
            let scope = scope.expect("sort requires scope");
            let column = resolve_column(scope, &sort.field, ColumnUse::Sort)?.0;
            qb.push(format!(" order by {column} {} nulls last", if sort.desc { "desc" } else { "asc" }));
        }
        (None, Some(_)) => {
            qb.push(" order by rank desc");
        }
        (None, None) => {
            // Browse order: newest catalog additions first.
            qb.push(" order by e.created_at desc, e.id");
        }
    }
    qb.push(" limit ").push_bind(request.limit.clamp(1, 500));
    qb.push(" offset ").push_bind(request.offset.max(0));

    let items: Vec<SearchHit> = qb.build_query_as().fetch_all(pool).await?;
    let total = items.first().map(|h| h.total).unwrap_or(0);

    let mut facets = std::collections::BTreeMap::new();
    for facet_field in &request.facets {
        let scope = scope.expect("facets require scope");
        let counts = facet_counts(pool, user_id, request, scope, facet_field).await?;
        facets.insert(facet_field.clone(), counts);
    }

    Ok(SearchResponse { items, total, facets })
}

/// Appends the shared FROM-joins and WHERE conditions used by both the main
/// query and facet-count queries.
fn push_conditions(
    qb: &mut QueryBuilder<'_, Postgres>,
    user_id: Uuid,
    request: &SearchRequest,
    scope: Option<&Manifest>,
) -> Result<(), QueryError> {
    // Always join the requester's state so tracked-ness is visible on every
    // hit; state filters below turn this into inner-join semantics.
    qb.push(" left join entity_state s on s.entity_id = e.id and s.user_id = ")
        .push_bind(user_id);
    qb.push(" where e.tombstoned_at is null");

    if let Some(instance_id) = request.instance_id {
        qb.push(" and e.instance_id = ").push_bind(instance_id);
    }
    if let Some(kind) = &request.kind {
        qb.push(" and e.kind = ").push_bind(kind.clone());
    }
    if !request.kinds.is_empty() {
        qb.push(" and e.kind = any(").push_bind(request.kinds.clone()).push(")");
    }
    if let Some(tsquery) = request.q.as_deref().and_then(prefix_tsquery) {
        // OR of english (stemmed) and simple (stopword-safe) prefix queries;
        // the empty side of the OR drops out for stopword-only text.
        qb.push(" and e.search @@ (to_tsquery('english', ")
            .push_bind(tsquery.clone())
            .push(") || to_tsquery('simple', ")
            .push_bind(tsquery)
            .push("))");
    }
    if let Some(target) = request.related_to {
        // Within two edge hops, direction-agnostic: e -- mid -- target.
        qb.push(
            " and exists (\
               select 1 from edges e1 left join edges e2 on \
                 e2.from_entity = (case when e1.from_entity = e.id then e1.to_entity else e1.from_entity end) \
                 or e2.to_entity = (case when e1.from_entity = e.id then e1.to_entity else e1.from_entity end) \
               where (e1.from_entity = e.id or e1.to_entity = e.id) and (\
                 e1.from_entity = ",
        )
        .push_bind(target)
        .push(" or e1.to_entity = ")
        .push_bind(target)
        .push(" or e2.from_entity = ")
        .push_bind(target)
        .push(" or e2.to_entity = ")
        .push_bind(target)
        .push("))");
    }

    for filter in &request.filters {
        let scope = scope.expect("filters require scope");
        qb.push(" and ");
        push_field_filter(qb, scope, filter)?;
    }
    if !request.any_filters.is_empty() {
        let scope = scope.expect("filters require scope");
        qb.push(" and (");
        for (index, filter) in request.any_filters.iter().enumerate() {
            if index > 0 {
                qb.push(" or ");
            }
            push_field_filter(qb, scope, filter)?;
        }
        qb.push(")");
    }

    if let Some(status) = &request.state.status {
        qb.push(" and s.status = ").push_bind(status.clone());
    }
    for tag in &request.state.tags {
        qb.push(" and exists (select 1 from entity_tags t where t.entity_id = e.id and t.user_id = ")
            .push_bind(user_id)
            .push(" and t.tag = ")
            .push_bind(tag.clone())
            .push(")");
    }
    for filter in &request.state.custom {
        let key = safe_key(&filter.field)?;
        match &filter.value {
            Value::Number(n) => {
                let value = n.as_f64().ok_or_else(|| bad_value(filter))?;
                qb.push(format!(" and (s.custom ->> '{key}')::numeric {} ", sql_op(filter.op)))
                    .push_bind(value);
            }
            Value::String(v) => {
                qb.push(format!(" and s.custom ->> '{key}' {} ", sql_op(filter.op)))
                    .push_bind(v.clone());
            }
            Value::Bool(v) => {
                qb.push(format!(" and (s.custom ->> '{key}')::boolean {} ", sql_op(filter.op)))
                    .push_bind(*v);
            }
            _ => return Err(bad_value(filter)),
        }
    }
    Ok(())
}

/// Builds a prefix-matching tsquery string from free text: each word becomes
/// `word:*`, joined with AND, so "fro" matches "From" and "ben lin" matches
/// "Ben Linus". Words are reduced to alphanumeric runs, which also makes the
/// string safe for to_tsquery. Returns None when nothing searchable remains.
fn prefix_tsquery(q: &str) -> Option<String> {
    let words: Vec<String> = q
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| format!("{}:*", w.to_lowercase()))
        .collect();
    if words.is_empty() { None } else { Some(words.join(" & ")) }
}

/// Writes one filter condition (no leading joiner) with bound values.
fn push_field_filter(
    qb: &mut QueryBuilder<'_, Postgres>,
    scope: &Manifest,
    filter: &FieldFilter,
) -> Result<(), QueryError> {
    let (column, field_type) = resolve_column(scope, &filter.field, ColumnUse::Filter)?;
    match (filter.op, field_type) {
        (FilterOp::In, field_type) => {
            let values = filter.value.as_array().ok_or_else(|| bad_value(filter))?;
            match field_type {
                FieldType::TextList => {
                    let values: Vec<String> = values
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect();
                    qb.push(format!("jsonb_exists_any(e.fields -> '{}', ", filter.field))
                        .push_bind(values)
                        .push(")");
                }
                FieldType::Number => {
                    let values: Vec<f64> = values.iter().filter_map(|v| v.as_f64()).collect();
                    qb.push(format!("{column} = any(")).push_bind(values).push(")");
                }
                _ => {
                    let values: Vec<String> = values
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect();
                    qb.push(format!("{column} = any(")).push_bind(values).push(")");
                }
            }
        }
        (FilterOp::Contains, FieldType::TextList) => {
            let value = filter.value.as_str().ok_or_else(|| bad_value(filter))?;
            qb.push(format!("jsonb_exists(e.fields -> '{}', ", filter.field))
                .push_bind(value.to_owned())
                .push(")");
        }
        (FilterOp::Contains, _) | (_, FieldType::TextList) => {
            return Err(bad_value(filter));
        }
        (op, FieldType::Number) => {
            let value = filter.value.as_f64().ok_or_else(|| bad_value(filter))?;
            qb.push(format!("{column} {} ", sql_op(op))).push_bind(value);
        }
        (op, FieldType::Bool) => {
            let value = filter.value.as_bool().ok_or_else(|| bad_value(filter))?;
            qb.push(format!("{column} {} ", sql_op(op))).push_bind(value);
        }
        (op, FieldType::Text | FieldType::Date | FieldType::Image) => {
            let value = filter.value.as_str().ok_or_else(|| bad_value(filter))?;
            qb.push(format!("{column} {} ", sql_op(op))).push_bind(value.to_owned());
        }
    }
    Ok(())
}

async fn facet_counts(
    pool: &PgPool,
    user_id: Uuid,
    request: &SearchRequest,
    scope: &Manifest,
    field: &str,
) -> Result<Vec<FacetCount>, QueryError> {
    let (column, field_type) = resolve_column(scope, field, ColumnUse::Facet)?;
    let mut qb = match field_type {
        FieldType::TextList => QueryBuilder::new(format!(
            "select v.value, count(*) as count \
             from entities e cross join lateral \
             jsonb_array_elements_text(e.fields -> '{field}') as v(value)"
        )),
        _ => QueryBuilder::new(format!(
            "select {column}::text as value, count(*) as count from entities e"
        )),
    };
    // Standard faceted-search semantics: a field's counts ignore filters on
    // that same field, so selecting a value never hides its siblings.
    let mut scoped_request = request.clone();
    scoped_request.filters.retain(|f| f.field != field);
    scoped_request.any_filters.retain(|f| f.field != field);
    push_conditions(&mut qb, user_id, &scoped_request, Some(scope))?;
    if !matches!(field_type, FieldType::TextList) {
        qb.push(format!(" and {column} is not null"));
    }
    qb.push(" group by 1 order by 2 desc, 1 limit 50");
    Ok(qb.build_query_as().fetch_all(pool).await?)
}

enum ColumnUse {
    Filter,
    Sort,
    Facet,
}

/// Resolves a field name to its generated column, checking the manifest
/// declares it with the matching index hint.
fn resolve_column(
    manifest: &Manifest,
    field_id: &str,
    usage: ColumnUse,
) -> Result<(String, FieldType), QueryError> {
    for kind in &manifest.kinds {
        if let Some(field) = kind.fields.iter().find(|f| f.id == field_id) {
            let allowed = match usage {
                ColumnUse::Filter | ColumnUse::Facet => field.facet,
                ColumnUse::Sort => field.sort,
            };
            if !allowed {
                return Err(QueryError::FieldNotIndexed(field_id.to_string()));
            }
            let column = schema::column_name(&manifest.id, field_id)
                .map_err(|_| QueryError::FieldNotIndexed(field_id.to_string()))?;
            return Ok((column, field.field_type));
        }
    }
    Err(QueryError::UnknownField(field_id.to_string()))
}

/// Custom state keys are interpolated into jsonb path expressions; restrict
/// them to safe identifiers.
fn safe_key(key: &str) -> Result<&str, QueryError> {
    if key.is_empty()
        || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(QueryError::UnknownField(key.to_string()));
    }
    Ok(key)
}

fn sql_op(op: FilterOp) -> &'static str {
    match op {
        FilterOp::Eq => "=",
        FilterOp::Ne => "<>",
        FilterOp::Gt => ">",
        FilterOp::Gte => ">=",
        FilterOp::Lt => "<",
        FilterOp::Lte => "<=",
        FilterOp::Contains | FilterOp::In => "=",
    }
}

fn bad_value(filter: &FieldFilter) -> QueryError {
    QueryError::InvalidFilter { field: filter.field.clone(), value: filter.value.clone() }
}

/// Query failures.
#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    #[error("filters, sorts, and facets require an instance scope")]
    ScopeRequired,
    #[error("unknown instance")]
    UnknownInstance,
    #[error("unknown field `{0}`")]
    UnknownField(String),
    #[error("field `{0}` is not indexed for this use")]
    FieldNotIndexed(String),
    #[error("invalid filter on `{field}`: {value}")]
    InvalidFilter { field: String, value: Value },
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}
