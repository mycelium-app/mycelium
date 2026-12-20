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
