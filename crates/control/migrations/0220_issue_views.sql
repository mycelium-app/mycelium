create table issue_views (
    id uuid primary key default gen_random_uuid(),
    owner uuid not null references users(id) on delete cascade,
    name text not null,
    query text not null,
    position integer not null,
    created_at timestamptz not null default now()
);

create unique index issue_views_owner_name on issue_views (owner, lower(name));
create index issue_views_owner_position on issue_views (owner, position);
