//! Plugin contract for Lapidary trackers.
//!
//! A plugin is a declarative [`Manifest`] plus one sync function. The manifest
//! declares entity kinds, typed fields with index hints, relations, a config
//! schema, and tracking-state configuration. Sync interacts with the framework
//! only through the narrow ctx API, whose inputs and outputs are all
//! JSON-serializable so the contract can cross a language boundary.

pub mod manifest;
pub mod sync;

pub use manifest::Manifest;
pub use sync::{Candidate, EntityIn, SearchDoc, SyncCtx, Tracker};
