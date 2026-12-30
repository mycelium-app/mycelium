# Setup export

How another app, such as Mycelium Runtime, reads a person's assistants, schedules, agents on duty, projects and integrations out of Mycelium. It changes nothing in Mycelium. Available from Mycelium v0.34.225.

All addresses are under `<Mycelium>/api/v1`. JSON fields are in snake case and times are RFC 3339 in UTC.

## Permission

The app uses the device sign-in with the kind `setup`, in the same steps as [Memories export](MEMORIES-EXPORT.md#permission). A Mycelium older than v0.34.225 refuses the first request with a 4xx status, because it does not know the kind.

The token is sent as `Authorization: Bearer <token>`. It has one scope, `setup:export`, which opens the addresses below, every address of the [Chats export](CHATS-EXPORT.md#reading) and nothing else. It belongs to the person who approved it and expires after 24 hours. Keep it in memory only.

## Reading

| Address | Answer |
|---|---|
| `GET /export/setup` | The document below, whole |
| `GET /export/setup/assistants/{id}/files/{path}` | One file of an assistant, as bytes. At most 1 MiB a file and 25 MiB an assistant |
| `GET /attachments/{sha256}` | A picture that `picture` names |

Optional fields are null and lists are empty: no field is left out. Ignore fields you do not know.

```json
{
  "groups": [{"id": "uuid", "name": "Garden", "builtin": null}],
  "machines": [{"id": "uuid", "name": "atlas", "hostname": "atlas", "os": "linux", "removed": false}],
  "assistants": [{
    "id": "uuid", "name": "Planner", "description": "text or null", "group_id": "uuid or null",
    "builtin": "key of a built-in assistant, or null", "icon": "name or null", "colour": "name or null", "picture": "sha256 or null",
    "pinned": false, "archived_at": null, "created_at": "time", "keeps_todos": false,
    "instructions": "full text",
    "secrets": ["GITHUB_TOKEN"],
    "files": [{"path": "notes/standup.md", "size": 120, "sha256": "hex", "updated_at": "time"}],
    "actions": [{"id": "uuid", "name": "Weekly report", "prompt": "Report on {topic}", "pinned": true, "position": 0, "builtin": null, "machine_id": null,
      "inputs": [{"name": "topic", "kind": "text|date|choice", "options": [], "required": true, "default": null}],
      "model": {"agent": "claude", "model": "opus", "provider": "name of a chat model provider or null", "any_model": false}}]
  }],
  "schedules": [{
    "id": "uuid", "prompt": "text", "cron": "0 9 * * 1-5", "time_zone": "Europe/London", "each_run": "new|same", "paused": false, "created_at": "time", "next_run_at": "time", "last_run_at": null,
    "assistant_id": null, "action_id": null, "action_inputs": {"topic": "beans"},
    "agent_id": "chat ID of the agent it wakes, or null", "chat_id": "chat it belongs to, or null",
    "project_id": null, "machine_id": null, "folder": "/work/harbour or empty", "agent": "claude or null", "model": "opus or null", "any_model": "any_model, claude_any and so on, or null"
  }],
  "duties": [{
    "holder": {"kind": "assistant|agent", "id": "assistant ID or chat ID", "name": "Reviewer", "group_id": null, "project_id": null, "machine_id": null, "folder": null, "agent": null, "model": null},
    "text": "the duty",
    "role": {"id": "page ID or null", "name": "Reviewer", "text": "full Markdown of the role page"},
    "paused": false, "overseer": false, "wake_every_seconds": 7200, "wake_on": ["issue", "push", "ci_failure", "dependency_release"],
    "five_hour_limit": 80.0, "weekly_limit": 80.0, "daily_token_cap": 5000000,
    "project_ids": ["uuid"], "branch_prefix": "review/", "comment_write_up": true, "post_digest": true, "docker": false, "created_at": "time"
  }],
  "projects": [{
    "id": "uuid", "name": "Harbour", "group_id": null, "icon": null, "picture": null, "repository": "owner/name or null", "forge": "https://git.example.com or null",
    "test_command": null, "archived_at": null, "created_at": "time",
    "checkouts": [{"machine_id": "uuid", "path": "/work/harbour"}]
  }],
  "integrations": [{
    "id": "uuid", "name": "Zulip", "kind": "mcp, zulip, email, caldav and so on", "app": "known app of an mcp server, such as outline, or null",
    "address": "https://mcp.example.com/mcp", "address_shortened": false, "enabled": true, "tool_prefix": "zulip",
    "sign_in": "oauth|key|none",
    "preset": "ask_writes|ask_all|ask_all_edit|dont_ask",
    "ask": {"read": null, "write": true, "tools": {"send_message": false}},
    "edit": {"read": null, "write": null, "tools": {}},
    "tools": [{"name": "send_message", "kind": "read|write", "asks": true, "edits": false, "fields": ["channel", "text"]}],
    "blocks": {
      "cloud": false, "zero_retention": false, "eu": false, "local": false,
      "blocked_groups": ["uuid"], "only_groups": null,
      "limits": [{"group_id": "uuid", "blocked_tools": ["delete_message"], "fields": [{"field": "channel", "allowed": ["harbour"], "when_missing": "fill|refuse"}]}]
    }
  }]
}
```

- `asks` and `edits` of a tool are the result of `preset`, `ask` and `edit`. `edits` means the person can change the answer before the agent sees it.
- `only_groups` is a list when the integration is offered only in chosen groups.
- `machine_id` is the ID of an entry in `machines`. `removed` marks a machine that is no longer connected to Mycelium.
- `builtin` of a group or an assistant is the key of one that Mycelium makes by itself.
- An assistant that is in the Swarm has the group it was in before.
- Instructions are in `instructions`, not in `files`. They and the text of a role come from Artefacts while Mycelium uses Artefacts.
- `text` of a role is empty when its page no longer exists.

## What is left out

- Every saved secret: values, hints, account names and the settings of an integration. `secrets` holds only names.
- Whatever can hold a key in an address: user name, password, query and fragment. From the first part of the path that looks like a key, the rest is cut. Then `address_shortened` is true and the person has to enter the address again. The address is empty when the host itself looks like a key.
- Schedules the person has not confirmed, earlier runs, and the duties of archived assistants and chats.

Mycelium cannot tell whether a person typed a key into a file, a prompt, an instruction or a role. Those texts come as they are.

## Ending the sign-in and errors

As in the [Chats export](CHATS-EXPORT.md#ending-the-sign-in).
