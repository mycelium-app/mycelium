create table error_reporting (
    id boolean primary key default true check (id),
    address text not null default '',
    api_token text,
    users_a_day integer not null default 5 check (users_a_day > 0),
    events_a_day integer not null default 50 check (events_a_day > 0),
    updated_at timestamptz not null default now()
);

insert into error_reporting default values;

create table error_reporting_parts (
    part text primary key check (part in ('server', 'web', 'desktop', 'android', 'node')),
    dsn text not null,
    updated_at timestamptz not null default now()
);

create table error_report_routes (
    id uuid primary key default gen_random_uuid(),
    owner uuid not null references users(id) on delete cascade,
    glitchtip_project text not null unique,
    project_id uuid not null references projects(id) on delete cascade,
    owner_conversation_id uuid references conversations(id) on delete set null,
    secret text not null,
    created_at timestamptz not null default now()
);

create table error_report_issues (
    route_id uuid not null references error_report_routes(id) on delete cascade,
    glitchtip_issue text not null,
    group_issue_id uuid references group_issues(id) on delete set null,
    held_until timestamptz,
    updated_at timestamptz not null default now(),
    primary key (route_id, glitchtip_issue)
);
