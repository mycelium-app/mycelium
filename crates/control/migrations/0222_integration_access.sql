create table integration_blocks (
    server_id uuid not null references chat_tool_servers(id) on delete cascade,
    scope text not null check (scope in ('cloud', 'local', 'group')),
    group_id uuid references groups(id) on delete cascade,
    check ((scope = 'group') = (group_id is not null)),
    unique nulls not distinct (server_id, scope, group_id)
);

insert into integration_blocks (server_id, scope, group_id)
select s.id, 'group', g.id
from chat_tool_servers s
join groups g on g.owner = s.owner
where exists (select 1 from integration_groups m where m.server_id = s.id)
  and not exists (select 1 from integration_groups m where m.server_id = s.id and m.group_id = g.id);

drop table integration_groups;
