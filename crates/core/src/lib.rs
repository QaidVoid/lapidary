//! Lapidary core: storage, indexing, search, the sync engine, and tracking
//! state, all backed by a single Postgres database.

pub mod db;
pub mod query;
pub mod registry;
pub mod schema;
pub mod search;
pub mod state;
pub mod store;
pub mod sync;
