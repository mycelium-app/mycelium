alter table queued_prompts add column returned_event bigint references events(id) on delete cascade;
