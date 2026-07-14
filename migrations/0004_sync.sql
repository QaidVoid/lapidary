-- Sync engine: per-instance scheduling state, cursors, generations, and run
-- records.

alter table tracker_instances
    add column sync_interval_seconds integer not null default 3600,
    add column sync_cursor jsonb,
    add column current_generation bigint not null default 0,
    add column tombstone_after_generations integer not null default 3;

create table sync_runs (
    id uuid primary key default gen_random_uuid(),
    instance_id uuid not null references tracker_instances(id) on delete cascade,
    started_at timestamptz not null default now(),
    finished_at timestamptz,
    status text not null default 'running' check (status in ('running', 'succeeded', 'failed')),
    error text,
    entities_upserted bigint not null default 0,
    edges_linked bigint not null default 0,
    entities_tombstoned bigint not null default 0
);

create index sync_runs_instance_idx on sync_runs (instance_id, started_at desc);
