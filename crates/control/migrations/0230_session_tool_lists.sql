alter table mcp_session_tokens add column tool_list bytea references tool_lists(hash);

update mcp_session_tokens t set tool_list = c.tool_list
from conversation_tool_lists c
where c.conversation_id = t.conversation_id and t.listed_tools_at is not null;
