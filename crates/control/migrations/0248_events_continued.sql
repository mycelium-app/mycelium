-- no-transaction
create index concurrently if not exists events_continued on events (conversation_id, seq) where kind = 'continued';
