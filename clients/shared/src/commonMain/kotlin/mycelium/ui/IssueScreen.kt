package mycelium.ui

import kotlinx.coroutines.launch
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.FlowRowScope
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import mycelium.api.Assistant
import mycelium.api.GroupIssue
import mycelium.api.IssueEntry
import mycelium.api.IssueReplier
import mycelium.api.IssueEntryKind
import mycelium.api.IssueStatus
import mycelium.api.UpdateGroupIssueRequest
import mycelium.state.Annotation
import mycelium.state.AppState
import mycelium.state.PendingPrefix
import mycelium.state.Store
import mycelium.state.hiddenRows
import mycelium.state.issueParticipants
import mycelium.state.parsedMarkdown
import mycelium.state.runsOnModel
import mycelium.state.utcStamp

private const val IssueDockPreference = "issue-dock"
private const val IssueDockAssistantPreference = "issue-dock-assistant"
private const val IssueDetail = "issue"
private val TimelineAvatar = 32.dp
private val SideColumnWidth = 240.dp
private val TwoColumnsFrom = 720.dp
private val TimelineRail = 16.dp

@Composable
fun IssueScreen(store: Store, state: AppState, id: String, onBack: () -> Unit, onRedirect: (String) -> Unit, onOpenConversation: (String) -> Unit, onOpenIssue: (String) -> Unit) {
    val platform = LocalPlatform.current
    val touch = LocalTouch.current
    val issue = state.groupIssues[id]
    val entries = state.issueEntries[id]
    val loadFailures by store.loadFailures.collectAsState()
    val pending by store.rowActions.pending.collectAsState()
    val busy = hiddenRows(pending)
    var docked by remember { mutableStateOf(!touch && platform?.loadPreference(IssueDockPreference) == true.toString()) }
    var dockWidth by remember { mutableStateOf(Tokens.Size.SidePanel) }
    val load = { store.load("$IssueDetail:$id") { store.refreshGroupIssue(id) } }

    LaunchedEffect(state.issueRedirects[id]) {
        state.issueRedirects[id]?.let(onRedirect)
    }

    LaunchedEffect(id) {
        if (!id.startsWith(PendingPrefix)) {
            load()
        }
    }

    LaunchedEffect(Unit) {
        store.load { store.refreshIssueTypes() }
    }

    LaunchedEffect(issue?.unread, entries != null) {
        if (issue != null && entries != null) {
            store.markIssueRead(issue)
        }
    }

    fun dock(shown: Boolean) {
        docked = shown
        platform?.savePreference(IssueDockPreference, shown.toString())
    }

    Column(Modifier.fillMaxSize()) {
        if (!(touch && docked)) {
            Bar {
                OpenListButton()
                Label("Issues", Modifier.pressable(onBack, description = "Back to issues", shape = ControlShape).padding(horizontal = Tokens.Space.S1), Tokens.Type.Title, maxLines = 1)
                val crumb = listOfNotNull(issue?.number?.takeIf { it > 0 }?.let { "#$it" } ?: "New issue", issue?.title).joinToString(" ")

                Label("/ $crumb", Modifier.weight(1f).semantics { contentDescription = crumb }, Tokens.Type.Ui, MyTheme.colors.textMuted, maxLines = 1)

                if (issue != null) {
                    MyButton({ dock(!docked) }, icon = MyIcon.PanelRight, description = "Ask an assistant about this issue", muted = true, selected = docked, stateDescription = if (docked) "Shown" else "Hidden")
                    RowMenu("#${issue.number} ${issue.title}") { close ->
                        IssuePinItem(store, issue, close)
                    }
                }
            }
        }

        Row(Modifier.weight(1f).fillMaxWidth()) {
            if (!(touch && docked)) {
                Box(Modifier.weight(1f).fillMaxHeight()) {
                    when {
                        issue == null && "$IssueDetail:$id" in loadFailures -> LoadFailedState("the issue", load, Modifier.fillMaxSize())
                        issue == null || entries == null -> IssueSkeleton()
                        else -> CompositionLocalProvider(LocalRemoteImages provides remember { store.issueImages() }) {
                            IssueBody(store, state, issue, entries, busy, onBack, onOpenConversation, onOpenIssue)
                        }
                    }
                }
            }

            if (docked && issue != null) {
                if (!touch) {
                    ResizeHandle("Resize the assistant") { moved -> dockWidth = (dockWidth - moved).coerceIn(Tokens.Size.SidePanelMin, Tokens.Size.SidePanelMax) }
                }

                Column((if (touch) Modifier.weight(1f) else Modifier.width(dockWidth)).fillMaxHeight()) {
                    IssueDock(store, state, issue, onClose = { dock(false) }, onOpenConversation = onOpenConversation)
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun IssueBody(store: Store, state: AppState, issue: GroupIssue, entries: List<IssueEntry>, busy: Set<String>, onDeleted: () -> Unit, onOpenConversation: (String) -> Unit, onOpenIssue: (String) -> Unit) {
    val colors = MyTheme.colors
    val touch = LocalTouch.current
    val group = state.groups[issue.groupId]?.name
    val comments = entries.count { it.kind == IssueEntryKind.Comment }
    var editingTitle by remember(issue.id) { mutableStateOf(false) }
    val host = issue.ownerConversationId
    val sideKind = if (state.conversations[host]?.runsOnModel == true) "side" else "btw"
    val commentActions = GeneratedUiActions(
        onSendMessage = { typed -> store.commentOnIssue(issue, typed) },
        onSideChat = { typed -> if (host != null) store.act { onOpenConversation(store.api.startSideChat(host, sideKind, typed).id) } },
    )
    val scroll = rememberScrollState()
    val scope = rememberCoroutineScope()
    var content by remember { mutableStateOf<LayoutCoordinates?>(null) }
    var commentBox by remember { mutableStateOf<LayoutCoordinates?>(null) }
    val commentBoxEnd = content?.takeIf { it.isAttached }?.let { outer -> commentBox?.takeIf { it.isAttached }?.let { outer.localBoundingBoxOf(it, clipBounds = false).bottom.toInt() } }
    val scrollToComment = commentBoxEnd?.let { (it - scroll.viewportSize).coerceIn(0, scroll.maxValue) }
    val commentBoxPlacement = Modifier.onGloballyPositioned { commentBox = it }

    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize().verticalScroll(scroll).onGloballyPositioned { content = it }.padding(horizontal = if (touch) Tokens.Space.S3 else Tokens.Space.S8, vertical = Tokens.Space.S6), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
            if (editingTitle) {
                TitleEditor(issue.title, onCancel = { editingTitle = false }, onSave = { title ->
                    editingTitle = false
                    store.updateIssue(issue, UpdateGroupIssueRequest(title = title))
                })
            } else {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.Top) {
                    FlowRow(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                        Label(issue.title, Modifier.semantics { heading() }, Tokens.Type.Display)

                        if (issue.number > 0) {
                            Label("#${issue.number}", style = Tokens.Type.Display, color = colors.textMuted)
                        }
                    }

                    MyButton({ editingTitle = true }, text = "Edit", description = "Edit the title", size = ButtonSize.Sm, variant = ButtonVariant.Outline)
                }
            }

            FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1), itemVerticalAlignment = Alignment.CenterVertically) {
                OpenStatePill(issue.open)
                Label(listOfNotNull("${issue.author ?: "You"} opened this issue at ${utcStamp(issue.createdAt)}", "$comments ${if (comments == 1) "comment" else "comments"}", group).joinToString(" · "), style = Tokens.Type.Ui, color = colors.textMuted)

                issue.authorConversationId?.let { from ->
                    MyButton({ onOpenConversation(from) }, text = "from ${state.conversations[from]?.title ?: "its conversation"}", icon = MyIcon.Chat, size = ButtonSize.Sm, muted = true)
                }
            }

            Hairline()

            CompositionLocalProvider(LocalGeneratedUiActions provides commentActions) {
                BoxWithConstraints {
                    if (touch || maxWidth < TwoColumnsFrom) {
                        Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S6)) {
                            Timeline(store, issue, entries, state.issueReplies[issue.id].orEmpty(), busy, commentBoxPlacement)
                            IssueSide(store, state, issue, entries, onDeleted, onOpenConversation, onOpenIssue)
                        }
                    } else {
                        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S6)) {
                            Column(Modifier.weight(1f)) {
                                Timeline(store, issue, entries, state.issueReplies[issue.id].orEmpty(), busy, commentBoxPlacement)
                            }

                            Column(Modifier.width(SideColumnWidth)) {
                                IssueSide(store, state, issue, entries, onDeleted, onOpenConversation, onOpenIssue)
                            }
                        }
                    }
                }
            }
        }

        if (scrollToComment != null && scroll.value < scrollToComment) {
            ScrollToNewestButton("Scroll to the newest comment", Modifier.align(Alignment.BottomEnd)) {
                scope.launch { scroll.animateScrollTo(scrollToComment) }
            }
        }
    }
}

@Composable
private fun TitleEditor(title: String, onCancel: () -> Unit, onSave: (String) -> Unit) {
    var edited by remember { mutableStateOf(title) }
    var error by remember { mutableStateOf<String?>(null) }

    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.Top) {
        TextInput(edited, { edited = it; error = null }, label = "Title", modifier = Modifier.weight(1f), showLabel = false, large = true, error = error, onSubmit = { if (edited.isBlank()) error = "Enter a title for the issue." else onSave(edited.trim()) })
        MyButton(onCancel, text = "Cancel", variant = ButtonVariant.Outline)
        MyButton({ if (edited.isBlank()) error = "Enter a title for the issue." else onSave(edited.trim()) }, text = "Save", variant = ButtonVariant.Primary)
    }
}

@Composable
private fun OpenStatePill(open: Boolean) {
    val colors = MyTheme.colors
    val fill = if (open) colors.statusDone else colors.bgSelected
    val text = if (open) colors.bgContent else colors.text

    Row(Modifier.height(Tokens.Size.ControlMd).background(fill, RoundedPill).padding(horizontal = Tokens.Space.S3), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
        Icon(if (open) MyIcon.Issue else MyIcon.CircleCheck, text, Tokens.Size.IconSm)
        Label(if (open) "Open" else "Closed", style = Tokens.Type.UiStrong, color = text)
    }
}

private val RoundedPill = androidx.compose.foundation.shape.RoundedCornerShape(Tokens.Radius.Full)

@Composable
private fun Timeline(store: Store, issue: GroupIssue, entries: List<IssueEntry>, replying: List<IssueReplier>, busy: Set<String>, commentBox: Modifier) {
    val colors = MyTheme.colors
    var draft by remember(issue.id) { mutableStateOf(TextFieldValue("")) }
    var error by remember(issue.id) { mutableStateOf<String?>(null) }
    var editingBody by remember(issue.id) { mutableStateOf(false) }

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4)) {
        Column(
            Modifier.drawBehind { drawLine(colors.border, Offset(TimelineRail.toPx(), 0f), Offset(TimelineRail.toPx(), size.height), 2.dp.toPx()) },
            verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4),
        ) {
            if (editingBody) {
                CommentEditor(store, issue.body, onCancel = { editingBody = false }, onSave = { body ->
                    editingBody = false
                    store.updateIssue(issue, UpdateGroupIssueRequest(body = body))
                })
            } else {
                CommentCard(issue.author, false, "commented ${utcStamp(issue.createdAt)}", issue.body.ifBlank { "_No description._" }, opener = true, pending = issue.id in busy || issue.id.startsWith(PendingPrefix), onEdit = { editingBody = true }, onDelete = null)
            }

            for (entry in entries) {
                if (entry.kind == IssueEntryKind.Comment) {
                    CommentEntry(store, issue, entry, pending = entry.id in busy)
                } else {
                    EventEntry(entry)
                }
            }

            for (replier in replying) {
                ReplyingEntry(replier)
            }
        }

        Row(commentBox, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
            AuthorAvatar(null)

            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                MarkdownEditor(draft, { draft = it; error = null }, label = "Comment", upload = store::uploadIssueFile, placeholder = "Leave a comment")

                error?.let { Label(it, style = Tokens.Type.MetaStrong, color = colors.statusFailed) }

                Row(Modifier.align(Alignment.End), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                    val withText = draft.text.isNotBlank()
                    val closing = if (issue.open) (if (withText) "Close with comment" else "Close issue") else (if (withText) "Reopen with comment" else "Reopen issue")

                    MyButton({
                        if (withText) {
                            store.commentOnIssue(issue, draft.text)
                            draft = TextFieldValue("")
                        }

                        store.setIssueOpen(issue, !issue.open)
                    }, text = closing, icon = if (issue.open) MyIcon.CircleCheck else MyIcon.Issue, variant = ButtonVariant.Outline)

                    MyButton({
                        if (draft.text.isBlank()) {
                            error = "Enter a comment."
                        } else {
                            store.commentOnIssue(issue, draft.text)
                            draft = TextFieldValue("")
                        }
                    }, text = "Comment", variant = ButtonVariant.Primary)
                }
            }
        }
    }
}

@Composable
private fun CommentEntry(store: Store, issue: GroupIssue, entry: IssueEntry, pending: Boolean) {
    var editing by remember(entry.id) { mutableStateOf(false) }
    var confirmingDelete by remember(entry.id) { mutableStateOf(false) }
    val own = entry.author == null && !entry.id.startsWith(PendingPrefix)
    val stamp = if (entry.id.startsWith(PendingPrefix)) "Commenting" else "commented ${utcStamp(entry.createdAt)}${if (entry.editedAt != null) " · edited" else ""}"

    if (editing) {
        CommentEditor(store, entry.body, onCancel = { editing = false }, onSave = { body ->
            editing = false
            store.editIssueComment(issue, entry, body)
        })

        return
    }

    CommentCard(entry.author, entry.authorIsAssistant, stamp, entry.body, opener = false, pending = pending || entry.id.startsWith(PendingPrefix), onEdit = if (own) ({ editing = true }) else null, onDelete = if (own) ({ confirmingDelete = true }) else null)

    if (confirmingDelete) {
        ConfirmDialog("Delete this comment?", "The comment is removed from the issue for good.", "Delete comment", onDismiss = { confirmingDelete = false }, onConfirm = {
            confirmingDelete = false
            store.deleteIssueComment(issue, entry)
        })
    }
}

@Composable
private fun CommentEditor(store: Store, body: String, onCancel: () -> Unit, onSave: (String) -> Unit) {
    var edited by remember { mutableStateOf(TextFieldValue(body)) }

    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
        AuthorAvatar(null)

        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            MarkdownEditor(edited, { edited = it }, label = "Edit comment", upload = store::uploadIssueFile)

            Row(Modifier.align(Alignment.End), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                MyButton(onCancel, text = "Cancel", variant = ButtonVariant.Outline)
                MyButton({ onSave(edited.text) }, text = "Save", variant = ButtonVariant.Primary)
            }
        }
    }
}

@Composable
fun AuthorAvatar(name: String?, size: Dp = TimelineAvatar) {
    val colors = MyTheme.colors
    val shown = name ?: "You"
    val hue = if (name == null) colors.statusWorking else labelHueOf(shown)

    Box(Modifier.size(size).background(lerp(colors.bgContent, hue, 0.4f), CircleShape).semantics { contentDescription = shown }, contentAlignment = Alignment.Center) {
        Label(shown.take(1).uppercase(), style = Tokens.Type.MetaStrong, color = colors.text)
    }
}

@Composable
private fun CommentCard(name: String?, assistant: Boolean, stamp: String, body: String, opener: Boolean, pending: Boolean, onEdit: (() -> Unit)?, onDelete: (() -> Unit)?) {
    val colors = MyTheme.colors
    val shown = name ?: "you"
    val headerFill = if (name == null) lerp(colors.bgContent, colors.statusWorking, 0.12f) else colors.bgPanel
    val edge = if (name == null) lerp(colors.bgContent, colors.statusWorking, 0.4f) else colors.border

    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3), modifier = Modifier.semantics { contentDescription = "$shown $stamp" }) {
        AuthorAvatar(name)

        Column(Modifier.weight(1f).border(Tokens.Size.Hairline, edge, FloatShape)) {
            Row(
                Modifier.fillMaxWidth().background(headerFill, androidx.compose.foundation.shape.RoundedCornerShape(topStart = Tokens.Radius.Float, topEnd = Tokens.Radius.Float)).padding(start = Tokens.Space.S3, end = Tokens.Space.S1).heightIn(min = Tokens.Size.Bar - Tokens.Space.S1),
                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Label(shown, style = Tokens.Type.UiStrong, maxLines = 1)

                when {
                    opener -> RoleBadge("Author")
                    assistant -> RoleBadge("Assistant")
                }

                Label(if (LocalTouch.current) stamp.removePrefix("commented ") else stamp, Modifier.weight(1f), Tokens.Type.Ui, if (pending) colors.textFaint else colors.textMuted, maxLines = 1)

                if (onEdit != null || onDelete != null) {
                    RowMenu("Comment") { close ->
                        onEdit?.let { edit -> MenuItem("Edit", onClick = { close(); edit() }) }
                        onDelete?.let { delete -> MenuItem("Delete", onClick = { close(); delete() }) }
                    }
                }
            }

            Hairline()

            Box(Modifier.fillMaxWidth().padding(Tokens.Space.S4)) {
                CompositionLocalProvider(LocalGeneratedUiActions provides if (assistant) LocalGeneratedUiActions.current else GeneratedUiActions()) {
                    MarkdownBlocks(parsedMarkdown(body))
                }
            }
        }
    }
}

@Composable
private fun RoleBadge(text: String) {
    Box(Modifier.height(18.dp).border(Tokens.Size.Hairline, MyTheme.colors.borderControl, RoundedPill).padding(horizontal = Tokens.Space.S1_5), contentAlignment = Alignment.Center) {
        Label(text, style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun EventEntry(entry: IssueEntry) {
    val colors = MyTheme.colors
    val who = entry.author ?: "You"
    val icon = when (entry.kind) {
        IssueEntryKind.Branch -> MyIcon.Branch
        IssueEntryKind.Labels -> MyIcon.Tag
        IssueEntryKind.Closed -> MyIcon.CircleCheck
        IssueEntryKind.Reopened -> MyIcon.Issue
        IssueEntryKind.Type -> MyIcon.Tag
        IssueEntryKind.Parent, IssueEntryKind.SubIssues, IssueEntryKind.BlockedBy, IssueEntryKind.Blocks -> MyIcon.Link
        else -> MyIcon.ArrowRight
    }
    val muted: @Composable (String) -> Unit = { Label(it, style = Tokens.Type.Ui, color = colors.textMuted) }
    val strong: @Composable (String) -> Unit = { Label(it, style = Tokens.Type.Ui, color = colors.text) }
    val linkChanges: @Composable (String, String) -> Unit = { added, removed ->
        if (entry.added.isNotEmpty()) {
            muted(added)
            strong(entry.added.joinToString(", "))
        }

        if (entry.removed.isNotEmpty()) {
            muted(if (entry.added.isEmpty()) removed else "and $removed")
            strong(entry.removed.joinToString(", "))
        }
    }

    TimelineEvent(icon, colors.textMuted) {
        strong(who)

        when (entry.kind) {
            IssueEntryKind.Status -> {
                muted("moved this from")
                statusOf(entry.from)?.let { IssueStatusPill(it) }
                muted("to")
                statusOf(entry.to)?.let { IssueStatusPill(it) }
            }
            IssueEntryKind.Labels -> {
                if (entry.added.isNotEmpty()) {
                    muted("added")
                    entry.added.forEach { IssueLabel(it) }
                }

                if (entry.removed.isNotEmpty()) {
                    muted(if (entry.added.isEmpty()) "removed" else "and removed")
                    entry.removed.forEach { IssueLabel(it) }
                }
            }
            IssueEntryKind.Branch -> {
                muted("linked branch")
                Label(entry.to.orEmpty(), style = Tokens.Type.Code, color = colors.text)
            }
            IssueEntryKind.Owner -> {
                muted("made")
                strong(entry.to.orEmpty())
                muted("the owner")
            }
            IssueEntryKind.Estimate -> if (entry.to == null) muted("cleared the release estimate") else {
                muted("set the release estimate to")
                strong(entry.to.orEmpty())
            }
            IssueEntryKind.Project -> if (entry.to == null) muted("removed the project") else {
                muted("moved this to")
                strong(entry.to.orEmpty())
            }
            IssueEntryKind.Title -> {
                muted("changed the title to")
                strong(entry.to.orEmpty())
            }
            IssueEntryKind.Closed -> muted("closed this")
            IssueEntryKind.Reopened -> muted("reopened this")
            IssueEntryKind.Type -> {
                muted("changed the type from")
                strong(entry.from.orEmpty())
                muted("to")
                strong(entry.to.orEmpty())
            }
            IssueEntryKind.Parent -> if (entry.to == null) {
                muted("took this out of")
                strong(entry.from.orEmpty())
            } else {
                muted("made this a sub-issue of")
                strong(entry.to.orEmpty())
            }
            IssueEntryKind.SubIssues -> linkChanges("added sub-issue", "removed sub-issue")
            IssueEntryKind.BlockedBy -> linkChanges("marked this blocked by", "removed blocked by")
            IssueEntryKind.Blocks -> linkChanges("marked this as blocking", "removed blocking")
            IssueEntryKind.Comment -> Unit
        }

        muted("· ${utcStamp(entry.createdAt)}")
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TimelineEvent(icon: MyIcon, tint: Color, modifier: Modifier = Modifier, content: @Composable FlowRowScope.() -> Unit) {
    Row(modifier.padding(start = TimelineRail - Tokens.Size.ControlSm / 2), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(Tokens.Size.ControlSm).background(MyTheme.colors.bgSelected, CircleShape), contentAlignment = Alignment.Center) {
            Icon(icon, tint, Tokens.Size.IconSm)
        }

        FlowRow(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5), itemVerticalAlignment = Alignment.CenterVertically, content = content)
    }
}

@Composable
private fun ReplyingEntry(replier: IssueReplier) {
    val colors = MyTheme.colors

    TimelineEvent(MyIcon.Working, colors.statusWorking, Modifier.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }) {
        Label(replier.name, style = Tokens.Type.Ui, color = colors.text)
        Label("is replying…", style = Tokens.Type.Ui, color = colors.textMuted)
    }
}

private fun statusOf(text: String?): IssueStatus? = IssueStatus.entries.firstOrNull { it.name.equals(text, ignoreCase = true) }

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun IssueSide(store: Store, state: AppState, issue: GroupIssue, entries: List<IssueEntry>, onDeleted: () -> Unit, onOpenConversation: (String) -> Unit, onOpenIssue: (String) -> Unit) {
    val colors = MyTheme.colors
    var confirmingDelete by remember(issue.id) { mutableStateOf(false) }
    val knownLabels = state.groupIssues.values.filter { it.groupId == issue.groupId }.flatMap { it.labels }.distinct().sortedBy { it.lowercase() }
    val types = state.issueTypes[issue.groupId].orEmpty().sortedBy { it.position }

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
        SideSection("Status", edit = { close ->
            for (status in IssueStatus.entries) {
                MenuItem(status.label, onClick = { close(); store.updateIssue(issue, UpdateGroupIssueRequest(status = status)) }, checked = status == issue.status)
            }
        }) {
            IssueStatusPill(issue.status)
        }

        SideSection("Type", edit = { close ->
            for (type in types) {
                MenuItem(type.name, onClick = { close(); store.updateIssue(issue, UpdateGroupIssueRequest(typeId = type.id)) }, checked = type.id == issue.typeId, leadingColour = issueTypeHue(type.colour))
            }
        }) {
            val type = types.firstOrNull { it.id == issue.typeId }

            if (type == null) {
                Label("None yet", style = Tokens.Type.Ui, color = colors.textMuted)
            } else {
                IssueTypePill(type)
            }
        }

        SideSection("Labels", edit = { close -> LabelPicker(knownLabels, issue.labels) { labels -> close(); store.updateIssue(issue, UpdateGroupIssueRequest(labels = labels)) } }) {
            if (issue.labels.isEmpty()) {
                Label("None yet", style = Tokens.Type.Ui, color = colors.textMuted)
            } else {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                    issue.labels.forEach { IssueLabel(it) }
                }
            }
        }

        SideSection("Project") {
            Label(issue.projectId?.let { state.projects[it]?.name } ?: "None", style = Tokens.Type.Ui, color = if (issue.projectId == null) colors.textMuted else colors.text)
        }

        SideSection("Owner") {
            val owner = issue.ownerConversationId

            if (owner == null) {
                Label("No owner yet", style = Tokens.Type.Ui, color = colors.textMuted)
            } else {
                Row(Modifier.pressable({ onOpenConversation(owner) }, description = "Open ${issue.ownerConversationTitle}", shape = ControlShape), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                    AuthorAvatar(issue.ownerConversationTitle, Tokens.Size.Avatar)
                    Label(issue.ownerConversationTitle.orEmpty(), style = Tokens.Type.Ui, maxLines = 2)
                }
            }
        }

        SideSection("Release") {
            Label(issue.releaseEstimate?.let { "Estimated $it" } ?: "No estimate yet", style = Tokens.Type.Ui, color = if (issue.releaseEstimate == null) colors.textMuted else colors.text)
        }

        IssueRelations(store, state, issue, onOpenIssue)

        SideSection("Participants") {
            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                AuthorAvatar(null, Tokens.Size.Avatar)
                issueParticipants(entries).forEach { AuthorAvatar(it, Tokens.Size.Avatar) }
            }
        }

        MyButton({ confirmingDelete = true }, text = "Delete issue", icon = MyIcon.Trash, variant = ButtonVariant.Danger)
    }

    if (confirmingDelete) {
        ConfirmDialog("Delete issue #${issue.number}?", "The issue, its comments and its timeline are removed for good.", "Delete issue", onDismiss = { confirmingDelete = false }, onConfirm = {
            confirmingDelete = false
            store.deleteIssue(issue, onDeleted)
        })
    }
}

@Composable
private fun SideSection(title: String, edit: (@Composable (close: () -> Unit) -> Unit)? = null, content: @Composable () -> Unit) {
    var open by remember { mutableStateOf(false) }

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5)) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Label(title, Modifier.weight(1f).semantics { heading() }, Tokens.Type.MetaStrong, MyTheme.colors.textMuted)

            if (edit != null) {
                Box {
                    MyButton({ open = true }, icon = MyIcon.Settings, description = "Change ${title.lowercase()}", size = ButtonSize.Sm, muted = true, selected = open)

                    if (open) {
                        MenuPopup(onDismiss = { open = false }) {
                            edit { open = false }
                        }
                    }
                }
            }
        }

        content()
        Hairline(Modifier.padding(top = Tokens.Space.S1_5))
    }
}

@Composable
fun LabelPicker(known: List<String>, chosen: List<String>, onDone: (List<String>) -> Unit) {
    var picked by remember { mutableStateOf(chosen) }
    var adding by remember { mutableStateOf("") }
    val add = {
        val label = adding.trim()

        if (label.isNotEmpty() && picked.none { it.equals(label, ignoreCase = true) }) {
            picked = picked + label
        }

        adding = ""
    }

    MenuLabel("Labels")
    TextInput(adding, { adding = it }, label = "Add a label", modifier = Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1), showLabel = false, placeholder = "Add a label", onSubmit = add)

    for (label in (known + picked).distinct()) {
        MenuItem(label, onClick = { picked = if (label in picked) picked - label else picked + label }, checked = label in picked, multiple = true)
    }

    Row(Modifier.fillMaxWidth().padding(Tokens.Space.S2), horizontalArrangement = Arrangement.End) {
        MyButton({ add(); onDone(picked) }, text = "Apply", variant = ButtonVariant.Primary, size = ButtonSize.Sm)
    }
}

@Composable
private fun IssueSkeleton() {
    val touch = LocalTouch.current

    Column(Modifier.fillMaxSize().padding(horizontal = if (touch) Tokens.Space.S3 else Tokens.Space.S8, vertical = Tokens.Space.S6).semantics { contentDescription = "Loading the issue" }, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
        SkeletonBlock(Modifier.fillMaxWidth(0.6f).height(26.dp))
        SkeletonBlock(Modifier.width(260.dp).height(Tokens.Size.ControlMd))
        Hairline()

        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S6)) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4)) {
                repeat(2) {
                    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
                        SkeletonBlock(Modifier.size(TimelineAvatar))
                        SkeletonBlock(Modifier.weight(1f).height(140.dp))
                    }
                }
            }

            if (!touch) {
                Column(Modifier.width(SideColumnWidth), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4)) {
                    repeat(5) {
                        SkeletonBlock(Modifier.width(80.dp).height(Tokens.Space.S3))
                        SkeletonBlock(Modifier.width(140.dp).height(18.dp))
                    }
                }
            }
        }
    }
}

@Composable
private fun IssueDock(store: Store, state: AppState, issue: GroupIssue, onClose: () -> Unit, onOpenConversation: (String) -> Unit) {
    val platform = LocalPlatform.current
    val assistants = state.assistants.values.filter { it.groupId == issue.groupId && it.archivedAt == null }.sortedBy { it.name.lowercase() }
    val preference = "$IssueDockAssistantPreference:${issue.groupId}"
    var chosenId by remember(issue.groupId) { mutableStateOf(platform?.loadPreference(preference)) }
    val assistant = assistants.firstOrNull { it.id == chosenId } ?: assistants.firstOrNull()
    val group = state.groups[issue.groupId]?.name
    val cite = Annotation("Issue #${issue.number} in ${group ?: "this group"}: ${issue.title}", "")

    LaunchedEffect(Unit) {
        store.load { store.refreshAssistants() }
    }

    val title: @Composable RowScope.() -> Unit = {
        Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            if (LocalTouch.current) {
                BackButton("#${issue.number}", onClose)
            }

            if (assistant != null) {
                AssistantChoice(assistants, assistant) { picked -> chosenId = picked.id; platform?.savePreference(preference, picked.id) }
                Label("reading #${issue.number}", Modifier.weight(1f), Tokens.Type.Meta, MyTheme.colors.textMuted, maxLines = 1)
            } else {
                Spacer(Modifier.weight(1f))
            }
        }
    }

    val conversationId = assistant?.conversationId

    if (assistant == null || conversationId == null) {
        Column(Modifier.fillMaxSize()) {
            Bar { title() }
            EmptyState(if (assistant == null) "This group has no assistant yet. Create one in Assistants to ask about issues here." else "Open ${assistant.name} once from Assistants, then ask about this issue here.", Modifier.fillMaxSize())
        }

        return
    }

    CompositionLocalProvider(LocalComposerPlaceholder provides "Ask about this issue") {
        key(conversationId, issue.id) {
            ConversationScreen(store, state, conversationId, onArchived = onClose, onOpenConversation = onOpenConversation, panels = false, header = HeaderSlots(title, menu = { close -> MenuItem("Open the whole conversation", onClick = { close(); onOpenConversation(conversationId) }, leading = MyIcon.Chat) }, notices = {}), cite = cite)
        }
    }
}

@Composable
private fun AssistantChoice(assistants: List<Assistant>, current: Assistant, onPick: (Assistant) -> Unit) {
    var open by remember { mutableStateOf(false) }

    Box {
        Row(Modifier.pressable({ if (assistants.size > 1) open = true }, description = if (assistants.size > 1) "Assistant: ${current.name}. Choose another" else current.name, shape = ControlShape).padding(horizontal = Tokens.Space.S1), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
            AssistantAvatar(current)
            Label(current.name, style = Tokens.Type.Title, maxLines = 1)

            if (assistants.size > 1) {
                Icon(MyIcon.ChevronDown, MyTheme.colors.textMuted, Tokens.Size.IconSm)
            }
        }

        if (open) {
            MenuPopup(onDismiss = { open = false }) {
                MenuLabel("Ask an assistant")

                for (assistant in assistants) {
                    MenuItem(assistant.name, onClick = { open = false; onPick(assistant) }, checked = assistant.id == current.id)
                }
            }
        }
    }
}
