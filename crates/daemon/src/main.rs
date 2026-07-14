//! Lapidary daemon entry point: connects to Postgres, registers plugins,
//! starts the sync scheduler, and serves the HTTP API.

mod api;

use std::sync::Arc;

use anyhow::Context;
use lapidary_core::registry::Registry;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let database_url =
        std::env::var("DATABASE_URL").context("DATABASE_URL must be set")?;
    let listen_addr =
        std::env::var("LAPIDARY_LISTEN").unwrap_or_else(|_| "0.0.0.0:8480".into());

    let pool = lapidary_core::db::connect(&database_url)
        .await
        .context("failed to connect to Postgres")?;
    lapidary_core::db::migrate(&pool)
        .await
        .context("failed to run migrations")?;

    let mut registry = Registry::new();
    registry
        .register(&pool, Arc::new(lapidary_plugin_movies::MoviesPlugin))
        .await
        .context("failed to register movies plugin")?;

    let plugins_dir =
        std::env::var("LAPIDARY_PLUGINS_DIR").unwrap_or_else(|_| "plugins".into());
    for tracker in lapidary_steel_host::load_dir(std::path::Path::new(&plugins_dir))
        .context("failed to load steel plugins")?
    {
        let id = lapidary_plugin_api::Tracker::manifest(tracker.as_ref()).id;
        registry
            .register(&pool, tracker)
            .await
            .with_context(|| format!("failed to register steel plugin `{id}`"))?;
        tracing::info!(plugin = %id, "registered steel plugin");
    }

    let state = api::AppState { pool, registry: Arc::new(registry) };

    tokio::spawn(api::scheduler(state.clone()));

    let ui_dist = std::env::var("LAPIDARY_UI_DIST").unwrap_or_else(|_| "ui/dist".into());
    let app = api::router(state, &ui_dist);
    tracing::info!(%listen_addr, "lapidary listening");
    let listener = tokio::net::TcpListener::bind(&listen_addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    tokio::signal::ctrl_c().await.ok();
}
