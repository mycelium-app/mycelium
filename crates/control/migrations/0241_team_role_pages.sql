alter table knowledge_collections add column builtin_key text check (builtin_key = 'swarm');
create unique index knowledge_collections_one_builtin on knowledge_collections (owner, builtin_key) where builtin_key is not null;

alter table knowledge_pages add column builtin_key text check (builtin_key = 'team');
create unique index knowledge_pages_one_builtin on knowledge_pages (collection_id, builtin_key) where builtin_key is not null;

alter table duties add column role_page_id uuid references knowledge_pages(id) on delete set null;
create index duties_role_page on duties (role_page_id) where role_page_id is not null;

create table team_role_copies (
    owner uuid primary key references users(id) on delete cascade,
    integration_id uuid references chat_tool_servers(id) on delete set null,
    collection_id text not null,
    retry_at timestamptz not null default now()
);

create function add_swarm_knowledge(person uuid) returns void language plpgsql as $$
declare
    swarm uuid;
begin
    insert into knowledge_collections (owner, name, restricted, builtin_key) values (person, 'Swarm', true, 'swarm') returning id into swarm;
    insert into knowledge_collection_groups (collection_id, group_id) select swarm, id from groups where owner = person and builtin_key = 'swarm';
    insert into knowledge_pages (collection_id, title, edited_by, builtin_key) values (swarm, 'Team', 'Mycelium', 'team');
end;
$$;

create function add_base_team_roles(person uuid) returns void language plpgsql as $$
begin
    insert into knowledge_pages (collection_id, parent_id, title, body, position, edited_by)
    select team.collection_id, team.id, base.title, base.body, (select coalesce(max(position) + 1, 0) from knowledge_pages where parent_id = team.id) + base.place, 'Mycelium'
    from knowledge_pages team
    join knowledge_collections c on c.id = team.collection_id and c.owner = person
    cross join (values
        (0, 'Patch scout', E'Prepares a tested patch and a write-up for open issues.\n\n## Duty\n\nFor each open issue in your projects, prepare a tested patch on its own branch and a write-up: the change, the test evidence and the directions you considered. Re-test prepared branches when main moves.\n\n## Defaults\n\n- Wake on: issue, push, ci\n- Every: 2 h\n- Branch prefix: scout/'),
        (1, 'Gardener', E'Tests dependency upgrades and fixes what they break.\n\n## Duty\n\nWhen a dependency releases a new version, upgrade it on its own branch, run the tests, fix what breaks and write up what changed.\n\n## Defaults\n\n- Wake on: dependency release, push\n- Every: 6 h\n- Branch prefix: gardener/'),
        (2, 'Scribe', E'Keeps docs and agent context current.\n\n## Duty\n\nWhen main moves, update the documentation and agent context files the change left out of date, on its own branch, with a write-up of what changed.\n\n## Defaults\n\n- Wake on: push\n- Every: 6 h\n- Branch prefix: scribe/'),
        (3, 'Flake hunter', E'Finds flaky tests and fixes their cause.\n\n## Duty\n\nWhen a CI run fails, find the tests that fail without a code change, reproduce the failure and fix its cause on its own branch, never by retrying or raising a timeout. Write up the evidence.\n\n## Defaults\n\n- Wake on: ci, push\n- Every: 6 h\n- Branch prefix: flake/')
    ) as base(place, title, body)
    where team.builtin_key = 'team'
      and not exists (select 1 from knowledge_pages taken where taken.parent_id = team.id and lower(taken.title) = lower(base.title));

    update duties d set role_page_id = (
        select p.id from knowledge_pages p
        join knowledge_pages team on team.id = p.parent_id and team.builtin_key = 'team'
        join knowledge_collections c on c.id = team.collection_id and c.owner = person
        where lower(p.title) = lower(trim(d.role))
        order by p.position, p.created_at, p.id limit 1)
    where d.owner = person and d.role is not null and d.role_page_id is null;
end;
$$;

create or replace function seed_swarm_group() returns trigger language plpgsql as $$
begin
    perform add_swarm_group(new.id);
    perform add_swarm_knowledge(new.id);
    perform add_base_team_roles(new.id);

    return new;
end;
$$;

select add_swarm_knowledge(id) from users;

insert into team_role_copies (owner, integration_id, collection_id)
select owner, team_roles_integration_id, team_roles_collection_id from user_settings
where team_roles_integration_id is not null and team_roles_collection_id is not null;

select add_base_team_roles(id) from users where not exists (select 1 from team_role_copies where owner = users.id);

alter table user_settings drop column team_roles_integration_id;
alter table user_settings drop column team_roles_collection_id;
