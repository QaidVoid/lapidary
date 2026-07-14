-- Tracking state: per-user, keyed by entity, never written by sync.
-- The RESTRICT foreign keys are the hard-delete guard: an entity referenced
-- by any state cannot be hard-deleted.

create table entity_state (
    user_id uuid not null references users(id) on delete cascade,
    entity_id uuid not null references entities(id) on delete restrict,
    status text,
    rating numeric,
    progress jsonb,
    notes text,
    custom jsonb not null default '{}',
    started_at timestamptz,
    finished_at timestamptz,
    updated_at timestamptz not null default now(),
    primary key (user_id, entity_id)
);

create index entity_state_status_idx on entity_state (user_id, status);

create table entity_tags (
    user_id uuid not null references users(id) on delete cascade,
    entity_id uuid not null references entities(id) on delete restrict,
    tag text not null,
    primary key (user_id, entity_id, tag)
);

create index entity_tags_tag_idx on entity_tags (user_id, tag);
