create table working_copies (
    conversation_id uuid primary key references conversations(id) on delete cascade,
    node_id uuid not null references nodes(id) on delete cascade,
    copy jsonb not null,
    taken_at timestamptz not null default now()
);

create table standby_copies (
    conversation_id uuid not null references conversations(id) on delete cascade,
    node_id uuid not null references nodes(id) on delete cascade,
    session_id text not null,
    bytes bigint not null,
    taken_at timestamptz not null,
    primary key (conversation_id, node_id)
);

create table left_behind (
    conversation_id uuid not null references conversations(id) on delete cascade,
    node_id uuid not null references nodes(id) on delete cascade,
    branch text not null,
    changed_files bigint not null,
    base text,
    patch text,
    commit text,
    left_at timestamptz not null default now(),
    primary key (conversation_id, branch)
);

create table handovers (
    id bigserial primary key,
    conversation_id uuid not null references conversations(id) on delete cascade,
    from_node_id uuid not null,
    to_node_id uuid not null,
    from_offline_node boolean not null,
    from_ready_copy boolean not null,
    ready_ms integer not null,
    running_ms integer not null,
    copied_at timestamptz not null default now(),
    moved_at timestamptz not null default now()
);

create index handovers_moved_at on handovers (moved_at);

alter table conversations add column hand_over_by_itself boolean not null default false;

create table sync_pauses (
    conversation_id uuid primary key references conversations(id) on delete cascade,
    node_id uuid not null references nodes(id) on delete cascade,
    paused jsonb not null,
    paused_at timestamptz not null default now()
);

alter table projects add column sync_limit_bytes bigint not null default 67108864, add column sync_left_out text[] not null default '{}';
