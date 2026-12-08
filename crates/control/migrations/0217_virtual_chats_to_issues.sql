do $$
begin
    if to_regclass('virtual_chats') is null then
        return;
    end if;

    create temporary table virtual_chat_groups on commit drop as
    select c.id as chat_id, c.owner, a.conversation_id, a.name as assistant_name,
           coalesce(
               a.group_id,
               (select conversation_group(v.cwd, v.node_id, v.project_id, v.owner) from conversations v where v.id = a.conversation_id),
               (select g.id from groups g where g.owner = c.owner order by g.created_at, g.id limit 1)
           ) as group_id
    from virtual_chats c
    join assistants a on a.id = c.assistant_id;

    insert into groups (owner, name)
    select distinct owner, 'Assistants' from virtual_chat_groups where group_id is null
    on conflict (owner, name) do nothing;

    update virtual_chat_groups m set group_id = (select g.id from groups g where g.owner = m.owner and g.name = 'Assistants')
    where m.group_id is null;

    create temporary table virtual_chat_issues on commit drop as
    select c.id as chat_id, gen_random_uuid() as issue_id, m.group_id, m.conversation_id, m.assistant_name,
           coalesce((select max(i.number) from group_issues i where i.group_id = m.group_id), 0)
             + row_number() over (partition by m.group_id order by c.created_at, c.id) as number
    from virtual_chats c
    join virtual_chat_groups m on m.chat_id = c.id;

    insert into group_issues (id, owner, group_id, number, title, body, open, owner_conversation_id, created_at, updated_at, closed_at, read_at, type_id)
    select n.issue_id, c.owner, n.group_id, n.number, left(c.title, 256), coalesce(c.description, ''), c.closed_at is null, n.conversation_id,
           c.created_at, c.updated_at, c.closed_at, c.read_at,
           (select t.id from group_issue_types t where t.group_id = n.group_id and t.name = 'Task')
    from virtual_chats c
    join virtual_chat_issues n on n.chat_id = c.id;

    insert into group_issue_entries (issue_id, kind, author_conversation_id, author_name, author_is_assistant, body, created_at)
    select n.issue_id, 'comment',
           case when m.from_person then null else n.conversation_id end,
           case when m.from_person then null else n.assistant_name end,
           not m.from_person,
           concat_ws(e'\n\n', nullif(m.text, ''), (
               select string_agg(
                   case when file->>'media_type' like 'image/%' then '!' else '' end
                     || '[' || translate(file->>'name', e'[]\n', '   ') || '](/api/v1/attachments/' || (file->>'sha256') || ')',
                   e'\n' order by position)
               from jsonb_array_elements(m.attachments) with ordinality as files(file, position)
           )),
           m.created_at
    from virtual_messages m
    join virtual_chat_issues n on n.chat_id = m.chat_id
    where m.text <> '' or jsonb_array_length(m.attachments) > 0
    order by m.created_at, m.id;

    delete from queued_prompts where origin = 'virtual_chat';

    drop table virtual_messages;
    drop table virtual_chats;
end
$$;
