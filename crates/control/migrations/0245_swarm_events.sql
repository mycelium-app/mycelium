create table swarm_events (
    id bigint generated always as identity primary key,
    owner uuid not null references users(id) on delete cascade,
    assistant_id uuid references assistants(id) on delete cascade,
    conversation_id uuid references conversations(id) on delete cascade,
    kind text not null check (kind in ('start', 'stop', 'pause', 'resume', 'archive', 'restore', 'manage', 'leave', 'move', 'flag', 'unflag')),
    manager_id uuid,
    runner jsonb,
    created_at timestamptz not null default now(),
    check (num_nonnulls(assistant_id, conversation_id) = 1)
);

create index swarm_events_owner on swarm_events (owner, created_at, id);
create index swarm_events_assistant on swarm_events (assistant_id) where assistant_id is not null;
create index swarm_events_conversation on swarm_events (conversation_id) where conversation_id is not null;

create function swarm_agent_id(conversation uuid) returns uuid language sql stable as $$
    select coalesce(assistant_id, id) from conversations where id = conversation
$$;

create function log_swarm_event(conversation uuid, event text, manager uuid default null) returns void language sql as $$
    insert into swarm_events (owner, assistant_id, conversation_id, kind, manager_id)
    select owner, assistant_id, case when assistant_id is null then id end, event, swarm_agent_id(manager) from conversations where id = conversation
$$;

create function log_conversation_swarm_events() returns trigger language plpgsql as $$
begin
    if (new.agent, new.account, new.provider_id) is distinct from (old.agent, old.account, old.provider_id) or (old.model is not null and new.model is distinct from old.model) then
        insert into swarm_events (owner, assistant_id, conversation_id, kind, runner)
        values (new.owner, new.assistant_id, case when new.assistant_id is null then new.id end, 'move', jsonb_build_object('agent', new.agent, 'account', new.account, 'provider_id', new.provider_id, 'model', new.model));
    end if;

    if new.assistant_id is not null then
        return null;
    end if;

    if (new.archived_at is null) <> (old.archived_at is null) then
        perform log_swarm_event(new.id, case when new.archived_at is null then 'restore' else 'archive' end);
    end if;

    if new.left_swarm_at is not null and new.left_swarm_at is distinct from old.left_swarm_at then
        perform log_swarm_event(new.id, 'leave');
    elsif new.managed_by is distinct from old.managed_by then
        perform log_swarm_event(new.id, 'manage', new.managed_by);
    end if;

    if (new.flagged_at is null) <> (old.flagged_at is null) then
        perform log_swarm_event(new.id, case when new.flagged_at is null then 'unflag' else 'flag' end);
    end if;

    return null;
end
$$;

create trigger conversations_log_swarm_events after update of agent, account, provider_id, model, archived_at, left_swarm_at, managed_by, flagged_at on conversations
for each row when (
    (new.agent, new.account, new.provider_id, new.model, new.archived_at, new.left_swarm_at, new.managed_by, new.flagged_at)
    is distinct from (old.agent, old.account, old.provider_id, old.model, old.archived_at, old.left_swarm_at, old.managed_by, old.flagged_at)
) execute function log_conversation_swarm_events();

create function log_swarm_start() returns trigger language plpgsql as $$
begin
    perform log_swarm_event(new.conversation_id, 'start', new.started_by_conversation);

    return null;
end
$$;

create trigger swarm_agents_log_start after insert on swarm_agents for each row execute function log_swarm_start();

create function log_swarm_hold() returns trigger language plpgsql as $$
declare
    was_held boolean := tg_op <> 'INSERT' and old.holds_queue;
    is_held boolean := tg_op <> 'DELETE' and new.holds_queue;
begin
    if was_held <> is_held then
        perform log_swarm_event(case when tg_op = 'DELETE' then old.conversation_id else new.conversation_id end, case when is_held then 'pause' else 'resume' end);
    end if;

    return null;
end
$$;

create trigger swarm_holds_log_pause after insert or update or delete on swarm_holds for each row execute function log_swarm_hold();

create function log_duty_pause() returns trigger language plpgsql as $$
begin
    insert into swarm_events (owner, assistant_id, conversation_id, kind)
    select holder.owner, holder.assistant_id, holder.conversation_id, case when new.paused then 'pause' else 'resume' end
    from (
        select owner, id as assistant_id, null::uuid as conversation_id from assistants where id = old.assistant_id
        union all
        select owner, null, id from conversations where id = old.conversation_id
    ) holder;

    return null;
end
$$;

create trigger duties_log_pause after update of paused on duties for each row when (new.paused <> old.paused) execute function log_duty_pause();

create trigger duties_log_removal after delete on duties for each row when (old.paused) execute function log_duty_pause();

create function log_assistant_archive() returns trigger language plpgsql as $$
begin
    insert into swarm_events (owner, assistant_id, kind) values (new.owner, new.id, case when new.archived_at is null then 'restore' else 'archive' end);

    return null;
end
$$;

create trigger assistants_log_archive after update of archived_at on assistants
for each row when ((new.archived_at is null) <> (old.archived_at is null)) execute function log_assistant_archive();

insert into swarm_events (owner, assistant_id, conversation_id, kind, manager_id, created_at)
with began as (
    select owner, min(created_at) as at from (select owner, created_at from swarm_posts union all select owner, created_at from swarm_agents) recorded group by owner
), known as (
    select s.conversation_id, 'start' as kind, s.started_by_conversation as manager, s.created_at as at from swarm_agents s
    union all select id, 'manage', managed_by, now() from conversations where managed_by is not null and archived_at is null
    union all select id, 'leave', null, left_swarm_at from conversations where left_swarm_at is not null
    union all select id, 'flag', null, flagged_at from conversations where flagged_at is not null and assistant_id is null
    union all select id, 'archive', null, archived_at from conversations where archived_at is not null and assistant_id is null
    union all select conversation_id, 'pause', null, held_at from swarm_holds where holds_queue
)
select c.owner, c.assistant_id, case when c.assistant_id is null then c.id end, known.kind, swarm_agent_id(known.manager), known.at
from known join conversations c on c.id = known.conversation_id left join began on began.owner = c.owner
where known.kind = 'manage' or known.at >= began.at
union all
select a.owner, a.id, null, 'archive', null, a.archived_at from assistants a join began on began.owner = a.owner where a.archived_at >= began.at
union all
select a.owner, a.id, null, 'pause', null, now() from duties d join assistants a on a.id = d.assistant_id where d.paused
order by 6;
