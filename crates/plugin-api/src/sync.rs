//! The procedural half of the plugin contract: the [`Tracker`] trait and the
//! narrow [`SyncCtx`] surface a sync function runs against.
//!
//! Every type crossing this boundary is JSON-serializable by construction, so
//! the same contract can be implemented over a language boundary (the Steel
//! host) without change.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Manifest;

/// Weighted text buckets for an entity's full-text document.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchDoc {
    #[serde(default)]
    pub high: String,
    #[serde(default)]
    pub medium: String,
    #[serde(default)]
    pub low: String,
}

/// An entity as a plugin produces it during sync.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityIn {
    pub kind: String,
    pub external_id: String,
    pub fields: Value,
    #[serde(default)]
    pub search: SearchDoc,
}

/// An HTTP request issued through the framework's rate-limited client.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpRequest {
    #[serde(default = "default_method")]
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body: Option<String>,
}

fn default_method() -> String {
    "GET".into()
}

/// The response handed back to the plugin.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

/// The complete call surface available to a sync function.
#[async_trait]
pub trait SyncCtx: Send {
    /// Upserts an entity by external identity.
    async fn upsert(&mut self, entity: EntityIn) -> Result<(), CtxError>;
    /// Links two entities of this instance by external id. Linking an entity
    /// that does not exist yet is an error the plugin should avoid by
    /// upserting endpoints first.
    async fn link(&mut self, from: &str, edge_kind: &str, to: &str) -> Result<(), CtxError>;
    /// Persists a resume cursor. The framework provides it back via
    /// [`SyncCtx::cursor`] on the next run.
    async fn checkpoint(&mut self, cursor: Value) -> Result<(), CtxError>;
    /// The cursor from the last completed checkpoint, if any.
    fn cursor(&self) -> Option<Value>;
    /// Performs an HTTP request through the rate-limited client.
    async fn http(&mut self, request: HttpRequest) -> Result<HttpResponse, CtxError>;
    /// Emits a log line attributed to this sync run.
    fn log(&self, message: &str);
    /// This instance's configuration (secret fields included).
    fn config(&self) -> Value;
}

/// A tracker plugin: one manifest, one sync function.
#[async_trait]
pub trait Tracker: Send + Sync {
    fn manifest(&self) -> Manifest;
    async fn sync(&self, ctx: &mut dyn SyncCtx) -> Result<(), SyncError>;
}

/// Errors surfaced to plugins from ctx calls.
#[derive(Debug, thiserror::Error)]
pub enum CtxError {
    #[error("storage error: {0}")]
    Storage(String),
    #[error("http error: {0}")]
    Http(String),
    #[error("unknown entity `{0}` in link")]
    UnknownEntity(String),
}

/// A failed sync run.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct SyncError(pub String);

impl From<CtxError> for SyncError {
    fn from(err: CtxError) -> Self {
        SyncError(err.to_string())
    }
}
