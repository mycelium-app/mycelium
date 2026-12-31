# Changelog

## v0.34.232

- Settings, Instructions no longer waits for your list of forges before it shows. v0.34.231 made it wait.
- An app can no longer ask for the sign-in that was made for the first import into Artefacts. Nothing used it: Mycelium gives Artefacts its access itself when you move.

## v0.34.231

- Settings, Instructions appears in one piece. Before, the node table showed first and moved down twice while the instructions and the extensions loaded.

## v0.34.230

- A terminal that runs one command closes when the command ends. Before, it sometimes stayed open, because tmux had missed the end of the command.
- The output of a quick command always shows. On a busy machine it could be missing, because tmux had moved it off the screen.

## v0.34.229

- After a Linux node updates itself, processes that its previous version started no longer stay in the process list once they have finished.

## v0.34.228

- The Swarm's usage and its list of agents answer faster. They no longer read the saved uncommitted changes of every agent to show a few numbers about them.

## v0.34.227

- Traces show where a slow tool call spends its time after the tool has answered: the firewall's checks and the look for changed tools are steps of their own. For files and git, they show how long the node itself needed, apart from the way there and back.

## v0.34.226

- While Artefacts is in use, an agent's artefact and knowledge tools answer faster: each call needs one request to Artefacts instead of two.

## v0.34.225

- An agent in the Swarm whose machine is offline says so, with the time since when, next to the number of messages waiting for it. When the machine is back after more than 2 minutes, the Overseer gets one message that names the agents on it with messages waiting.
- An app such as Mycelium Runtime can ask to read your setup: assistants with their files, schedules, agents on duty, projects, and integrations with their rules, besides your chats. You approve it on a screen that names all of this. It reads no saved password, key or secret, changes nothing, and its access ends after 24 hours.

## v0.34.224

- An agent can write about usage limits in its reply without stopping its chat. Before, a last paragraph that mentioned a weekly, session or 5-hour limit made the chat fail and marked its account as used up.
- When an agent refuses a turn because of a limit but the account's last reading still shows room, only that chat pauses. It goes on when a new reading shows room.
- Mistral Vibe's message that its allowance is used up pauses the chat like the other agents' limits.
- A move to Artefacts goes on as long as Artefacts still reads files from Mycelium. Before, an artefact with many versions could stop the move after 5 minutes with "The import made no progress for 5 minutes".

## v0.34.223

- You can move your memories to Mycelium Memories in Settings, Mycelium Next Migration. Choose the machine that has Memories, allow Mycelium in the Memories window, choose where each group's memories go, then press Move to Memories. Both the node on that machine and Mycelium Runtime need a version with this connection.
- While Memories is in use, agents save and recall there, and only recall memories of the groups they may read. Mycelium keeps a copy, so recall also works while that machine is off. What agents learn meanwhile is sent when it is back.
- When Memories wants your approval before every group may know a memory, the request appears in the chat and in the Inbox.
- You can go back to Mycelium's copies, with what agents learned since the move.

## v0.34.222

- You can move your artefacts, knowledge, instructions and public links to Mycelium Artefacts in Settings, Mycelium Next Migration, and go back to Mycelium's copies. While Artefacts is in use, the Artefacts tab and artefacts open there, and Instructions are read-only in Mycelium.
- While Artefacts is in use, a chat reaches a restricted collection, such as Swarm, only if its group is on it. Other chats have to ask you for access.

## v0.34.221

- A server whose certificate Mycelium does not trust is no longer reported to GlitchTip as an error in Mycelium. The request still fails with the reason, as before.

## v0.34.220

- A Claude chat runs on the model you chose for it. Before, a chat or subagent started on another model than the account's default ran on the default, while Mycelium showed your choice. Changing the model during a chat works again too. This works once the node has this version.
- When the Overseer resumes an agent, it is told when nothing can happen: the agent's node is offline, an earlier message to it still waits, or the agent is paused until you write to it. Before, it was told the agent had resumed, and each try could add another message to the agent's queue.
- Another app, such as Mycelium Runtime, can import your chats. You approve it on a screen that names the app's host. For 24 hours it can read your groups, chats and pictures, and it can change nothing.

## v0.34.219

- The Memories app can import your memories. You approve it on a screen that names the app's host, its access ends after 24 hours, and it can read nothing else.

## v0.34.218

- A chat no longer hangs as working after its node restarted while the agent was still starting. The agent is closed, and the chat says to send the message again. This also frees a chat that already hangs this way.

## v0.34.217

- The Artefacts app can import your artefacts, knowledge pages and instructions. You approve it on a screen that names the app's host, its access ends after 24 hours, and it can read nothing else.
- Once Artefacts has imported them, artefacts, knowledge pages and instructions can be read-only in Mycelium. Settings, Import shows since when, and Allow changes here ends it. A change made while they are read-only is refused with "This has moved to Artefacts. Change it there."
- A chat no longer stays stuck on "The previous keeper for this conversation is still running and did not stop" after its agent was slow to start. A chat that is stuck now starts again with the next message, once its node has this version.

## v0.34.216

- A node stays online while the database is slow. The control plane keeps answering and pinging it while its events wait to be saved, and still saves them in order. Before, a database that stalled for a minute and a half could show nodes as offline.

## v0.34.215

- While a draft of a new issue is being saved, the app waits for that save and then sends only the newest text. Before, it sent every change at once, so on a slow server the saves piled up, some failed with "Something went wrong on the server", and an older text could replace a newer one.

## v0.34.214

- A chat that stopped at a usage limit and then moved to another agent or account sends its next message at once. Before, a move to an agent with no signed-in account still waited for the first account's reset.

## v0.34.213

- A reply cut off by a usage limit or an error is kept for the next agent: it is in the note a new session starts with, and in `read_earlier_turns`. Before, only replies from turns that ended normally were. Replies cut off before this version are not added.
- When an agent's session cannot be resumed, the next session starts with the usual note about the conversation so far. Before, it started knowing nothing.

## v0.34.212

- Replace a forge's token from its menu in Settings, Forges. The forge keeps its projects, watches and MCP integration, which gets the new token too. A token for another account, or one the forge does not accept, is refused and the old token stays.

## v0.34.211

- An assistant can propose a standing duty for a swarm agent it manages. You still approve each duty on a card, and nothing changes before that. Before, only the Overseer could propose one.

## v0.34.210

- An assistant's own chat starts swarm agents in its own group at once, without an approval card. Other chats still show the card, and so do subagents, standing duties and starts in a group that is not connected. The swarm's token cap still applies.
- An assistant can start a swarm agent without naming a project. The agent joins the assistant's group and works in a private, empty folder of its own. Before, the start was refused, because an assistant's private folder belongs to no group.
- Conversations in a group share the group's artefacts. Any of them, including an assistant's next session, can find, view and edit what another one made without asking, also after the conversation that made it is deleted. Approving an access request gives the access to the whole group, and the request says so. Existing artefacts and approved access are carried over. Manage access lists the group and can remove it. Artefacts of another group still need approval.

## v0.34.209

- A chat that wakes itself with a wake-up, or wakes because a release or pipeline it watches finished, now tells the chats watching it when that turn ends. Before, those turns ended without a notice, so a manager could hear nothing from a chat that works through wake-ups. A turn started by another chat's notice still tells nobody, so two chats that watch each other cannot wake each other for ever.

## v0.34.208

- An assistant is told once when a chat it watches finishes its turn. After the assistant moved to a new session, a watch set from its earlier session could deliver every notice a second time.
- The Overseer's round shows each agent's latest result once, with its time, and any newer message to or from that agent.

## v0.34.207

- Sending a message to a long conversation, and opening the Swarm's usage, no longer read the conversation's whole history. On a busy control plane those reads could hold database connections long enough for other requests to fail with "Something went wrong on the server".

## v0.34.206

- A message or mention sent to a conversation whose last turn failed is kept in its queue while the node is offline, and the conversation starts again with it when the node reconnects. Before, it was refused.

## v0.34.205

- A Discord message that mentions the bot's own role now reaches the assistant or agent its rule names, like a mention of the bot itself.
- Discord mentions sent while Mycelium is reconnecting are no longer lost: Mycelium resumes its Discord session and receives them. A connection that Discord stops answering is replaced.

## v0.34.204

- A running chat is no longer closed with "The agent's session ended" after two quiet minutes when the control plane asks the node to start a session it already runs.
- After a node restart, running agents keep their Mycelium tools: the node loads each chat's access before it answers requests.
- A large working copy no longer interrupts the connection between a node and the control plane.
- The node logs a proxied request that waits 30 seconds, with its host and the stage it waits on. It never logs the path, query or body.
- On the Swarm graph, hovering an agent or focusing it from the keyboard highlights the agents it is linked to and the links between them.
- GlitchTip is a built-in integration: add it with its address and an API token, and agents can read issues and stack traces. It replaces the entry that needed GlitchTip's own MCP server.

## v0.34.203

- At the session limit, a node keeps idle assistants open and closes the least recently used idle conversation that is not an assistant. If every session is busy, a new assistant can start over the limit.
- When a transcript is missing from the node, Mycelium restores the stored copy and its subagent transcripts before resuming or forking the session.
- In Needs you, dismiss a chat waiting for input until its next turn ends. The card disappears immediately. If dismissal fails, the card returns with Try again. Buttons wrap on narrow screens.
- The Swarm graph and its history show only swarm agents and keep their place while loading. History indicates when its data is stale.
- A session still starting on the node keeps its turn. If the control plane abandons the start, the node closes the session.
- An overseer without a group can no longer start a chat-model subagent.

## v0.34.202

- Swarm agents can hold a duty and a schedule. An agent's sheet beside the graph shows its duty, runs and messenger role. Docker for a duty is approved by you and can be withdrawn from the sheet. The graph keeps every agent in view beside the sheet, and on a phone the sheet takes the lower half.
- The Swarm has a History tab: scrub back through the day to see which agents were working, who managed whom and the messages between them. Labels can be hidden.
- Firewall rules have values they never mask and hosts they are not applied to. The Emails rule never masks the Claude and OpenAI noreply addresses. A covered match is logged with its exception.
- Custom firewall strings and emails match whatever their case and in every written form. Secrets, keys and .env values still match exactly.

## v0.34.201

- The Windows and macOS node apps build again. Mycelium v0.34.200 published no release because those builds failed. This release carries its changes: Swarm board posts show their Markdown formatted.

## v0.34.200

- Posts on the Swarm board show their Markdown formatted, as the Overseer dock does: bold text, lists, links and code. Agent posts stay muted.

## v0.34.199

- The control plane's outside requests, such as images in chats and email, always check that an address is public or allowed, even when a proxy is set in its environment. Before, a proxy setting sent the request on without the check.

## v0.34.198

- Deleting a conversation keeps every stored file that is still used elsewhere: in another message or queued prompt, any version or thumbnail of an artefact, a design's artboards and their pictures, project and assistant avatars, images in issues and drafts, and cached web images. Before, a file attached in that conversation was removed even if an artefact or issue also showed it.

## v0.34.197

- A design stores each artboard on its own, so a design can grow past 20 MB: the limit applies to one artboard, and an artboard over it is refused by name. An artboard that has not changed is stored once, however many versions hold it. Designs saved before this read as they did, and are split on their next save.
- Deleting a conversation keeps a file that a design uses as an artboard.

## v0.34.196

- The firewall checks each string of a JSON request body on its own and encodes it again when it masks or redacts part of it, so the body stays valid JSON. Before, an email or secret right after a line break could leave a broken escape, and the model host refused every later turn of that conversation.

## v0.34.195

- The Swarm graph shows live activity: each agent has a ring for the output tokens it wrote in the last minute, a dot travels along an edge for each message between agents, and edges fade when they are quiet. An agent's card says what it is doing, with its rate. Claude and Codex agents have a rate.
- The Overseer dock is a short thread above the chat's own composer: messages show as bubbles formatted as in the chat, it follows a reply to its end, and messages that are sending, queued or not sent show there. Images can be pasted, dropped or attached.
- Approvals waiting in the Overseer's conversation show in the dock. A proposed assistant shows in the Inbox too, with Approve and Decline at the top of the card and Show more for long instructions. Answering in one place clears both.
- Declining a proposed assistant tells the proposer, even when it already has messages waiting.
- Agents' posts on the Swarm board are muted.
- A swarm agent starts on an account under the Swarm's 5-hour and weekly limits, and is refused only when every account it could use is over them, naming each with its reset time in UTC. Settings, Swarm shows and changes those limits.
- Team roles are pages in the knowledge base's Swarm collection. The New agent dialog and the Duty tab read them from there, and an agent's edit to a role waits for approval.
- A subagent started with start_subagent sits in the Swarm, managed by the conversation that started it, which can archive it.

## v0.34.194

- A key or other match in a request to a model provider is masked before it leaves the node, and the turn goes on. The history is masked on every later turn, so one key in a conversation no longer stops it for good. Each match is logged once per conversation, rule and host. Requests to other hosts are still blocked.

## v0.34.193

- OpenSSL clients such as `curl` and Python trust the HTTPS certificates the node firewall presents. Each certificate named the firewall's authority instead of the host, so OpenSSL reported "self-signed certificate".

## v0.34.192

- A prompt sent while the previous turn is still closing is sent again after the node's link drops, instead of being lost.

## v0.34.191

- A Firewall tab, below Artefacts, checks what agents send and receive: their outgoing network requests and MCP tool call arguments, and the results and responses that come back. The Activity page lists what was caught, newest first, with filters by way and action.
- Built-in rules block Mycelium API keys, agent secrets and `.env` values, and catch email addresses. Custom rules look for strings you choose, outgoing or incoming. Each rule has its own action for network traffic and for MCP calls (Block, Redact or Log), and applies to every agent or to chosen agents and groups.
- Email addresses are redacted in network traffic and only logged in MCP calls by default, so an agent can still send mail and messages to an address.
- A secret sent to its own service passes: a GitHub token to GitHub, a forge token to its forge, a Mycelium API key to the control plane. Any other host is blocked.
- An event's detail offers Allow once and Allow for this agent. Allowances, including the automatic ones, show under their rule, and Remove withdraws one.
- The log never holds a matched value, only a fixed mask with the rule and the variable name.
- Model API requests are never rewritten: a Redact rule only logs there, once per conversation.
- The integrations audit moved from Settings to the Firewall tab.
- Telemetry is off for every agent Mycelium starts: Claude Code, Codex, Vibe and OpenCode, including Codex in session pods.

## v0.34.190

- The Artefacts tab is a knowledge base: collections of nested pages you edit in place as live Markdown, beside your artefacts. Edits save as you type, and a page changed elsewhere asks before it overwrites.
- One search covers pages, artefacts and memories, with the matching words highlighted and filters by kind and collection. It stays quick across thousands of pages.
- A collection is open to everyone or restricted to one or more groups. Deleting a group never opens a restricted collection to everyone.
- Agent instructions are pages in an Instructions collection: the global layer, each group and each assistant. Proposed changes show inline on the page, where you accept or decline them.
- An assistant's settings choose which instructions page it uses.
- Agents can search, read and write knowledge pages, and Swarm rounds start with the pages that match the work.
- Every rail tab has a sidebar: Inbox, Issues, History, Apps, Usage, Activity and Wellness.
- Team agents are part of the Swarm. They appear on the graph, New agent in the Swarm creates one in a group the Swarm is on for, and Settings, Team is now part of Settings, Swarm.
- The Swarm graph moves continuously: agents settle around the centre, keep their labels apart, follow a drag and stay within the graph's area. With reduced motion it settles at once.
- The overseer sees each agent's latest result and whether it has a wake-up set, and resumes agents that have stopped with work left.
- A built-in Swarm group holds the overseer. It reaches every group the Swarm is on for, one way only, and cannot be renamed or deleted.

## v0.34.189

- Schedules, duty rounds, digests, forge sync, mentions, snoozes and goals no longer time out waiting for a database connection when the server is busy. Nothing holds a connection while it waits on another, and background jobs have their own share of the pool.
- Tools that manage another conversation say it moves to the Swarm, where the Managed by assistant section used to be.

## v0.34.188

- A Swarm tab shows every agent working for your assistants as a graph, coloured by group, with a board of their posts and an overseer you can talk to underneath.
- Conversations managed by an assistant live in the Swarm. Workspaces and Chats list only what you work in directly, and a conversation moves back when you write in it or it is flagged to you.
- Swarm agents start other agents without an approval card, within the daily swarm budget and per-group budgets. Stopping an agent also stops everything it started.
- Messenger agents vet messages between connected groups and post on the board what they held back and why.
- The Swarm's Usage view shows each agent's tokens, account windows and recent commits, and the overseer can pause or move agents to stay within limits.
- Settings, Swarm sets the daily token cap and which groups take part. A new group starts off.
- The Artefacts filters include Public, showing only artefacts with a public link.
- Integration access has ZDR models and EU models beside Cloud and Local models, and each model provider can be marked as hosted in the EU.

## v0.34.187

- A secret an assistant asks for can be dismissed. The assistant is told you declined, and an assistant can withdraw a request it no longer needs.

## v0.34.186

- A message whose send drops is sent again by itself when the connection comes back, as it was before Mycelium v0.34.184.

## v0.34.185

- Signing in, signing out, integration sign-in and remote images also show that the control plane could not be reached when a connection drops, instead of risking a crash.

## v0.34.184

- The Android and desktop apps no longer crash when the server closes a connection mid-response, such as after a network change. A read is sent again once, and anything else shows that the control plane could not be reached.

## v0.34.183

- A node that reports only its modes no longer makes its old model list look like the newest one, so the model picker keeps the names from the node that reported its models last.

## v0.34.182

- Model providers list models released after they were added, such as Claude Opus 5.6, without pressing refresh.
- The model picker names each model from the newest node report, so a node with an old list no longer shows the opus alias as an older model or two entries with the same name.

## v0.34.181

- Agents and Indexing settings say "No nodes." when there are none, and show their load error with Try again when their data cannot be read, instead of a blank page.
- "No groups." and the Indexing summary line up with their headings.
- On phones a settings section no longer repeats the page title as its first heading.

## v0.34.180

- An empty assistant list shows "No assistants." and the header's New assistant button, without a second button under it.
- Indexing and IDEs settings fit a phone screen: Indexing's column headers no longer break inside words, and the IDE command fields show in full.

## v0.34.179

- Screens drop the description line under a title where it repeated the title or what the screen already shows: the Settings index, empty states, settings sections, assistant settings, dialogs and cards. Lines that warn about data loss, name a step that must come first, or say what a setting does are kept.
- Control-plane tests copy a database migrated once per set of migrations, instead of migrating a fresh one for every test.

## v0.34.178

- The error report tunnel sends to GlitchTip through the traced sender, like every other outside call, so its requests show in traces.

## v0.34.177

- Mistral Vibe is kept on its latest release on every node, as Claude Code, Codex and OpenCode already were: the control plane reads its newest version from PyPI and nodes update it with uv.
- After an agent updates, its node reads the models it offers again, so new models appear without restarting the node.

## v0.34.176

- The web app sends its error reports to GlitchTip through the control plane, so ad blockers no longer drop them. The control plane forwards only reports for the web app's own DSN.
- When the database pool runs out, the error report says how many connections were in use and what the database was waiting on, from a check of the database every second on a connection of its own.
- Usage projections read only the last 8 days of a node's usage history instead of all of it.

## v0.34.175

- Files added to an issue comment all go into it: picking several at once no longer loses the first, a quick upload no longer disappears, and finished uploads no longer leave an "Uploading, 0%" chip behind.
- A release run fails unless the release is public with all its files.

## v0.34.174

- Snooze and Let an assistant manage this in the desktop conversation menu open with their choices again; since Mycelium v0.34.171 they opened with no room to show them.
- Retrying a conversation straight after it hit a usage limit no longer leaves the automatic resume scheduled.

## v0.34.173

- The Hand over by itself checkbox lines up with the heading of the node menu and the phone node sheet.

## v0.34.172

- On phones the node sheet lines up with the header: its heading, hand-over rows, System and Agents rows, Move and All nodes all start 16 px from the screen edge. In the desktop node menu the heading, Hand over to and the node rows now share one left edge.
- The Sessions menu marks the open session with its tick alone, so its details no longer wrap on phones.

## v0.34.171

- An assistant's earlier sessions open from a Sessions menu in its header, with search and Today, This week and Earlier groups; nothing from them loads until one is opened, and an opened session loads newest first. A busy assistant with many sessions no longer fetches them all when its thread opens.
- Every item of the desktop conversation and assistant menus is in More on phones: More always shows, the header's tools and Sessions move into it when they do not fit, and a failed conversation can be dismissed from it.
- A long menu stays below or above the button that opened it and scrolls, instead of covering the header. Menus shown as sheets on phones keep their rows in line with the header and clear of the screen edges.
- Team roles live in an Outline collection you choose: the New team agent dialog and Settings, Team pick an Outline account and a collection, and Mycelium writes nothing to Outline until you press Add the four base roles here. Every Outline integration is offered, whichever groups it is limited to, including an Outline added as a plain MCP server.

## v0.34.170

- Team agents: an assistant can be given a duty that it works on forever, in rounds. It sleeps between rounds and wakes on a new issue or comment, a push to main, a failed CI run on main, a dependency release in the repository or its workspace members, or its timer (2 hours by default). Interrupting it ends only the current round, Pause duty stops it after the round and Run now starts one.
- A duty only runs on spare quota: it waits while the 5-hour window is at or above 50%, the weekly window at or above 70%, or the agent has used its daily token cap (3M by default).
- Roles come from Outline: each document under Agents/Team is a role that sets the default duty, wake triggers, spend and branch prefix, and a change applies at the next round.
- A team agent hands over a prepared branch with a write-up on its Mycelium issue. Its page lists them under Ready for you, Pick up opens a workspace on the branch with the write-up as the first message, and branches show Retesting or Stale when main moves until the agent has rebased and retested them. A daily digest goes to the feed, and the agent keeps a journal per issue so it does not repeat dead ends.
- Hard limits: a team agent never pushes to a default branch or outside its own branch prefix, never writes to GitHub or GitLab, and on Linux runs in a sandbox where SSH keys, forge logins, git credential stores and the node's state are unreadable. A remote URL holding a token is refused. Team agents are refused on Windows and macOS until their sandbox is proven there.
- The sidebar has a Team section showing what each agent is doing, its page shows the duty and Ready for you, settings have a Duty tab, and New team agent starts one from a role.
- On phones, an assistant's name keeps its room in the conversation header, and the header's tools move into the More menu when they do not fit.

## v0.34.169

- A conversation can be handed over to another node at any time, including when its node is offline. The node keeps a copy of the working tree (branch, uncommitted and untracked changes, and commits no remote has) on the control plane, taken at every turn end and within 2 seconds of any edit, and other nodes with the project keep the transcript ready, so a hand-over sends only what they lack. Claude Code, Codex, Mistral Vibe and OpenCode sessions all travel.
- When a conversation's node is offline, the node button reads "<node> offline" and its menu lists the nodes to hand over to with how ready each is. A notice above the message box offers Continue on the freshest node, and sending a message hands the conversation over to it. "Hand over by itself", off by default, moves a conversation as soon as its node goes offline.
- An offline node's conversations show their last sync in the sidebar and can be handed over from their menu, and the node's page lists them with Hand over all.
- A node that comes back after its conversation moved keeps any later changes on a `mycelium/left/...` branch, and the conversation shows them with View and Apply here.
- The node menu shows sync state while online, and pauses sync with the copy's size and largest files when it goes over the project's limit (64 MB by default). Projects set the limit and paths to leave out of the copy in Settings. Phones show the same in the node sheet.
- Assistants hand over from an offline node too, with their transcript kept ready on nodes where their agent is signed in.
- Every hand-over records how long it took to be ready and running, and `GET /api/v1/handovers/timings` gives the p50 and p90 over 30 days.

## v0.34.168

- `mycelium node service install` on Windows starts the service and waits until its node has connected before it removes the sign-in task. If the service does not start, or its node does not connect within 60 seconds, the service is removed and the node keeps running from the sign-in task, with the reason. The service runs as the installing user unless `--account` names another, because LocalService cannot read the user's profile, where `mycelium.exe` and the agents' sign-ins live.
- A node with the Codex CLI but without `codex-acp` gets `codex-acp` installed on its own, so Codex installed with npm is offered as an agent.

## v0.34.167

- Pages can read the phone's compass, so a map can turn to face the way the viewer is looking. The readings come through the artefact's own frame, because browsers refuse them to a page inside another site's frame.

## v0.34.166

- Pages can vibrate the viewer's phone. Chrome refuses vibration to a page inside another site's frame, so the request goes through the artefact's own frame.

## v0.34.165

- Pages get the viewer's location through the artefact's own frame, so the browser asks for the artefact's address. Firefox and other browsers that refuse location to sandboxed pages now share it.

## v0.34.164

- A page no longer leaves a white strip below it on a phone when the address bar hides, and the space around it follows the light or dark setting.

## v0.34.163

- Pages can show map tiles from CARTO and Esri. Images from any other site stay blocked.

## v0.34.162

- Pages can ask for the viewer's location. The browser still asks the viewer first.

## v0.34.161

- Same as v0.34.160. The tag was pushed by mistake.

## v0.34.160

- Pages can save to the viewer's own browser with `window.mycelium.device.list()` and `.set(key, value)`, without signing in. Each artefact keeps its own store, and nothing is shared with other people who open it.

## v0.34.159

- Reopening a conversation that has grown by more than a page since the app last showed it loads its newest messages straight away, and scrolling up loads the rest. It used to fetch every new event first, which took minutes for a busy conversation.
- When a conversation cannot start because the disk is full, the error says so and how much space is free.

## v0.34.158

- A node that connects no longer asks every folder project for its git remotes each time: each checkout is checked once.
- A repository synced from a slow forge waits a full minute after its last sync finishes before it is asked again.

## v0.34.157

- A folder registered as a project joins the project of the repository it holds, so a repository checked out on several nodes shows as one project with its logo. Folder projects that already duplicate a repository project are merged into it, with their conversations and checkouts, when their node connects.
- Zooming an enlarged image with the wheel or a pinch keeps the point under the pointer or fingers where it was.
- Opening an image from a conversation no longer scrolls the conversation, so it is where you left it after Esc or Close.

## v0.34.156

- Sending a message, creating a conversation or chat, and messaging an assistant no longer hold a database connection open while the work runs, so a burst of them cannot use up the connections the rest of Mycelium needs.
- Sending the same request again while the first is still being handled no longer waits on the server: the apps resend it after a second until the first has finished, and it is still applied once.

## v0.34.155

- Assistants are back in the Workspaces sidebar, listed above Conversations, with Show all opening the Assistants page. The rail has two sidebar modes, Workspaces and Chats, and Workspaces stays highlighted while an assistant, its settings or the Assistants page is open.

## v0.34.154

- A Claude Code workflow keeps working when the instructions change. The agent restarts with the first message after the workflow's agents have finished.
- Nodes on Windows and macOS also keep a command running that an agent left in the background, when the instructions change, when Mycelium gains a tool and when the node is at its session limit.

## v0.34.153

- A command an agent left running in the background keeps running when the instructions change or Mycelium gains a tool. The agent restarts with the first message after the command has ended, instead of with the next one.
- A node at its session limit no longer closes a Codex chat whose background command runs inside Codex's sandbox.

## v0.34.152

- A chat that could not start always shows the real reason, for example a missing folder. The node keeps the reason on disk until the control plane has saved it, so a restart or a lost connection no longer replaces it with a general message.
- A chat whose agent had crashed shows why its next start failed. That reason was dropped before.
- A running Codex or Mistral Vibe chat gets a new Mycelium tool with your next message. Its agent restarts between turns and keeps the conversation.
- A new Mistral Vibe chat sees a new or changed tool straight away. Vibe used to show it up to 24 hours late.

## v0.34.151

- A chat no longer loses events when the database is briefly unavailable. The control plane acknowledges an event only once it is saved, keeps trying for as long as the database is away, and the node keeps every event until then. Each one arrives once and in order.
- An event the database itself refuses is skipped alone after five tries and reported to error reporting with its chat, kind and database error code, never its content.
- Updates an agent streams while its node reconnects arrive after the ones sent again, instead of before them.
- A message sent to a new Any node or scratch chat before its agent has started waits for that agent, instead of starting it a second time.

## v0.34.150

- A to-do list, an approval request or another event is no longer lost when two things write to the same chat at the same moment.
- Changing the model of a chat while it replies stops the reply and switches straight away, instead of hanging. A message waiting behind that reply goes to the new model.
- A Mycelium tool refuses a choice it does not know and lists the valid ones, instead of quietly doing something else. Tool definitions list every choice the tool accepts.

## v0.34.149

- A chat that stays open across an update gets Mycelium's new tools without a new session, in Claude Code and OpenCode. Codex and Mistral Vibe do not load new tools into a running chat.
- When an update changes a tool a chat already has, the chat is told once what changed, so it can use new parameters straight away.
- An agent that sends true, false, a number or a list as text is understood. A value a Mycelium tool cannot use is refused by name instead of being ignored.

## v0.34.148

- The columns of the Nodes table stay in place when an update becomes available.
- The latest release is the newest one that has fully published. A newer release that fails no longer keeps nodes and apps on an older version, and the container images' latest tag moves only after its release is published.

## v0.34.147

- OpenCode is a fourth agent beside Claude Code, Codex and Mistral Vibe. It runs on the providers in Chat models, so a provider such as SubQ can power an agent that works in a folder.
- Choose providers, in the OpenCode group of Settings, Accounts and nodes, sets once which providers OpenCode may use on every node. No node needs a sign-in or a key of its own.
- A chat's provider key leaves the control plane only when that chat starts or resumes. Mycelium holds it in the memory of that chat's own process and adds it to each request, so OpenCode never sees it and it is not written to the node's disk, logs, command lines or events. A changed or removed key applies from the next start.
- OpenCode installs itself on a node when the first chat there needs it, and the chat says it is installing. A failed install says why and can be retried from the chat.
- The Nodes table has one row per node: its agents as icons, and Versions says "Up to date" or names only what is behind, with Update on that row. Exact versions and Install are on the node's own page.
- On a phone, Join a node shows its instructions again instead of an empty sheet.

## v0.34.145

- Agents can take labels and blockers off an issue, and close or reopen it, with update_issue: remove_labels, remove_blocked_by, remove_blocks and open. Each change shows in the issue's timeline under the conversation that made it. Deleting issues and editing or deleting comments stay with you.

## v0.34.144

- The group selector at the top of the sidebar has the same space above it as below, and lines up with the sidebar button beside it.
- Clicking the active mode in the rail (Assistants, Workspaces or Chats) hides the sidebar, and clicking it again shows it.
- In Report from anywhere, changing the project keeps the type you chose. If the project's group has no type of that name, the form uses its first type.
- Report from anywhere draws faster: it sends the screenshot to the graphics card once instead of on every frame.

## v0.34.143

- A workspace row keeps its height while its branch loads. Mycelium v0.34.142 made it start one line tall and grow when the branch arrived; chats outside a project stay one line.

## v0.34.142

- A chat row with nothing on its second line is one line tall, with its title, age, status dot and icon on one centre line. Workspace rows with a branch line keep two lines.
- The .deb installs on a system without a desktop menu directory: its desktop entry ships in /usr/share/applications instead of being installed by xdg-desktop-menu, which failed the install there.

## v0.34.141

- The .deb installs its desktop entry as app.mycelium.desktop.desktop, the name the desktop's shortcut portal needs to register Mycelium, so the report shortcut can work over any app on Debian and Ubuntu too. An upgrade replaces the old mycelium-mycelium.desktop entry.

## v0.34.140

- One rail item is active at a time. Assistants, Workspaces and Chats each show their own open item, or "Choose a conversation or start a new one." when nothing is open, and never a page opened from Inbox, Issues or another rail item. Each mode reopens what it last had open.
- Esc in an open conversation, chat or assistant thread closes it and shows the placeholder. In a field with text, or with a dialog, menu or popover open, Esc keeps its usual meaning.
- Report from anywhere draws its overlay 4 to 5 times faster: the capture is scaled to the window once instead of on every frame, and a hidden area's mosaic is worked out once.
- Inbox cards from an assistant show the assistant's name, not the id of its folder.
- Settings, Shortcuts tells a turned-down prompt apart from a desktop shortcut service that failed, and from a desktop that has no shortcut service. Mycelium now registers its app id, app.mycelium.desktop, before asking, which KDE requires, and the Nix package installs its desktop entry under that id. Each step of the request is recorded as a "shortcut" client event.

## v0.34.139

- Background jobs report the real error to GlitchTip, not "Something went wrong on the server". A job that fails once and succeeds on the next tick is logged as a warning, not reported as an error.
- A repository the forge keeps refusing waits its full back-off, counted from the refusal.

## v0.34.138

- A conversation uses about 90% less data. Measured on a seeded server, a session of start, open, switch, one streamed turn and five idle minutes drops from 322 KB to 13 KB on web and desktop, and from 148 KB to 13 KB on Android.
- The live session stream is compressed with permessage-deflate. Desktop and Android ask for it; browsers already do.
- Each tool output reaches the apps once, and the output of read, search and fetch tools arrives as the one line their row shows. The stored conversation keeps the full output.
- Every app opens a conversation with its latest 100 events. Web and desktop loaded 500.
- An unchanged Inbox activity poll is answered with 304 Not Modified and no body.

## v0.34.137

- Stop and Send stay on screen when an agent offers many options. Mycelium v0.34.136 pushed them out of view in a crowded composer.

## v0.34.136

- Find in a conversation: Ctrl+F (Cmd+F on macOS) opens a find box at the top right that searches the whole conversation, including turns not loaded yet. It lists matching messages newest first with who wrote them, when (UTC) and a snippet. Up and Down move the selection, Enter or a click jumps to the message and loads older turns when needed, matches in the transcript are highlighted, and Escape closes it where you are. On a phone the list fills the width under the header.
- The sidebar's modes move into the rail.
- A camera button in the rail, above Wellness & Learning, starts Report from anywhere. Settings, Shortcuts says when the shortcut works only while Mycelium has focus, and why, and offers Ask again when the desktop's prompt was dismissed or turned down. The embedded browser no longer asks the desktop for global shortcuts of its own under the name Chromium.
- Attach files sits at the start of the composer's controls again.
- GitLab sync asks about each repository once a minute instead of every 15 seconds, and asks less and less often about one that keeps refusing.
- A secret filled in for an assistant reaches its running session even when saving it takes a while.
- A conversation whose previous keeper was still shutting down starts reliably, and a keeper that cannot start says why in the session's stderr.log.
- Error reports are ordinary group issues: a GlitchTip project maps to a Mycelium project, its errors open issues that reach the group's assistants like any new issue, and a repeat comments on the issue and tells them too. The route's owner chat is gone. A closed issue stays closed when GlitchTip alerts again and reopens only when a new event arrives after it was closed, titles no longer start with "Error: Error: ", and every GlitchTip hook Mycelium receives is logged with its route and result.


## v0.34.135

- Release builds again: the web app's lock file includes the GlitchTip reporting packages, so Mycelium v0.34.134's error reporting reaches every client. Mycelium v0.34.134 was not published.

## v0.34.134

- Error reporting: Settings, Error reporting takes a GlitchTip address, an API token and a DSN for each part of Mycelium (server, web app, desktop app, Android app and nodes). Each part reports its errors through the Sentry SDK with the Mycelium version as the release. Message content, request bodies, tokens and email addresses are removed before a report leaves the device. Nothing is sent while a part has no DSN.
- Errors to issues: map a GlitchTip project to a Mycelium project and its owner chat, and give GlitchTip the webhook address shown. A new error, or one that comes back after it was resolved, opens one issue labelled `error report` for the owner chat, or comments on the issue that is already open. Warnings and lower wait until they reach the users-a-day or events-a-day limit, 5 and 50 by default.
- Each release is announced to GlitchTip with its version when the repository sets `GLITCHTIP_URL`.
- GlitchTip is in the integration catalogue, through its own MCP server.
- Client events hold connection, visibility and timing events only. Errors go to GlitchTip, and an older app's error reports are accepted and dropped.

## v0.34.133

- The control plane's unit tests run in its integration test binary, so a test build compiles the crate once instead of twice. A full test build now peaks at 4.7 GB with two jobs (it was killed at the 5 GB cap before) and takes 3 min 42 s instead of 7 min.

## v0.34.132

- Switching the runner of a conversation in a turn is pending: it applies when the turn ends, before the next queued message starts, and a later request replaces it. If it cannot apply then, the conversation that asked is told why and the conversation keeps its runner.
- A watch removed while its check is running sends nothing afterwards.
- A forge Mycelium cannot reach is reported with the reason, such as a timeout.
- A release or pipeline watch whose check can never succeed, such as on a project that hides its pipelines, says so once and stops checking.

## v0.34.131

- A failed turn's unanswered messages are back in the queue before the conversation shows as failed, so no client sees one without the other.

## v0.34.130

- Field limits: on Integration access, choose a group, tick an account and limit a field to the values allowed there. Mycelium refuses a call with any other value before it reaches the integration, fills in or refuses a call that leaves the field out, and can block tools that take no such field. The tool list offers only the allowed values. This applies to agents, assistants, model chats and Platform Chats.
- Platform Chats can act as a Mycelium group: `group_id` on `/api/v1/mcp`, the access list and new chats, and `/api/v1/chat-tool-servers/access/groups` lists the groups.
- The Email tools only list and move to accounts that the conversation's group may use.

## v0.34.129

- Everything in v0.34.128, which GitHub did not publish: the Inbox shows what a conversation waits on, never a stand-in Flagged card.
- Release publishing tries an upload again when GitHub refuses it, and publishes a release that an earlier attempt left as a draft.

## v0.34.128

- The Inbox no longer shows a conversation that is waiting on you as Flagged for you, with a reply form, before its thread has loaded. It appears once its thread is known, with the request it is actually waiting on. A conversation that has been flagged still appears straight away.

## v0.34.127

- Rounded containers no longer have a border. Menus, popovers, tooltips, toasts and the selection bar float on a shadow, and cards, notices, panels, tables and image tiles stand apart by their surface colour. Tags, chips and issue labels are filled, outline buttons take the selected fill, and the segmented control has no outline. Text fields, checkboxes, radios, project icons, focus rings and puzzle and calendar tiles keep their edge.

## v0.34.126

- The macOS Apple silicon desktop download is back. The v0.34.125 release went out without it after GitHub refused the upload.

## v0.34.125

- Error boxes, such as the alert at the top of a screen and the "There is a problem" summary in dialogs, keep their rounded corners on a red-tinted surface and no longer have a border.

## v0.34.124

- Actual Budget connects to your Actual server directly. Mycelium signs in with the server password, downloads the budget, decrypts it when it uses end-to-end encryption, and keeps it in step with the server's sync, so the Actual HTTP API bridge is no longer needed. Setup asks for the server address, the server password, the budget's sync id and, for an encrypted budget, its encryption password. Existing Actual connections stop working until you edit them in Settings, Integrations and enter the server password.
- On a phone or tablet, tapping Usage opens the usage card in a bottom sheet. Its arrow opens Usage history and Use reset works as on desktop. Before, a tap went straight to Usage history and the card could not be seen.
- Swiping a bottom sheet down closes it. If its content is scrolled, the swipe scrolls it back to the top first.
- Retrying a conversation on Automatic (`{"model": {"any_model": true}}` on `POST /api/v1/conversations/{id}/retry`) chooses the account the same way Continue on Automatic does, then answers the last message again. Before, it was refused with `model_required`.
- A release or pipeline watch on a GitLab project whose pipelines are hidden, because CI/CD is off or the token's user cannot see them, says so instead of saying the token cannot read your account.

## v0.34.123

- The workspace list shows conversations whose managing chat has been archived in their own section, such as Failed or Settled, as soon as it loads. Before, they appeared only after opening Managed by assistant.

## v0.34.122

- Report from anywhere: in the desktop app, Ctrl+Alt+I freezes the screen over any app. Drag to pick an area, or press Enter for the whole screen, then mark it up with Arrow, Box, Pen, Text or Hide in three colours. The form under the selection sends it as a new issue, with the group and project you used last, or to a chat or assistant, with a message. The marked-up area is attached as an image, and a toast links to where it went. Settings, Shortcuts changes or resets the combination. Without the desktop's GlobalShortcuts portal, the shortcut works only while Mycelium has focus, and that page says so.
- Settings, Integrations has an Access view that sets which models and groups can use each integration account: cloud models, local models and each group, with a switch per account or for all of them at once. Every place that offers or calls integration tools uses the same rule. Accounts that were limited to chosen groups before keep that limit, so ungrouped conversations and new groups do not gain them. The Availability tab on each account is gone.
- Chat models opens with the Default model, then what needs attention (a sign-in on a node, an offline node, an account at its usage limit, a provider that needs an API key), then Connected providers, which lists signed-in agents and API providers once each, with Manage for the full provider table. The Default model is saved on the control plane and applies on every device; without one, new chats and conversations start on Automatic.
- "Any model" is now called Automatic everywhere. The model picker never refuses a model: it shows whether each is ready, needs a sign-in, is on an offline node or is at its usage limit, and choosing one that needs a sign-in opens that sign-in on its node. When nothing is ready the picker offers the sign-in or the key that would fix it.
- Add key and Replace key set the API key of an existing model provider. Mycelium checks the key by listing the provider's models and refreshes them; the key is never shown again.
- The Mycelium API for Platform apps such as Chats:
  - `POST /auth/token-exchange` swaps a Platform access token for a scoped Mycelium token, for issuers listed in `MYCELIUM_TOKEN_EXCHANGE_ISSUERS` and clients in `MYCELIUM_TOKEN_EXCHANGE_CLIENT_IDS` (default `chats`). It never creates a user: a sign-in links to an existing user by its verified email address.
  - `GET /api/v1/models` lists Automatic, every signed-in agent account with its models and every provider model, with whether each can run now and, if not, why and when usage returns.
  - `POST /api/v1/chats` takes a routing choice, extra instructions, the integration servers to offer and tools the caller runs itself. Those tool calls arrive on `GET /api/v1/conversations/{id}/stream`, which streams one conversation's events, and the caller answers them at `POST /api/v1/conversations/{id}/tool-results`.
  - `GET /api/v1/chat-tool-servers/access` says which integration servers a model may use, with each server's name, description and tool prefix.
  - `POST /api/v1/mcp` accepts a scoped token, for listing and calling the integration tools a cloud model may use.
  - Conversations carry `url`, their address in the web app, and `project`. Retry can take a model and client tools.
- Actual Budget gains `list_payees`, `update_transaction`, which also categorises, and `set_budget_amount`. `list_accounts` returns balances, `list_categories` returns category groups, and `get_budget_month` returns the month's totals. The writes ask first.
- The error toast offers Try again.

## v0.34.121

- The Issues list has a row of views above the search. "All open" and one view for each label that starts with "needs ", such as "Needs you" and "Needs testing", with its open count, come first, then your own saved views. Choosing a view fills in the search query, and a view shows as selected while the query matches it.
- Save view saves the current query under a name you give. Saved views are stored on the control plane, so they show on every device. Right-click, long-press or press the menu key on a saved view to rename it, update it to the current filter or delete it. Deleting removes it at once and offers Undo. The built-in views have no menu, and the control plane refuses to rename, update or delete them.
- Opening an issue and coming back to the list keeps the query, the selected view and the scroll position.

## v0.34.120

- An H.264 MP4 in an issue, a comment or a chat message plays inline in the desktop app, in the comment Preview and once posted, and seeking works. The desktop app's built-in browser cannot decode H.264, so the control plane makes a VP9 WebM copy of the video the first time a player needs one and keeps it. A video that cannot be converted still shows the download message. The control plane image now includes ffmpeg; `MYCELIUM_FFMPEG` names another binary.

## v0.34.119

- Agents are told that the first time a session resumes after v0.34.118, a notice can say a broad set of mcp__mycelium__* tools are no longer available, because the integrations moved to the mycelium-integrations server. Before concluding Mycelium's own tools are missing, they load or call a specific one, such as set_todos.

## v0.34.118

- Integration tools come from a second MCP server, `mycelium-integrations`, so agents see them as `mcp__mycelium-integrations__<integration>__<tool>`. When an integration is switched off or leaves the group, Claude Code's notice names only that server, and agents no longer read it as Mycelium's own tools having gone. Claude, Codex and Vibe sessions get both servers.
- Stop always ends a turn. When the node no longer runs the conversation's agent, it answers that the agent is not running instead of ignoring the Stop, and if a Stop or Send now gets no answer within 30 seconds, the control plane ends the turn itself and delivers the queue.
- A conversation whose agent session ended mid-turn and did not start again, or whose session was asked to start and never did, stops working within two minutes on its own: it shows as failed with its messages back in the queue, instead of showing "Thinking" until someone presses Stop.
- Choosing Use reset in the usage card opens the confirmation as its own dialog, which stays open while you move to it, and confirming uses the reset. The usage card no longer moves the rail buttons below it when it opens.

## v0.34.117

- The control plane's background sweep, which moves finished turns to review and archives idle managed conversations, reads only the events of the conversations it is checking. It no longer scans the whole events table every 10 seconds, which had slowed every other request as the history grew. Waking the conversations that wait for a node that has come online reads the same way.
- Virtual messages are gone: agents no longer have the post_virtual_message tool, and the Virtual mode item and virtual bubbles are gone from the conversation screen. Messages agents posted that way before still show, as ordinary agent messages.
- A Windows node can run as a Windows service, so it keeps running with nobody signed in. `mycelium node service install` sets it up to run as LocalService, or as an account given with `--account`, `mycelium node service status` shows its state and `mycelium node service uninstall` removes it. The service restarts the node when it exits and replaces the scheduled task. The Windows installer offers to set the service up.

## v0.34.116

- While an agent is working on a reply to an issue, the bottom of the timeline, above the comment box, shows a row with the working icon and "<agent> is replying…". Each agent replying has its own row, and a row leaves when that agent posts its comment or finishes without one. The rows are never saved to the timeline.

## v0.34.115

- Issues and comments take any file, not only images. Paste, drop or choose files and they go in where the cursor is. While a file uploads, a chip under the text shows "Uploading, n%" with a button to cancel it.
- An attached file shows as a chip with its name, size and a download button. A video plays inline in a player with play, time, seek, mute, full screen and download, with its name and size under it. Videos attached to chat messages play in the same player.
- Downloads save to the Downloads folder in the desktop and Android apps and through the browser on the web.
- The Project picker in the issue editor, and every other picker long enough to have a search field, opens with the search field focused.
- When every account a chat can use is at its 5-hour limit, the chat waits for the earliest reset instead of switching back and forth between the accounts. A recorded limit now holds until a usage reading taken after it shows room.
- A schedule held while its group is closed runs once the group opens again, instead of being skipped until its next time.

## v0.34.114

- Pushing or fetching from the Git panel of a project conversation, including one in a worktree of the project's checkout, uses the checkout's own remote and credentials (an SSH key or a credential helper), the same as the checkout itself, so a repository in an organisation that has not approved Mycelium's forge token no longer fails with a 403. Mycelium's forge token is only used when the checkout has no credential of its own for an HTTPS remote.
- When the forge refuses Mycelium's token with a 403, the Git panel shows the forge's own reason and the step that fixes it (organisation approval of the token or app, the token's resource owner, or the missing scope) instead of a bare 403, with the token redacted.
- Issues have types. Every group starts with Bug, Feature and Task, existing issues become Task, and under Labels and types you can add, rename, recolour, reorder and delete types. The list shows each issue's type as a pill before its title, with a Type filter and a `type:` search keyword, and new issues need a type.
- Issues can have sub-issues and blockers. The list is a tree that folds, a parent shows how many of its sub-issues are done, and a blocked issue shows an amber icon with "Blocked by #n". The issue page has a relations panel with Link issue.
- An issue that changed since you last opened it shows a blue dot beside its bold title, and you can select several issues, or all of them, and mark them as read.
- The issue row menu opens at the row, and on a phone each issue row shows its group and project again.
- Agents can open issues with the new create_issue tool, and set an issue's type, parent and blockers with update_issue.
- Virtual chats are gone. Each one became an issue in its assistant's group, with its messages as comments in order, and closed chats became closed issues.
- The sidebar has Assistants, Workspaces and Chats tabs and a rail beside it with the sidebar toggle, New, Inbox, Issues, History, Apps and Artefacts, and at its foot Wellness, the usage bars, the light and dark switch, Activity and Settings. The usage card is a bar per account that opens the full card on hover.
- History is no longer an experiment and always shows in the rail.
- Voice is removed: the microphone, the voice card, the wake phrase and the Voice assistant. Dictation in the composer stays.
- A chat paused at a usage limit resumes as soon as its account has room again, and Send now on a paused chat resumes it with that message or says why it cannot.
- Message and start proposal cards show their real state and no longer stay pending after they are answered.
- The composer keeps Attach, Teach me and goal together on the left and the pickers and Send on the right, at every width.
- Queued messages sit at the end of the thread as dashed messages in the order they will send.
- The walkthrough tool can cover the staged changes, one commit, or a branch or commit range, as well as the working tree, and the Walkthrough tab says which.
- request_artifact_access refuses a request without a permission instead of filing it as a view request.

## v0.34.113

- The control plane no longer hangs on a Postgres lock pile-up when several schedules are due at once. Claiming due schedules now commits before any run starts, and each run is recorded in its own short write, so no transaction is held open across a conversation start; the same shape is fixed in workflow rounds, runner continuation and virtual chat messages.

## v0.34.112

- A turn end whose prompt was redelivered after a session failure, for example on a runner resume, no longer sends the watcher a second "finished its turn" notice: the notice is keyed on the logical message, so a re-run of the same prompt claims the same notification and both copies can no longer land in one delivery.

## v0.34.111

- A watched or managed chat's "finished its turn" notice is delivered exactly once per turn. A turn end re-reported under a new session, for example after a runner resume re-answers the same prompt, no longer claims a second notification and wakes the watcher for an extra turn.

## v0.34.110

- A chat whose session was reported failed but whose agent went on to answer and finish its turn is idle again, so its queued messages go when that turn ends instead of waiting until you press Retry. The message put back in the queue at the failure is not sent a second time, because the agent already answered it.

## v0.34.109

- An issue's header shows its title, and the issue page has the same scroll-to-bottom control as a chat.
- Agent comments on an issue render like virtual messages: artefact and artboard embeds, galleries, callouts, task lists, footnotes and mycelium-ui blocks. A button that sends a message posts it as your next comment on that issue. Artefact links you paste in your own comments render too.
- Picking a project that belongs to a group in a new issue sets the group straight away.
- Each row in the issues list names its project, group and number above the title, with when it was opened, its status and its comments. A Group filter sits beside Project and narrows its options.
- Pin an issue from its page's menu or its row's menu. Pinned issues sit under Pinned at the top of the list, and the filters still apply to them.
- Wellness's Last 7 days bars show hours and minutes, such as 9h6m, instead of minutes.
- A chat whose agent has exited shows as failed straight away, with its queue kept. When the node cannot write a session's journal, for example on a full disk, it stops the agent and the chat says why, instead of showing Thinking with nobody listening.
- A usage limit without a reset time waits for the reset of the spent window, or an hour, instead of a weekly reset days away. A reply held by a limit says which account and until when, and a chat waiting on you is no longer listed as paused under Working.
- Using a reset, or any usage reading that shows room in every window, clears an account's recorded limit straight away and resumes every chat paused on that account.
- A recorded limit no longer outlives its reset or contradicts the account's reported usage, so switching runner and "Every signed-in account is at its limit" no longer refuse an account with quota left.
- A Codex account is "Out of credits" only after Codex refused it for credits, and that clears once credits appear or a usage window starts a new period. An empty purchased credit balance on a plan with usage left no longer counts.
- Picking the account a chat already runs on pins that account instead of answering "This conversation already runs there", so the selector no longer keeps saying Any account after you pick one.
- A failed resume after a runner switch retires the stale session id and starts a fresh session, so recovery no longer fails with "A turn is already running" and then "Session not found"; the history is kept and every queued message is sent exactly once.
- The node sends one prompt at a time to an agent, so a second queued message no longer arrives while a turn is running.

## v0.34.108

- Send all now never drops a queued message. On a chat paused at its usage limit it first moves the chat to an account that has usage left and sends everything; when no account has usage, every message stays in the queue and the refusal says why, with Retry.
- A message put back in the queue after a usage limit stays there once, even when the chat fails again before it is answered.
- Every failed action in the apps offers Retry.
- When no account can take a chat, the notice also names each account that is out of credits and each account signed in on another node but not on this one, for example "Sign in Claude Code sam@example.com on the atlas node to use it here."
- A chat the node has no free session for waits and tries again every minute until the node has a free session, instead of failing with "The agent for this conversation is not running on this node".
- Archiving a conversation that waits on a permission closes its session on the node, and a node that reconnects closes the sessions of conversations archived while it was away, so they no longer hold the node's session slots.
- An assistant can switch the runner of a conversation it manages while that conversation is still running on an account at its limit.
- Assistants no longer show in the sidebar's Chats view. They stay in Workspaces and everywhere else.
- A half-written new issue is kept on the server when you leave it, and comes back the next time you press New issue, on any device, until you create it or press Discard draft.
- An issue title is bold only when something changed since you last opened it, and screen readers hear "unread".
- The Project filter on the issues page and the Group and Project pickers in a new issue search their options once the list is long, like the other menus.
- The Markdown preview of a new issue shows its pasted and attached images.
- Leaving New issue with a draft keeps the draft open in a floating window over every page, at the bottom right or as a bottom sheet on a phone. It collapses to its title, opens back as the page, or hides until you next press New issue.
- Create issue has "Create and new", which creates the issue and starts the next one in the same group and project.
- The usage panel, the Usage column in Settings, Accounts and nodes, and an account's own page say "Out of credits" for an account that is out of credits, instead of showing its last percentages.

## v0.34.107

- Images you paste or drop into a message stay where you put them. The queued message, the sent message and what the agent receives all keep text and images in the order you wrote them, for Claude Code, Codex and Vibe.
- A node that connects gets its instructions before any session starts or any waiting message is sent again.

## v0.34.106

- Issues sit below Inbox for each group, numbered per group. Search, filter and sort them. Each issue has a Markdown timeline of comments, status moves, labels and linked branches, and a comment box that takes pasted, dropped or chosen images. Agents read and comment on issues and move them along, but only you create, edit, close or delete them. Opening or commenting tells the group's assistants.
- The sidebar's top links fold into one row of icons, kept per device.
- An issue can dock the group's assistant beside it, with the issue cited in the message box.

## v0.34.105

- While Past conversations restores, archives or deletes, the bar shows a working mark beside "Restoring 3".

## v0.34.104

- Past conversations can select several conversations at once: a checkbox on every row, Shift-click for a range, a header box that selects or clears everything shown, and Escape to clear. A bar at the bottom restores, archives or deletes the selection, asking once before deleting.
- Archiving, restoring and deleting a conversation, from the sidebar, the conversation menu or Past conversations, takes the row away at once. A row the server refuses comes back with its error and Retry for that row.
- A conversation archived because its pull request was merged withdraws the messages it proposed that are still waiting for the person, as any other archive does.

## v0.34.103

- An agent that proposes a message to a subagent chat is told straight away that the chat is read-only, and no card reaches the Inbox.
- Messages a conversation proposed and the person has not answered are withdrawn when that conversation is archived or fails for a reason other than a usage limit, so their cards leave the Inbox. A conversation that will resume after a usage limit keeps them.

## v0.34.102

- An assistant can switch a conversation it manages to another signed-in runner on the same node, or change the provider of a model chat. It can explicitly resume pending work while keeping the conversation, workspace, history and watches.
- A conversation on Any model that is waiting at a limit moves to another account as soon as a usage report shows that account is free, instead of waiting for the scheduled resume, and a resume picks the account before it restarts the session, so it never retries the exhausted one.
- A Codex workspace that is out of credits stays unavailable, with no timed retry, until its usage shows credits again, and it no longer keeps a free Claude account from being chosen.

## v0.34.101

- A message a usage limit cut off before the agent answered is sent again on its own after a move, a scheduled resume or Retry, without a needless "Continue from where you stopped" turn after it.

## v0.34.100

- A node link no longer drops when an assistant's workspace turn copies back a storage folder larger than 16 MiB: the control plane now accepts node messages up to the same 64 MiB the node sends.

## v0.34.99

- When GitHub has no macOS runner for a release build, the release workflow tries the build again, up to six times, and adds its files to the published release.

## v0.34.98

- When a node cannot send to the control plane, its log names the type and size of the message it was sending.

## v0.34.97

- A permission request that names only its tool call, as Mistral Vibe sends them, now shows the command it asks about, and approvals that go by the tool's name cover it.
- Permission requests are told apart per agent session, so an agent that numbers its requests from zero again in a new session can no longer hide a new request behind an old answered one.
- A message sent while the agent waits for an answer to a permission request says once in the thread that it waits in the queue until the request is answered.
- When a moved chat finds two diverged copies of its session, the agent now hears of it with the first message after the move, not the one after.
- The control plane and nodes log why each node link ended, after how long, and which side or step failed, so repeated disconnects can be traced.

## v0.34.96

- While a chat is paused for a usage limit, or its account is known to be at one, messages wait in its queue and go when the limit resets or the chat moves to another account. Reports, watches and wake-ups wait too. Nothing is sent only to fail.
- A message that met a limit, an adapter failure or a closed session before the agent answered goes back to the front of the queue, in order and with its images. It shows once in the thread. On continue the agent gets every message it had not seen, not only the words to continue.
- Pressing Send now again while a steered message was being recorded could lose that record. It no longer can.
- A session that came back on another model than the chat's own was changed back by stopping the message it had just been given. The node now applies the chosen model before the first message, and no message is stopped for it.
- A chat that moves between accounts resumes from the copy of its session with the latest turn, not the first copy found. Turns that only an older copy has are kept beside it, and the thread and the agent are told once when two copies have diverged.
- Choosing a specific model keeps that model and its agent when continuing on another account. Mycelium explains when no eligible account can run the model.
- A session with a command running in the background is not closed to make room at a node's session limit. If other background work stops with a closed session, the chat says so and the agent hears of it. Nodes log each session they close for this.
- A node counts as online only after its own pending update is noted, so an agent update is never offered just before it.
- In Settings, menus whose choices load late keep their size and place, and on touch screens a bottom sheet keeps its opening height while its content loads.

## v0.34.95

- The group selector at the top of the sidebar takes several groups. Choosing a row ticks or unticks it and the menu stays open, Workspaces lists the conversations of every ticked group, No group included, and All groups clears the rest. The closed selector lists the chosen names. A choice saved before carries over.
- The selector's menu has the same left and right edges as the selector at every sidebar width and in the phone's drawer.
- In option menus the up and down arrow keys move between the rows.
- In a sidebar narrower than its default, a conversation row gives its first line to the title and puts the time, Cancel and the icons on the second, so titles show at every width.
- Agent updates on a node run one at a time, and the node's own update waits for the one running. A new adapter or claude command installs into a folder of its own, has to answer, and only then replaces the one in use, so a failed or interrupted update leaves the previous version working and a retry starts clean. npm's global folder is no longer changed.
- An adapter started by a wrapper script is recognised by what the script runs, so it updates too, without npm's global folder. If the new adapter does not answer with the node on the PATH, the node its wrapper names is tried.
- A replaced agent version is removed only when no process on the node can be using it, and the version before the current one is always kept.
- Nodes log every agent update: what was asked, each command, its result and the reason it failed.
- The control plane offers an agent update only when no update of the node itself is pending, offers a failed one again after an hour and then at doubling intervals up to a day, and no longer skips a node whose adapter reports no version.

## v0.34.94

- A forge that has used up its rate limit, such as GitHub answering a watch on a public repository, now says so: "GitHub has paused answering Mycelium because its rate limit is used up." It is no longer reported as a token that cannot read your account. A refused read without a token shows its status, and only a token the forge refuses is blamed on the token.

## v0.34.93

- Nodes keep their agents up to date on their own. When a node reports an ACP adapter, or a claude command, older than the latest release, the control plane starts the same update the Update button runs, once for each new version, without anyone pressing it. Nodes now report the version of their claude command alongside the adapter.

## v0.34.92

- Signing in to Claude Code from Mycelium checks the version of the claude command it will run first. One too old to sign in from Mycelium (before 2.1.126) is refused with its path, its version and the version needed, instead of opening an interactive session.
- Updating Claude Code on a node also updates the claude command the node runs, whether it came from npm or from the native installer, not just the ACP adapter.

## v0.34.91

- Signing in to a named Claude Code account from Settings, Nodes no longer asks to trust the node's home folder or warns about its settings: the sign-in runs in the account's own folder, and agent updates and default sign-ins run in the node's state folder.

## v0.34.90

- An artefact or artboard image in a message is shown whenever you can view the artefact, even if the conversation that posted it cannot. The conversation's own artefact access is unchanged.

## v0.34.89

- A message with a table or several images inside a quote or a callout no longer crashes the desktop app. Quote, callout, thinking and failure bars are drawn beside their content instead of being measured from it.

## v0.34.88

- Controls keep their place and size. A button whose label changes, such as Show and Hide, Take over and Hand back, Saving or a count, is as wide as its longest label. Controls that appear late, such as usage, watches, badges, project icons and Build log, have their space reserved from the start.
- The composer bar no longer moves while a turn runs: Stop keeps its slot beside Send, Stopping shows in that slot, and the usage, mode and settings buttons keep their widths. Dictate stays in voice mode, unavailable, and Send keeps its slot while a queued message is edited.
- The conversation header keeps the watching, project and node controls beside the IDE and More buttons, so a long or changing title, renaming or a watch arriving no longer moves them. Project, node and assistant headers ellipsise long names instead of squeezing their menus.
- Approval and inbox cards keep their buttons where they were clicked: errors show below the buttons, a resolved card keeps its height until it leaves, Revoke no longer appears where Approve was, an action item's output has a fixed height below its buttons, and the inbox stats line has a fixed height.
- Sidebar rows with a session always have two lines, so a branch arriving late no longer changes the row's height, and their time, pop-out and node slots have fixed widths. The Cancel button for a scheduled resume sits in that slot.
- Images in the thread, inline images and queued thumbnails keep one frame from loading to shown, so the thread no longer jumps when an image loads.
- Dialogs grow downwards from a fixed top, search menus keep their list height while you type, and a paged table keeps its first page's column widths.
- The new conversation and new chat screens are anchored from the top, so a notice, an error or a longer message no longer moves the card's controls.
- Virtual chats show rich messages as the conversation does: artefact and artboard images load at once, and buttons in a generated interface send their message to the chat or open a side chat.
- Full API access covers the narrower Mycelium scopes, including reading nodes and worktrees and continuing a conversation on another account. Conversation reach, expiry and per-integration grants still apply.
- When Claude profiles on a node share one sign-in, Mycelium lists that account once and uses the signed-in profile when starting a session.

## v0.34.87

- Reinstalling a Windows node with install.ps1 keeps its running sessions: it stops only the node and its runner, not the session keepers, and a binary that is still in use is set aside under a name of its own instead of being overwritten.
- MYCELIUM_INSTALL_DIR and MYCELIUM_TASK_NAME give a second Windows node on the same machine its own folder and scheduled task.

## v0.34.86

- A virtual chat opens at its last message, the way a conversation does, without scrolling down first. New messages still scroll into view while you are at the bottom.
- The memories shown after a failed call have to share words that are rare among your memories, and enough of the memory's own words. Words most memories contain no longer count, and an expected outcome such as "Nothing was resolved" is not treated as a failure.

## v0.34.85

- A virtual chat's row has the same menu as a conversation's, from a right-click or long-press: Rename edits the name in the row (Enter saves, Escape cancels) and Close removes the row. An assistant can rename a chat too, with rename_virtual_chat. Renaming a conversation from its row menu works the same way, in the row, instead of in a dialog.
- A virtual chat the assistant is working on shows in a muted colour, below the idle ones, and its name says working, until the turn that answers it ends.
- A message written in a virtual chat while the assistant's previous turn was still ending no longer stays on Sending without an answer.
- The text of a virtual message can be selected, copied and quoted, as a plain reply's can.
- A virtual message is smaller and less tall, and its box starts where the thread's text starts.

## v0.34.84

- A tool call that waits for your approval keeps its connection open while it waits, so approving after a minute or more still runs it. Before, every approval-gated call, such as tandoor__plan_meal or zulip__get_messages, was cut off after 60 seconds and nothing was saved.
- The control plane can update itself soon after a release: it checks for a new release every 10 minutes and, when one is newer than itself, calls the update hook set in MYCELIUM_UPDATE_HOOK_URL once, such as Watchtower's HTTP API.
- Tandoor pantry tools: list_inventory, book_inventory (add, remove and move between locations), list_inventory_locations, create_inventory_location and list_inventory_log. update_food can mark a food on hand, which the makenow recipe search relies on, and create_food adds a food no recipe uses yet.
- A Windows node whose running sessions started from an earlier version updates again: the running binary is set aside under a name of its own, and copies nothing uses any more are removed.
- An image pasted or dropped into a virtual chat shows as an inline badge in the message, as in a conversation.

## v0.34.83

- A node that updates itself starts the new version on its own, so a node run by hand in a terminal or PowerShell window no longer stops after an update. On Linux and macOS it replaces itself in place; on Windows it starts the new copy, unless it runs under the scheduled task from install.ps1, which restarts it as before.
- A node waiting to join shows in Needs you, with its code to match against the one the node printed and how long the code has left. Approve joins the node and Deny refuses it; either way, or when the code expires, the item leaves. Its link opens the Nodes page. The approve page works as before.
- Closing a virtual chat removes it from the sidebar, as archiving a conversation does. It stays readable and searchable, and writing in it, from either side, reopens it and brings it back.
- A node joined with its own config (MYCELIUM_NODE_CONFIG in a folder of its own) keeps its state in a folder of the same name, so two nodes on one machine no longer share sessions and status. The default config keeps the default state folder, and existing configs are unchanged.
- A screenshot pasted into a virtual chat, or a file dropped on it, is attached to the message, as in a conversation.
- The memories shown after a failed call are found by the words of its error, not by the names of the programs or tools it ran. A memory needs at least two of those words to be shown, a failure whose error no memory shares adds no notice, and memories about the person's identity are never shown there.

## v0.34.82

- Virtual mode shows only what you wrote: messages Mycelium sends on your behalf (failed-call memories, messages relayed from other conversations, schedules, workflows, mentions and wake-ups) fold into the turn's Worked line, and the queue above the message box lists only what you typed; the others are still delivered. A turn that sent no virtual message shows its last reply as one, so every answer is visible without opening the turn.
- An agent opens a virtual chat without asking first, and can give it its first message in the same call. It can also close a chat once its topic is settled; writing in it opens it again.
- A message written in a virtual chat while a tool is running waits for that tool to finish before it reaches the agent, so it no longer makes the running call fail.
- propose_instructions_edit also takes small edits, the exact old text and its replacement, applied to the revision the agent read.
- SSH access can be asked for up to 24 hours. More than 4 hours needs a reason for the length, shown on the card.

## v0.34.81

- Virtual chats: an assistant keeps each topic in a chat of its own, listed under it in the sidebar, while one session answers them all. Each virtual chat has its own messages, attachments and to-do list. Write in one with New virtual chat or from the assistant's menu; the assistant can open one too, after you approve it. A message sent while the assistant is busy is read mid-turn: until then it shows Sending, and Cancel puts it back in the message box. Closing a chat keeps it under the assistant as Closed, and writing in it opens it again.
- Virtual messages: an agent can send you a message with post_virtual_message, to a virtual chat or shown in the conversation it came from as a bubble in the assistant's colour. When a turn started in a virtual chat ends without one, its final text goes to that chat.
- Virtual mode, in any conversation's More menu, shows only your messages and virtual messages; everything else in a turn folds into one line that opens in place.

## v0.34.80

- Includes everything in v0.34.79, which was not published: GitHub refused one of the desktop client's wake word downloads during its build. That download now tries again after 10, 30 and 90 seconds before the build gives up.

## v0.34.79

- Discord and Stoat mentions are routed by ordered rules on the integration page: each rule says which server (or any server) and which people (or everyone) it takes, and sends the message to an assistant or starts a conversation with an agent in a project. The first rule that matches wins, and anything no rule takes is ignored. Add a rule with Add rule, open one to edit it in place, and reorder by dragging or with Move up and Move down in its menu. An account's single assistant from before becomes one rule for any server and everyone.
- An assistant's Schedules and triggers lists the mention rules that send to it; they are edited on the integration page.
- The memories shown after a failed call are no longer looked up by a file path or by everyday commands such as sleep and tail.

## v0.34.78

- The node binary for macOS on Apple silicon, mycelium-macos-arm64, is published: install it with install.sh. It is unsigned for now.
- The memories shown after a failed command skip the lines of a heredoc and the arguments of wrappers such as timeout.

## v0.34.77

- Terminals on a Windows node start their shell. Windows' console asks the terminal where its cursor is and waits for the answer, which Mycelium's terminal now gives. Tested on Windows 11 ARM64.

## v0.34.76

- Includes everything in v0.34.75, which was not published: Maven Central's rate limit turned its client build away, so client builds now download from Google's mirror of Maven Central first.

## v0.34.75

- macOS on Apple silicon: `install.sh` installs the node on a Mac, which then updates itself, and the desktop app ships as mycelium-desktop-macos-arm64.dmg. Both are unsigned for now. If macOS says the app is damaged or cannot be opened, clear the quarantine flag after copying it to Applications: `xattr -dr com.apple.quarantine /Applications/mycelium.app`. Wake word listening is not available on macOS yet.
- MCP tool calls from newer Claude adapters name their server once in the conversation, as a tool card again.
- The memories shown after a failed command ignore quoted text such as grep patterns and everyday utilities such as grep and head, so they are about the program that failed.
- Releases no longer carry Docker build records, and the ones on earlier releases are removed.

## v0.34.74

- Mistral Vibe conversations get the Mycelium MCP server, and with it the Mycelium tools and every enabled integration's tools, as Claude Code and Codex conversations do.

## v0.34.73

- When a tool call fails, Mycelium brings the agent what earlier conversations remembered about it, without the agent asking: the memories that mention the command's programs or hosts, or the tool's name, ranked by the error text.
- recall finds a memory that matches only some of the query's words, ranked by how many match, and returns the best matches from every group, each marked with its group. Pass groups to limit the search.

## v0.34.72

- Built-in terminals on a Windows node run cmd.exe and find agents and tools on the node's own Path, such as Node.js and the agents Install put in Mycelium's folder. Secrets stay out of them. Tested on Windows 11 ARM64.

## v0.34.71

- Includes everything in v0.34.70, which was not published: its builds were turned away by Maven Central's rate limit, so builds now retry dependency downloads for longer.

## v0.34.70

- Update on a Windows node finds how each agent was installed, through npm's .cmd shims or uv's launcher, and updates it in place. Tested on Windows 11 ARM64.

## v0.34.69

- Install puts Claude Code, Codex or Mistral Vibe on a Windows node. It uses the node's npm when it has one, otherwise downloads Node.js into Mycelium's own folder first, and installs uv with astral's Windows installer for Mistral Vibe. Tested on Windows 11 ARM64.
- Update on a Windows node still cannot tell how an agent installed through npm got there, and says so.

## v0.34.68

- Accounts and Nodes are one settings page, Accounts and nodes. Both tables list nodes in the same order, fill the page width and scroll sideways in a narrow window with the first column kept in view, and never cut a version, usage or button short.
- A node shows each available update in its row, such as 0.34.60 → 0.34.66, and has one Update button that applies them all and follows each in a dialog. Update agents is gone; the row menu holds the node's other actions.
- An agent a node lacks shows Install in its cell. Install uses the same command and dialog as Update, installs Node.js or uv first when the node has neither, and is refused where Update would be.
- A message sent while the agent is working, or while messages are queued, goes to the end of the Queued messages list instead of showing as Sending in the thread.
- A message the agent has been sent but has not started on yet shows greyed out in the thread, and turns normal once the agent answers it.
- Enter in an empty composer no longer sends the next queued message, and Send now pressed repeatedly steers a queued message into the running turn once, so repeated Enter can no longer deliver the same message many times.
- A conversation that moves to another agent drops the old agent's models and settings, so the composer no longer shows Codex controls on a conversation now running on Claude Code.
- A watched conversation that fails the same way again tells its watcher once, until the failure changes or the conversation does something else.
- The no-routing message points to Settings, Accounts and nodes.
- Nodes run on Windows 11 ARM64: mycelium-windows-arm64.exe and install.ps1, which joins the node and starts it at sign-in. Windows nodes update themselves, and sign-in and agents find claude.exe and npm's .cmd shims on the node's Path. Joining, Claude Code sign-in, running an agent and SSH are tested on Windows 11 ARM64; install.ps1, the scheduled task and self-update from a published release are not yet.

## v0.34.67

- Each Stoat or Discord account chooses the assistant that gets its mentions and direct messages, or Off, from the integration's page or from the assistant's Schedules and triggers. It is one setting, so changing it in either place changes both, and an account goes to at most one assistant.
- A Stoat account signed in as you hears mentions of you and your direct messages. A Discord account keeps its bot, and hears mentions of the bot and direct messages to it.
- An assistant's Schedules and triggers table lists its mention triggers beside its schedules, and New offers a schedule or a mention.
- An assistant can enforce its to-do list: with Enforce to-do list on under Instructions, a turn that ends without the list being updated since your last message gets one reminder to update it before stopping.
- A conversation that reaches a usage limit tries every other signed-in account of the same agent before moving to another agent on its Any model list.
- An account that reached its limit is not chosen again until the limit resets, even when its usage reads late, so a conversation no longer flips between exhausted accounts. When every signed-in account is at its limit, the conversation stops and the thread says so and when the next one resets.
- An account folder whose credentials hold no token shows as Signed out and is never chosen for a conversation.
- A model chosen in the composer before the agent's session has started is kept and applied when it starts, instead of refusing with "The session is still starting".
- The composer's model control shows a chosen account in full; the model name is shortened first.
- A message the server kept but could not deliver at once is no longer kept a second time when it is sent again.

## v0.34.66

- A message you send shows in the thread at once, dimmed with Sending. A message that could not be sent no longer disappears: it stays in place with a red border, says why it was not sent, and has Retry and Delete.
- Unsent messages are kept on the device, on the web, desktop and Android, across reloads and restarts, and are sent again by themselves when the connection comes back. A retry reuses the message's client id, so a send that arrived but whose answer was lost is never duplicated.
- Messages on their way no longer show in the Queued messages list; they show in the thread instead.
- An agent can show an image artefact, or one artboard of a design drawn as a picture, inline in its message with ![description](artifact:<id>) or ![description](artifact:<id>#<artboard id>). It loads at once through your own session; if the conversation cannot view the artefact, the description shows instead.
- Includes everything in v0.34.65, which was not published.

## v0.34.65

- An assistant's thread starts on the node chosen in its header and the model chosen in its composer, Any node and Any model unless you change them, the same way a new conversation does. Both stay switchable afterwards, as in any conversation.
- Assistants no longer have their own models and nodes: the Models and nodes settings page is gone, assistant_update no longer takes models or nodes, and an assistant's conversation handles usage limits the way any conversation does. Voice settings are kept.

## v0.34.64

- An assistant's action row menu pins or unpins it above the composer, beside Edit.
- An assistant can propose a change to one of its existing actions. The card reads Proposed a change to an action, underlines and highlights the prompt text it adds, and lists each other field as changed (Pinned: yes, was no) or unchanged. Approve changes the action in place, so its schedules keep running it; Edit opens the action dialog with the change; Decline leaves it as it was.
- An assistant can propose an action already pinned above the composer, and the card shows Pinned: yes.
- Pinned action chips sit evenly between the to-do bar and the message box, instead of right under the to-do bar's divider.
- Proposing a new action under an existing action's name is still refused, and the reply gives that action's id so the assistant can propose a change to it instead.
- A node signed in to an agent lists that agent's models as soon as it is signed in, so the model menu offers them before any conversation has run there. Mistral Large 4 and Mistral Medium 3.5 were greyed out on a node signed in to Mistral Vibe until a Vibe conversation had started on it.

## v0.34.63

- Plans show in sentence case, such as Individual instead of INDIVIDUAL, on the Usage card, the account page and Usage history.
- Every usage window shows when it resets the same way: the hours and minutes left when it resets within a day, such as 2h 40m, the weekday up to a week away, such as Tue, and the days left beyond that, such as 8d. The tooltip gives the full date: Monthly allowance, 0% used, resets Tuesday 1 December.
- A default login that reports no account name, such as Mistral Vibe's, shows the agent's name on the Usage card and its account page instead of "default".

## v0.34.62

- The sign-in from a chat's Authentication required card names exactly what it signs in: Sign in to Claude Code as an account on a node. A chat on a node's default sign-in says so, asks for the account the chat should use, and names who was last signed in there. The card names the account and node too.
- Runs on in the composer's model menu says where each account runs, lists this chat's node first and each account once per node. An expired or signed-out login shows that state, and choosing it opens its sign-in on that node.
- A newly signed-in account's usage shows as soon as the sign-in finishes, instead of up to ten minutes later.
- A Mistral Vibe plan that has no usage to share says "Mistral doesn't share usage for this plan." on the Usage card instead of showing nothing.

## v0.34.61

- On Settings, Accounts, a Claude Code login whose token and refresh have both run out shows Expired, before a chat runs into it.
- When an agent stops because its login needs signing in again, that account shows Expired on that node straight away, the banner counts it and Sign in to all includes it. It stays Expired until the account signs in again.
- Node columns on Settings, Accounts fit their state and Sign in button, and a narrow window scrolls the table instead of clipping them.

## v0.34.60

- Traces show every call the control plane makes to an outside service, such as forges, integrations, chat and speech providers, and Prometheus, with its host, path and status.

## v0.34.59

- A command run in a terminal reports its exit code once tmux has recorded it, instead of -1, and a command ended by a signal reports 128 plus the signal.
- Traces of the Usage card's provider readings show the calls to OpenRouter and Anthropic, with their host, path and status.

## v0.34.58

- While the agent works and nothing streams, the conversation ends with a thinking block: dots that hold still with reduced motion, Thinking and the seconds. Streamed thought shows live inside it, and when the turn moves on it collapses to Thought for Ns, which opens to show the thought.
- On Settings, Nodes, a node with an agent update has Update agents. It updates each agent the way it was installed, with npm or uv, and shows each one's progress, Updated, or Failed with the reason.
- A close the node never confirms ends after 15 seconds in "The agent didn't stop. Close the session to end it.", the same as Stop.

## v0.34.57

- Settings, Accounts replaces Providers: one grid with a row per agent account and a column per node, each cell Signed in, Signed out or Expired with an inline Sign in, Add, or Not installed. A banner counts the sign-ins that need you, and Sign in to all runs each sign-in in turn. Selecting an account opens its page: where it is signed in, with Sign in, Sign out and Remove per node and Sign in on another node, its plan and price, usage with Usage history, limit resets, and Remove this account.
- Any agent account can be signed out on a node, including the agent's own sign-in, so Mistral Vibe is signed in, out and removed like Claude Code and Codex.
- Settings, Chat models holds the chat, speech and decisions providers, and Settings, Nodes is a table of each node's state and its Mycelium and agent versions, with updates shown as old to new. A node opens its page inside Settings.
- The Nodes, Projects and Issues pages are gone: their old addresses open Settings, Nodes or History. A project opens from its group's Projects tab, or from Projects not in a group on Settings, Groups.
- Stop never spins forever: once the node confirms, the turn ends, and when the agent does not stop within 15 seconds the conversation says "The agent didn't stop. Close the session to end it." with Close session.
- Closing a session ends the agent's processes, leaves the working state once the node confirms they exited, and dismisses a failed conversation. Close session shows only while a session is open, and a session that fails ends its agent instead of leaving it running.
- In an assistant's menu, Retry uses the refresh icon and Clear an eraser.
- A conversation's usage no longer scans its whole history for the latest context figure, and adding to the search index no longer waits behind a pending list merge.

## v0.34.56

- On Settings, Providers, an account's menu offers Sign in again on each node where that account is signed out or expired, and it signs that same account back in. Sign in on a node in the agent's menu still adds a new account.
- A conversation that stops because its account needs signing in again, such as a Claude login that reached its time limit, shows Sign in on its error instead of Retry. It opens the sign-in for that account on that node.

## v0.34.55

- Mistral Vibe is a third agent beside Claude Code and Codex. A node with `vibe-acp` on its PATH (or `MYCELIUM_VIBE_ACP`) reports it, and conversations, assistants, subagents, workflows and Any model routing can run on it. It shows as Mistral Vibe with its own mark wherever agents are listed.
- A node signs in to Mistral Vibe with a Mistral account in the browser: the sign-in page shows in the app like the Claude and Codex logins, and the key is kept in the account's `.env` on the node. A `MISTRAL_API_KEY` in the node's environment also counts as signed in.
- A Mistral Vibe account's monthly allowance shows in the Usage card and the account's usage, with its plan and whether pay-as-you-go is on. An account whose organisation hides usage shows its plan and says so.
- Known gaps: a key that Vibe saved to the OS keyring when run directly shows as signed out; Vibe does not take per-conversation instructions, so an assistant on Vibe gets only the global instructions; Vibe sessions cannot be imported.

## v0.34.54

- A chat can be popped out into its own window: Open in new window in the conversation's More menu or the sidebar row menu, or drag its row out of the sidebar on desktop. The main window shows that the chat is open in its own window, with Go to window and Show here, and the row shows the pop-out icon. The chat window shows only that conversation, and Show in main window or closing it brings the chat back. On the web the chat opens in a browser window.

## v0.34.53

- Drop-down lists open in the desktop app's built-in browser, so the design editor's page picker can be used to move between pages instead of only the arrow keys.
- A sideways trackpad swipe, and Shift with the wheel, pan the design canvas sideways.

## v0.34.52

- An assistant runs one session at a time. Starting a new session closes any earlier session still mid-turn, and moves its watches, wake-ups, managed conversations and connections to the new session. Messages and watch notifications sent to an earlier session go to the current one, or start the next session when the assistant has none, instead of reopening the old session.

## v0.34.51

- The break reminder is a card at the bottom of the left sidebar, above Usage and the other open cards, so nothing overlaps it. It shows how long the break is overdue in minutes and seconds, announces itself once, and offers Start break and one Snooze.
- The break clock counts elapsed time: it keeps counting for up to three minutes after the window loses focus, and a longer absence pauses it without clearing it. Overdue time pauses while snoozed or on a break, starting a break resets it, and time with no conversation open is not counted.
- Mycelium refuses an Outline document patch that would delete table rows, because Outline would remove the rest of the table with them. The error names the rows and says to patch the whole table with every row to keep.

## v0.34.50

- The web client stays connected to the live stream instead of reconnecting in a loop.
- Dictation shows the words as they are heard in the composer, and the final words replace them.
- Saying just "send" while dictating sends the message without the word; "send" inside a sentence stays in the text.

## v0.34.49

- An OAuth integration whose token could not be refreshed shows Needs sign-in in Settings until it is signed in again, like FreeAgent does.
- No control is shorter than 24 pixels in any density, so every target meets the minimum size. Small controls are 24 pixels at default density too, and taller ones still get shorter in compact density.
- The setup flow's token form labels its expiry menu Expiration and its main button is the primary one, as in the design.
- Closing the integration setup while a sign-in waits for the browser, or after it finished but before Add integration, cancels that sign-in.

## v0.34.48

- Changing a conversation's model, account, agent or node while it is working takes effect at once: Mycelium stops the running turn, applies the change, and then sends any queued messages under the new settings. The move sheet has one Move, which stops the turn first. An agent that moves its own conversation still moves when its reply ends, and moves at a usage limit are unchanged.

## v0.34.47

- An agent's whole process tree stops with it: the agent CLI an ACP adapter starts no longer outlives a restart or a killed keeper, and a new keeper stops anything a dead one left running before its own agent starts, so a conversation can no longer have two copies of its agent at work.
- Keeper and SSH proxy tests wait for the event they expect instead of a short wall-clock read, so a busy machine no longer fails them.

## v0.34.46

- Conversation events say when the control plane received them, so the time an agent's harness spends reviewing a tool call before sending it can be measured.
- Mycelium's tools that only read are marked as read-only for agent harnesses.

## v0.34.45

- The archive loads 100 conversations at a time and the next page as you scroll, instead of every archived conversation at once, and its search finds archived conversations on the server.

## v0.34.44

- The apps load the sidebar 50 conversations at a time instead of every conversation at once, with anything waiting on you, pinned, flagged or running always included, and the next page as the sidebar scrolls. Subagents, managed conversations, an assistant's chats and searches are asked for where they are shown. The last list appears straight away at start.
- Integration tool calls reuse their MCP session instead of starting a new one each time.
- The Apps tab answers from what is stored and refreshes from Coolify in the background, and starting, stopping or redeploying an app refreshes it at once.

## v0.34.43

- The control plane gzips its answers, and the desktop and Android apps ask for it: the conversation list a phone downloads at start is about nine times smaller.
- Two flaky tests are fixed: the automatic logo tests wait for the node's answer, and the store tests wait for their requests in real time.

## v0.34.42

- The control plane records how long each request and tool call takes, with the database queries, node round-trips and outside calls inside the slow ones, for 48 hours. Agents read them with read_traces to find where time goes, and every response carries an x-request-id.
- The apps report how long the conversation list took to show after start and how long a conversation took to open, under the request id they waited on, so a slow start can be traced to the requests behind it.

## v0.34.41

- The web, desktop and Android apps report their errors and connection events to the control plane: uncaught errors with their stack, the notices the web page shows, lost WebGL, and the live connection opening, closing with its code and reason, and the page being hidden or shown. Agents read them with read_client_events, and they are kept for 14 days with tokens and secrets removed.
- The live connection no longer drops when an app falls behind a burst of updates, such as many agents streaming at once on an iPad: the app reopens it straight away and catches up, without showing that it is reconnecting. An idle connection is kept open with a ping every 25 seconds.

## v0.34.40

- The web app no longer shows a notice for errors while it is running, including "Script error." from scripts outside the page such as the iPad keyboard. A notice appears only when the app cannot start or has not drawn anything, and it is smaller and can be dismissed.

## v0.34.39

- The web app's error notice sits at the top of the visible page instead of over the message box, stays clear of the on-screen keyboard, and shows the same error only once per session.
- Tapping the web app on an iPad no longer raises an error: notification permission is asked on a click, and a refusal is no longer reported as one.

## v0.34.38

- People can sign in on extra addresses, such as plain HTTP inside a private network: list them in `MYCELIUM_EXTRA_ORIGINS` and add each one's `/auth/callback` to the identity provider. The public address keeps its callback and secure cookies.

## v0.34.37

- The web app draws again in Safari 27.2 on iPad, iPhone and Mac, which had left it white after loading (WebKit bug 329421, Compose CMP-10986).
- If the web app still has not drawn shortly after it loads, loses its graphics, or hits an error, a notice says what happened while it keeps running, and a blank-canvas notice goes away by itself once it draws.
- A new release of the web app is picked up on the next load instead of a cached older copy.

## v0.34.36

- The web app shows what went wrong instead of a white page when it stops after loading, or when the browser refuses or loses its WebGL context.

## v0.34.35

- A release or pipeline watch on github.com reads GitHub's public API, even when a GitHub account is connected whose token cannot read Actions. Watch a private repository through the connected forge by its kind, id or project.

## v0.34.34

- A release or pipeline watch that Mycelium cannot check tells its conversation why, once, and keeps checking, instead of staying silent until it is stopped.

## v0.34.33

- elect.horse results are read again: the horse's seats come from the game's seat list, the expert daily counts as its own puzzle, and a draw is kept and shown as "Draw, N seats" with a drawn count in the stats.

## v0.34.32

- read_usage reports the tokens a readable conversation used between two times: input, output, cache read and cache write, and cost, in total and per model.
- An agent stops when its keeper goes away, and a second keeper for the same conversation is refused, so an orphaned agent can no longer keep editing beside its replacement.
- Projects can be archived, restored and removed from the project page's menu. Archived projects leave the pickers and show under Archived in the Projects list's node filter; removing one keeps its conversations and leaves its files on the nodes.
- read_conversation shows each message once.
- A bot mention on Discord, or on Stoat with a bot token, wakes the assistant a mention trigger routes it to, with the message and the ten before it. Triggers are set up through /api/v1/mention-triggers for now.
- The desktop app no longer keeps Outline browsers running after their panel closes, and never closes one that is still on screen.

## v0.34.31

- A subagent or workflow with a step in a group the asking conversation's group is not connected to names that group on the approval card, on that step only, and approving re-checks every step after your choices. Steps reaching two unconnected groups are refused before any card, and approving never connects the groups.

## v0.34.30

- An action item can carry a command. add_action_item takes a command, and optionally the node and folder to run it in; the Inbox card shows the command with Run, Copy and Mark as done. Run starts it in a terminal on that node, shows its output on the card, and resolves the item when it exits with code 0; a failure shows the exit code and output with Retry and Open in terminal, and the agent that added the item is told the result.
- Approving an instruction edit merges it onto the current text, read fresh from GitLab, GitHub or Forgejo, instead of refusing because the instructions changed. Two proposals on the same layer can both be approved, a change made on the forge is kept, and a write that races another commit is retried. An edit the file already has is approved without a commit, and a write the forge refuses gives the forge's reason. A proposal is out of date only when its lines overlap a newer change; then nothing is written, it keeps waiting, and Ask the agent to redo hands the agent the overlapping lines. Approving the same proposal twice at once commits it once.

Running an action item's command needs its node on Mycelium v0.34.30 or later; older nodes refuse Run and say which version they need. Opening a card while its command is already running shows output from that point on.

## v0.34.29

- An agent can ask to start one conversation in a group its group is not connected to. Instead of refusing, start_conversation shows a card naming both groups, the project, node and first message; Create starts exactly that conversation and never connects the groups, and Create and connect links only the two conversations.
- A refused API call says why: the action needs full access, the conversation is in a group the token cannot reach, or the token lacks a named scope.
- A conversation that fails before its first message tells the conversation that started it why, and read_conversation shows a conversation's errors among its messages.

## v0.34.28

- The Discord and Stoat message tools read past one page: get_messages takes before or after a message id and up to 500 messages, and each result says what it covered and where to carry on. Discord search pages through its results too.

## v0.34.27

- A repository is one project, with a checkout on each node it is on. Projects lists each repository once with its nodes, the project page shows and manages its checkouts, starting a conversation picks the project and then the node, and New project offers to add a checkout when the repository is already a project. Existing duplicate projects of one repository are merged when the control plane starts, keeping every conversation.
- A flagged item in Needs you can be opened or dismissed without replying, the chevron only expands it, and the project and chat title are one link to the conversation.
- An assistant can manage an existing conversation, through manage_conversation or "Let <assistant> manage this" in the conversation's menu.
- Agents can message an assistant by name or id, and read or watch its chat, with the usual approval across groups.
- An agent can ask for full API access, shown as its own choice on the approval card that you can untick down to narrower scopes.

## v0.34.26

- Adding an MCP server offers Sign in whenever its authorisation server can be found, not only when it accepts dynamic registration. Mycelium uses its own client metadata document where the server reads one, or a client ID and secret you registered yourself, with the callback address shown to copy. The setup waits for the browser, says why when sign-in fails or is not offered, and keeps Token as the other choice. Re-authenticating an integration in Settings waits for the result too.
- A signed-in integration is refreshed after any rejected token, including calls through the integration API proxy, and one that needs more access says which.

Desktop and Android apps older than v0.34.26 cannot add a new integration by browser sign-in against this control plane; signing an existing one in again still works.

## v0.34.25

- In a narrow Usage card the bars get shorter instead of the percentages and reset times being cut off, so "100%" and "23h 59m" always show in full and the columns still line up.

## v0.34.24

- A Claude conversation keeps its Mycelium tools when its session restarts, for example on a move to another account at a usage limit or a model change. Each run of an agent now has its own credentials file, so the end of an earlier run no longer removes the file a newer run is using.

## v0.34.23

- A message you send arrives once, even after a double tap, a retry or a reconnect, and a double tap on Start makes one conversation or chat. Voice sends are covered too.

## v0.34.22

- elect.horse, the daily gerrymandering puzzle, is in the Wellness puzzles. Mycelium reads today's result from the game when you open it, with the seats won as the score, or you can enter it by hand.
- The desktop app zooms out to 50%: Ctrl+- steps through 75, 67, 60 and 50%.

## v0.34.21

- Switching to another tab and back keeps the Outline panel as it was: the open document, collection and account, the expanded folders, the tree's scroll position and whether the panel is open. On the desktop the document itself keeps its page, scroll and history without reloading.

## v0.34.20

- You can record a Claude limit reset by hand, with its kind and expiry, from the Claude account's menu on Settings, Providers. Recorded resets show in the Usage card like Codex banked resets, soonest expiry first, and Use reset marks one used in Mycelium without contacting Anthropic. Expired and used ones drop off.
- One malformed tool can no longer hide every Mycelium tool from an agent. A session that starts without its Mycelium tools says so in the conversation, and a client that reconnects after the control plane restarts is told to fetch its tools again.

## v0.34.19

- The Usage card marks the account an assistant's chat runs on as This chat, as it does in any other conversation.

## v0.34.18

- Agents can show images in a reply. A new Web search integration offers search_images, and images whose exact address came from that search load in place, fetched by the control plane and never by your device. Several in a row form a gallery, and the enlarged view names the site and opens the page the image came from.
- Any other image in a reply waits behind Load image from its host, and nothing is requested until you press it. An image on a private network, over 10 MB or not an image says why it is not shown and keeps a link to it.
- Fetches made for agents refuse private addresses on every redirect, not only the first address.

## v0.34.17

- The desktop app stays responsive while agents stream into long conversations. Pinned cards no longer re-read every earlier reply, which pushed recent messages out of the formatting cache, and Needs you no longer rebuilds a whole conversation for each of its waiting approvals on every streamed word.

## v0.34.16

- A side chat or fork of an agent chat stays in Chats under its parent instead of also showing in Workspaces, and shares its parent's folder, which is kept until no conversation uses it.
- A side chat of an assistant's conversation stays with its assistant.
- An agent chat continued on a model and back again returns to Chats with a fresh folder, and a model chat continued on an agent with no folder becomes an agent chat in Chats.
- The subagents card starts collapsed unless a subagent is waiting on you.
- An integration tool whose input schema is a reference is listed with the object it names, so agents can call it.

## v0.34.15

- An environment started from an assistant's chat shows there, in the same side panel as in any other conversation. Assistant chats now have the full panel rail.
- Using an existing folder as a project recognises a remote that names the forge through an SSH config host alias or a git insteadOf rewrite, by resolving it the way git does. The node needs Mycelium v0.34.15 or newer for this.
- A folder on a node in the New project dialog no longer shows a ~/projects path under Set up on.
- A message proposal in Needs you is headed by its assistant's name and shows the reason the agent gave for it, not the conversation's latest message. An agent can withdraw its own pending message with withdraw_message, and a newer message to the same conversation replaces the older one.

## v0.34.14

- The Usage card is half as tall: each window is one row with its bar, percentage and reset, and one line says when usage was last read. Anthropic API spend shows beside the subscription accounts, today's and this month's, once an Admin API key is added to the Anthropic provider in Settings, Providers. OpenRouter spend uses the same row.
- Agent chats in the Chats list sit flush left like every other chat, with the same status dot and agent mark, and an Inbox item without a project no longer leaves an empty icon space.
- Feed badges keep their full label at every text size.
- The project tools name the node by its name instead of its id.
- A Claude conversation's Mycelium credentials no longer appear in the node's process list: the node keeps them in a private file that the agent reads, and removes it when the session ends. You can revoke a conversation's Mycelium credentials, or one credential by its SHA-256, with POST /api/v1/mcp-session-tokens/revoke. The node needs this release.

## v0.34.13

- A new chat can open in an existing worktree of its project, including worktrees made with plain git. The node needs Mycelium v0.34.13 or newer.
- Cloning a project no longer reports failure when the clone worked, and a clone still becomes a project when the app stops waiting. Cloning again onto a folder that already holds the same repository registers that folder instead of refusing it, so a clone left behind by an earlier failure can be recovered. A new project is filed under the group it was started from.
- Three changes announced in Mycelium v0.34.11 that were missing from v0.34.11 and v0.34.12 are back: a model, mode or setting the agent refuses leaves a notice instead of failing the conversation, Needs you lists every waiting approval from any conversation that is not archived, and Stop shows only while a turn is running.

## v0.34.12

- The Wellness & Learning page has a Start a break now button that starts a break straight away, the same break the reminder offers.
- A conversation that arrives just after the app connects stays in the list instead of being dropped by the first refresh.

## v0.34.11

- A conversation that reaches a usage limit is caught even when the agent sends the limit message before a usage update or after its turn has ended, so it moves to another account instead of sitting still. A side chat at a limit with every account spent moves on when another account resets.
- A model, mode or setting the agent refuses leaves a notice in the conversation instead of failing it, and the model button shows the model the agent is using.
- Stop shows only while a turn is running and turns into Stopping when pressed.
- Needs you lists every approval that is waiting, from any conversation that is not archived.
- Release and pipeline watches report back even when a webhook was registered, and a workflow step stays running while its agent waits on background work.
- Feed posts can carry inline badges for a project, type, outcome or anything custom.
- You can open a to-do item to its details and edit the list, saving with or without telling the agent, and an assistant's list survives Clear.

## v0.34.10

- Voice mode in any conversation: one control in the composer listens, then reads the reply aloud. The agent is told when voice mode starts and stops, and can add a short spoken version of its answer, which is the only part read aloud and is never shown in the thread.
- The subagents card also lists the subagents a conversation started itself, with the reply field when one is waiting, and a subagent that fails tells the conversation that started it.
- A group connection can work one way or both ways. Agent connections shows each connection's direction and can change it, and the approval card connects only the direction asked for.
- A conversation whose finished turn asked you a question moves straight away instead of waiting for a turn end that never comes.

## v0.34.9

- Action items: an agent can add things for you to do, such as an update only you can run. Each stays in Needs you, even after you write in the conversation, until you mark it done or the agent sees it has happened and resolves it. A conversation can hold several, adding one raises a notification, and a conversation with an open item is not archived when idle. Agents use the add_action_item and resolve_action_item tools.
- A chat turn's token usage is saved together with the end of the turn, so the Activity page never shows a finished turn with no tokens.

## v0.34.8

- Opening a chat that runs an agent in a scratch folder keeps the sidebar on Chats instead of switching to Workspaces.
- A workflow step or subagent that names a model starts on that model, checked against the models its node reported, instead of failing with "none reported yet".
- Each release publishes the local speech runner image as ghcr.io/mycelium-app/mycelium-local-speech.

## v0.34.7

- Settings has a Voice section holding every voice setting: how you talk, how speech becomes text, how replies are spoken and what leaves the machine, with Try it for speech to text and reading aloud. It replaces Privacy and takes the Speech table from Providers, the voice and speed from the Voice assistant and dictation from Experiments.
- Speech to text can run on the server with a Hugging Face model. The control plane downloads it once, shows its progress and size, reuses it and can remove it, so audio stays on the server.
- An OpenRouter provider lists its transcription models, such as Voxtral, and transcribes with them.

## v0.34.6

- The subagents card lists waiting and running subagents and those finished in the last hour, in a list that stops at about five rows and scrolls. It is not drawn when nothing qualifies; older subagents stay in the side panel's history.

## v0.34.5

- Tandoor: edit and delete recipes with their steps and ingredients, set recipe images, import a recipe from a page, find foods, units and keywords, set food nutrition, change and delete meal plans, and uncheck or remove shopping list entries. search_recipes takes filters, and get_recipe returns everything update_recipe takes. check_off_item no longer takes checked; use uncheck_item.
- A conversation that hits a limit with no free account resumes when another account in its routing resets.
- An approval review refused for exhausted credits counts as the account's limit, so the conversation moves to another account.

## v0.34.4

- A message sent while an assistant's session is mid-turn queues into that session instead of starting a new one.
- An API token granted to a conversation reaches conversations in its group and connected ones, with the same limits as reading another conversation.
- Re-authenticating an OAuth integration such as Outline signs the same account in again, keeping its name and tool names.
- The start proposal test for a call with no conversation runs again.

## v0.34.3

- The Outline side panel shows the collection's document tree above the document, with an account and collection picker, on desktop, Android and the web.
- Clicking a Linux notification's body opens its conversation, break notifications open nothing, and a failing notify-send falls back to gdbus.
- A Codex conversation on a signed-in account resumes after moving to another node. Only the control plane needs this version.
- The unread dot sits in the row's trailing status slot, where the time or status icon goes.

## v0.34.2

- The subagent proposal card lets you change the model, using the same model picker as the message box. A Claude agent that has offered no models in a conversation falls back to the models its node reported.
- The start proposal integration tests run again.

## v0.34.1

- The built-in Voice assistant is no longer listed under Assistants in the sidebar; it stays at the bottom left, in the Inbox dock and on the Assistants page.
- Voice conversations never wait in Needs you or add to the Inbox count.
- A Claude conversation on a signed-in account resumes after moving to another node. Only the control plane needs this version.

## v0.34.0

- A conversation's watches are one Watching control in the header.
- A conversation with an agent reply you have not opened is unread: its sidebar row shows a white dot and a semibold title.
- A favourite that names only a harness, with no model, can be chosen.
- Inbox items and sent messages render Markdown; compact previews keep their line limits.
- Managed conversations idle for 3 days archive themselves, and managers can archive theirs. A manager's message reopens an archived conversation it manages. The 3 days is fixed, with no setting.
- Settings, Providers has a Speech section: speech to text and reading replies aloud each use a stored provider and model, chosen in a model dialog, with "Choose a model" when no model is recognised.

## v0.33.0

- Tool calls no longer fold into a "Show N tool calls" row; they show as they did before v0.32.0.
- Subagents show in the thread as a card, each row with its status, harness, model, status and run time. A subagent waiting for an answer gets its own card with its question and a reply field that sends straight into it.
- A pending artefact access request appears in the Inbox's Needs you.
- Renaming an integration account changes its title and keeps the tool names agents use.
- A backup asked for while one is running goes round again instead of being dropped, so a deletion always reaches the repository.
- read_artifact takes save_to, writing what it reads to a file in the conversation folder.

## v0.32.0

- Workflows leave the sidebar for the conversation's side panel: Subagents and workflows is one history, newest first, and a workflow opens there to its steps, with a waiting gate's Decline and Approve in the gate's row. The Workflows page and manual workflow form are gone.
- show_conversation brings another chat into an assistant's thread as a live card: its state, latest result and everything it waits on, with the same approval cards as the chat itself, and a reply box that sends straight into it as you. Only you can approve.
- Three or more tool calls in a row fold into one row, and anything waiting on you inside them is shown above the composer instead.
- Chats and workflow steps that agents start use Any model when they name no model or account, and take an optional routing.
- The Inbox's Voice dock always sits below Needs you and takes typed requests; the microphone setting only controls listening.
- An assistant's notifications carry the assistant's name rather than the thread's title.
- A conversation restarted while busy, for new secrets, a reload or another account, no longer gets stuck before it starts. Nodes need this version.
- design_set_artboard takes the artboard's HTML from a file in the conversation folder.

## v0.31.0

- Tasks is retired: the board, its sidebar link, the /api/v1/tasks routes and the propose_task, ask_question, list_tasks, approve_task, decline_task and close_tasks tools are gone, and the tasks table is dropped. An agent asks its question as an ordinary message and ends its turn; a turn whose last agent message ends with a question leaves the conversation in Needs input, and the thread shows "Waiting for your answer" after the last message.
- The Inbox feed is native: agents post one sentence per release or finished feature with post_to_feed, shown newest first with a link to the chat. Murmur is no longer a feed source.
- An assistant's conversation moves to another node with its storage, transcript and secrets. Nodes need this version.
- Chats started by another conversation before v0.29.0 count as managed even when their starter has been renamed since.
- A failed workflow marks its unstarted steps not run at the same moment, and a goal sent again shows as pending before it is delivered.

## v0.30.0

- Inbox sits under New conversation and is the screen the app opens on. Stats show tokens per second, today's spend by hour, account usage and what is running; Needs you lists pending permissions, questions, proposals, workflow gates and flagged chats from every conversation, each resolved in place; the feed shows Murmur posts when a Murmur integration is set up. Narrow windows collapse the stats, and phones get Needs you, Feed and Stats tabs.
- With Voice open on the Inbox, saying approve, decline or an answer acts on the outlined question or proposal. Permission requests and workflow gates still need a tap.
- Paperless-ngx has an api tool for any /api/ path and query, with all_pages; GET runs at once and writes follow the account's approvals. download_document saves a document's original unchanged with save_to, and get_document saves the whole OCR text when save_to is used.
- all_pages keeps the caller's filters on every page. FreeAgent's next-page links drop them, so a filtered read used to return every row after the first page.
- send_to_conversation delivers at once to a conversation in the same group, as read_conversation already allowed.
- A connection between two conversations expires a week after it was last used, and each delivered message renews it. A managing link is kept while the managed chat is busy. Settings, Agent connections shows when each expires. Group connections do not expire.

## v0.29.0

- A conversation started by another conversation is managed by it. Managed conversations sit in a Managed by assistant section below Working, collapsed by default, and never notify the person: their events go to the manager. Conversations started that way before this version count as managed.
- flag_for_person brings a managed conversation to the person with a reason: it returns to its usual section showing the reason, and notifies. The flag clears when the person writes in it, and Take over in the conversation menu ends management. Archiving the manager returns its conversations to their usual sections.
- An approved or declined assistant change no longer stays above the composer. Applied changes are listed under Changes agents made in the assistant's settings, each with Undo.
- Pinned sidebar assistants show a pin, and the sidebar lists up to 12 assistants.
- An assistant's instructions approved while it works in a folder survive the copy back and reach the folder.
- send_to_conversation says a message was queued, not sent, when the target is in the middle of a turn or its node is offline.
- Integration tests fail, saying how to start the test database, when MYCELIUM_TEST_DATABASE_URL is unset.

## v0.28.1

- Republishes v0.28.0, whose desktop and web build failed.

## v0.28.0

- A conversation started with start_conversation or start_subagent tells the one that started it when its turn ends and it has finished, failed or is waiting on the person. watch_conversation does the same for other conversations it can read, and unwatch and list_watches manage watches.
- watch_pipeline and watch_release tell a conversation when a GitHub Actions run or GitLab pipeline finishes, or when every run for a release tag has finished. Connected forges deliver through webhooks Mycelium registers; otherwise, and for public GitHub repositories, Mycelium checks every minute.
- wake_at wakes a conversation once at a time with a note to itself, and survives restarts.
- Notifications arrive as messages that wake an idle conversation. Several that arrive while it works come as one turn, each state change notifies once, and a turn started by a notification notifies nobody.
- A turn that ends with an open question leaves the conversation in Needs input instead of looking finished.
- A conversation shows its pending wake-ups and what it watches above the thread, each with Cancel or Stop.

## v0.27.0

- Add account on FreeAgent reuses the existing account's OAuth app, so it goes straight to naming and signing in. Use another app enters new credentials.
- FreeAgent accounts are titled with their company's name from FreeAgent, and an account set up without a name takes the company's name.
- FreeAgent has an api tool for any v2 endpoint. GET runs at once, writes follow the account's approvals, all_pages returns every row, and requests wait out rate limits.
- A file argument can ask for base64 with "encoding": "base64", for attachments such as PDFs.
- Any integration tool takes save_to, which writes the whole answer into the conversation folder. Nodes need this version.
- Opening the project picker puts the cursor in its search.

## v0.26.2

- Ctrl+` shows or hides the terminal in the desktop app whatever has keyboard focus in the window.

## v0.26.1

- The environment live view reconnects with a fresh ticket after its connection drops, instead of staying black.
- Publishes the v0.26.0 changes, whose build did not finish.

## v0.26.0

- Assistants can have an icon, an uploaded image or their first letter, on a colour, chosen from Change icon in their settings.
- With All groups chosen, sidebar assistant rows start with their group's name, as conversation rows start with their project's.
- A subagent's model can be named by its id or display name. A model the agent does not offer is refused before the approval card, with the models it does offer, and list_places names each agent's models.
- Workflow cards under a conversation can be unpinned, and a finished, failed or stopped workflow leaves two minutes after it ends.

## v0.25.1

- Cmd+V, Ctrl+V and Shift+Insert paste into the terminal on desktop and the web.
- Agents and terminals start with the folder's direnv environment when direnv is installed and the folder's .envrc is allowed.

## v0.25.0

- Agents can list the task board with list_tasks, showing each task's column, age and source, and approve, decline or close tasks with approve_task, decline_task and close_tasks. Each change asks on an Approve or Deny card in the conversation, and closing several tasks asks once for the whole batch.
- Tasks have a Closed state. A closed task leaves the board.
- Agents can register a project with create_project and change its group or test command with update_project, each after an Approve or Deny card.
- API tokens with conversation read access can read the task board.
- Swiping the phone sidebar open closes the keyboard.

## v0.24.4

- The pull request panel renders markdown in its summary and comments.

## v0.24.3

- Any account, and each favourite in the Any model list, now picks the account whose weekly window resets soonest while it still has usage, so weekly usage is not lost at the reset.

## v0.24.2

- The break reminder can no longer be dismissed. It ends when you start a break or switch break reminders off, and it can be snoozed once: when it comes back it offers only Start break.

## v0.24.1

- View staged in the git panel opens a Staged changes tab with only the staged files and their staged hunks, and says so when nothing is staged. View diff still shows every change.

## v0.24.0

- The default mode in Settings, Agents offers the modes each agent last reported, under its own names. Auto for Claude Code is its real auto mode and Accept edits is a choice of its own, and Codex defaults are applied with the ids Codex reports. Saved Codex defaults move to the new ids.
- An assistant working in a workspace has the Mode control of any workspace conversation.
- Each walkthrough step has a reviewed toggle, and Approve in a step marks it reviewed and opens the next one. Sections show as reviewed once all their steps are, the header counts reviewed steps, and reviewed state is kept with the walkthrough on every device. Steps are no longer marked viewed on their own.
- Check your understanding shows each question as a card with radio options, its feedback under the options, a Back to step link and a primary Check. The step list stacks above the step in a narrow panel.
- Agents can read another conversation in the same group, a connected group or a connected conversation with read_conversation.

## v0.23.1

- Tab copies a prepared squash or merge message into an empty commit field so it can be edited.
- Two-line conversation icons are smaller, with the same title alignment.
- Conversation rows hide a standalone main branch subtitle and retain feature branches and pull request details.

## v0.23.0

- The New conversation project menu lists each project once. The node follows the project you choose; when no online node has it, Run on asks you to choose a node and offers to clone it there. Tasks and Schedules pick projects the same way, and a project you just cloned stays chosen.
- Terminals keep running under tmux when the node restarts, and come back with their conversation and scrollback.
- Environments open no network ports: the desktop is shared over a private socket and the browser is driven over a pipe.
- Kubernetes outposts join with a single-use token from Add an outpost, and adopt session pods from before outposts.
- New conversation applies the chosen Mode and reported Effort before its first prompt, underlines the project in the headline and shows nodes in their colours everywhere.
- Provider accounts are named by the part after the @ everywhere, two-line sidebar rows show a larger project icon, and the phone Projects screen fits its rows.

## v0.22.0

- Stored secrets are encrypted at rest. Set MYCELIUM_SECRET_KEY, or the control plane creates a key in its data folder on first boot; back that file up. `mycelium control rotate-secrets` rotates it.
- Kubernetes outposts: several Kubernetes nodes can share one control plane, each in its own namespace with its own names and labelled pods. Add one from Nodes, Join, Add an outpost.
- Terminals survive closing and reopening the app, including when the first load fails or the node is slow to send the scrollback.
- Up in an empty composer edits the last queued message.
- Zulip tools fetch a message by id or permalink, page through history, filter by channel, topic, sender and date, accept Zulip search operators such as from:me, and say whether more messages exist.
- The place strip under New conversation is two controls: Run on for the node and a control for the checkout, worktree or folder.
- Show chat beside an app or artefact with no conversation lets you choose one, and Change chat picks another.
- A session approval for a Coolify api write covers only that method and resource, and deletes always ask.
- Permission cards close when the agent abandons the request, and an older node is told at once that it cannot create folders.
- Security hardening: the node link refuses another node's conversations and closes a flooding node, node folders stay inside the projects folder and are private, and terminals no longer inherit the node's secrets.

## v0.21.0

- Apps open inside Mycelium, beside the conversation that built them, and an open app can show its conversation next to it. Open in browser stays available.
- A new project's repository can be created on any connected forge, under its account or a GitLab group or organisation.
- Any model stays on the model a conversation is using until that model reaches a limit, then moves to the first favourite with usage left. It no longer switches back when usage returns, which would lose context.
- The usage card says the weekday a window resets when it is a day or more away.
- Ctrl and Alt with the arrow keys move and select by word across a pasted block, citation or image in the composer.

## v0.20.0

- Coolify agents can use the whole Coolify API, including databases, services, volumes and domains, and can create a database and get its connection URL. Reading never asks; anything that changes something asks first.
- The folder browser can create a folder. A new conversation with no project starts a new project with a generated name, and can create its repository on your forge at the same time.
- Repository lists have a Refresh button that fetches from the forge straight away.
- Repositories can be set up from the Projects screen on a phone.

## v0.19.0

- Terminals live on the node: they keep running through dropped connections, control plane restarts and app restarts, and come back with their scrollback. Tabs and splits are saved per conversation, so every device opens the same layout.
- The terminal on a phone is a full-screen sheet you type into with the keyboard, with a key row for Esc, Tab, Ctrl, the arrows and Paste, and one terminal at a time.
- Coolify can be given the whole instance. Agents choose the project, server and environment for each app, and an integration limited to one project can be widened from its account page.
- Environments no longer need Chromium on the node. Browser tools say when no Chromium-based browser is open.

## v0.18.0

- Agents keep a to-do list for the conversation, pinned above the composer and expandable to its checklist. Claude Code and Codex fill it from their plans, other agents and chat models set it with a tool, and whoever continues the conversation on another model or account is given it.
- New conversation chooses the project in the headline, with the place in a strip under the composer. The no-node notice is one line with Nodes inside it.
- The phone connects as soon as the server answers instead of after loading everything, and coming back to the app reconnects a stale connection at once.
- Move is a split button: move after this turn, interrupt and move now, or copy the conversation to another node and keep this one running.
- The model menu shows names only, its account submenu has icons, and the Fast mode and Agent harness settings are gone from the composer bar.
- Shorter switch and Any node lines, markdown tables with aligned cells, letter avatars for every assistant, and assistant actions that run on the assistant's own settings.
- Fixed the model menu crashing when a favourite was saved twice, and favourites that differ only by account are kept.

## v0.17.0

- One model selector combines agent accounts and chat models, with search, favourites and an account submenu. Favourites are the ordered Any model list. Selecting a particular account keeps it pinned when it reaches a usage limit.
- New conversation is the default screen. Schedules is in Settings; History, Tasks and Workflows are experiments, off by default. Groups have their own icons.
- Terminals open below the conversation with Ctrl+`, with tabs, splits and draggable dividers. They keep running when you leave the conversation. Agents can read or type through the existing approval flow, and session permissions are available from the mode menu.
- Any node chooses among the nodes holding the project, using free resources and the node preferences in Settings, Agents. The place menu can clone a project onto another node; sending while cloning waits for the checkout to finish. Conversations can be snoozed, and chat width can be Comfortable, Wide or Full.
- GitHub, GitLab and Forgejo share the issues and pull requests list, with authors and assignees. Pull request previews show Summary, Timeline and Code, refresh when the forge changes, and can filter unresolved comments. Pull request state appears on conversation rows, and typing @ in the composer can refer to an issue or pull request.
- Citations are inline composer chips, with surrounding text written in the composer. Path badges reveal local files in the system file browser and retain remote node context. Queued messages have a Send now split button, and assistant files and secrets are edited in dialogs.
- Chat models pick up MCP tool changes between tool rounds. An OpenAI-compatible chat provider can also supply Decisions answers from token probabilities.
- Fixed composer keyboard handling, overlapping daily activity, narrow sign-in screens, stale terminal scrollback and approval requests whose identifiers are reused. Codex credit exhaustion shows the explanation and recovery actions instead of Internal error, without inventing an automatic reset time.

## v0.16.1

v0.16.0 was tagged but not published. Every screen change in this release was designed in the canonical design artefact first.

- New conversation starts from the composer: project and place sit beside the account and model controls, the project picker searches and lists recent projects first, the place menu chooses the node and an existing checkout or a new worktree with its branch, and a folder is only asked for when there is no project. The composer starts on your most recent project and stays usable with no node online.
- The folder browser has the path first and a single primary action, Choose this folder.
- Cowork environments have a searchable app launcher with open windows, recent apps and apps grouped by kind, and the thread shows when an environment started, when you took over or handed back, and when it stopped.
- The live environment view renders again while the agent is in control.
- While listening, voice offers Send and Cancel, and the microphone says it sends what was heard.
- Wake phrase: say "Hey Mycelium" or "OK Mycelium" to start voice in the Linux desktop app (Settings, Privacy). Detection runs on the device, and audio is discarded unless the phrase is heard.
- Experiment: Kubernetes nodes. A node in a cluster runs each conversation in its own pod from the `ghcr.io/mycelium-app/mycelium-agent` image, with Claude Code and Codex preinstalled and agent sign-ins from a Kubernetes Secret. Turn it on in Settings, Experiments, then join one from Nodes. The node page shows its cluster settings and each conversation's pod. See `docs/KUBERNETES.md`.
- Every node page has the More menu with Rename, Drain and Revoke.
- Security, from independent reviews by Claude Opus 5.5 and Claude Mythos 5.1:
  - Each agent session gets its own short-lived Mycelium token instead of the node's credential, and Mycelium's tools act for the conversation's owner. Nodes on older versions lose Mycelium's tools until they update.
  - A scoped API token can no longer approve its own access requests, cookie requests are checked for their origin, and sign-in redirects stay on the control plane.
  - The global instruction layer and dashboards are limited to operators (`MYCELIUM_OPERATORS`, by default the first allowed email). Memories, imports, SSH access and device sign-ins are limited to their owner.
  - With `MYCELIUM_ALLOWED_EMAILS` set, sign-in needs the identity provider to mark the email as verified.
  - Outbound requests no longer follow redirects or reach link-local and cloud metadata addresses, and oversized replies are refused. Integrations on your own network keep working.
  - Forge credentials no longer reach repository hooks or a rewritten `origin`; git stays inside the projects folder.
  - Private artefacts are only shown to their owner, page artefacts run in a sandboxed frame and keep their data store, and only the owner can write to a page's data store.
  - Actual's encryption password is no longer returned with its settings.

## v0.15.6

The first release published on GitHub. v0.15.3 to v0.15.5 were tagged but never published.

Mycelium now lives at [github.com/mycelium-app/mycelium](https://github.com/mycelium-app/mycelium). The repository history was rewritten for the move, so clone it again rather than pulling into an old clone.

- Releases are published on GitHub: the binary, desktop, web and Android downloads are on the GitHub release, and the control plane image is `ghcr.io/mycelium-app/mycelium`. Nodes on this version update themselves from GitHub.
- The Android app is signed with a new key. Uninstall the old app once, add `https://github.com/mycelium-app/mycelium` in Obtainium and sign in again; later releases install over it as usual.
- The installer reads the latest version from `releases/latest/download/latest`. Its `MYCELIUM_S3` override is replaced by `MYCELIUM_RELEASES` and `MYCELIUM_LATEST`.
- On macOS the node's launch agent is now `app.mycelium.node`. Unload and remove the old Mycelium launch agent in `~/Library/LaunchAgents` before reinstalling.
- The Nix flake is `github:mycelium-app/mycelium`.
- The README and the landing page are up to date, and the landing page sends you to the README for installing.
- The control plane image is published without build attestations, and only once every download and the signed Android app are ready.
- Usage history no longer imports readings from the previous orchestrator. Readings it imported before stay in the history.
- The design editor's source moved to `clients/editor` beside the other clients.

## v0.15.2

Every screen change in this release was designed in the canonical design artefact first.

- The composer bar shows the same controls in the same order everywhere, each once: a failed conversation keeps the account control so you can switch to an account that works, and a chat on a chat model has one model control that also lists your agent accounts.
- The account control always names the current account or model in words, never an internal id.
- One account picker everywhere you choose an agent account or chat model: the composer, New conversation, New chat and open chats. It has search across accounts, nodes and models, favourites and recents, clear section headings, and each account shows its node (or This device) beside its usage.
- Continuing a conversation on an account on another node is refused when that node does not have the conversation's folder, with Move to that node offered instead, so a conversation can no longer end up on a node where it cannot run.
- A new chat started on an account on a given node starts on that node.
- The mode and model you chose are applied every time a session starts or resumes, and the composer shows what the agent reports, so a conversation that says Auto runs in Auto.
- A failed conversation can be moved, and the move button says Move unless a turn is running.
- The conversation header moves the project, node and Open in IDE into its menu when space runs out instead of dropping them, and a failed conversation shows one Retry, inside the error.
- Queued messages show their images, and editing one opens it in the composer with its images; it is held back until you save. Queued messages can be reordered from the keyboard.
- An alert's actions sit inside the alert, such as signing in to GitLab's MCP server.
- Images in the composer and its hover preview are shown whole instead of cropped to a square.
- A break that ran over records how long you were actually away, the break note box starts empty each time, and restoring an archived conversation keeps it open.
- The setup progress bar in Projects sits on its row's centre line, and the New conversation button there is no longer cut off.

## v0.15.1

- Every chat can have an environment, including chats on a chat model: the Environment tab is in every chat, and starting one uses a node that can run environments, with Run on to choose when there are several.
- Agents start the environment themselves with environment_start, and are told how to work in one: start it when needed, hand web goals to browser_task, click by describing the target, and take a screenshot after you hand back.
- Break notes are under Recent breaks in Wellness & Learning, Reflections, beside the weekly reflection, instead of in Settings.
- A project's new logo shows in the sidebar and every list straight away, including one an agent sets, instead of only after opening Projects.
- The project, node and Open in IDE controls in a conversation's header share one style.
- The sidebar can be hidden at any width, with the button at the top of the sidebar or Ctrl or Cmd+B, and it stays hidden after a restart. There is one Show the sidebar button, and a panel that takes over the chat has one header with Back to conversation.
- Moving a conversation no longer misses a file edited in the same second as the last commit.
- A failed action shows as a toast in the corner, with Retry where it can be retried, instead of a bar across the top of the app. It stays until you dismiss it, and the break reminder uses the same toast.
- A chat's account button names its model when it is not the provider's default, instead of showing an internal id.

## v0.15.0

Cowork follow-ups. Every screen in this release was designed in the canonical design artefact first.

- Chats can run Claude Code and Codex: the Chat section of the account menu lists your agent accounts, and Mycelium picks a node with that account online and gives the chat a scratch folder there, deleted with the chat. Continue on moves it to another node or account. A chat on an agent can start an environment without choosing a folder.
- Environments run any app the node offers, not only Chromium: choose what it starts with, see and switch its windows, and open more. Agents open apps with environment_launch. The node page lists the apps each node offers.
- Fast actions with a decisions model: a decisions provider can take the new Browser use. Agents hand a goal to browser_task and the model picks each step from the page's controls, shown live in the thread with Stop task. environment_click can find a described target on a screenshot of any app. Box questions need Jev 1.14 (typesafe/jev-1.14 on OpenRouter).
- The thread says when you started an environment, took it over and handed it back, and the agent is told with its next message.
- An environment stops when its conversation is closed or deleted, or when its node shuts down; starting it again reopens an archived conversation.
- While the agent has control the live view is view-only on the server too, and the node page names who is in control.
- Environment tools never ask for permission, in any mode.
- On the phone the environment opens full screen from the conversation bar.
- Before a break ends, early or on time, the break screen asks what you did in it. The notes show in Time and focus and the weekly reflection draws on them.

## v0.14.0

Every screen in this release was designed in the canonical design artefact first.

- Mycelium manages goals: after each turn it decides whether to nudge the agent and says why, the agent reports a goal done or blocked with report_goal, repeated outcomes back off and then stop, an open question holds the goal, and Stop never nudges. Nudge now and Continue are on the goal bar.
- Workflows have their own icon and a proper page: a table with status, where each workflow is, where it started and its project; a page with steps as lanes, every round kept, gates you approve or send back with a reason, a confirmed Stop, Re-run, and failures that name the step and the error. Claude Code workflow runs are listed too.
- New artefact kinds: Excalidraw drawings, Typst documents with a live preview and PDF, Docs, Slides with a presenter view, Grafana-compatible dashboards, Motion, and Design systems that designs can use. Artefacts can be created from the app.
- Apps: add Coolify and an Apps tab appears above Artefacts, with each app's status, deployments, build logs, environment variables and the conversation that built it. Agents create and deploy apps after you approve.
- Tandoor integration: recipes, meal plans and the shopping list.
- Cowork: a conversation can have its own environment, a headless Wayland desktop with a browser on a node, shown in the right sidebar. Agents see and act in it, and you can take over and hand back. It never shows your own screen.
- Voice: a built-in Voice assistant with its own instructions. With voice on, a microphone beside the usage gauge listens only when you press it or use Ctrl or Cmd+Shift+Space, and can read replies aloud through your provider. Settings has a Privacy page. The wake phrase is not available yet on any device.
- Wellness & Learning has an Activity tab: what was on screen through the day as a timeline, and the last week by hour.
- GitHub's MCP server uses your GitHub forge's token, from the forge or the catalogue, instead of a sign-in GitHub does not support.
- A pasted image keeps its place in a draft when you switch away and back, and the arrow keys no longer stick on an image in the composer.
- The built-in browser follows its container when the sidebar or a side panel is resized.
- Large files read from a node arrive in pieces, so reading one no longer drops the node's connection.

## v0.13.1

- During a break the keyboard stays on the break screen: Tab no longer reaches the app behind it, screen readers skip it, and End break early has focus.

## v0.13.0

Every screen in this release was designed in the canonical design artefact first. The code had a whole-codebase refactor for cohesion before the features landed, and the tests now check what the app does rather than its wording or layout.

- On a narrow window the left sidebar hides behind a menu button and opens over the chat; narrower still, an open side panel takes over the chat with Back to conversation. Your saved widths never change.
- Starting a break covers the app with a break screen and the time left. Running work carries on, notifications wait, and ending a break early asks first.
- When Mycelium itself is closed the sidebar shows no conversations or chats at all, and Close now takes a group out of every list at once.
- Workflow card actions sit at the right end of the header, and subagents are listed newest first.
- Settings has an Agents section: the default permission mode for Claude Code and Codex and for each account, the usage-limit choice, and your Any model list.
- Account menus offer Claude Code, any account; Codex, any account; and Any model. Mycelium starts on the one with the most usage left and moves the conversation when it hits a limit, with a line in the thread saying why.
- Each account can carry the price you actually pay, and Usage history uses it.
- A goal set on a conversation always reaches the agent, now or when its turn ends, and the goal bar says when it was sent. A goal stopped by a usage limit is held, not ended, and carries on when the limit resets without counting the held time.
- Wordle and Connections can be played in Mycelium itself. enclose.horse joins the puzzles, and every puzzle records its result and score with a streak and a calendar of past days.
- New integrations: Discord, FreeAgent, Actual Budget and Paperless-ngx.
- Local builds are lighter: one test binary per crate, the mold linker, pruning after test runs and Gradle's configuration cache.

## v0.12.1

v0.12.0 was tagged but never published: its Android and web builds failed. v0.12.1 is that release with both building.

## v0.12.0

The canonical UI design now lives in the design artefact "Mycelium UI (canonical)", and every screen in this release was designed there first. The code had a refactor for cohesion before the features landed; what still has more than one way is listed in docs/COHERENCE.md.

- History hides its Node and Agent columns when the window is too narrow for every column, so the row menu stays in reach.
- A usage-limit reply gets the paused card and the automatic resume even when the agent wrote a long answer before it hit the limit.
- Every tool call that passes through Mycelium has one approval flow: Approve, Approve and edit response, Always approve and Deny. Edit response opens a table, tree or text editor with a jq filter the agent can set, and Send to agent sends only what you kept. Zulip uses the same flow, with Edit response before the agent sees it as its default.
- An account's approvals are a preset (Ask before writes, Ask before everything, Ask before everything and edit responses, Don't ask) with a Customise table of Ask first and Edit response per tool.
- Buttons with alternatives are split buttons: Approve, Send and Decline have a chevron menu, and Decline without telling the agent skips the message to the conversation.
- Wellness & Learning: the leaf is green whatever accent you pick.
- Pomodoro is removed. Break reminders are the only break timer.
- Skills has a Show control with All and Hidden. Hidden lists the skills you hid and brings one back with Unhide skill.
- Show a solution on an exercise opens what the agent wrote in the conversation it came from.
- Recently learned on the Overview lists what Teach me, a walkthrough check or an exercise review noted you learned.
- Assistant notifications and sidebar badges are held during quiet hours when Hold assistant pings is on, and the Overview says how many were held this week.
- Puzzles is a tab on Wellness & Learning. The desktop app reads the day's result of Wordle, Connections, Daily Orbs and Catfishing from the game page in the built-in browser, only on those four sites; the phone and web keep the Played tick.
- Reflections says when the Wellness assistant drafted each week.
- Adding an MCP server, Outline, LiteLLM or Last.fm is one dialog with a numbered step strip: address, credential, test, name. Back keeps what you typed, the test runs by itself, and the token expiry is chosen beside the token.
- Each integration account has its own page with Overview, Approvals, Availability and Usage tabs. The integration page lists its accounts as links with the token expiry beside each.
- Changing an account's expiry, token, approvals or availability opens a dialog with Cancel and Save instead of editing in place. So do creating or renaming a group, adding a folder to a group, and editing a memory.
- Email, Zulip, Stoat and Calendar use the same step dialog as other integrations when you add them.
- An agent can ask for API access to an integration with request_api_access. After you approve, it calls the integration's API through Mycelium with a token that expires, without ever holding the integration's key, and you can revoke it on the account page.
- Any string argument of an integration tool can be a file in the conversation folder, written as {"file": "path"}. The node reads it, up to 25 MB, and Mycelium passes the exact text, or base64 for attachment tools, so a long document never passes through the chat.
- Providers has a Decisions section for an OpenJev or Jev-compatible server, and agents get a decide tool that answers yes or no, choice and score questions with probabilities.
- Sidebar rows open their menu on right-click, long-press, the context-menu key or Shift+F10. The three-dot button is gone from the sidebar and stays in tables.
- Buttons never truncate their label, and rows of buttons wrap on a narrow screen.
- Right-aligned table columns keep 12dp of padding after their header and cells.
- Artefact cards and the viewer show the project and conversation an artefact came from, and the list filters by project.
- A failed refresh offers Retry, a list that fails its first load says so with Retry, and every list has a Search box as its first control.
- A workflow card that was stopped, failed or has made no progress for 15 minutes says how it ended instead of spinning.
- A proposed instructions edit for a group opens that group's page, where its Instructions tab shows the proposal, and Decline can skip telling the agent.
- Assistant settings are split into Identity, Instructions, Models and nodes, Storage and secrets, and Schedules and actions, each saving on its own. A new assistant asks only for a name, group and instructions.
- Assistants have Actions: saved prompts with inputs, run from the Actions button or a pinned chip above the composer, and used by schedules. An assistant can propose a new action for you to approve.
- Calendar is a new integration for any CalDAV server such as Nextcloud, Radicale, Fastmail or iCloud. Give the server address, username and an app password, and Mycelium finds your calendars. Agents can list calendars, list and search events in a date range, and create, change or delete events, which ask first.
- Agents can list, create and update assistants over MCP. Creating and changing instructions wait for approval, other changes apply at once and can be undone, and the assistants scope of request_api_access covers the API.
- Wellness is a built-in assistant that drafts reflections, the end-of-day wrap-up and exercise reviews. It replaces the weekly reflection setup, which no longer has its own node, agent, folder or schedule.
- Usage history, opened from the arrow on the Usage card, charts the 5-hour and weekly windows over time with tokens per percentage point, the API-equivalent value and the subscription price, and is backfilled from orchestrator readings and imported conversations.
- Activity has an All time period that groups the chart by day.
- A conversation stopped by a usage limit shows a card on the first limit reply saying it is paused until the reset and resumes automatically by default; a second limit reply updates the same card.
- A workflow whose agents hit a usage limit says it is paused until the reset and resumes with its conversation.
- Quiet hours are now Mycelium hours: Time and focus sets when the app is open, with a day-by-day Opens and Closes table and Closed all day, and 24:00 as a closing time.
- Every group has hours of its own on a new Hours tab of the group page, and the Groups settings and table show each group's hours. New groups are always open.
- A group that is closed leaves the sidebar, the group selector and every list, its notifications and assistant pings wait until it opens, and agents, workflows and schedules keep running.
- The last 15 minutes before a group closes show a countdown above the main bar, and the composer works as usual.
- Selecting a closed group, or opening the app while everything is closed, shows a calm screen with the time it opens again and the groups that are open now.
- Open a closed group for 15 minutes asks why, shows a countdown with Close now while it is open, and the Overview lists what was opened out of hours this week.
- New conversation has a Model menu that lists the models the node's harness last reported, with the default model first, even before any conversation is open. The assistant form and the composer use the same list.
- The new branch field of New worktree says which folder the worktree is created in and which branch it starts from.
- An agent can show an Outline document beside the conversation with open_outline. The desktop app opens it in a side panel with Outline's own page; the phone and web open the system browser.
- Open in IDE: a split button in the conversation header, and a button on file cards, the Changes view and exercises, opens the folder in Zed, VS Code or JetBrains. Settings, IDEs chooses which are offered and their commands. A folder on another node opens through the IDE's SSH remote by way of Mycelium.
- A session that is idle when the instructions change closes and resumes under the same session id before its next message, so it follows the new instructions.


## v0.11.0

Experiments are now just Voice input: everything else that was an experiment is on for everyone.

- **Wellness & Learning**, a new sidebar page:
  - Time with agents and time looking at sessions.
  - Break reminders that never take focus, quiet hours per weekday, an optional 25/5 Pomodoro, and daily puzzles for breaks.
  - Teach me mode, where the agent gives hints instead of code.
  - A short check of understanding at the end of a walkthrough.
  - Weekly reflections drafted for you to edit.
  - Skills drawn from your work, and practice exercises on their own branch that an agent reviews without editing.
- **Integrations, redesigned:**
  - Cards by status, with search and filters.
  - A catalogue to add integrations from.
  - A page per integration with its accounts.
  - Per-account approval and result-review settings at three levels: integration, read or write, and tool.
  - Token expiry, with a warning before a token lapses.
  - Availability by group.
  - A usage tab and an activity log of every call.
- **New integrations:**
  - **Last.fm:** reads with an API key; love and scrobble after signing in.
  - **GitLab and GitHub MCP servers,** added with their forge.
- **Zulip asks before every call,** and you review results before the agent sees them: share, remove items or withhold.
- **New and re-enabled integrations work in open chats** without a reload.
- **Subagents and workflows need your approval:** Create, Create and connect, or Don't create. Agents can list nodes, accounts and folders to choose from.
- **Assistant secrets reload as soon as they change.**
- **Archived assistants** are listed under Archived and can be restored.
- **Idle assistants** stay in the sidebar.
- **Assistants and workflows get row menus,** with Close session, Retry and Stop where they apply.
- **A failed conversation can be dismissed** so it settles.
- **Continue on** lists every signed-in account of every harness, and the account picker no longer offers signed-out accounts.
- **Fixed: an assistant stuck after Continue on,** and messages that were held silently when a node was away.
- **Tables:** one table component everywhere. Columns no longer wrap or get squeezed; tables scroll sideways when they need to.
- **Walkthroughs:**
  - Regenerate is now **Iterate**, with an optional comment, and it sends your notes.
  - An empty scope no longer replaces the current walkthrough.
  - Notes no longer appear twice.
- **Layout:**
  - The side panel widens until the chat reaches its minimum.
  - The group selector fills the sidebar width.
  - Sidebar branch names stay on one line.
  - Assistant settings have a back button.
  - The worktree row under the composer is gone, and lives in the Git tab.
  - "Scroll to the newest message" stays clear of pinned cards.
- **Stoat** defaults to https://stoat.chat/api.

Folder browsing, account switching, banked resets, steering, live secrets and running exercise tests need nodes on v0.11.0.

## v0.10.1

- Experiments can be switched on again. Ticking a box no longer fails with a server error.
- Each experiment has a short description.
- Send now adds your message to the turn that is running, without stopping it. Agents that cannot take a message mid-turn, and nodes older than v0.10.1, still stop the turn first.
- Uploaded project logos show in the sidebar, the project menus and Projects.
- The project menu in a conversation shows each project's icon, and names the node only when projects are on several nodes.
- The group selector fills the width of the sidebar.
- The composer's picker row fades out where it is cut off.
- The sidebar no longer has a project filter.

## v0.10.0

Several features are new experiments, off until you turn them on in Settings, Experiments.

- Claude sign-in saves the login to the account it was started for, so several Claude accounts work on one node. The sign-in link is no longer cut short, and a pasted code completes the sign-in.
- Experiments in Settings turn Tasks, Workflows, Instructions editing, the Details and Subagents sidebars, walkthroughs and moving chats on or off for you. Turning one off keeps its data.
- Groups (experiment): Settings, Groups creates, renames and deletes groups and edits each group's instructions and folders. The group filter sits at the top of the sidebar, says when a hidden group needs you, and also scopes History, Artefacts, Tasks, Workflows and Schedules.
- Assistants (experiment): persistent assistants with their own instructions, group, storage and secrets, one thread that moves between chat and a node, ordered model and node fallback, optional Git backup, and schedules that wake them.
- Continue a conversation on another account, harness or chat model from "Continue on…" in the composer, and optionally switch automatically when a usage window is full.
- Projects: browse folders on a node instead of typing a path, put a conversation in a project from its breadcrumb, filter the sidebar by project, see branch and pull request on each row, and fold finished conversations into Settled. The Projects tab shows its last listing straight away.
- The model menu searches, groups OpenRouter models by vendor and lists favourite and recent models.
- Memory records which model, agent, node, account, project and conversation wrote each memory, and recall shows the source. Memory banks (experiment) limit recall by model class and group.
- Conversations in connected groups can message each other and start conversations in each other's projects (experiment).
- Voice input (experiment): dictate into the composer. Android and the web use the device's speech recognition, which may send audio to Google; the desktop uses your speech-to-text provider.
- Integrations: Outline by address and API key, MCP sign-in with OAuth, and LiteLLM as a gateway and as a chat-model provider.
- Codex banked resets show on the usage card, and Use reset spends one after asking.
- Email can delete and move messages, including between accounts. Deleting, moving and sending always ask you first, from agents as well as chats.
- The composer shows context use in a compact control, and the desktop browser shows its context menu inside the app.
- A running workflow stays pinned beside the chat after the turn that started it ends.

Folder browsing, account switching and banked resets need nodes on v0.10.0.

## v0.9.1

- Email, Stoat and Zulip connect directly from Integrations. Agents can read and search them, and sending from a chat always asks for approval. Email requires TLS or STARTTLS.
- The open conversation shows its reported context use and recorded spend above the composer.
- Anthropic chats and supported models on OpenRouter use prompt caching, with cache reads and writes included in usage.
- Projects find an icon in their repository without replacing one you chose. Existing conversations in project folders and worktrees regain their project association.
- The desktop browser renders at native resolution, relays page cursors and refreshes reliably when an artefact first opens.
- Artefact previews render at 2× pixel density, and usage bars show an even-pace marker and refresh when a window resets.
- PDF artefacts open in PDF.js with scripting disabled. Save to Mycelium stores annotations as a new version for the owner.
- The design editor keeps toolbar controls apart, makes small objects easier to select, shows resize cursors and can zoom to an artboard.
- Swiping inside an open artefact no longer opens the phone sidebar, and Codex sign-in is only offered on nodes where Codex is installed.

## v0.8.1

- The Usage card puts "last updated" at the right edge, keeps use and time left whole, gives the forecast as a relative time, and draws bars at 90% or more in red.
- A full weekly window hides the 5-hour window, which cannot be used until the week resets.
- Integrations can be renamed from their row menu, with the same naming rules as adding one.
- The desktop's built-in browser fills its panel again at UI scales above 100%.

## v0.8.0

- Chat models can propose tasks and ask questions without leaving unreadable tasks. Tool failures are reported as failures rather than declined approvals, and existing affected tasks are repaired.
- Codex MCP calls show tool cards with arguments and results, including batched tool execution, instead of shell command blocks.
- Settings has grouped navigation and a Providers page combining harness accounts and chat models. Unused generated signed-out accounts stay hidden, and large model lists are searchable and compact.
- Import separates progress from row actions, Instructions shows global and group layers, and Memories scrolls correctly with retryable load errors and less padding.
- Integrations replaces Chat tools, with compact MCP rows and direct or gateway connections. Agent connections has a clearer name, and Sessions sits above Account.
- Row actions use vertical three-dot menus consistently across Settings and the existing conversation, node and project menus.
- The Usage card is compact: each window shows its forecast, use and time left on one line above its bar, a window whose reset has passed shows as reset, and a full window no longer predicts when it runs out.
- OpenRouter usage shows spend against the key's active limit with a bar and the total below, sorts first when the open chat uses it, drops the repeated "OpenRouter: OpenRouter" name, and providers can be renamed in Settings.
- Ctrl+Backspace in the composer deletes only the word before the cursor, and a pasted badge counts as one word.

## v0.7.1

- Workspace rows in the sidebar show their project name in bold before the title again.

## v0.7.0

- Artefacts belong to projects and chats, with view/edit links, access requests and agent discovery.
- Edit files in Changes, stage, unstage and revert individual hunks, and open commits from History. Git commands find git-town through mise and use approved forge credentials for fetch and push.
- Run native workflows and subagents across nodes, agents and chat models, with dependencies, approval gates, nested workflows and saved progress.
- Approve a connection between chats to allow future messages in both directions, and revoke it in Settings.
- Goals show the running turn and reported token usage before it finishes. Agents can read their goal and account usage.
- Usage shows OpenRouter API-key spend in USD. Last successful usage readings and their fetch times survive restarts on the control plane.
- Project selection is searchable, the desktop composer keeps Stop and Send visible, and the first message appears immediately in a new conversation.
- Codex Guardian Review instructions render as cards, design saves finish correctly, and agents can set their project's icon from an image file.
- Startup recovery finishes before new chat replies are accepted, preventing an interrupted startup from leaving a new reply unfinished.

## v0.6.12

- The desktop's built-in browser is drawn by the app itself: the panel beside it resizes again, typing and clicks reach it directly, it follows the app's UI scale, and the scroll wheel and Ctrl+scroll zoom go the right way.

## v0.6.11

- Ctrl+Z and Ctrl+Shift+Z in the composer undo and redo pasted text and image badges whole, a word at a time for typing.

## v0.6.10

- A project without a chosen icon shows its first letter, so workspace rows show the project by its icon and no longer put its name before the title.

## v0.6.9

- Close session ends the agent of any conversation that still has one running, including ones waiting for review.
- Codex accounts show how much of their 5-hour and weekly usage is left.
- A sign-in that fails or is cancelled no longer leaves a signed-out account behind.
- Each Sign in button names the node it signs in on.
- The sign-in window shows Codex's output without colour codes, opens the right link, and copies the one-time code for you.
- Workspaces in the sidebar read "[project] title".

## v0.6.8

- The desktop app draws artefacts inside its own window, so they no longer open a separate blank window or show black.
- Hover over, or tap, an image in the composer to see a preview of it.
- The import page counts conversations, not every subagent inside them.

## v0.6.7

- Everything you see says artefact rather than artifact.
- Markdown artefacts are drawn by the app itself, so they read like chat messages and work everywhere.
- Pasted text and images sit in the composer as rounded inline badges, removed whole with Backspace.
- On a phone the sidebar only opens on a clearly sideways swipe, so scrolling an artefact no longer pulls it open.
- Claude Code and Codex sessions get the tools of your connected tool servers, and Mycelium tells running sessions when those change.
- Chats name each connected tool server and its tools, so they look them up instead of saying they have none.

## v0.6.6

- The desktop app starts its built-in browser when it opens and waits until it is ready, so opening an artefact no longer shows an error dialog on JetBrains Runtime 25.

## v0.6.5

- The desktop app's built-in browser starts on JetBrains Runtime 25, which the Nix package uses, so artefacts show inside the app there too.
- Each conversation remembers its own right-hand panel.

## v0.6.2

- Queued messages go to the agent together when its turn ends, so several points arrive in one turn without interrupting it. Send all now interrupts with all of them.
- Send now no longer stops the message it just sent.
- Pasted text sits inline in the composer as a chip, and Backspace removes it whole.
- Settings has an Import page for transcripts and Claude chats.
- Instructions shows only proposals still waiting, with decided ones behind Show decided.
- The right-hand panel stays open as you switch conversations.
- The Design viewer in the app follows your light or dark mode and accent.
- The desktop app says in its terminal output why its built-in browser could not start.

## v0.6.1

- Artefacts open inside the app. A conversation's Artefacts panel shows one beside the chat, and the full view keeps its chat beside it. Both reload when an agent saves a new version. The desktop app now runs on JetBrains Runtime for its built-in browser.
- Artefact cards show a preview: a snapshot of pages and designs, the opening lines of Markdown, and images themselves.
- Nodes update themselves when the control plane is newer, and the node page has an Update button.
- Working statuses are reliable: a chat shows Working while its agent replies, even unprompted, and returns to Review when nothing is running. The composer only shows Stop while the agent itself is answering.
- The workflow card lists stages before they start, shows each running agent's tokens, turns and time as they change, opens an agent's conversation when you click it, and marks agents that stop responding.
- The Subagents panel names workflow agents by their label, keeps the parent's list inside a subagent, and shows how long ago each was active.
- On a phone, swipe right anywhere to open the sidebar, and long conversations load far fewer messages.
- History hides empty conversations, shows how much of a conversation's tokens ran in subagents, and keeps its columns aligned.
- The git Stack tab is one column with aligned Switch buttons.
- Retry tells the agent to continue, and resuming after a usage limit says so.
- The Design editor uses the app's colours, and keeps text you type when you click away.

## v0.5.4

- Agents can ask for SSH access to one of your nodes. You approve it in the chat for a set time, and can shorten it or revoke it. The connection goes through the control plane, so the node opens no port.
- A long paste becomes a Pasted text badge in the composer and in the sent message, and expands in place.
- History leaves subagents out, counts their tokens and cost in their conversation's total, and keeps every row in line with the headers.
- Chat rows drop the agent icon and the indent, and show a dot on the right: white for a reply you have not read, blue while the agent answers.
- Much less writing to the database while agents stream, and faster lookups of a conversation's messages and turns.

## v0.5.2

- Subagents leave the sidebar. A conversation's subagents are listed in a Subagents panel on its right, with their status.

## v0.5.1

- A message you send after the agent's turn has ended goes straight to it, even while background agents keep the chat showing as working.
- Stop leaves the chat stopped, and ends the turn after a few seconds even when the agent keeps talking.
- The composer shows Stop only while the agent is answering you, not while background work runs.

## v0.5.0

- A public Design opens for visitors, instead of failing to load its viewer.
- Text typed into a text box or sticky note in the Design editor is kept when you click elsewhere or pick another tool.
- A public artefact's menu also copies its private link.
- A chat that finishes with messages still queued does not notify or chime until the queue has run.
- Linux desktop notifications stay up for five seconds.
- A diff of a long file shows only the changed lines.

## v0.4.0

- Artifacts: agents create, update and read web pages, Markdown, files such as PDF, and Design boards, each kept with every version, comments and a small data store pages can save to.
- A Design editor of your own: artboards an agent fills with HTML, shapes, text, sticky notes, a pen, comments, present mode and version history, saving as you work and updating live when the agent changes it.
- The Artifacts screen sits below History in the sidebar, with filters, search, public or private, rename and delete.
- Artifacts are served from their own host on their own domain, behind their own sign-in, private by default and public when you choose.
- History is a table with sortable and resizable columns, filters, grouping by project or node, and saved views.
- Agents can ask for temporary API access, scoped and expiring; you choose the scopes and approve it in the chat, and the token goes to a file on the node, never into the chat.
- Subagents appear as read-only side chats under their conversation, live and when imported.
- Imports wait for a transcript to finish uploading, and an account signed in on several nodes shows once.
- The workflow card shows each agent's tokens, turns and time.
- A chat stays Working while its workflow agents are still running, and moves to Ready to review when the last one reports.
- Slash commands and modes are kept on long chats even though their history loads lazily.
- A goal no longer prompts the agent in a loop while it waits on its own background work, and shows the weekly usage for chats without a recorded account.
- A chat waiting for a usage limit to reset sits under Working as "Waiting for reset", with times in your own time zone.
- The Usage toggle is an icon beside Activity and Settings, and the status dot sits in line when a project has no icon.
- What's new shows the changes since the version you last ran, and Settings opens it at any time.
- The release flake has an immutable versioned URL beside the moving one.

## v0.3.13

- Linux desktop notifications work through notify-send, and the web client asks for notification permission on the first click.
- Cloning an existing folder over the forge's own SSH or HTTPS address registers it as that repository, whatever host name the forge uses for SSH.
- Close session in the sidebar and header menus ends the agent process and leaves the chat in place.
- Agents can find and message other conversations, with an approval card before each message.
- Long chats load the newest messages first and older ones as you scroll.
- A restarted node restores an idle session as idle, Stop clears a turn the agent is not running, and a session whose keeper died ends instead of staying live.

## v0.3.12

- Pinned cards sit beside the chat.
- Notifications come with a chime.
- Walkthrough notes added, removed or sent show live on your other devices.
- Claude has a solid mark.
- A conversation started in a folder inside a project belongs to that project.
- A tool search in the thread is one quiet line naming the tools it loaded.

## v0.3.11

- Projects have a named icon or an uploaded logo of up to 256 KiB.
- Sidebar rows show status badges, and there is a usage card and an image viewer.
- Composer drafts are kept.
- A schedule's prompt, cadence, each-run choice and time zone can be changed after it is made.
- Row menus offer actions for each conversation.
- Signing in from the app asks the node for the sign-in methods it accepts.
- Progress bars and bar-chart tracks in generated UI are visible when empty.
- An import runs as a background job that commits each conversation on its own, lists files that fail with a reason, skips files still being written and shows its progress.

## v0.3.10

- Chats call tools from Mycelium and remote MCP servers, ask before each call and find tools with tool_search.
- Tool calls and results are cards, and an approval shows the tool, server and arguments with Allow once, Always allow and Deny.
- Settings, Chat tools adds, checks, switches, trusts and removes the MCP servers chats may call.
- Changes is one scrolling view of every changed file with sticky headers, stage, collapse and keyboard support.
- A Stack tab shows the current branch's Git Town stack with counts, sync and push tags and each branch's pull or merge request, and syncs or proposes when git-town is installed.
- A usage limit appears as its own card with its reset time, and a failed conversation can resume automatically after the reset.
- The walkthrough is a tab again, closed from the tab itself.
- When the terminal's shell exits, the side panel closes.
- Tool results longer than 50000 characters are cut before they are stored or sent.
- A NUL character in an event, a search text or a remembered text no longer makes the save fail.
