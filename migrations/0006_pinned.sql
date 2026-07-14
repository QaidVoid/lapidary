-- On-demand imports are pinned: list syncs never re-see them, so generation
-- sweeps must leave them alone.

alter table entities add column pinned boolean not null default false;
