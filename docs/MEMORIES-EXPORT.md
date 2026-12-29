# Memories export

How the Memories app reads a person's memories out of Mycelium. It changes nothing in Mycelium. Available from Mycelium v0.34.219.

All addresses are under `<Mycelium>/api/v1`. JSON fields are in snake case and times are RFC 3339 in UTC.

## Permission

The app uses the device sign-in with the kind `memories`.

1. It sends `POST /device` with `{"kind": "memories", "label": "Memories", "hostname": "<machine the app runs on>", "os": "", "arch": ""}`. The answer holds `device_code`, `user_code`, `verification_uri`, `verification_uri_complete`, `interval` and `expires_in` (both in seconds).
2. The person opens `verification_uri_complete` in a browser and approves. The page shows the label, the hostname and the address the request came from.
3. It sends `POST /device/token` with `{"device_code": "<device_code>"}` every `interval` seconds. Until the person answers, the answer is 400 with `error` set to `authorization_pending`. `access_denied` and `expired_token` end the sign-in. After approval the answer is 200 with `{"kind": "memories", "id": "<uuid>", "token": "<token>"}`, once.

A Mycelium older than v0.34.219 refuses the first request with a 4xx status, because it does not know the kind.

The token is sent as `Authorization: Bearer <token>`. It has one scope, `memories:export`, which opens the addresses below and nothing else. It belongs to the person who approved it and expires after 24 hours. Keep it in memory only.

## Reading

`GET /export/memories` answers with the oldest memories first, at most 500 at a time:

```json
{
  "memories": [
    {
      "id": "3f0c5a52-7f0e-4a53-9d0c-0d1f5c1b7a11",
      "text": "Releases are cut from main with one tag.",
      "global": false,
      "groups": [{ "id": "8a4e2a0e-52b5-4b8e-8f5e-2b1f0a6f9c22", "name": "Work" }],
      "project": "harbour",
      "bank": null,
      "models": "cloud",
      "author": { "agent": "claude", "model": "opus", "chat_id": "c20b7f0e-3d0a-4a86-9a55-0c4c1c0f7e55", "chat": "Plan the release" },
      "created_at": "2026-11-02T09:00:00Z",
      "updated_at": "2026-11-04T09:00:00Z"
    }
  ],
  "next": null
}
```

When `next` is a string, more memories follow: send the same request with `?after=<next>`, and repeat until `next` is `null`. Treat `next` as opaque. A memory written during the read appears at the end.

- **`global`** is true when every group and every chat without a group can read the memory. `groups` is then empty.
- **`groups`** lists the groups that can read it otherwise. Both `global` false and `groups` empty means that its group was deleted, and no agent can read it by group any more.
- **`id`** is the same in every export.
- **`project`** is the name of the project the memory was written in, or `null`.
- **`bank`** is the name of the memory bank that holds it, or `null`. For a memory in a bank, `global` and `groups` are those of the bank.
- **`models`** is the least private kind of model that may read it: `private` (private or on-device models only), `zdr` (models with zero data retention, or stricter) or `cloud` (any model). It is `cloud` without a bank. An app that cannot keep this limit must not let agents read a memory whose value is not `cloud`.
- **`author`** is the agent that wrote it: only agents write memories in Mycelium, and a person can edit one. Each field can be `null`. `chat_id` and `chat` are the id and title of the conversation it was written in, and `chat_id` is `null` once that conversation is deleted.
- Forgotten memories do not exist in Mycelium any more, so they are never listed.
- The signed-in account that wrote a memory is an email address. It is not in the answer.

## Ending the sign-in

From Mycelium v0.34.220, the app can send `POST <Mycelium>/auth/logout` with its token when the import ends or is stopped. This address is not under `/api/v1`. The answer is 204, and the token stops working at once. The person's other sign-ins and other apps' tokens keep working. An older Mycelium answers 403, and the token then ends after 24 hours.

## Errors

Every error is JSON with `error` and `message`.

| Status | `error` | When |
|---|---|---|
| 400 | `after_invalid` | `after` is not a value from `next` |
| 401 | `unauthorised` | The token expired, was revoked or is unknown |
| 403 | `scope_not_granted` | The token has another scope, or this token was used at another address |
