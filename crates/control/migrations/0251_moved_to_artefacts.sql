alter table device_codes drop constraint device_codes_kind_check;
alter table device_codes add constraint device_codes_kind_check check (kind in ('node', 'client', 'export'));

create table moved_to_artefacts (
    owner uuid primary key references users(id) on delete cascade,
    host text not null,
    moved_at timestamptz not null default now()
);

create function artefact_changes_key(person uuid) returns bigint language sql immutable as $$ select hashtextextended('moved_to_artefacts:' || person::text, 0) $$;

create function refuse_moved_change() returns trigger language plpgsql as $$
declare
    payload jsonb;
    holder uuid;
begin
    if pg_trigger_depth() > 1 or coalesce(current_setting('mycelium.keeps_content', true), '') = 'on' then
        if tg_op = 'DELETE' then
            return old;
        end if;

        return new;
    end if;

    if tg_op = 'DELETE' then
        payload := to_jsonb(old);
    else
        payload := to_jsonb(new);
    end if;

    if tg_argv[0] = 'owner' then
        holder := (payload ->> 'owner')::uuid;
    elsif tg_argv[0] = 'artifact' then
        holder := (select owner from artifacts where id = (payload ->> 'artifact_id')::uuid);
    elsif tg_argv[0] = 'collection' then
        holder := (select owner from knowledge_collections where id = (payload ->> 'collection_id')::uuid);
    elsif tg_argv[0] = 'author' then
        holder := (payload ->> 'author')::uuid;
    elsif tg_argv[0] = 'assistant' then
        holder := (select owner from assistants where id = (payload ->> 'assistant_id')::uuid);
    end if;

    if holder is null then
        if tg_op = 'DELETE' then
            return old;
        end if;

        return new;
    end if;

    perform pg_advisory_xact_lock_shared(artefact_changes_key(holder));

    if exists (select 1 from moved_to_artefacts where owner = holder) then
        raise exception 'moved_to_artefacts' using errcode = 'MYC01';
    end if;

    if tg_op = 'DELETE' then
        return old;
    end if;

    return new;
end;
$$;

create trigger artifacts_moved before insert or update or delete on artifacts for each row execute function refuse_moved_change('owner');
create trigger artifact_comments_moved before insert or update or delete on artifact_comments for each row execute function refuse_moved_change('artifact');
create trigger artifact_data_moved before insert or update or delete on artifact_data for each row execute function refuse_moved_change('artifact');
create trigger artifact_links_moved before insert or update or delete on artifact_links for each row execute function refuse_moved_change('artifact');
create trigger artifact_versions_moved before insert or delete on artifact_versions for each row execute function refuse_moved_change('artifact');
create trigger artifact_access_requests_moved before insert on artifact_access_requests for each row execute function refuse_moved_change('owner');
create trigger knowledge_collections_moved before insert or update or delete on knowledge_collections for each row execute function refuse_moved_change('owner');
create trigger knowledge_collection_groups_moved before insert or update or delete on knowledge_collection_groups for each row execute function refuse_moved_change('collection');
create trigger knowledge_pages_moved before insert or update or delete on knowledge_pages for each row execute function refuse_moved_change('collection');
create trigger instruction_versions_moved before insert on instruction_versions for each row when (new.layer not like 'assistant:%') execute function refuse_moved_change('author');
create trigger instruction_proposals_insert_moved before insert on instruction_proposals for each row execute function refuse_moved_change('owner');
create trigger instruction_proposals_update_moved before update on instruction_proposals for each row when (new.state in ('approved', 'superseded') and new.state is distinct from old.state) execute function refuse_moved_change('owner');
create trigger assistant_files_update_moved before update on assistant_files for each row when (old.path = 'AGENTS.md' and new.sha256 is distinct from old.sha256) execute function refuse_moved_change('assistant');
create trigger assistant_files_delete_moved before delete on assistant_files for each row when (old.path = 'AGENTS.md') execute function refuse_moved_change('assistant');
