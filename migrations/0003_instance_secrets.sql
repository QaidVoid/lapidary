-- Secret config values live apart from tracker_instances.config so read APIs
-- can return instance config without ever touching secrets.

create table instance_secrets (
    instance_id uuid primary key references tracker_instances(id) on delete cascade,
    secrets jsonb not null default '{}'
);
