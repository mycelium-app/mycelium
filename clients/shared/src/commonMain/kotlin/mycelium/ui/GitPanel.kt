package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.isShiftPressed as isShiftHeld
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import mycelium.api.Conversation
import mycelium.api.GitBranches
import mycelium.api.GitCommit
import mycelium.api.GitDiff
import mycelium.api.GitFile
import mycelium.api.GitStack
import mycelium.api.GitStatus
import mycelium.api.GraphCommit
import mycelium.state.BranchEntry
import mycelium.state.ChangeRow
import mycelium.state.DiffTab
import mycelium.state.Store
import mycelium.state.ToolStatus
import mycelium.state.WalkthroughScope
import mycelium.state.target
import mycelium.state.changeRows
import mycelium.state.changesTab
import mycelium.state.commitDiffTab
import mycelium.state.commitProblem
import mycelium.state.ChangesScope
import mycelium.state.diffIsStaged
import mycelium.state.firstChange
import mycelium.state.fullyStaged
import mycelium.state.parseUnifiedDiff
import mycelium.state.splitCommitDiff

private enum class GitTab { Changes, History, Graph, Stack }

private const val ShortHashLength = 7

private const val GraphPage = 200

internal const val DiskPollMillis = 2_000L

@Composable
fun GitPanel(store: Store, conversation: Conversation, modifier: Modifier = Modifier, onOpenDiff: ((DiffTab) -> Unit)? = null) {
    val colors = MyTheme.colors
    val id = conversation.id
    var status by remember(id) { mutableStateOf<GitStatus?>(null) }
    var log by remember(id) { mutableStateOf<List<GitCommit>>(emptyList()) }
    var tab by remember(id) { mutableStateOf(GitTab.Changes) }
    var graph by remember(id) { mutableStateOf<List<GraphCommit>>(emptyList()) }
    var graphComplete by remember(id) { mutableStateOf(false) }
    var graphLoading by remember(id) { mutableStateOf(false) }
    var selectedCommit by remember(id) { mutableStateOf<String?>(null) }
    var openCommit by remember(id) { mutableStateOf<GraphCommit?>(null) }
    var commitDiff by remember(id) { mutableStateOf<GitDiff?>(null) }
    var branches by remember(id) { mutableStateOf<GitBranches?>(null) }
    var stack by remember(id) { mutableStateOf<GitStack?>(null) }
    var townWorking by remember(id) { mutableStateOf<String?>(null) }
    var viewing by remember(id) { mutableStateOf<GitFile?>(null) }
    var diff by remember(id) { mutableStateOf<GitDiff?>(null) }
    var message by remember(id) { mutableStateOf("") }
    var signoff by remember(id) { mutableStateOf(false) }
    var skipHooks by remember(id) { mutableStateOf(false) }
    val files = status?.files.orEmpty()
    val shownPath = if (onOpenDiff != null) store.changesFile.collectAsState().value[id] else null

    suspend fun refresh() {
        status = store.api.gitStatus(id)
        log = store.api.gitLog(id)

        if (tab == GitTab.Graph) {
            val page = store.api.gitGraph(id)

            graph = page
            graphComplete = page.size < GraphPage
        }
    }

    val runner = rememberAction(conversation.id)

    LaunchedEffect(id, conversation.status) {
        runner { refresh() }
    }

    LaunchedEffect(id) {
        while (true) {
            delay(DiskPollMillis)

            attempt {
                val latest = store.api.gitStatus(id)

                if (latest != status) {
                    status = latest
                    log = store.api.gitLog(id)
                }
            }
        }
    }

    LaunchedEffect(id, tab) {
        if (tab == GitTab.Graph && graph.isEmpty()) {
            runner { refresh() }
        }
    }

    LaunchedEffect(id, tab, status?.branch, status?.ahead, status?.behind) {
        if (tab == GitTab.Stack) {
            runner { stack = store.api.gitStack(id) }
        }
    }

    Column(modifier.background(colors.bgPanel).semantics { contentDescription = "Git" }) {
        Bar {
            val open = viewing
            val commit = openCommit

            if (commit != null) {
                BackButton("the graph", { openCommit = null; commitDiff = null })
                Label(commit.subject, Modifier.weight(1f), Tokens.Type.Ui, maxLines = 1)
            } else if (open != null) {
                BackButton("the changes", { viewing = null; diff = null })
                Label(open.path, Modifier.weight(1f), Tokens.Type.Code, maxLines = 1)
            } else {
                PanelTitle("Git")
            }
        }

        runner.failure?.let { ErrorBanner(it, onDismiss = { runner.failure = null }, actions = { MyButton({ runner { refresh() } }, text = "Retry", description = "Retry", size = ButtonSize.Sm, variant = ButtonVariant.Outline) }) }

        val open = viewing
        val shown = diff

        val commit = openCommit
        val shownCommit = commitDiff

        if (commit != null) {
            Column(Modifier.weight(1f).fillMaxWidth().verticalScrollWithBar()) {
                Label("${commit.hash.take(ShortHashLength)} · ${commit.author} · ${timestamp(commit.date, ago = true)}", Modifier.padding(Tokens.Space.S3), Tokens.Type.Meta, colors.textMuted)

                if (shownCommit == null) {
                    Label("Loading the commit", Modifier.padding(Tokens.Space.S3), color = colors.textMuted)
                } else if (shownCommit.diff.isBlank()) {
                    Label("There are no text changes to show.", Modifier.padding(Tokens.Space.S3), color = colors.textMuted)
                } else {
                    for (file in splitCommitDiff(shownCommit.diff)) {
                        DiffCard(file, ToolStatus.Done)
                    }

                    if (shownCommit.truncated) {
                        Label("The diff is cut at 200 KB.", Modifier.padding(Tokens.Space.S3), Tokens.Type.Meta, colors.textMuted)
                    }
                }
            }
        } else if (open != null) {
            Column(Modifier.weight(1f).fillMaxWidth().verticalScrollWithBar()) {
                if (shown == null) {
                    Label("Loading the diff", Modifier.padding(Tokens.Space.S3), color = colors.textMuted)
                } else if (shown.diff.isBlank()) {
                    Label("There are no text changes to show.", Modifier.padding(Tokens.Space.S3), color = colors.textMuted)
                } else {
                    DiffCard(parseUnifiedDiff(open.path, shown.diff), ToolStatus.Done)

                    if (shown.truncated) {
                        Label("The diff is cut at 200 KB.", Modifier.padding(Tokens.Space.S3), Tokens.Type.Meta, colors.textMuted)
                    }
                }
            }
        } else {
            Segmented(
                listOf("Changes (${files.size})", "History", "Graph", "Stack"),
                when (tab) {
                    GitTab.Changes -> "Changes (${files.size})"
                    GitTab.History -> "History"
                    GitTab.Graph -> "Graph"
                    GitTab.Stack -> "Stack"
                },
                { tab = when (it) { "History" -> GitTab.History; "Graph" -> GitTab.Graph; "Stack" -> GitTab.Stack; else -> GitTab.Changes } },
                "Git view",
                Modifier.padding(Tokens.Space.S2),
            )

            if (tab == GitTab.Graph) {
                GitGraphTab(
                    commits = graph,
                    selected = selectedCommit,
                    onSelect = { selectedCommit = it },
                    onOpen = { commit ->
                        if (onOpenDiff != null) {
                            onOpenDiff(commitDiffTab(commit.hash))
                        } else {
                            openCommit = commit
                            commitDiff = null
                            runner { commitDiff = store.api.gitShow(id, commit.hash) }
                        }
                    },
                    hasMore = !graphComplete && !graphLoading,
                    onMore = {
                        graphLoading = true
                        runner {
                            try {
                                val page = store.api.gitGraph(id, skip = graph.size)

                                graph = graph + page
                                graphComplete = page.size < GraphPage
                            } finally {
                                graphLoading = false
                            }
                        }
                    },
                    modifier = Modifier.weight(1f),
                )
            } else Column(Modifier.weight(1f).fillMaxWidth().verticalScrollWithBar()) {
                if (tab == GitTab.Changes) {
                    ChangesList(
                        files = files,
                        shownPath = shownPath,
                        onViewDiff = { file, scope ->
                            val staged = scope == ChangesScope.Staged

                            when {
                                onOpenDiff != null -> onOpenDiff(changesTab(file?.path, scope))
                                file == null -> runner.failure = "Nothing is staged. Stage a file or a hunk to view the staged changes."
                                else -> {
                                    viewing = file
                                    diff = null
                                    runner { diff = store.api.gitDiff(id, file.path, staged || diffIsStaged(file)) }
                                }
                            }
                        },
                        onWalkthrough = {
                            store.chooseWalkthroughScope(id, WalkthroughScope.Uncommitted)
                            store.iterateWalkthrough(id, "", WalkthroughScope.Uncommitted.target())
                        },
                        onStageAll = { runner { store.api.gitStageAll(id); refresh() } },
                        onToggle = { file ->
                            runner {
                                if (fullyStaged(file)) store.api.gitUnstage(id, listOf(file.path)) else store.api.gitStage(id, listOf(file.path))
                                refresh()
                            }
                        },
                    )
                } else if (tab == GitTab.History) {
                    History(log) { commit ->
                        if (onOpenDiff != null) {
                            onOpenDiff(commitDiffTab(commit.hash))
                        } else {
                            openCommit = GraphCommit(commit.hash, emptyList(), commit.author, commit.date, emptyList(), commit.subject)
                            commitDiff = null
                            runner { commitDiff = store.api.gitShow(id, commit.hash) }
                        }
                    }
                } else {
                    GitStackTab(
                        stack = stack,
                        working = townWorking,
                        onSwitch = { branch -> runner { store.api.gitSwitch(id, branch); refresh(); stack = store.api.gitStack(id) } },
                        onSync = {
                            runner {
                                townWorking = "Syncing the stack"

                                try {
                                    store.api.gitTownSync(id)
                                } finally {
                                    townWorking = null
                                }

                                refresh()
                                stack = store.api.gitStack(id)
                            }
                        },
                        onPropose = {
                            runner {
                                townWorking = "Proposing the branch"

                                try {
                                    store.api.gitTownPropose(id)
                                } finally {
                                    townWorking = null
                                }

                                stack = store.api.gitStack(id)
                            }
                        },
                    )
                }
            }

            Hairline()

            CommitArea(
                status = status,
                lastCommit = log.firstOrNull(),
                message = message,
                onMessage = { message = it },
                onFetch = { runner { store.api.gitFetch(id); refresh() } },
                onPull = { rebase -> runner { store.api.gitPull(id, rebase); refresh() } },
                onPush = { force -> runner { store.api.gitPush(id, force); refresh() } },
                onCommit = {
                    val text = message.ifBlank { status?.preparedMessage.orEmpty() }
                    val problem = commitProblem(text, files)

                    if (problem != null) {
                        runner.failure = problem
                    } else {
                        runner { store.api.gitCommit(id, text.trim(), signoff = signoff, noVerify = skipHooks); message = ""; refresh() }
                    }
                },
                onAmend = { runner { store.api.gitCommit(id, message.trim(), amend = true, signoff = signoff, noVerify = skipHooks); message = ""; refresh() } },
                signoff = signoff,
                onSignoff = { signoff = !signoff },
                skipHooks = skipHooks,
                onSkipHooks = { skipHooks = !skipHooks },
                onUndo = {
                    runner {
                        val undone = store.api.gitUndo(id)

                        if (message.isBlank()) {
                            message = undone.message
                        }

                        refresh()
                    }
                },
                branches = branches,
                onOpenBranches = {
                    branches = null
                    runner { branches = store.api.gitBranches(id) }
                },
                onSwitch = { entry ->
                    runner {
                        when (entry) {
                            is BranchEntry.Local -> if (!entry.current) store.api.gitSwitch(id, entry.branch.name)
                            is BranchEntry.Remote -> store.api.gitSwitch(id, entry.localName, create = true, track = entry.branch.name)
                            is BranchEntry.Create -> store.api.gitSwitch(id, entry.name, create = true)
                        }

                        refresh()
                    }
                },
            )
        }
    }
}

@Composable
private fun ChangesList(files: List<GitFile>, shownPath: String?, onViewDiff: (GitFile?, ChangesScope) -> Unit, onWalkthrough: () -> Unit, onStageAll: () -> Unit, onToggle: (GitFile) -> Unit) {
    val colors = MyTheme.colors
    val additions = files.sumOf { it.additions }
    val deletions = files.sumOf { it.deletions }
    val first = firstChange(files)

    Row(
        Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S2),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
            SplitButton(
                "View diff",
                { first?.let { onViewDiff(it, ChangesScope.All) } },
                listOf(
                    SplitAlternative("View staged", { onViewDiff(firstChange(files.filter { it.staged }), ChangesScope.Staged) }),
                    SplitAlternative("Walk me through changes", onWalkthrough),
                ),
                icon = MyIcon.Diff,
                size = ButtonSize.Sm,
                variant = ButtonVariant.Outline,
            )
            Label("+$additions", style = Tokens.Type.Code, color = colors.diffAdd)
            Label("−$deletions", style = Tokens.Type.Code, color = colors.diffDel)
        }

        MyButton(onStageAll, text = "Stage all", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
    }

    if (files.isEmpty()) {
        Label("There are no changes in this folder.", Modifier.padding(Tokens.Space.S3), color = colors.textMuted)
    }

    for (row in changeRows(files)) {
        when (row) {
            is ChangeRow.Heading -> SectionHead(row.name)
            is ChangeRow.Folder -> Row(
                Modifier.fillMaxWidth().heightIn(min = rowHeight()).padding(horizontal = Tokens.Space.S3),
                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(MyIcon.Folder, colors.textMuted, Tokens.Size.IconSm)
                Label(row.path, style = Tokens.Type.Ui, color = colors.textMuted, maxLines = 1)
            }
            is ChangeRow.Change -> ChangeItem(row, shownPath == row.file.path, onOpen = { onViewDiff(row.file, ChangesScope.All) }, onToggle = { onToggle(row.file) })
        }
    }
}

@Composable
private fun ChangeItem(row: ChangeRow.Change, shown: Boolean, onOpen: () -> Unit, onToggle: () -> Unit) {
    val colors = MyTheme.colors
    val file = row.file
    val staged = fullyStaged(file)
    val partly = file.staged && !staged

    Row(
        Modifier.fillMaxWidth().padding(start = if (row.indented) Tokens.Space.S6 else Tokens.Space.S3, end = Tokens.Space.S1),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier
                .weight(1f)
                .heightIn(min = rowHeight())
                .pressable(onClick = onOpen, description = "Show the changes to ${file.path}", shape = ControlShape, selected = shown, stateDescription = if (shown) "Shown in Changes" else null)
                .padding(horizontal = Tokens.Space.S1),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(MyIcon.File, colors.textMuted, Tokens.Size.IconSm)
            Label(row.name, Modifier.weight(1f), maxLines = 1)

            if (file.additions > 0) {
                Label("+${file.additions}", style = Tokens.Type.Code, color = colors.diffAdd)
            }

            if (file.deletions > 0) {
                Label("−${file.deletions}", style = Tokens.Type.Code, color = colors.diffDel)
            }
        }

        Checkbox(
            checked = staged,
            description = when {
                staged -> "Unstage ${file.path}"
                partly -> "Stage the rest of ${file.path}"
                else -> "Stage ${file.path}"
            },
            onToggle = onToggle,
            partly = partly,
        )
    }
}

private const val InheritedAlpha = 0.45f

@Composable
fun Checkbox(
    checked: Boolean,
    description: String,
    onToggle: () -> Unit,
    checkedState: String = "Staged",
    uncheckedState: String = "Not staged",
    partly: Boolean = false,
    inherited: Boolean = false,
    partlyState: String = "Partly staged",
    onRangeToggle: (() -> Unit)? = null,
) {
    val colors = MyTheme.colors
    val target = touchMin(Tokens.Size.ControlMd)
    val filled = checked || partly
    val fill = if (inherited) colors.accent.copy(alpha = InheritedAlpha) else colors.accent
    var shiftPressed by remember { mutableStateOf(false) }
    val watchShift = if (onRangeToggle == null) Modifier else Modifier.pointerInput(Unit) {
        awaitPointerEventScope {
            while (true) {
                val event = awaitPointerEvent(PointerEventPass.Initial)

                if (event.type == PointerEventType.Press) {
                    shiftPressed = event.keyboardModifiers.isShiftHeld
                }
            }
        }
    }

    Box(
        Modifier
            .size(target)
            .then(watchShift)
            .pressable(onClick = {
                val range = shiftPressed
                shiftPressed = false

                if (range && onRangeToggle != null) {
                    onRangeToggle()
                } else {
                    onToggle()
                }
            }, role = Role.Checkbox, description = description, stateDescription = when {
                checked -> checkedState
                partly -> partlyState
                else -> uncheckedState
            }, shape = ControlShape),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier
                .size(Tokens.Size.IconMd)
                .background(if (filled) fill else colors.bgContent, ControlShape)
                .controlEdge(Tokens.Size.Hairline, if (filled) fill else colors.borderControl, ControlShape),
            contentAlignment = Alignment.Center,
        ) {
            if (checked) {
                Icon(MyIcon.Check, colors.onAccent, Tokens.Size.IconSm)
            } else if (partly) {
                Icon(MyIcon.Minus, colors.onAccent, Tokens.Size.IconSm)
            }
        }
    }
}

@Composable
private fun History(log: List<GitCommit>, onOpen: (GitCommit) -> Unit) {
    val colors = MyTheme.colors

    if (log.isEmpty()) {
        Label("There are no commits yet.", Modifier.padding(Tokens.Space.S3), color = colors.textMuted)
    }

    for (commit in log) {
        val committed = timestamp(commit.date, ago = true)

        Column(
            Modifier
                .fillMaxWidth()
                .padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S1_5)
                .pressable(onClick = { onOpen(commit) }, description = "Open commit ${commit.subject}, ${commit.author}, $committed", shape = ControlShape),
            verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5),
        ) {
            Label(commit.subject, maxLines = 2)

            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
                Icon(MyIcon.Person, colors.textMuted, Tokens.Size.IconSm)
                Label(commit.author, Modifier.weight(1f, fill = false), Tokens.Type.Meta, colors.textMuted, maxLines = 1)
                Label(timestamp(commit.date, ago = true), style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                Label(commit.hash.take(ShortHashLength), style = Tokens.Type.CodeSm, color = colors.textFaint, maxLines = 1)
            }
        }
    }
}

@Composable
fun CommitArea(
    status: GitStatus?,
    lastCommit: GitCommit?,
    message: String,
    onMessage: (String) -> Unit,
    onFetch: () -> Unit,
    onCommit: () -> Unit,
    onUndo: () -> Unit,
    branches: GitBranches? = null,
    onOpenBranches: () -> Unit = {},
    onSwitch: (BranchEntry) -> Unit = {},
    onAmend: () -> Unit = {},
    onPull: (rebase: Boolean) -> Unit = {},
    onPush: (force: Boolean) -> Unit = {},
    signoff: Boolean = false,
    onSignoff: () -> Unit = {},
    skipHooks: Boolean = false,
    onSkipHooks: () -> Unit = {},
) {
    val colors = MyTheme.colors
    var picking by remember { mutableStateOf(false) }
    var options by remember { mutableStateOf(false) }
    var remoteActions by remember { mutableStateOf(false) }
    val source = remember { MutableInteractionSource() }
    val focused = source.collectIsFocusedAsState()

    Column(Modifier.fillMaxWidth().padding(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f, fill = false)) {
                    Row(
                        Modifier
                            .heightIn(min = touchMin(Tokens.Size.ControlMd))
                            .pressable({ picking = true; onOpenBranches() }, description = "Switch branch, current branch ${status?.branch.orEmpty()}", shape = ControlShape)
                            .padding(horizontal = Tokens.Space.S1),
                        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(MyIcon.Branch, colors.textMuted, Tokens.Size.IconSm)
                        Label(status?.branch.orEmpty(), Modifier.weight(1f, fill = false), Tokens.Type.UiStrong, maxLines = 1)
                        Icon(MyIcon.ChevronDown, colors.textMuted, Tokens.Size.IconSm)
                    }

                    if (picking) {
                        BranchPicker(branches, onSwitch = { picking = false; onSwitch(it) }, onDismiss = { picking = false })
                    }
                }

                if (status != null && status.ahead > 0) {
                    Label("${status.ahead} ahead", style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                }

                if (status != null && status.behind > 0) {
                    Label("${status.behind} behind", style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                }
            }

            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                when {
                    status != null && status.upstream == null && status.branch.isNotEmpty() -> MyButton({ onPush(false) }, text = "Publish", icon = MyIcon.ArrowUp, description = "Publish ${status.branch}", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
                    status != null && status.behind > 0 -> MyButton({ onPull(false) }, text = "Pull", icon = MyIcon.ArrowDown, variant = ButtonVariant.Outline, size = ButtonSize.Sm)
                    status != null && status.ahead > 0 -> MyButton({ onPush(false) }, text = "Push", icon = MyIcon.ArrowUp, variant = ButtonVariant.Outline, size = ButtonSize.Sm)
                    else -> MyButton(onFetch, text = "Fetch", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
                }

                Box {
                    MyButton({ remoteActions = true }, icon = MyIcon.ChevronDown, description = "More remote actions", variant = ButtonVariant.Outline, size = ButtonSize.Sm)

                    if (remoteActions) {
                        MenuPopup(onDismiss = { remoteActions = false }) {
                            MenuItem("Fetch", onClick = { remoteActions = false; onFetch() })
                            MenuItem("Pull", onClick = { remoteActions = false; onPull(false) })
                            MenuItem("Pull (rebase)", onClick = { remoteActions = false; onPull(true) })
                            Hairline()
                            MenuItem("Push", onClick = { remoteActions = false; onPush(false) })
                            MenuItem("Force push", onClick = { remoteActions = false; onPush(true) })
                        }
                    }
                }
            }
        }

        Column(
            Modifier
                .fillMaxWidth()
                .focusRing(focused, ControlShape, always = true)
                .background(colors.bgContent, ControlShape)
                .controlEdge(Tokens.Size.Hairline, colors.borderControl, ControlShape),
        ) {
            BasicTextField(
                value = message,
                onValueChange = onMessage,
                textStyle = Tokens.Type.Code.themed().copy(color = colors.text),
                cursorBrush = SolidColor(colors.text),
                interactionSource = source,
                modifier = Modifier.keepsEscapeWhileFilled(message.isNotEmpty())
                    .fillMaxWidth()
                    .heightIn(min = 56.dp)
                    .onPreviewKeyEvent { event ->
                        val commit = event.type == KeyEventType.KeyDown && event.key == Key.Enter && (event.isCtrlPressed || event.isMetaPressed)
                        val prepared = status?.preparedMessage
                        val fill = event.type == KeyEventType.KeyDown && event.key == Key.Tab && message.isEmpty() && !prepared.isNullOrEmpty() && !event.isShiftPressed && !event.isCtrlPressed && !event.isMetaPressed && !event.isAltPressed

                        if (fill) {
                            onMessage(prepared.orEmpty())
                        } else if (commit && event.isShiftPressed) {
                            onAmend()
                        } else if (commit) {
                            onCommit()
                        }

                        fill || commit
                    }
                    .semantics { contentDescription = "Commit message" },
                decorationBox = { inner ->
                    Box(Modifier.padding(Tokens.Space.S2)) {
                        if (message.isEmpty()) {
                            Label(status?.preparedMessage ?: "Enter commit message", style = Tokens.Type.Code, color = colors.textFaint)
                        }

                        inner()
                    }
                },
            )

            Row(
                Modifier.fillMaxWidth().padding(Tokens.Space.S1),
                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1, Alignment.End),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                MyButton(onCommit, text = "Commit", variant = ButtonVariant.Primary, size = ButtonSize.Sm)

                Box {
                    MyButton({ options = true }, icon = MyIcon.ChevronDown, description = "Commit options", variant = ButtonVariant.Outline, size = ButtonSize.Sm)

                    if (options) {
                        MenuPopup(onDismiss = { options = false }) {
                            MenuItem("Amend", onClick = { options = false; onAmend() }, hint = "Ctrl+Shift+Enter")
                            MenuItem("Signoff", onClick = { options = false; onSignoff() }, checked = signoff)
                            MenuItem("Skip hooks", onClick = { options = false; onSkipHooks() }, checked = skipHooks)
                        }
                    }
                }
            }
        }

        if (lastCommit != null) {
            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                Label(lastCommit.subject, Modifier.weight(1f), Tokens.Type.Meta, colors.textMuted, maxLines = 1)
                MyButton(onUndo, text = "Undo", description = "Undo the last commit", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
            }
        }
    }
}
