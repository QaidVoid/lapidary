-- Baseline schema: users. Catalog and state tables arrive in later migrations.

create table users (
    id uuid primary key default gen_random_uuid(),
    username text not null unique,
    created_at timestamptz not null default now()
);

-- Single-user bootstrap; additional household users are created via the API.
insert into users (username) values ('default');
