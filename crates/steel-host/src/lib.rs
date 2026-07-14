//! The Steel plugin host: loads define-tracker files and runs their sync
//! lambdas on blocking threads against a synchronous ctx shim bridging to the
//! framework's async internals.
//!
//! v1 surface is load-file-and-call only: no packages, no REPL, no sandbox.
//! The Steel-visible ctx is exactly the contract's serializable call surface:
//! `upsert!`, `link!`, `checkpoint!`, `http`, `log`, `config`, `cursor`.

pub mod convert;

use std::sync::Arc;

use async_trait::async_trait;
use lapidary_plugin_api::sync::{EntityIn, HttpRequest, SyncCtx, SyncError};
use lapidary_plugin_api::{Manifest, Tracker};
use serde_json::Value;
use steel::rvals::SteelVal;
use steel::steel_vm::engine::Engine;
use steel::steel_vm::register_fn::RegisterFn;

use convert::{json_to_steel, steel_to_json};

/// Prelude evaluated before every plugin file. A plain function rather than a
/// macro: syntax-rules hygiene would rename introduced globals, hiding them
/// from `Engine::extract_value`.
const PRELUDE: &str = r#"
(define *manifest* #f)
(define *sync* (lambda (ctx) #f))
(define (define-tracker m . rest)
  (set! *manifest* m)
  (if (pair? rest) (set! *sync* (car rest)) #f))
"#;

/// A tracker implemented as a Steel source file.
pub struct SteelTracker {
    manifest: Manifest,
    source: String,
}

impl SteelTracker {
    /// Loads and validates a define-tracker file: evaluates it in a fresh
    /// engine, extracts `manifest` as data, and checks it deserializes into a
    /// valid [`Manifest`]. Load failures report the Steel or validation error.
    pub fn load(path: &std::path::Path) -> Result<Self, SteelHostError> {
        let source = std::fs::read_to_string(path)
            .map_err(|e| SteelHostError::Io(path.display().to_string(), e.to_string()))?;
        let manifest = Self::extract_manifest(&source)?;
        manifest.validate().map_err(|e| SteelHostError::InvalidManifest(e.to_string()))?;
        Ok(Self { manifest, source })
    }

    fn extract_manifest(source: &str) -> Result<Manifest, SteelHostError> {
        let mut engine = Engine::new();
        register_ctx_stubs(&mut engine);
        engine
            .compile_and_run_raw_program(PRELUDE.to_string())
            .map_err(|e| SteelHostError::Eval(e.to_string()))?;
        engine
            .compile_and_run_raw_program(source.to_string())
            .map_err(|e| SteelHostError::Eval(e.to_string()))?;
        let manifest = engine
            .extract_value("*manifest*")
            .map_err(|_| SteelHostError::InvalidManifest("no define-tracker form".into()))?;
        if matches!(manifest, SteelVal::BoolV(false)) {
            return Err(SteelHostError::InvalidManifest("no define-tracker form".into()));
        }
        let json = steel_to_json(&manifest).map_err(SteelHostError::InvalidManifest)?;
        serde_json::from_value(json).map_err(|e| SteelHostError::InvalidManifest(e.to_string()))
    }
}

/// Registers inert ctx functions so plugin files compile at load time (Steel
/// rejects free identifiers even in uncalled lambdas). Sync runs replace
/// these with the real bridge in a fresh engine.
fn register_ctx_stubs(engine: &mut Engine) {
    engine.register_fn("upsert!", |_: SteelVal| -> SteelVal { SteelVal::Void });
    engine.register_fn("checkpoint!", |_: SteelVal| -> SteelVal { SteelVal::Void });
    engine.register_fn("http", |_: SteelVal| -> SteelVal { SteelVal::Void });
    engine.register_fn("log", |_: SteelVal| -> SteelVal { SteelVal::Void });
    engine.register_fn("link!", |_: String, _: String, _: String| -> SteelVal {
        SteelVal::Void
    });
    engine.register_fn("config", || -> SteelVal { SteelVal::Void });
    engine.register_fn("cursor", || -> SteelVal { SteelVal::Void });
}

/// A ctx call crossing from the Steel thread to the async side.
enum Cmd {
    Upsert(Value),
    Link(String, String, String),
    Checkpoint(Value),
    Http(Value),
    Log(String),
}

struct Call {
    cmd: Cmd,
    reply: std::sync::mpsc::Sender<Result<Value, String>>,
}

#[async_trait]
impl Tracker for SteelTracker {
    fn manifest(&self) -> Manifest {
        self.manifest.clone()
    }

    async fn sync(&self, ctx: &mut dyn SyncCtx) -> Result<(), SyncError> {
        let (call_tx, mut call_rx) = tokio::sync::mpsc::channel::<Call>(16);
        let source = self.source.clone();
        let config = ctx.config();
        let cursor = ctx.cursor().unwrap_or(Value::Null);

        let engine_thread = tokio::task::spawn_blocking(move || {
            run_engine(&source, config, cursor, call_tx)
        });

        // Dispatch ctx calls until the Steel side hangs up.
        while let Some(call) = call_rx.recv().await {
            let result: Result<Value, String> = match call.cmd {
                Cmd::Upsert(entity) => match serde_json::from_value::<EntityIn>(entity) {
                    Ok(entity) => {
                        ctx.upsert(entity).await.map(|_| Value::Bool(true)).map_err(|e| e.to_string())
                    }
                    Err(e) => Err(format!("bad entity: {e}")),
                },
                Cmd::Link(from, kind, to) => ctx
                    .link(&from, &kind, &to)
                    .await
                    .map(|_| Value::Bool(true))
                    .map_err(|e| e.to_string()),
                Cmd::Checkpoint(cursor) => ctx
                    .checkpoint(cursor)
                    .await
                    .map(|_| Value::Bool(true))
                    .map_err(|e| e.to_string()),
                Cmd::Http(request) => match serde_json::from_value::<HttpRequest>(request) {
                    Ok(request) => match ctx.http(request).await {
                        Ok(response) => {
                            // Pre-parse JSON bodies so scheme never needs a
                            // JSON parser: `(hash-ref response 'json)`.
                            let json_body: Value =
                                serde_json::from_str(&response.body).unwrap_or(Value::Null);
                            Ok(serde_json::json!({
                                "status": response.status,
                                "body": response.body,
                                "json": json_body,
                            }))
                        }
                        Err(e) => Err(e.to_string()),
                    },
                    Err(e) => Err(format!("bad request: {e}")),
                },
                Cmd::Log(message) => {
                    ctx.log(&message);
                    Ok(Value::Bool(true))
                }
            };
            let _ = call.reply.send(result);
        }

        match engine_thread.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(SyncError(e)),
            Err(e) => Err(SyncError(format!("steel thread panicked: {e}"))),
        }
    }
}

/// Runs the plugin's sync lambda inside a fresh engine on this (blocking)
/// thread. Every ctx function sends a command and blocks on the reply; a ctx
/// error raises a Steel error, failing the run.
fn run_engine(
    source: &str,
    config: Value,
    cursor: Value,
    call_tx: tokio::sync::mpsc::Sender<Call>,
) -> Result<(), String> {
    let mut engine = Engine::new();

    let call = Arc::new(move |cmd: Cmd| -> Result<SteelVal, String> {
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        call_tx
            .blocking_send(Call { cmd, reply: reply_tx })
            .map_err(|_| "ctx channel closed".to_string())?;
        let value = reply_rx.recv().map_err(|_| "ctx reply channel closed".to_string())??;
        Ok(json_to_steel(&value))
    });

    macro_rules! ctx_fn {
        ($name:literal, $builder:expr) => {{
            let call = call.clone();
            engine.register_fn($name, move |arg: SteelVal| -> SteelVal {
                let build = $builder;
                let cmd = match build(&arg) {
                    Ok(cmd) => cmd,
                    Err(e) => panic!("{}: {e}", $name),
                };
                match call(cmd) {
                    Ok(value) => value,
                    Err(e) => panic!("{}: {e}", $name),
                }
            });
        }};
    }

    ctx_fn!("upsert!", |arg: &SteelVal| steel_to_json(arg).map(Cmd::Upsert));
    ctx_fn!("checkpoint!", |arg: &SteelVal| steel_to_json(arg).map(Cmd::Checkpoint));
    ctx_fn!("http", |arg: &SteelVal| steel_to_json(arg).map(Cmd::Http));
    ctx_fn!("log", |arg: &SteelVal| {
        steel_to_json(arg).map(|v| Cmd::Log(v.as_str().unwrap_or_default().to_owned()))
    });

    {
        let call = call.clone();
        engine.register_fn(
            "link!",
            move |from: String, kind: String, to: String| -> SteelVal {
                match call(Cmd::Link(from, kind, to)) {
                    Ok(value) => value,
                    Err(e) => panic!("link!: {e}"),
                }
            },
        );
    }

    // SteelVal is not Send, so closures capture the JSON values and convert
    // on each call.
    engine.register_fn("config", move || -> SteelVal { json_to_steel(&config) });
    engine.register_fn("cursor", move || -> SteelVal { json_to_steel(&cursor) });

    engine
        .compile_and_run_raw_program(PRELUDE.to_string())
        .map_err(|e| e.to_string())?;
    engine
        .compile_and_run_raw_program(source.to_string())
        .map_err(|e| e.to_string())?;
    engine
        .compile_and_run_raw_program("(*sync* (config))".to_string())
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Loads every `.scm` tracker in a directory. Returns the loaded trackers so
/// the caller can register them with the framework.
pub fn load_dir(dir: &std::path::Path) -> Result<Vec<Arc<SteelTracker>>, SteelHostError> {
    let mut trackers = Vec::new();
    if !dir.exists() {
        return Ok(trackers);
    }
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| SteelHostError::Io(dir.display().to_string(), e.to_string()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "scm"))
        .collect();
    entries.sort();
    for path in entries {
        trackers.push(Arc::new(SteelTracker::load(&path)?));
    }
    Ok(trackers)
}

/// Host failures.
#[derive(Debug, thiserror::Error)]
pub enum SteelHostError {
    #[error("cannot read `{0}`: {1}")]
    Io(String, String),
    #[error("steel evaluation failed: {0}")]
    Eval(String),
    #[error("invalid manifest: {0}")]
    InvalidManifest(String),
}
