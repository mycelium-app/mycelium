package mycelium.ui

import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import mycelium.api.Conversation
import mycelium.api.MoveRequest
import mycelium.api.MoveState
import mycelium.api.NodeSummary
import mycelium.api.NodeWorkingCopy
import mycelium.api.PatchConversationRequest
import mycelium.api.WorkingCopy
import mycelium.api.Project
import mycelium.api.SyncMegabyteBytes
import mycelium.api.SyncPause
import mycelium.state.ago
import mycelium.state.instantOrNull
import kotlin.time.Clock
import mycelium.state.AppState
import mycelium.state.DiffTab
import mycelium.state.Store
import mycelium.state.ThreadItem
import mycelium.state.hasWorkspace
import mycelium.state.runsOnModel
import mycelium.state.utcStamp

private const val CopyBytesPerSecond = 2_000_000L

val LocalStoppedBy = compositionLocalOf<String?> { null }

val LocalOfflineCopies = compositionLocalOf<Map<String, NodeWorkingCopy>> { emptyMap() }

class HandOverTarget(val node: NodeSummary, val readyAt: String?)

class HandOver(
    private val store: Store,
    private val scope: CoroutineScope,
    val conversation: Conversation,
    val node: NodeSummary,
    val copy: WorkingCopy?,
    val targets: List<HandOverTarget>,
    val moving: Boolean,
    val failure: String?,
    private val onFailure: (String?) -> Unit,
    val refresh: () -> Unit,
) {
    val offline: Boolean get() = !node.online

    val paused: SyncPause? get() = copy?.paused

    val freshest: HandOverTarget? get() = targets.firstOrNull()

    fun start(target: NodeSummary, then: suspend () -> Unit = {}) {
        onFailure(null)

        scope.launch {
            val failed = attempt { store.requestMove(conversation.id, MoveRequest(target.id)) }
            onFailure(failed)

            if (failed == null) {
                then()
            }
        }
    }

    fun dismissFailure() = onFailure(null)

    fun setByItself(on: Boolean) = store.act { store.api.patchConversation(conversation.id, PatchConversationRequest(handOverByItself = on)) }

    fun readiness(target: HandOverTarget): String {
        val readyAt = target.readyAt

        if (readyAt != null) {
            return "${if (paused == null) "Ready now" else "Ready"}, with the copy from ${utcStamp(readyAt, withSeconds = true)}"
        }

        return "Downloads the copy first, about ${copySeconds(copy?.bytes ?: 0L)} s"
    }
}

@Composable
fun rememberHandOver(store: Store, state: AppState, conversation: Conversation, node: NodeSummary?): HandOver? {
    val scope = rememberCoroutineScope()
    val offline = node != null && !node.online
    val shown = node != null && conversation.hasWorkspace && !conversation.runsOnModel
    var copy by remember(conversation.id) { mutableStateOf<WorkingCopy?>(null) }
    var failure by remember(conversation.id) { mutableStateOf<String?>(null) }
    var asked by remember(conversation.id) { mutableStateOf(0) }

    LaunchedEffect(conversation.id, shown, offline, asked) {
        if (shown) {
            copy = runCatching { store.api.workingCopy(conversation.id) }.getOrNull()
        }
    }

    if (!shown || node == null) {
        return null
    }

    val held = copy
    val readyAt = held?.ready.orEmpty().associate { it.nodeId to it.takenAt }
    val targets = if (held?.takenAt == null && offline) emptyList() else handOverTargets(state, node, readyAt)
    val progress = state.moves[conversation.id]
    val moving = progress?.state == MoveState.Waiting || progress?.state == MoveState.Moving
    val shownFailure = failure ?: progress?.message.takeIf { progress?.state == MoveState.Failed }

    return HandOver(store, scope, conversation, node, held, targets, moving, shownFailure, { failure = it }) { asked++ }
}

@Composable
fun rememberOfflineCopies(store: Store, state: AppState): Map<String, NodeWorkingCopy> {
    val offline = state.nodes.values.filter { !it.online }.map { it.id }.sorted()
    val online = state.nodes.values.count { it.online }
    var copies by remember { mutableStateOf<Map<String, NodeWorkingCopy>>(emptyMap()) }

    LaunchedEffect(offline, online) {
        copies = offline.flatMap { node -> runCatching { store.api.nodeWorkingCopies(node) }.getOrDefault(emptyList()) }.associateBy { it.conversationId }
    }

    return copies
}

fun copySeconds(bytes: Long): Long = ((bytes + CopyBytesPerSecond - 1) / CopyBytesPerSecond).coerceAtLeast(1)

fun handOverTargets(state: AppState, from: NodeSummary, readyAt: Map<String, String>): List<HandOverTarget> =
    state.nodes.values
        .filter { it.id != from.id && it.online && !it.draining }
        .map { HandOverTarget(it, readyAt[it.id]) }
        .sortedWith(compareBy<HandOverTarget> { it.readyAt == null }.thenByDescending { it.readyAt }.thenBy { it.node.name })

fun leftBehind(stopped: List<String>, files: List<String>, node: String): String? {
    val commands = stopped.distinct().joinToString(", ").takeIf { it.isNotEmpty() }?.let { "$it stopped" }
    val kept = files.joinToString(", ").takeIf { it.isNotEmpty() }?.let { "$it ${if (files.size == 1) "stays" else "stay"} on $node" }

    return when {
        commands != null && kept != null -> "$commands, and $kept."
        commands != null -> "$commands."
        kept != null -> "${kept.replaceFirstChar { it.uppercase() }}."
        else -> null
    }
}

@Composable
fun HandOverMenu(handOver: HandOver, onDismiss: () -> Unit, project: Project? = null, onOpenProject: (String) -> Unit = {}, more: @Composable () -> Unit = {}) {
    MenuPopup(onDismiss = onDismiss, width = Tokens.Size.LoginPopover) {
        Column(Modifier.padding(vertical = Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            HandOverContent(handOver, onDismiss, project, onOpenProject)
            more()
        }
    }
}

@Composable
fun HandOverContent(handOver: HandOver, onDismiss: () -> Unit, project: Project?, onOpenProject: (String) -> Unit) {
    val colors = MyTheme.colors
    val node = handOver.node
    val copy = handOver.copy
    val takenAt = copy?.takenAt
    val paused = handOver.paused
    val assistant = handOver.conversation.assistantId != null
    var chosenId by remember { mutableStateOf<String?>(null) }
    val chosen = handOver.targets.firstOrNull { it.node.id == chosenId } ?: handOver.freshest
    var byItself by remember(handOver.conversation.handOverByItself) { mutableStateOf(handOver.conversation.handOverByItself) }
    val status = when {
        handOver.offline -> listOfNotNull(node.lastSeenAt?.let { "Since ${utcStamp(it)}." }, takenAt?.let { "Last synced ${utcStamp(it, withSeconds = true)}." }).joinToString(" ")
        takenAt == null -> "Online. Not synced yet."
        paused != null -> "Online. Last synced ${utcStamp(takenAt, withSeconds = true)}."
        assistant -> "Online. Transcript and storage synced ${syncedAgo(takenAt)}."
        else -> "Online. Synced ${syncedAgo(takenAt)}, at ${utcStamp(takenAt, withSeconds = true)}."
    }

    LaunchedEffect(Unit) { handOver.refresh() }

    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        Column(Modifier.padding(horizontal = Tokens.Space.S2)) {
            Label(if (handOver.offline) "${node.name} is offline" else node.name, Modifier.semantics { heading() }, Tokens.Type.UiStrong)
            status.takeIf { it.isNotEmpty() }?.let { Label(it, style = Tokens.Type.Meta, color = colors.textMuted) }
        }

        if (paused != null && !handOver.offline) {
            SyncPausedNotice(paused, project?.let { shown -> { onDismiss(); onOpenProject(shown.id) } }, project?.name)
        }

        if (handOver.offline && takenAt == null) {
            Label("No copy of this conversation's folder has been taken, so it continues when ${node.name} is back.", Modifier.padding(horizontal = Tokens.Space.S2), style = Tokens.Type.Meta, color = colors.textMuted)
        } else if (handOver.targets.isEmpty()) {
            Label("No other node is online. Start or join another node to hand over to it.", Modifier.padding(horizontal = Tokens.Space.S2), style = Tokens.Type.Meta, color = colors.textMuted)
        } else {
            Column(Modifier.selectableGroup().semantics { contentDescription = "Hand over to" }) {
                MenuLabel("Hand over to")

                for (target in handOver.targets) {
                    MenuItem(
                        target.node.name,
                        onClick = { chosenId = target.node.id },
                        checked = target.node.id == chosen?.node?.id,
                        leading = nodeIcon(target.node),
                        leadingColour = nodeColour(target.node),
                        detail = handOver.readiness(target),
                    )
                }
            }

            if (handOver.moving) {
                IndeterminateProgress("Handing over to ${chosen?.node?.name.orEmpty()}")
            }

            handOver.failure?.let { ErrorBanner(it, onDismiss = handOver::dismissFailure) }

            Row(Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S2), horizontalArrangement = Arrangement.End) {
                chosen?.let { target ->
                    MyButton({ handOver.start(target.node) { onDismiss() } }, text = "Hand over to ${target.node.name}", variant = ButtonVariant.Primary, size = ButtonSize.Sm)
                }
            }
        }

        Hairline()

        Row(Modifier.fillMaxWidth().heightIn(min = rowHeight()).padding(horizontal = Tokens.Space.S2), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.layout { measurable, constraints ->
                val box = measurable.measure(constraints)
                val inset = ((box.width - Tokens.Size.IconMd.roundToPx()) / 2).coerceAtLeast(0)

                layout(box.width - inset, box.height) { box.place(-inset, 0) }
            }) {
                Checkbox(byItself, "Hand over by itself", {
                    val on = !byItself
                    byItself = on
                    handOver.setByItself(on)
                }, checkedState = "On", uncheckedState = "Off")
            }

            Column(Modifier.weight(1f)) {
                Label("Hand over by itself")
                Label("When its node goes offline, to the node with the freshest copy", style = Tokens.Type.Meta, color = colors.textMuted)
            }
        }
    }
}

@Composable
private fun SyncPausedNotice(paused: SyncPause, onOpenProject: (() -> Unit)?, projectName: String?) {
    val colors = MyTheme.colors
    val largest = paused.largest.joinToString(", ") { "${it.path} ${megabytes(it.bytes)}" }

    Column(Modifier.fillMaxWidth().background(colors.bgRaised, BlockShape).padding(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.Top) {
            Icon(MyIcon.Alert, colors.statusAttention, Tokens.Size.IconSm)

            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5)) {
                Label("Sync paused at ${utcStamp(paused.at)}", style = Tokens.Type.UiStrong)
                Label("The copy is ${megabytes(paused.bytes)}, over the ${megabytes(paused.limit)} limit.${if (largest.isEmpty()) "" else " Largest: $largest."}", style = Tokens.Type.Meta, color = colors.textMuted)
            }
        }

        if (onOpenProject != null && projectName != null) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                MyButton(onOpenProject, text = "Open $projectName settings", size = ButtonSize.Sm, muted = true)
            }
        }
    }
}

private fun megabytes(bytes: Long): String = "${(bytes + SyncMegabyteBytes / 2) / SyncMegabyteBytes} MB"

private fun syncedAgo(iso: String): String {
    val then = instantOrNull(iso) ?: return ""
    val seconds = (Clock.System.now() - then).inWholeSeconds.coerceAtLeast(0)

    return if (seconds < 60) "$seconds s ago" else ago(iso)
}

@Composable
fun OfflineNotice(handOver: HandOver, stopped: List<String>) {
    val colors = MyTheme.colors
    val node = handOver.node
    val copy = handOver.copy
    val since = node.lastSeenAt?.let { " at ${utcStamp(it)}" }.orEmpty()
    val detail = if (copy?.takenAt == null) {
        "No copy of its folder was taken, so it continues when ${node.name} is back."
    } else {
        listOfNotNull(copy.takenAt?.let { "Its copy was synced at ${utcStamp(it, withSeconds = true)}." }, leftBehind(stopped, copy.ignoredFiles, node.name)).joinToString(" ")
    }

    val freshest = handOver.freshest
    val action: @Composable () -> Unit = {
        if (handOver.moving) {
            IndeterminateProgress("Handing over")
        } else if (freshest != null) {
            SplitButton(
                "Continue on ${freshest.node.name}",
                { handOver.start(freshest.node) },
                handOver.targets.drop(1).map { target -> SplitAlternative("Continue on ${target.node.name}", { handOver.start(target.node) }, hint = handOver.readiness(target), icon = nodeIcon(target.node)) },
                size = ButtonSize.Sm,
                menuDescription = "Choose another node",
            )
        }
    }

    Column(Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S3), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        BoxWithConstraints(Modifier.widthIn(max = readingMeasure()).fillMaxWidth()) {
            val stacked = maxWidth < Tokens.Size.LoginPopover

            Row(
                Modifier.fillMaxWidth().background(colors.bgRaised, ControlShape).padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2),
                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                verticalAlignment = if (stacked) Alignment.Top else Alignment.CenterVertically,
            ) {
                Icon(MyIcon.Alert, colors.statusAttention, Tokens.Size.IconSm)

                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                    Column(Modifier.semantics(mergeDescendants = true) {}) {
                        Label("${node.name} went offline$since", style = Tokens.Type.UiStrong)
                        Label(detail, style = Tokens.Type.Meta, color = colors.textMuted)
                    }

                    if (stacked) {
                        action()
                    }
                }

                if (!stacked) {
                    action()
                }
            }
        }

        handOver.failure?.let { ErrorBanner(it, onDismiss = handOver::dismissFailure) }
    }
}

@Composable
fun HandedOverMarker(item: ThreadItem.HandedOver) {
    val why = listOfNotNull(
        item.copiedAt.takeIf { it.isNotEmpty() }?.let { "Copy from ${utcStamp(it, withSeconds = true)}." },
        leftBehind(item.stopped, item.leftFiles, item.from),
    ).joinToString(" ")

    val colors = MyTheme.colors
    val moved = buildAnnotatedString {
        append("Moved to ")
        withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) { append(item.to) }
        append(" at ${utcStamp(item.at, withSeconds = true)}, because ${item.from} went offline")
    }

    Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.Top) {
        Icon(MyIcon.Move, colors.textMuted, Tokens.Size.IconSm)

        Column {
            BasicText(moved, style = Tokens.Type.Meta.copy(color = colors.text))

            if (why.isNotEmpty()) {
                Label(why, style = Tokens.Type.Meta, color = colors.textMuted)
            }
        }
    }
}

@Composable
fun RunningMark() {
    val node = LocalStoppedBy.current

    if (node != null) {
        StatusMark("Stopped when $node went offline", Tone.Muted, MyIcon.Stop)
    } else {
        StatusMark("Running", Tone.Working, MyIcon.Working)
    }
}

class LeftBehindActions(val store: Store, val conversationId: String, val onView: (DiffTab) -> Unit)

val LocalLeftBehind = compositionLocalOf<LeftBehindActions?> { null }

@Composable
fun LeftBehindCard(item: ThreadItem.LeftBehind) {
    val actions = LocalLeftBehind.current
    val colors = MyTheme.colors
    var applied by remember(item.key) { mutableStateOf(false) }
    val files = if (item.changedFiles == 1) "1 file" else "${item.changedFiles} files"
    val after = item.copiedAt.takeIf { it.isNotEmpty() }?.let { " after ${utcStamp(it, withSeconds = true)}" }.orEmpty()
    val where = "${item.from} came back at ${utcStamp(item.leftAt)} with $files changed$after. They're kept in "

    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val stacked = maxWidth < Tokens.Size.LoginPopover
        val buttons = @Composable {
            if (actions != null && item.commit != null) {
                Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                    MyButton({ actions.onView(DiffTab(key = "left:${item.commit}", title = "Left on ${item.from}", closeLabel = "Close Left on ${item.from}", hash = item.commit)) }, text = "View", size = ButtonSize.Sm, muted = true, description = "View the changes left on ${item.from}")

                    if (applied) {
                        Label("Applied here", style = Tokens.Type.Meta, color = colors.textMuted)
                    } else {
                        MyButton({
                            applied = true
                            actions.store.act {
                                try {
                                    actions.store.api.applyLeftBehind(actions.conversationId, item.branch)
                                } catch (error: Throwable) {
                                    applied = false
                                    throw error
                                }
                            }
                        }, text = "Apply here", size = ButtonSize.Sm, variant = ButtonVariant.Primary, description = "Apply the changes left on ${item.from} here")
                    }
                }
            }
        }

        Row(
            Modifier.fillMaxWidth().background(colors.bgRaised, BlockShape).padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
            verticalAlignment = Alignment.Top,
        ) {
            Icon(MyIcon.Branch, colors.textMuted, Tokens.Size.IconSm)

            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5)) {
                Label("Changes left on ${item.from}", style = Tokens.Type.UiStrong)
                BasicText(buildAnnotatedString {
                    append(where)
                    withStyle(SpanStyle(fontFamily = Tokens.Type.Code.fontFamily)) { append(item.branch) }
                    append(".")
                }, style = Tokens.Type.Meta.copy(color = colors.textMuted))

                if (stacked) {
                    buttons()
                }
            }

            if (!stacked) {
                buttons()
            }
        }
    }
}
