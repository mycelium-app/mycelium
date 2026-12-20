alter table user_settings add column team_roles_integration_id uuid references chat_tool_servers(id) on delete set null;
alter table user_settings add column team_roles_collection_id text;
