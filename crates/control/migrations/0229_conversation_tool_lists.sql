create table tool_lists (
    hash bytea primary key,
    definitions jsonb not null
);

create table conversation_tool_lists (
    conversation_id uuid primary key references conversations(id) on delete cascade,
    tool_list bytea not null references tool_lists(hash)
);
