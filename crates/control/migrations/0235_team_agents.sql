create table duties (
    assistant_id uuid primary key references assistants(id) on delete cascade,
    text text not null,
    role text,
    state text not null default 'sleeping' check (state in ('sleeping', 'working', 'waiting_for_quota', 'paused')),
    paused boolean not null default false,
    sleep_until timestamptz,
    wake_reason text,
    reason text,
    wake_every_seconds integer not null default 7200 check (wake_every_seconds >= 60),
    five_hour_limit double precision not null default 50 check (five_hour_limit between 0 and 100),
    weekly_limit double precision not null default 70 check (weekly_limit between 0 and 100),
    daily_token_cap bigint not null default 3000000 check (daily_token_cap > 0),
    wake_on text[] not null default '{}',
    project_ids uuid[] not null default '{}',
    branch_prefix text not null check (branch_prefix ~ '^[a-z0-9][a-z0-9._-]*/$'),
    wake_detail text,
    pending_wake text,
    round_started_at timestamptz,
    digest_posted_at timestamptz,
    comment_write_up boolean not null default true,
    post_digest boolean not null default true,
    created_at timestamptz not null default now(),
    updated_at timestamptz not null default now()
);

create index duties_due on duties (sleep_until) where state in ('sleeping', 'waiting_for_quota');

create table duty_dependency_versions (
    forge_id uuid not null references forges(id) on delete cascade,
    repository text not null,
    ecosystem text not null check (ecosystem in ('npm', 'crates')),
    name text not null,
    version text not null,
    checked_at timestamptz not null default now(),
    primary key (forge_id, repository, ecosystem, name)
);

create table duty_forge_marks (
    forge_id uuid not null references forges(id) on delete cascade,
    repository text not null,
    head text,
    failed_run text,
    issues_seen_at timestamptz,
    checked_at timestamptz not null default now(),
    primary key (forge_id, repository)
);

create table duty_results (
    assistant_id uuid not null references assistants(id) on delete cascade,
    issue_id uuid not null references group_issues(id) on delete cascade,
    branch text,
    state text not null check (state in ('ready', 'retesting', 'stale', 'write_up')),
    summary text not null,
    write_up text not null,
    write_up_entry_id uuid references group_issue_entries(id) on delete set null,
    created_at timestamptz not null default now(),
    updated_at timestamptz not null default now(),
    primary key (assistant_id, issue_id)
);
