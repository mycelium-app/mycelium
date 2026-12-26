package mycelium.ui

import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.foundation.text.BasicText
import androidx.compose.ui.text.style.TextOverflow
import kotlin.time.Clock
import kotlin.time.Instant
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import mycelium.api.PendingDevice
import mycelium.api.Project
import mycelium.state.AppState
import mycelium.state.Store
import mycelium.state.parsedMarkdown
import mycelium.state.ThreadItem
import mycelium.state.relativeTime

private const val ResolvedLingerMillis = 4_000L
private const val RecentMessages = 3

data class FeedPost(
    val author: String,
    val avatarLetter: String,
    val time: String,
    val text: String,
    val conversationId: String,
    val projectName: String?,
    val conversationTitle: String,
    val project: Project?,
)

@Composable
fun InboxScreen(store: Store, state: AppState, onOpenConversation: (String) -> Unit, onOpenNodes: () -> Unit) {
    val memory = inboxMemory(store)
    val group = LocalGroupFilter.current
    val items = rememberInbox(store, state)
    val lingering = remember { mutableStateMapOf<String, InboxItem>() }
    var previous by remember { mutableStateOf(items) }
    val scope = rememberCoroutineScope()
    val posts = feedPostsIn(state, group).filter { memory.project == null || it.project == memory.project }.map { post ->
        val project = state.conversations[post.conversationId]?.projectId?.let { state.projects[it] }

        FeedPost(post.author, post.author.take(1).uppercase(), relativeTime(post.createdAt), post.message, post.conversationId, post.project, post.conversationTitle, project)
    }

    LaunchedEffect(items) {
        val present = items.map { it.key }.toSet()

        for (gone in previous.filter { it.key !in present }) {
            val kept = gone.resolved() ?: continue

            lingering[gone.key] = kept
            scope.launch {
                delay(ResolvedLingerMillis)
                lingering.remove(gone.key)
            }
        }

        lingering.keys.removeAll(present)
        previous = items
        memory.record(items)
    }

    LaunchedEffect(store, state.streamOpenings) {
        store.refreshFeed()
    }

    val waitingKeys = items.map { it.key }.toSet()
    val departing = previous.filter { it.key !in waitingKeys }.mapNotNull { it.resolved() }
    val resolved = (lingering.values + departing).filter { it.key !in waitingKeys }.distinctBy { it.key }
    val listed = if (memory.section == InboxSection.Resolved) memory.resolved else (items + resolved).filter { it.section == memory.section }.sortedByDescending { it.waitingSince }
    val shown = inboxItemsIn(listed, group).filter { memory.project == null || it.place == memory.project }
    val resolvedKeys = if (memory.section == InboxSection.Resolved) shown.map { it.key }.toSet() else resolved.map { it.key }.toSet()

    Column(Modifier.fillMaxSize()) {
        Bar {
            OpenListButton("Inbox sections")
            BarTitle("Inbox")
        }

        ColumnHeading(memory.section.title)

        if (memory.section == InboxSection.Feed) {
            FeedColumn(posts, state.projects.values, onOpenConversation, Modifier.weight(1f).fillMaxWidth())
        } else {
            key(memory.section) {
                InboxItems(store, state, shown, resolvedKeys, memory.section.empty, onOpenConversation, onOpenNodes, Modifier.weight(1f).fillMaxWidth())
            }
        }
    }
}

@Composable
private fun ColumnHeading(text: String) {
    Label(text, Modifier.padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S3).semantics { heading() }, Tokens.Type.UiStrong, MyTheme.colors.textMuted)
}

@Composable
private fun InboxItems(store: Store, state: AppState, items: List<InboxItem>, resolvedKeys: Set<String>, empty: String, onOpenConversation: (String) -> Unit, onOpenNodes: () -> Unit, modifier: Modifier) {
    val listState = rememberLazyListState()

    Box(modifier) {
        if (items.isEmpty()) {
            Box(Modifier.fillMaxSize().padding(Tokens.Space.S4), contentAlignment = Alignment.Center) {
                Label(empty, style = Tokens.Type.Title, color = MyTheme.colors.textMuted)
            }
        } else {
            LazyColumn(Modifier.fillMaxSize(), listState) {
                items(items, key = { it.key }) { item ->
                    Column(Modifier.animateItem()) {
                        Hairline()
                        InboxItemRow(store, state, item, item.key in resolvedKeys, onOpenConversation, onOpenNodes)
                    }
                }
            }
        }
    }
}

@Composable
private fun InboxItemRow(store: Store, state: AppState, item: InboxItem, resolved: Boolean, onOpenConversation: (String) -> Unit, onOpenNodes: () -> Unit) {
    val colors = MyTheme.colors
    val density = LocalDensity.current
    var expanded by remember { mutableStateOf(false) }
    var tallest by remember { mutableStateOf(0) }
    val conversation = item.conversation
    val recent = item.thread.filter { it is ThreadItem.UserMessage || it is ThreadItem.AgentMessage }.takeLast(RecentMessages)

    val flagged = item.request is InboxRequest.Flag

    fun openConversation() {
        if (conversation == null) {
            onOpenNodes()
            return
        }

        if (flagged && !resolved) {
            store.clearFlag(conversation.id)
        }

        onOpenConversation(conversation.id)
    }

    val held = if (resolved) Modifier.heightIn(min = with(density) { tallest.toDp() }) else Modifier

    Column(Modifier.fillMaxWidth().onSizeChanged { tallest = maxOf(tallest, it.height) }.then(held).padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S3), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            if (item.assistant != null) {
                AssistantAvatar(item.assistant)
            } else if (item.project != null) {
                ProjectIcon(item.project)
            } else if (item.request is InboxRequest.Join) {
                Icon(MyIcon.Server, colors.textMuted, Tokens.Size.IconMd)
            }

            Row(Modifier.weight(1f)) {
                val link = buildAnnotatedString {
                    if (item.projectName != null) {
                        withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) { append(item.projectName) }
                        append(" ")
                    }

                    append(item.name)
                }

                BasicText(
                    link,
                    Modifier.weight(1f, fill = false).pressable(::openConversation, description = listOfNotNull(item.projectName, item.name).joinToString(" "), shape = ControlShape),
                    style = Tokens.Type.Ui.themed().copy(color = colors.text, textDecoration = TextDecoration.Underline),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            Label(relativeTime(item.waitingSince), style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
            if (conversation != null) {
                MyButton({ expanded = !expanded }, icon = if (expanded) MyIcon.ChevronUp else MyIcon.ChevronDown, description = if (expanded) "Show less of ${item.name}" else "Show more of ${item.name}", size = ButtonSize.Sm, muted = true)
            }
        }

        val mayHaveContext = conversation != null && (item.request is InboxRequest.Approval || item.request is InboxRequest.Mycelium || item.request is InboxRequest.Instructions || item.request is InboxRequest.NewAssistant)

        if (mayHaveContext || item.context != null) {
            Box {
                if (mayHaveContext) {
                    Label(" \n ", Modifier.alpha(0f).clearAndSetSemantics {}, Tokens.Type.Ui)
                }

                item.context?.let { MarkdownText(it, style = Tokens.Type.Ui, color = colors.textMuted, maxLines = 2, overflow = TextOverflow.Ellipsis) }
            }
        }

        if (!resolved || item.resolved() != null) {
            RequestCard(store, state, conversation?.id.orEmpty(), item.request, onOpenConversation)
        }

        if (expanded) {
            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                for (message in recent) {
                    when (message) {
                        is ThreadItem.UserMessage -> MarkdownText("You: ${message.text}", style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 4, overflow = TextOverflow.Ellipsis)
                        is ThreadItem.AgentMessage -> MarkdownText(message.text, style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 4, overflow = TextOverflow.Ellipsis)
                        else -> Unit
                    }
                }
            }
        }
    }
}

@Composable
fun RequestCard(store: Store, state: AppState, conversationId: String, request: InboxRequest, onOpenConversation: (String) -> Unit) {
    when (request) {
        is InboxRequest.Approval -> ToolApprovalCard(request.permission, onAnswer = { requestId, option -> store.act { store.api.answerPermission(conversationId, requestId, option) } })
        is InboxRequest.Mycelium -> MyceliumCard(request.call, request.parsed)
        is InboxRequest.Instructions -> ProposalCard(store, state.instructionProposals[request.proposal.id] ?: request.proposal)
        is InboxRequest.NewAssistant -> AssistantChangeCard(store, state, state.assistantChanges[request.change.id] ?: request.change)
        is InboxRequest.Gate -> {
            val workflow = state.workflows[request.workflow.id] ?: request.workflow
            val workflows = ConversationWorkflows(listOf(workflow), null, onControl = { workflowId, control -> store.act { store.controlWorkflow(workflowId, control) } })

            CompositionLocalProvider(LocalConversationWorkflows provides workflows) {
                MyceliumWorkflowCard(workflow)
            }
        }
        is InboxRequest.Flag -> FlagCard(
            request.text,
            request.flagged,
            onReply = { store.send(conversationId, it) },
            onOpen = { store.clearFlag(conversationId); onOpenConversation(conversationId) },
            onDismiss = { state.conversations[conversationId]?.let(store::dismiss) },
        )
        is InboxRequest.ActionItem -> ActionItemCard(store, state, conversationId, request, onOpenConversation)
        is InboxRequest.Join -> JoinCard(store, request.device)
    }
}

@Composable
private fun JoinCard(store: Store, device: PendingDevice) {
    val colors = MyTheme.colors
    var now by remember { mutableStateOf(Clock.System.now()) }
    val minutes = ((Instant.parse(device.expiresAt) - now).inWholeSeconds + 59).coerceAtLeast(0) / 60

    LaunchedEffect(device.userCode) {
        while (true) {
            delay(JoinTickMillis)
            now = Clock.System.now()
        }
    }

    Card {
        CardHead {
            StatusMark("Waiting for your approval", Tone.Attention, MyIcon.Alert)
        }

        Column(Modifier.padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            Label(device.label, style = Tokens.Type.UiStrong)
            Label("Code ${device.userCode}. Check it matches the code the node printed. Expires in $minutes ${if (minutes == 1L) "minute" else "minutes"}", style = Tokens.Type.Meta, color = colors.textMuted)
        }

        Hairline()

        Row(
            Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            MyButton({ store.act { store.answerJoin(device.userCode, approve = true) } }, text = "Approve", variant = ButtonVariant.Primary, description = "Approve ${device.label}")
            MyButton({ store.act { store.answerJoin(device.userCode, approve = false) } }, text = "Deny", variant = ButtonVariant.Outline, description = "Deny ${device.label}")
        }
    }
}

private const val JoinTickMillis = 15_000L

@Composable
private fun FlagCard(text: String, flagged: Boolean, onReply: (String) -> Unit, onOpen: () -> Unit, onDismiss: () -> Unit) {
    val colors = MyTheme.colors
    var reply by remember { mutableStateOf("") }

    fun send() {
        if (reply.isNotBlank()) {
            onReply(reply)
            reply = ""
        }
    }

    Card {
        CardHead {
            if (flagged) {
                StatusMark("Flagged for you", Tone.Attention, MyIcon.Alert)
            }

            Label("Waiting for a reply", Modifier.weight(1f), Tokens.Type.Meta.copy(textAlign = if (flagged) TextAlign.End else TextAlign.Start), colors.textMuted, maxLines = 1)
        }

        Column(Modifier.padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            if (text.isNotBlank()) {
                MarkdownBlocks(parsedMarkdown(text), textStyle = Tokens.Type.Ui, blockSpacing = Tokens.Space.S2)
            }

            TextInput(reply, { reply = it }, "Reply", Modifier.fillMaxWidth(), placeholder = "Reply to this chat", onSubmit = ::send)

            FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                MyButton(::send, text = "Send reply", variant = ButtonVariant.Primary)
                MyButton(onOpen, text = "Open conversation", variant = ButtonVariant.Outline)
                MyButton(onDismiss, text = "Dismiss", variant = ButtonVariant.Outline)
            }
        }
    }
}

@Composable
private fun FeedColumn(posts: List<FeedPost>, projects: Collection<Project>, onOpenConversation: (String) -> Unit, modifier: Modifier) {
    Column(modifier) {
        if (posts.isEmpty()) {
            Label(InboxSection.Feed.empty, Modifier.padding(horizontal = Tokens.Space.S4), Tokens.Type.Ui, MyTheme.colors.textMuted)
        } else {
            LazyColumn(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
                items(posts) { post ->
                    CompositionLocalProvider(LocalFeedProjects provides projects) {
                        FeedPostRow(post, onOpenConversation)
                    }
                }
            }
        }
    }
}

@Composable
private fun FeedPostRow(post: FeedPost, onOpenConversation: (String) -> Unit) {
    val colors = MyTheme.colors
    val place = listOfNotNull(post.projectName, post.conversationTitle).joinToString(", ")
    val shownProject = post.projectName?.takeIf { name -> feedBadges(post.text).none { it.kind == FeedBadgeKind.Project && it.label.equals(name, ignoreCase = true) } }

    Row(Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S4), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        Box(Modifier.size(Tokens.Size.Avatar).clip(CircleShape).background(colors.bgSelected), contentAlignment = Alignment.Center) {
            Label(post.avatarLetter, style = Tokens.Type.MetaStrong, color = colors.textMuted)
        }

        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5)) {
            MarkdownBlocks(parsedMarkdown(post.text), textStyle = Tokens.Type.Ui, blockSpacing = Tokens.Space.S0_5)

            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
                Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5)) {
                    Label(post.author, Modifier.weight(1f, fill = false), Tokens.Type.Meta, colors.textMuted, maxLines = 1)

                    if (shownProject != null) {
                        Label(shownProject, Modifier.weight(1f, fill = false), Tokens.Type.Meta, colors.textMuted, maxLines = 1)
                    }
                }

                Label(post.time, style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                MyButton({ onOpenConversation(post.conversationId) }, icon = MyIcon.Chat, description = "Open chat: $place", size = ButtonSize.Sm, muted = true)
            }
        }
    }
}
