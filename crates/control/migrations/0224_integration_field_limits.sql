create table integration_field_limits (
    server_id uuid not null references chat_tool_servers(id) on delete cascade,
    group_id uuid not null references groups(id) on delete cascade,
    field text not null,
    allowed jsonb not null,
    when_missing text not null check (when_missing in ('fill', 'refuse')),
    check (when_missing = 'refuse' or jsonb_array_length(allowed) = 1),
    primary key (server_id, group_id, field)
);

create table integration_tool_blocks (
    server_id uuid not null references chat_tool_servers(id) on delete cascade,
    group_id uuid not null references groups(id) on delete cascade,
    tool text not null,
    primary key (server_id, group_id, tool)
);

alter table conversations add column chat_group_id uuid references groups(id) on delete set null;
