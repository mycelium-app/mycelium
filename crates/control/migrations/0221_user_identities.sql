create table user_identities (
    issuer text not null,
    subject text not null,
    user_id uuid not null references users(id) on delete cascade,
    created_at timestamptz not null default now(),
    primary key (issuer, subject)
);

alter table conversations
    add column chat_system text,
    add column chat_tool_servers uuid[],
    add column client_tools jsonb not null default '[]';

create table client_tool_calls (
    conversation_id uuid not null references conversations(id) on delete cascade,
    call_id text not null,
    name text not null,
    arguments jsonb not null,
    state text not null default 'waiting' check (state in ('waiting', 'answered', 'expired')),
    created_at timestamptz not null default now(),
    primary key (conversation_id, call_id)
);
