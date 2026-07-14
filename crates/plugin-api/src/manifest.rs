//! Manifest types: the declarative half of the plugin contract.

use serde::{Deserialize, Serialize};

/// Declares everything the framework needs to know about a tracker:
/// its entity kinds, relations, config schema, and state configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    /// Unique plugin identifier in kebab-case (e.g. `movies`).
    pub id: String,
    /// Human-readable tracker name.
    pub name: String,
}
