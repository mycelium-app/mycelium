alter table model_providers add column hosted_in_eu boolean not null default false;

alter table integration_blocks
    drop constraint integration_blocks_scope_check,
    add constraint integration_blocks_scope_check check (scope in ('cloud', 'zdr', 'eu', 'local', 'group'));

insert into integration_blocks (server_id, scope)
select distinct b.server_id, added.scope
from integration_blocks b
cross join (values ('zdr'), ('eu')) added(scope)
where b.scope in ('cloud', 'local')
on conflict do nothing;
