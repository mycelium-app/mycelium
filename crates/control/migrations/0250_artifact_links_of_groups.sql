alter table artifact_links add column group_id uuid references groups(id) on delete cascade;
alter table artifact_links drop constraint artifact_links_check;
alter table artifact_links add constraint artifact_links_one_target check (num_nonnulls(project_id, conversation_id, group_id) = 1);
create unique index artifact_links_group on artifact_links (artifact_id, group_id) where group_id is not null;

insert into artifact_links (artifact_id, group_id, permission)
select artifact_id, group_id, case when bool_or(permission = 'edit') then 'edit' else 'view' end
from (
    select l.artifact_id, l.permission, coalesce(
        (select p.group_id from projects p where p.id = l.project_id),
        (select a.group_id from conversations c join assistants a on a.id = c.assistant_id where c.id = l.conversation_id),
        (select coalesce(c.chat_group_id, conversation_group(c.cwd, c.node_id, c.project_id, c.owner)) from conversations c where c.id = l.conversation_id)
    ) as group_id
    from artifact_links l
) as held
where group_id is not null
group by artifact_id, group_id;
