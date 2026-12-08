update assistants set archived_at = now() where builtin_key = 'voice' and archived_at is null;
