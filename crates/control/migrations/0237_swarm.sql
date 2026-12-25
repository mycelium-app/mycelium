create table swarm_posts (
    id uuid primary key default gen_random_uuid(),
    owner uuid not null references users(id) on delete cascade,
    author_kind text not null check (author_kind in ('agent', 'person')),
    assistant_id uuid references assistants(id) on delete set null,
    conversation_id uuid references conversations(id) on delete set null,
    author_name text not null,
    group_id uuid references groups(id) on delete set null,
    project_id uuid references projects(id) on delete set null,
    text text not null check (length(text) between 1 and 4000),
    created_at timestamptz not null default now()
);

create index swarm_posts_owner on swarm_posts (owner, created_at desc);

alter table duties add column swarm_overseer boolean not null default false;
alter table duties add column owner uuid references users(id) on delete cascade;
update duties d set owner = a.owner from assistants a where a.id = d.assistant_id;
create unique index duties_one_swarm_overseer on duties (owner) where swarm_overseer;

alter table group_connections add column messenger_id uuid references assistants(id) on delete set null;

alter table user_settings add column swarm_daily_token_cap bigint not null default 5000000 check (swarm_daily_token_cap > 0);

create table swarm_agents (
    conversation_id uuid primary key references conversations(id) on delete cascade,
    owner uuid not null references users(id) on delete cascade,
    started_by_conversation uuid references conversations(id) on delete set null,
    reason text not null,
    created_at timestamptz not null default now()
);

alter table message_proposals drop constraint message_proposals_state_check;
alter table message_proposals add constraint message_proposals_state_check check (state in ('proposed', 'sent', 'declined', 'withdrawn', 'superseded', 'held'));
alter table message_proposals add column held_reason text;
alter table message_proposals add column messenger_id uuid references assistants(id) on delete set null;

alter table conversations add column left_swarm_at timestamptz;

alter table groups add column in_swarm boolean not null default false;

create table swarm_group_budgets (
    owner uuid not null references users(id) on delete cascade,
    group_id uuid not null references groups(id) on delete cascade,
    daily_tokens bigint not null check (daily_tokens > 0),
    primary key (owner, group_id)
);

create table swarm_holds (
    conversation_id uuid primary key references conversations(id) on delete cascade,
    held_at timestamptz not null default now(),
    holds_queue boolean not null,
    carries_on boolean not null default false,
    lifts_at timestamptz
);
