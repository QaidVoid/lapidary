//! Manifest types: the declarative half of the plugin contract.
//!
//! Everything here is pure data. A manifest fully describes a tracker to the
//! framework: its entity kinds, their typed fields with index hints, relations
//! between kinds, the instance config schema, and tracking-state configuration.

use serde::{Deserialize, Serialize};

/// Declares everything the framework needs to know about a tracker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    /// Unique plugin identifier in kebab-case (e.g. `movies`).
    pub id: String,
    /// Human-readable tracker name.
    pub name: String,
    /// Data-source attribution the UI must display (e.g. TMDB's required
    /// notice).
    #[serde(default)]
    pub attribution: Option<String>,
    /// Entity kinds this tracker stores.
    pub kinds: Vec<Kind>,
    /// Relations between entity kinds.
    #[serde(default)]
    pub relations: Vec<Relation>,
    /// Per-instance configuration fields (API tokens, repo lists, ...).
    #[serde(default)]
    pub config: Vec<ConfigField>,
    /// Preset views: named kind-plus-filter combinations rendered as tabs.
    #[serde(default)]
    pub views: Vec<View>,
}

/// A preset view: pure data in the search API's filter shape.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct View {
    pub id: String,
    pub name: String,
    /// Kinds to scope to; empty means the tracker's primary kinds.
    #[serde(default)]
    pub kinds: Vec<String>,
    /// Filters as the search API accepts them (array of field/op/value).
    #[serde(default)]
    pub filters: serde_json::Value,
}

/// One entity kind (e.g. `show`, `character`, `pr`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Kind {
    pub id: String,
    pub fields: Vec<Field>,
    /// Tracking-state configuration for this kind.
    #[serde(default)]
    pub state: StateConfig,
    /// Primary kinds are what the tracker is about (movies, PRs); supporting
    /// kinds (people, characters, repos) stay out of default browse views.
    #[serde(default)]
    pub primary: bool,
}

/// A typed entity field with index hints.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Field {
    pub id: String,
    #[serde(rename = "type")]
    pub field_type: FieldType,
    /// Materialize as an indexed generated column for filtering/facet counts.
    #[serde(default)]
    pub facet: bool,
    /// Materialize as an indexed generated column for sorting.
    #[serde(default)]
    pub sort: bool,
    /// Include in full-text search at this weight.
    #[serde(default)]
    pub search: SearchWeight,
}

/// Scalar field types storable in the entity jsonb document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldType {
    Text,
    Number,
    Bool,
    Date,
    /// Free-form list of text values (genres, labels).
    TextList,
    /// URL of an image; a declarative display hint for generic UIs.
    Image,
}

/// Full-text search weight, mapping to Postgres tsvector weights.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchWeight {
    /// Not searchable.
    #[default]
    None,
    /// Highest weight (titles, names).
    High,
    /// Medium weight (subtitles, short descriptors).
    Medium,
    /// Low weight (synopses, bodies).
    Low,
}

/// A directed relation between two entity kinds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Relation {
    /// Edge kind identifier (e.g. `appears-in`).
    pub id: String,
    pub from_kind: String,
    pub to_kind: String,
}

/// One instance-config field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigField {
    pub id: String,
    #[serde(rename = "type")]
    pub field_type: FieldType,
    /// Secrets are stored separately and never returned by read APIs.
    #[serde(default)]
    pub secret: bool,
    #[serde(default)]
    pub required: bool,
}

/// Tracking-state configuration for an entity kind: which of the six shared
/// primitives apply, plus custom scalar fields.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StateConfig {
    /// Allowed status values; empty means the status primitive is disabled.
    #[serde(default)]
    pub status: Vec<String>,
    /// Rating scale as (min, max); `None` disables the rating primitive.
    #[serde(default)]
    pub rating: Option<(i32, i32)>,
    /// Shape of the progress primitive for this kind.
    #[serde(default)]
    pub progress: ProgressKind,
    /// Whether notes and tags apply (they usually do).
    #[serde(default)]
    pub notes: bool,
    #[serde(default)]
    pub tags: bool,
    /// Custom scalar state fields (tier 2). Scalars only, by contract.
    #[serde(default)]
    pub custom: Vec<CustomStateField>,
}

/// Declared shape of the progress primitive.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressKind {
    /// Progress does not apply (movies, PRs).
    #[default]
    None,
    /// A single position number (page, chapter, minute).
    Number,
    /// Season and episode position.
    SeasonEpisode,
}

/// A tier-2 custom state field. Restricted to scalar types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomStateField {
    pub id: String,
    #[serde(rename = "type")]
    pub field_type: CustomStateType,
    /// Allowed values when `field_type` is `Enum`.
    #[serde(default)]
    pub values: Vec<String>,
}

/// Scalar types allowed for custom state fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CustomStateType {
    Number,
    Bool,
    Date,
    Text,
    Enum,
}

impl Manifest {
    /// Validates internal consistency: unique ids, known relation endpoints,
    /// and enum custom fields declaring their values.
    pub fn validate(&self) -> Result<(), ManifestError> {
        let mut kind_ids = std::collections::HashSet::new();
        for kind in &self.kinds {
            if !kind_ids.insert(kind.id.as_str()) {
                return Err(ManifestError::DuplicateKind(kind.id.clone()));
            }
            let mut field_ids = std::collections::HashSet::new();
            for field in &kind.fields {
                if !field_ids.insert(field.id.as_str()) {
                    return Err(ManifestError::DuplicateField {
                        kind: kind.id.clone(),
                        field: field.id.clone(),
                    });
                }
            }
            for custom in &kind.state.custom {
                if custom.field_type == CustomStateType::Enum && custom.values.is_empty() {
                    return Err(ManifestError::EnumWithoutValues {
                        kind: kind.id.clone(),
                        field: custom.id.clone(),
                    });
                }
            }
        }
        for relation in &self.relations {
            for endpoint in [&relation.from_kind, &relation.to_kind] {
                if !kind_ids.contains(endpoint.as_str()) {
                    return Err(ManifestError::UnknownRelationKind {
                        relation: relation.id.clone(),
                        kind: endpoint.clone(),
                    });
                }
            }
        }
        Ok(())
    }
}

/// Manifest validation failures, reported at plugin load time.
#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("duplicate kind `{0}`")]
    DuplicateKind(String),
    #[error("duplicate field `{field}` on kind `{kind}`")]
    DuplicateField { kind: String, field: String },
    #[error("custom state field `{field}` on kind `{kind}` is an enum without values")]
    EnumWithoutValues { kind: String, field: String },
    #[error("relation `{relation}` references unknown kind `{kind}`")]
    UnknownRelationKind { relation: String, kind: String },
}
