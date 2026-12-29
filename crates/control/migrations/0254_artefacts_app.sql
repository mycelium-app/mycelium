create table artefacts_connections (
    owner uuid primary key references users(id) on delete cascade,
    origin text,
    network uuid not null default gen_random_uuid(),
    signing_key text not null,
    public_key jsonb not null,
    person_token text,
    network_token text,
    connected_at timestamptz,
    refused_at timestamptz,
    in_use_since timestamptz,
    move_state text not null default 'idle' check (move_state in ('idle', 'moving', 'failed', 'cancelled', 'done')),
    move_error text,
    move_progress jsonb,
    created_at timestamptz not null default now()
);

create table artefacts_suggestions (
    suggestion_id text primary key,
    owner uuid not null references users(id) on delete cascade,
    conversation_id uuid not null references conversations(id) on delete cascade,
    layer_name text not null,
    role boolean not null default false,
    created_at timestamptz not null default now(),
    told_at timestamptz
);

create table artefacts_copies (
    owner uuid primary key references users(id) on delete cascade,
    instructions jsonb not null default '[]',
    swarm jsonb not null default '[]',
    received_at timestamptz
);

alter table duties drop constraint duties_role_page_id_fkey;

create function forget_role_page() returns trigger language plpgsql as $$
begin
    update duties set role_page_id = null where role_page_id = old.id;

    return null;
end;
$$;

create trigger knowledge_pages_forget_role after delete on knowledge_pages for each row execute function forget_role_page();
