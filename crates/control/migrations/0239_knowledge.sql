create table knowledge_collections (
    id uuid primary key default gen_random_uuid(),
    owner uuid not null references users(id) on delete cascade,
    name text not null check (length(name) between 1 and 200),
    restricted boolean not null default false,
    position integer not null default 0,
    created_at timestamptz not null default now()
);

create index knowledge_collections_owner on knowledge_collections (owner, position);

create table knowledge_collection_groups (
    collection_id uuid not null references knowledge_collections(id) on delete cascade,
    group_id uuid not null references groups(id) on delete cascade,
    primary key (collection_id, group_id)
);

create table knowledge_pages (
    id uuid primary key default gen_random_uuid(),
    collection_id uuid not null references knowledge_collections(id) on delete cascade,
    parent_id uuid references knowledge_pages(id) on delete cascade,
    title text not null check (length(title) between 1 and 300),
    body text not null default '' check (length(body) <= 1000000),
    position integer not null default 0,
    edited_by text not null,
    edited_at timestamptz not null default now(),
    created_at timestamptz not null default now(),
    search tsvector generated always as (setweight(to_tsvector('english', title), 'A') || setweight(to_tsvector('english', left(body, 250000)), 'B')) stored
);

create index knowledge_pages_tree on knowledge_pages (collection_id, parent_id, position);
create index knowledge_pages_search on knowledge_pages using gin (search);

create table artifact_texts (
    artifact_id uuid primary key references artifacts(id) on delete cascade,
    version integer not null,
    body text not null,
    search tsvector generated always as (setweight(to_tsvector('english', left(body, 250000)), 'B')) stored
);

alter table assistants add column instructions_layer text;

alter table groups add column builtin_key text check (builtin_key = 'swarm');
alter table groups add constraint groups_builtin_not_in_swarm check (builtin_key is null or not in_swarm);
create unique index groups_one_builtin on groups (owner, builtin_key) where builtin_key is not null;

alter table assistants add column group_before_swarm uuid references groups(id) on delete set null;

create function add_swarm_group(person uuid) returns void language sql as $$
    insert into groups (owner, name, builtin_key)
    select person, candidate.name, 'swarm'
    from (select 'Swarm' as name, 1 as position union all select 'Swarm-' || number, number from generate_series(2, 1000) as number) candidate
    where not exists (select 1 from groups taken where taken.owner = person and lower(taken.name) = lower(candidate.name))
    order by candidate.position limit 1;
$$;

create function seed_swarm_group() returns trigger language plpgsql as $$
begin
    perform add_swarm_group(new.id);

    return new;
end;
$$;

create trigger users_seed_swarm_group after insert on users for each row execute function seed_swarm_group();

select add_swarm_group(id) from users;

update assistants a set group_before_swarm = a.group_id, group_id = g.id
from duties d join groups g on g.owner = d.owner and g.builtin_key = 'swarm'
where d.assistant_id = a.id and d.swarm_overseer;
