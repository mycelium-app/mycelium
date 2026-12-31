delete from device_codes where kind = 'export';
alter table device_codes drop constraint device_codes_kind_check;
alter table device_codes add constraint device_codes_kind_check check (kind in ('node', 'client', 'memories', 'chats', 'setup'));
