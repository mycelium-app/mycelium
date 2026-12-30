create table memories_connections (
    owner uuid primary key references users(id) on delete cascade,
    node_id uuid references nodes(id) on delete set null,
    token text,
    state text not null default 'idle' check (state in ('idle', 'waiting', 'connected')),
    error text,
    connected_at timestamptz,
    off_since timestamptz,
    in_use_since timestamptz,
    rules jsonb,
    group_places jsonb not null default '{}',
    choices jsonb not null default '{}',
    move_state text not null default 'idle' check (move_state in ('idle', 'moving', 'failed', 'cancelled', 'done')),
    move_error text,
    move_progress jsonb,
    created_at timestamptz not null default now()
);

create table memories_copy (
    owner uuid not null references users(id) on delete cascade,
    id uuid not null,
    original uuid,
    text text not null,
    group_id uuid,
    subject text not null,
    heading text not null,
    chat uuid,
    learned_at timestamptz not null,
    checked_at timestamptz,
    primary key (owner, id)
);

create index memories_copy_text_search on memories_copy using gin (to_tsvector('english', text));
create index memories_copy_original on memories_copy (owner, original);

create table memories_learned (
    id uuid primary key,
    owner uuid not null references users(id) on delete cascade,
    created_by text not null,
    conversation_id uuid references conversations(id) on delete set null,
    model text,
    agent text,
    node_id uuid references nodes(id) on delete set null,
    node_name text,
    account text,
    project_id uuid references projects(id) on delete set null,
    project_name text,
    message_seq bigint,
    tool_call_id text,
    text text not null,
    group_id uuid references groups(id) on delete set null,
    runtime_group uuid,
    every_group boolean not null,
    approved boolean not null default false,
    state text not null check (state in ('asking', 'declined', 'waiting', 'saved', 'refused')),
    saved_as uuid,
    reason text,
    learned_at timestamptz not null,
    decided_at timestamptz
);

create index memories_learned_state on memories_learned (owner, state);

create table memories_stayed (
    memory_id uuid primary key references memories(id) on delete cascade
);
