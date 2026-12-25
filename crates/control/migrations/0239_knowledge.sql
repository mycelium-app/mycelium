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
