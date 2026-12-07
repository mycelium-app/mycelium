create table group_issue_drafts (
    owner uuid primary key references users(id) on delete cascade,
    group_id uuid references groups(id) on delete set null,
    title text not null default '',
    body text not null default '',
    labels text[] not null default '{}',
    project_id uuid references projects(id) on delete set null,
    updated_at timestamptz not null default now()
);
