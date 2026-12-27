with stale as (
    select w.id, w.target_id, a.conversation_id as current
    from watches w
    join conversations c on c.id = w.watcher_id
    join assistants a on a.id = c.assistant_id
    where w.kind = 'conversation' and w.ended_at is null and c.parent_id is null and a.archived_at is null and a.conversation_id <> c.id
)
update watches w set ended_at = now()
from stale
where w.id = stale.id
  and (
    stale.target_id = stale.current
    or exists (select 1 from watches held where held.watcher_id = stale.current and held.target_id = stale.target_id and held.kind = 'conversation' and held.ended_at is null)
    or exists (select 1 from stale other where other.current = stale.current and other.target_id = stale.target_id and other.id < stale.id)
  );

update watches w set watcher_id = a.conversation_id
from conversations c
join assistants a on a.id = c.assistant_id
where c.id = w.watcher_id and w.kind = 'conversation' and w.ended_at is null and c.parent_id is null and a.archived_at is null and a.conversation_id <> c.id;
