create table group_issue_types (
    id uuid primary key default gen_random_uuid(),
    group_id uuid not null references groups(id) on delete cascade,
    name text not null,
    colour text not null,
    position integer not null,
    created_at timestamptz not null default now()
);

create unique index group_issue_types_by_name on group_issue_types (group_id, lower(name));

create function seed_group_issue_types() returns trigger language plpgsql as $$
begin
    insert into group_issue_types (group_id, name, colour, position)
    values (new.id, 'Bug', 'rose', 0), (new.id, 'Feature', 'violet', 1), (new.id, 'Task', 'blue', 2);

    return new;
end;
$$;

create trigger groups_seed_issue_types after insert on groups for each row execute function seed_group_issue_types();

insert into group_issue_types (group_id, name, colour, position)
select g.id, seed.name, seed.colour, seed.position
from groups g cross join (values ('Bug', 'rose', 0), ('Feature', 'violet', 1), ('Task', 'blue', 2)) as seed (name, colour, position);

alter table group_issues add column type_id uuid references group_issue_types(id);
update group_issues i set type_id = t.id from group_issue_types t where t.group_id = i.group_id and t.name = 'Task';
alter table group_issues alter column type_id set not null;

alter table group_issues add column parent_id uuid references group_issues(id) on delete set null;
alter table group_issues add column collapsed boolean not null default false;
alter table group_issues add column author_conversation_id uuid references conversations(id) on delete set null;
alter table group_issues add column author_name text;

create index group_issues_by_parent on group_issues (parent_id) where parent_id is not null;

create table group_issue_blocks (
    blocker_id uuid not null references group_issues(id) on delete cascade,
    blocked_id uuid not null references group_issues(id) on delete cascade,
    created_at timestamptz not null default now(),
    primary key (blocker_id, blocked_id),
    check (blocker_id <> blocked_id)
);

create index group_issue_blocks_by_blocked on group_issue_blocks (blocked_id);

alter table group_issue_drafts add column type_id uuid references group_issue_types(id) on delete set null;
