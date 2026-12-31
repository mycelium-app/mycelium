alter table working_copies add column summary jsonb;
update working_copies set summary = (copy - array['patch', 'bundle']) || jsonb_build_object('change_bytes', (coalesce(octet_length(copy->>'patch'), 0) + coalesce(octet_length(copy->>'bundle'), 0))::bigint * 3 / 4);
alter table working_copies alter column summary set not null;
