create table group_issues (
    id uuid primary key default gen_random_uuid(),
    owner uuid not null references users(id) on delete cascade,
    group_id uuid not null references groups(id) on delete cascade,
    number integer not null,
    title text not null,
    body text not null default '',
    open boolean not null default true,
    status text not null default 'reported',
    labels text[] not null default '{}',
    project_id uuid references projects(id) on delete set null,
    owner_conversation_id uuid references conversations(id) on delete set null,
    release_estimate text,
    created_at timestamptz not null default now(),
    updated_at timestamptz not null default now(),
    closed_at timestamptz,
    read_at timestamptz,
    unique (group_id, number)
);

create index group_issues_by_owner on group_issues (owner, updated_at desc);

create table group_issue_entries (
    id uuid primary key default gen_random_uuid(),
    issue_id uuid not null references group_issues(id) on delete cascade,
    kind text not null,
    author_conversation_id uuid references conversations(id) on delete set null,
    author_name text,
    author_is_assistant boolean not null default false,
    body text not null default '',
    detail jsonb not null default '{}',
    created_at timestamptz not null default now(),
    edited_at timestamptz
);

create index group_issue_entries_by_issue on group_issue_entries (issue_id, created_at);
