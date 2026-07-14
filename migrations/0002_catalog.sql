-- Catalog storage: tracker instances, entities, and edges.

create table tracker_instances (
    id uuid primary key default gen_random_uuid(),
    plugin_id text not null,
    name text not null unique,
    config jsonb not null default '{}',
    created_at timestamptz not null default now()
);

create table entities (
    id uuid primary key default gen_random_uuid(),
    instance_id uuid not null references tracker_instances(id) on delete cascade,
    kind text not null,
    external_id text not null,
    fields jsonb not null default '{}',
    search tsvector,
    -- Sync-generation bookkeeping for upstream-deletion detection.
    last_seen_generation bigint not null default 0,
    tombstoned_at timestamptz,
    created_at timestamptz not null default now(),
    updated_at timestamptz not null default now(),
    unique (instance_id, external_id)
);

create index entities_instance_kind_idx on entities (instance_id, kind);
create index entities_search_idx on entities using gin (search);

create table edges (
    from_entity uuid not null references entities(id) on delete cascade,
    kind text not null,
    to_entity uuid not null references entities(id) on delete cascade,
    primary key (from_entity, kind, to_entity)
);

create index edges_to_idx on edges (to_entity, kind);
