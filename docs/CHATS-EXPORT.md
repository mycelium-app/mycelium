# Chats export

How another app, such as Mycelium Runtime, reads a person's groups, chats and pictures out of Mycelium. It changes nothing in Mycelium. Available from Mycelium v0.34.220.

All addresses are under `<Mycelium>/api/v1`. JSON fields are in snake case and times are RFC 3339 in UTC.

## Permission

The app uses the device sign-in with the kind `chats`, in the same steps as [Memories export](MEMORIES-EXPORT.md#permission). A Mycelium older than v0.34.220 refuses the first request with a 4xx status, because it does not know the kind.

The token is sent as `Authorization: Bearer <token>`. It has one scope, `chats:export`, which opens the addresses below and nothing else. It belongs to the person who approved it and expires after 24 hours. Keep it in memory only.

## Reading

| Address | Answer |
|---|---|
| `GET /groups` | The person's groups |
| `GET /conversations` | Every chat that is not archived, newest change first. `?archived=true` lists the archived ones |
| `GET /conversations/{id}` | One chat. `queued_messages` is the number of messages that still wait to be sent to the agent |
| `GET /conversations/{id}/events?after=<seq>&limit=<number>` | The chat's events with a higher `seq` than `after`, oldest first. Start with `after=0`. `limit` is at most 1000. Repeat with the last `seq` until the answer is empty |
| `GET /attachments/{sha256}` | A picture. The `attachments` of a `user_message` event hold its `sha256` |

- The output of some tool calls is shortened to its first line, as the Mycelium apps show it.
- Files that are not pictures are refused.
- The text of waiting messages cannot be read. A message that was sent once and went back to the queue is in the events, so `queued_messages` leaves it out.

## Ending the sign-in

When the import ends or is stopped, the app sends `POST <Mycelium>/auth/logout` with its token. This address is not under `/api/v1`. The answer is 204, and the token stops working at once. The person's other sign-ins and other apps' tokens keep working. Without this call the token ends after 24 hours.

## Errors

Every error is JSON with `error` and `message`.

| Status | `error` | When |
|---|---|---|
| 401 | `unauthorised` | The token expired, was revoked or is unknown |
| 403 | `scope_not_granted` | The token has another scope, this token was used at another address or to change something, or the file is not one of the person's pictures |
| 404 | `not_found` | The chat does not exist or belongs to somebody else |
