# Lapidary

A self-hostable framework for building trackers. Trackers (movies/TV, GitHub
PRs, and eventually anything) are plugins over a shared core that provides
storage, indexing, full-text search, sync scheduling, and per-user tracking
state, all backed by a single Postgres database.

## Development

Requirements: Rust, Docker.

```sh
# start Postgres only
docker compose up -d postgres

# run the daemon locally against it
export DATABASE_URL=postgres://lapidary:lapidary@localhost:5434/lapidary
cargo run --bin lapidary
```

The daemon listens on `:8480` (`LAPIDARY_LISTEN` overrides). Health check at
`GET /healthz`.

## Deployment

The full stack (daemon plus Postgres) runs from the compose file:

```sh
POSTGRES_PASSWORD=change-me docker compose --profile full up -d
```

Tracking state is the only backup-critical data; catalog data can always be
re-imported by plugins.

## Workspace layout

- `crates/core`: storage, indexing, search, sync engine, tracking state
- `crates/plugin-api`: the plugin contract (manifest types, ctx API)
- `crates/daemon`: axum HTTP API, scheduler, web UI host
- `crates/plugins/movies`: movies/TV tracker (Rust, TMDB)
- `plugins/`: Steel tracker definitions (GitHub tracker)
