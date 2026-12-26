alter table duties drop constraint duties_pkey;
alter table duties
    alter column assistant_id drop not null,
    add constraint duties_assistant_id_key unique (assistant_id),
    add column conversation_id uuid unique references conversations(id) on delete cascade,
    add constraint duties_one_holder check (num_nonnulls(assistant_id, conversation_id) = 1),
    add constraint duties_overseer_is_an_assistant check (not swarm_overseer or assistant_id is not null),
    add column holder_id uuid generated always as (coalesce(assistant_id, conversation_id)) stored primary key,
    add column last_failed_at timestamptz,
    add column last_failure text,
    add column docker_approved_at timestamptz;

alter table duty_results drop constraint duty_results_pkey;
alter table duty_results
    alter column assistant_id drop not null,
    add column conversation_id uuid references conversations(id) on delete cascade,
    add constraint duty_results_one_holder check (num_nonnulls(assistant_id, conversation_id) = 1),
    add column holder_id uuid generated always as (coalesce(assistant_id, conversation_id)) stored,
    add primary key (holder_id, issue_id);

alter table schedules add column agent_conversation_id uuid references conversations(id) on delete cascade;
create index schedules_agent_conversation on schedules (agent_conversation_id) where agent_conversation_id is not null;

update schedules s set agent_conversation_id = c.id
from conversations c
where s.each_run = 'same' and s.assistant_id is null and c.id = s.conversation_id and c.managed_by is not null and c.assistant_id is null;

alter table assistant_changes
    drop constraint assistant_changes_kind_check,
    add constraint assistant_changes_kind_check check (kind in ('create', 'update', 'duty')),
    add column agent_id uuid,
    add column duty jsonb;

alter table group_connections drop constraint group_connections_messenger_id_fkey;
alter table message_proposals drop constraint message_proposals_messenger_id_fkey;
