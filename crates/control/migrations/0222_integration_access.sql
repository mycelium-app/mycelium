alter table chat_tool_servers add column groups_chosen boolean not null default false;

update chat_tool_servers s set groups_chosen = true
where exists (select 1 from integration_groups g where g.server_id = s.id);

create table integration_blocks (
    server_id uuid not null references chat_tool_servers(id) on delete cascade,
    scope text not null check (scope in ('cloud', 'local', 'group')),
    group_id uuid references groups(id) on delete cascade,
    check ((scope = 'group') = (group_id is not null)),
    unique nulls not distinct (server_id, scope, group_id)
);
