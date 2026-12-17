create or replace function merge_project(duplicate uuid, survivor uuid) returns void
language plpgsql as $$
declare
    reference record;
begin
    update projects survivor_row
    set group_id = coalesce(survivor_row.group_id, duplicate_row.group_id),
        test_command = coalesce(survivor_row.test_command, duplicate_row.test_command)
    from projects duplicate_row
    where survivor_row.id = survivor and duplicate_row.id = duplicate;

    update projects survivor_row
    set icon = duplicate_row.icon, avatar_sha256 = duplicate_row.avatar_sha256, avatar_automatic = duplicate_row.avatar_automatic
    from projects duplicate_row
    where survivor_row.id = survivor and duplicate_row.id = duplicate
      and survivor_row.icon is null and survivor_row.avatar_sha256 is null
      and (duplicate_row.icon is not null or duplicate_row.avatar_sha256 is not null);

    delete from artifact_links held
    where held.project_id = duplicate
      and exists (select 1 from artifact_links kept where kept.project_id = survivor and kept.artifact_id = held.artifact_id);

    for reference in
        select constraint_row.conrelid::regclass as source, attribute.attname as source_column
        from pg_constraint constraint_row
        join pg_attribute attribute on attribute.attrelid = constraint_row.conrelid and attribute.attnum = constraint_row.conkey[1]
        where constraint_row.contype = 'f' and constraint_row.confrelid = 'projects'::regclass
    loop
        execute format('update %s set %I = $2 where %I = $1', reference.source, reference.source_column, reference.source_column) using duplicate, survivor;
    end loop;

    delete from projects where id = duplicate;
end
$$;
