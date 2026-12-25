package mycelium.ui

import mycelium.state.postedMessage

import androidx.compose.foundation.background
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.setValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.mutableStateSetOf
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.runtime.staticCompositionLocalOf
import mycelium.state.isFilePath
import mycelium.state.threadSubagentsOf
import mycelium.state.foundItems
import mycelium.state.BadgeGap
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.style.BaselineShift
import androidx.compose.ui.unit.em
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.foundation.gestures.animateScrollBy
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.runtime.Stable
import androidx.compose.foundation.lazy.LazyListItemInfo
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import kotlin.time.Clock
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import mycelium.state.GeneratedUiLanguage
import mycelium.state.CalloutKind
import mycelium.state.Token
import mycelium.state.ColumnAlign
import mycelium.state.TokenKind
import mycelium.state.highlight
import mycelium.state.browserTaskGoal
import mycelium.state.chatToolName
import mycelium.state.myceliumCall
import mycelium.state.toolSearchText
import mycelium.state.myceliumTool
import mycelium.state.MarkdownBlock
import mycelium.state.PastedSegment
import mycelium.state.parsePasted
import mycelium.state.inlineAttachmentShas
import mycelium.state.MarkdownListItem
import mycelium.state.parseUiBlock
import mycelium.state.pinnedCards
import mycelium.state.pinnedWorkflows
import mycelium.state.agentName
import mycelium.state.clockTime
import mycelium.state.quietFor
import mycelium.state.stalled
import mycelium.state.workflowPinKey
import mycelium.state.markdownImages
import mycelium.state.parsedMarkdown
import mycelium.state.remoteThreadImage
import mycelium.state.DiffLine
import mycelium.state.FileDiff
import mycelium.state.PlanStatus
import mycelium.state.ThreadItem
import mycelium.state.ToolStatus
import mycelium.state.UiNode
import mycelium.state.workflowStats
import mycelium.state.workflowTokens
import mycelium.state.suggestedReplies
import mycelium.state.WorkflowProgress
import mycelium.api.Attachment
import mycelium.api.WorkflowKinds
import mycelium.api.WorkflowStatuses
import mycelium.state.Delivery
import mycelium.state.ThreadImage
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.liveRegion
import kotlin.time.Duration.Companion.seconds
import kotlin.time.Instant
import kotlinx.coroutines.delay
import mycelium.state.instantOrNull

private const val ShortOutputLimit = 40
private const val OlderLoadThreshold = 5

@Stable
internal class FollowNewest(state: LazyListState) {
    val atNewest by derivedStateOf { state.firstVisibleItemIndex == 0 && state.firstVisibleItemScrollOffset == 0 }
    var following by mutableStateOf(true)
}

@Composable
internal fun rememberFollowNewest(state: LazyListState, newest: Any?): FollowNewest {
    val follow = remember(state) { FollowNewest(state) }

    LaunchedEffect(state) {
        snapshotFlow { state.isScrollInProgress }.collect { scrolling ->
            if (!scrolling) {
                follow.following = follow.atNewest
            }
        }
    }

    LaunchedEffect(state) {
        var before: LazyListItemInfo? = null

        snapshotFlow { state.layoutInfo.visibleItemsInfo.firstOrNull { it.index == state.firstVisibleItemIndex } }.collect { item ->
            val grown = if (item != null && item.key == before?.key) item.size - (before?.size ?: item.size) else 0

            before = item

            if (grown != 0 && !follow.following) {
                state.dispatchRawDelta(grown.toFloat())
            }
        }
    }

    LaunchedEffect(newest) {
        if (follow.following && !state.isScrollInProgress) {
            state.requestScrollToItem(0)
        }
    }

    return follow
}

@Composable
internal fun ScrollToNewestButton(description: String, modifier: Modifier = Modifier, end: Dp = Tokens.Space.S4, onClick: () -> Unit) {
    Box(modifier.padding(end = end, bottom = Tokens.Space.S3)) {
        MyButton(onClick = onClick, icon = MyIcon.ScrollToBottom, description = description, variant = ButtonVariant.Outline)
    }
}

@Composable
fun ThreadView(
    items: List<ThreadItem>,
    onAnswer: (requestId: String, optionId: String) -> Unit,
    onStopWorkflow: () -> Unit,
    modifier: Modifier = Modifier,
    onSuggest: (String) -> Unit = {},
    onRetry: (() -> Unit)? = null,
    onSignIn: (() -> Unit)? = null,
    signInFor: String? = null,
    onDismissFailure: (() -> Unit)? = null,
    limitActions: LimitActions? = null,
    agent: String = "",
    runsOnModel: Boolean,
    dismissedPins: Set<String> = emptySet(),
    onUnpin: (String) -> Unit = {},
    hasOlder: Boolean = false,
    loadingOlder: Boolean = false,
    onLoadOlder: () -> Unit = {},
    waitingForAnswer: Boolean = false,
    working: Boolean = false,
    lastActivityAt: String? = null,
    outbox: OutboxControls? = null,
    trailing: (@Composable () -> Unit)? = null,
    found: FoundInThread? = null,
    onJumped: () -> Unit = {},
) {
    val state = rememberLazyListState()
    val loadOlder by rememberUpdatedState(onLoadOlder)
    val now = rememberNow(30_000L)
    val pinned = remember(items, dismissedPins, now) { pinnedCards(items, dismissedPins, now) }
    val pinnedKeys = remember(pinned) { pinned.map { it.key }.toSet() }
    val scope = rememberCoroutineScope()
    val clipboard = LocalClipboardManager.current
    val follow = rememberFollowNewest(state, items.size to items.lastOrNull())

    LaunchedEffect(state, hasOlder, loadingOlder) {
        if (hasOlder && !loadingOlder) {
            snapshotFlow { state.layoutInfo.totalItemsCount > 0 && (state.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0) >= state.layoutInfo.totalItemsCount - OlderLoadThreshold }.collect { nearOldest ->
                if (nearOldest) {
                    loadOlder()
                }
            }
        }
    }

    val gallery = remember(items) {
        items.flatMap {
            when (it) {
                is ThreadItem.UserMessage -> it.images + markdownImages(parsedMarkdown(it.text)).map(::remoteThreadImage)
                is ThreadItem.AgentMessage -> markdownImages(parsedMarkdown(it.text)).map(::remoteThreadImage)
                is ThreadItem.ToolCall -> it.images
                else -> emptyList()
            }
        }.filter { it.sameAs == null }.distinctBy { it.key }
    }
    val shownImages = remember { mutableStateSetOf<String>() }
    val lastFailure = remember(items) { items.indexOfLast { it is ThreadItem.Failure } }
    val subagents = LocalThreadSubagents.current
    val workflowCards = pinnedWorkflows(LocalConversationWorkflows.current?.workflows?.filter { it.kind == WorkflowKinds.Mycelium }.orEmpty(), dismissedPins, now)


    suspend fun showTopOf(target: Int) {
        state.animateScrollToItem(target)
        val placed = state.layoutInfo.visibleItemsInfo.firstOrNull { it.index == target } ?: return
        state.animateScrollBy(-(state.layoutInfo.viewportEndOffset - placed.offset - placed.size).toFloat())
    }

    val jumpToImage: (String) -> Unit = { key ->
        val target = items.indexOfFirst { it.key == key }

        if (target >= 0) {
            scope.launch { showTopOf(items.lastIndex - target) }
        }
    }

    val jumped by rememberUpdatedState(onJumped)
    val strongKeys = remember(items, found?.selected) { found?.selected?.let { seq -> foundItems(items, seq).map { items[it].key }.toSet() }.orEmpty() }

    LaunchedEffect(found?.jump, items) {
        val seq = found?.jump ?: return@LaunchedEffect
        val target = foundItems(items, seq).firstOrNull() ?: return@LaunchedEffect

        follow.following = false
        showTopOf(items.lastIndex - target)
        jumped()
    }

    BoxWithConstraints(modifier.fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
        val height = maxHeight
        val spare = (maxWidth - readingMeasure()) / 2
        val side = maxOf(Tokens.Space.S4, spare + Tokens.Space.S4)
        val beside = spare >= PinnedRailWidth + Tokens.Space.S8

        Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
            Box(Modifier.weight(1f).fillMaxWidth()) {
                LazyColumn(
                    Modifier.fillMaxSize().scrollbar(state, reverse = true).semantics { contentDescription = "Conversation" },
                    state = state,
                    reverseLayout = true,
                    contentPadding = PaddingValues(
                        start = side,
                        top = Tokens.Space.S8,
                        end = side,
                        bottom = Tokens.Space.S4,
                    ),
                    verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4),
                ) {
                    if (trailing != null) {
                        item(key = "queued") {
                            trailing()
                        }
                    }

                    if (waitingForAnswer) {
                        item(key = "waiting-for-answer") {
                            WaitingForAnswerLine()
                        }
                    }

                    val last = items.lastOrNull()
                    val toolRunning = last is ThreadItem.ToolCall && (last.status == ToolStatus.Pending || last.status == ToolStatus.Running)

                    if (working && !waitingForAnswer && !toolRunning && !(last is ThreadItem.Thought && !last.finished)) {
                        item(key = "thinking") {
                            QuietThinking(lastActivityAt)
                        }
                    }

                    if (workflowCards.isNotEmpty()) {
                        item(key = "mycelium-workflows") {
                            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4)) {
                                for (workflow in workflowCards) {
                                    MyceliumWorkflowCard(workflow, onUnpin = { onUnpin(workflowPinKey(workflow.id)) })
                                }
                            }
                        }
                    }

                    if (subagents != null && threadSubagentsOf(subagents.state.conversations.values, subagents.conversationId, subagents.state.workflows.values).isNotEmpty()) {
                        item(key = "subagents") {
                            SubagentCards(subagents)
                        }
                    }

                    itemsIndexed(items.asReversed(), key = { _, item -> item.key }, contentType = { _, item -> item::class }) { reversedIndex, item ->
                        val index = items.lastIndex - reversedIndex

                        if (item is ThreadItem.TurnEnd) {
                            val asked = items.subList(0, index).indexOfLast { it is ThreadItem.UserMessage }
                            val answer = items.subList(asked + 1, index).filterIsInstance<ThreadItem.AgentMessage>().joinToString("\n\n") { it.text }

                            TurnEnd(
                                item = item,
                                suggestions = if (index == items.lastIndex && item.stopReason == "end_turn") suggestedReplies(answer) else emptyList(),
                                onSuggest = onSuggest,
                                onCopy = if (answer.isEmpty()) null else ({ clipboard.setText(AnnotatedString(answer)) }),
                                onScrollToMessage = if (asked < 0) null else ({ scope.launch { showTopOf(items.lastIndex - asked) } }),
                                onScrollToTop = if (asked + 1 >= index) null else ({ scope.launch { showTopOf(items.lastIndex - (asked + 1)) } }),
                            )
                        } else {
                            CompositionLocalProvider(LocalImageJump provides jumpToImage, LocalImageGallery provides gallery, LocalShownImages provides shownImages, LocalPinnedKeys provides pinnedKeys, LocalFoundText provides found?.let { FoundText(it.query, item.key in strongKeys) }) {
                                ThreadRow(item, onAnswer, onStopWorkflow, if (index == lastFailure) onRetry else null, if (index == lastFailure) onSignIn else null, signInFor, if (index == lastFailure) onDismissFailure else null, if (index == lastFailure) limitActions else null, agent, runsOnModel, working && index == items.lastIndex, outbox)
                            }
                        }
                    }

                    if (loadingOlder) {
                        item(key = "loading-older") {
                            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                                Label("Loading earlier messages", style = Tokens.Type.Meta, color = MyTheme.colors.textMuted)
                            }
                        }
                    }
                }

                if (!follow.atNewest) {
                    ScrollToNewestButton("Scroll to the newest message", Modifier.align(Alignment.BottomEnd), end = if (pinned.isNotEmpty() && beside) PinnedRailWidth + Tokens.Space.S8 else Tokens.Space.S4) {
                        follow.following = true
                        scope.launch { state.animateScrollToItem(0) }
                    }
                }
            }

            if (pinned.isNotEmpty() && !beside) {
                PinnedStack(pinned, onStopWorkflow, onUnpin, Modifier.widthIn(max = readingMeasure()).fillMaxWidth().heightIn(max = height / 3))
            }
        }

        if (pinned.isNotEmpty() && beside) {
            PinnedRail(pinned, onStopWorkflow, onUnpin, Modifier.align(Alignment.TopEnd))
        }
    }
}

@Composable
private fun ThreadRow(item: ThreadItem, onAnswer: (String, String) -> Unit, onStopWorkflow: () -> Unit, onRetry: (() -> Unit)?, onSignIn: (() -> Unit)?, signInFor: String?, onDismissFailure: (() -> Unit)?, limitActions: LimitActions?, agent: String, runsOnModel: Boolean, thinkingLive: Boolean, outbox: OutboxControls?) {
    when (item) {
        is ThreadItem.UserMessage -> UserMessage(item.text, item.files, item.images, item.goalSentAt, item.goalNudge, item.goalWhy, item.spoken, item.spokenAt, agent, item.delivery, outbox, item.waiting)
        is ThreadItem.GoalReport -> GoalReportBlock(item, agent)
        is ThreadItem.AgentMessage -> AgentMessage(item.text)
        is ThreadItem.Thought -> if (item.finished || !thinkingLive) ThoughtSummary(item) else ThinkingBlock(item.text, item.startedAt)
        is ThreadItem.ToolCall -> Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            if (toolLabel(item.kind, item.title) != "workflow" || item.status == ToolStatus.Failed) {
                ToolCall(item, chat = runsOnModel)
            }

            for (image in item.images) {
                ThreadImageView(image, myceliumTool(item.title)?.label ?: item.title)
            }
        }
        is ThreadItem.Plan -> PlanCard(item)
        is ThreadItem.Permission -> ToolApprovalCard(item, onAnswer)
        is ThreadItem.ResponseEdit -> ResponseEditorCard(item)
        is ThreadItem.TurnEnd -> Unit
        is ThreadItem.Failure -> if (item.limit != null) {
            UsageLimitCard(item.limit, agent, limitActions, item.message.removePrefix("Internal error: "))
        } else if (item.signInRequired && onSignIn != null && onDismissFailure != null) {
            ErrorBanner(item.message, onDismiss = onDismissFailure, detail = signInFor, actions = { MyButton(onSignIn, text = "Sign in", size = ButtonSize.Sm, variant = ButtonVariant.Outline, description = "Sign in ${agentName(agent)} again") })
        } else if (onRetry != null && onDismissFailure != null) {
            ErrorBanner(item.message, onDismiss = onDismissFailure, actions = { MyButton(onRetry, text = "Retry", size = ButtonSize.Sm, variant = ButtonVariant.Outline, description = "Retry this conversation") })
        } else {
            StatusMark(item.message, Tone.Failed, MyIcon.Failed, Modifier.semantics { contentDescription = "Error: ${item.message}" })
        }
        is ThreadItem.Workflow -> if (workflowPinKey(item.progress.runId) in LocalPinnedKeys.current) PinnedReference("Workflow") else WorkflowCard(item.progress, onStopWorkflow)
        is ThreadItem.ModelChanged -> ModelChangedDivider("Switched to ${item.provider} · ${item.model}")
        is ThreadItem.HandedOver -> HandedOverMarker(item)
        is ThreadItem.LeftBehind -> LeftBehindCard(item)
        is ThreadItem.Notice -> Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) { contentDescription = "Notice: ${item.text}" }, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.Top) {
            Icon(MyIcon.Alert, MyTheme.colors.statusAttention, Tokens.Size.IconSm)
            Label(item.text, style = Tokens.Type.Meta, color = MyTheme.colors.textMuted)
        }
        is ThreadItem.Continued -> if (item.why != null) SwitchLine(item.text, item.why) else ModelChangedDivider(item.text)
        is ThreadItem.TeachMode -> ModelChangedDivider(if (item.on) "Teach me on" else "Teach me off")
        is ThreadItem.EnvironmentLine -> {
            val platform = LocalPlatform.current
            val time = item.at?.let { at -> clockTime(at) { millis -> platform?.localDateTime(millis) } }.orEmpty()

            SwitchLine(item.text, if (time.isEmpty()) item.why else "$time · ${item.why}", environmentLineIcon(item.event))
        }
        is ThreadItem.Note -> Label(item.text, style = Tokens.Type.Meta, color = MyTheme.colors.textMuted)
        is ThreadItem.BroughtIn -> LocalBroughtIn.current?.let { BroughtInConversation(it, item.conversationId, item.title) }
    }
}

@Composable
private fun ModelChangedDivider(text: String) {
    val colors = MyTheme.colors

    Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
        Hairline(Modifier.weight(1f))
        Label(text, style = Tokens.Type.Meta, color = colors.textMuted)
        Hairline(Modifier.weight(1f))
    }
}

private fun environmentLineIcon(event: String): MyIcon = when (event) {
    "took_over" -> MyIcon.Person
    "handed_back" -> MyIcon.Agent
    "stopped" -> MyIcon.Stop
    else -> MyIcon.Desktop
}

@Composable
private fun SwitchLine(text: String, why: String, icon: MyIcon = MyIcon.Refresh) {
    val colors = MyTheme.colors

    Column(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            Hairline(Modifier.weight(1f))
            Icon(icon, colors.textMuted, Tokens.Size.IconSm)
            Label(text, style = Tokens.Type.Meta, color = colors.textMuted)
            Hairline(Modifier.weight(1f))
        }

        Label(why, style = Tokens.Type.Meta, color = colors.textMuted)
    }
}

@Composable
internal fun MessageBubble(color: Color = MyTheme.colors.bgPanel, spacing: Dp = 0.dp, fill: Boolean = true, content: @Composable ColumnScope.() -> Unit) {
    Annotatable {
        Column(
            (if (fill) Modifier.fillMaxWidth() else Modifier)
                .testTag("message-bubble")
                .background(color, BlockShape)
                .padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2),
            verticalArrangement = Arrangement.spacedBy(spacing),
            content = content,
        )
    }
}

@Composable
internal fun UserMessage(text: String, files: List<Attachment>, images: List<ThreadImage>, goalSentAt: String?, goalNudge: Int?, goalWhy: String?, spoken: Boolean, spokenAt: String?, agent: String, delivery: Delivery? = null, outbox: OutboxControls? = null, waiting: Boolean = false, fill: Boolean = true) {
    val colors = MyTheme.colors
    val platform = LocalPlatform.current

    MessageBubble(if (delivery?.failure != null) colors.bgFailed else colors.bgPanel, if (delivery != null) Tokens.Space.S1_5 else 0.dp, fill) {
        Column(Modifier.alpha(if (delivery != null || waiting) OutgoingAlpha else 1f)) {
            if (goalSentAt != null) {
                val sentAt = clockTime(goalSentAt) { millis -> platform?.localDateTime(millis) }
                val sender = if (goalNudge == null) "Goal" else "Nudge $goalNudge"

                Label("$sender from Mycelium to ${agentName(agent)} at $sentAt", style = Tokens.Type.Meta, color = colors.textMuted)
            }

            if (spoken) {
                Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                    Icon(MyIcon.Microphone, colors.textMuted, Tokens.Size.IconSm)
                    Label(if (spokenAt != null) "Spoken at ${clockTime(spokenAt) { millis -> platform?.localDateTime(millis) }}" else "Spoken", style = Tokens.Type.Meta, color = colors.textMuted)
                }
            }

            for (segment in remember(text) { parsePasted(text) }) {
                when (segment) {
                    is PastedSegment.Plain -> if (segment.text.isNotBlank()) {
                        MarkdownBlocks(parsedMarkdown(segment.text.trim('\n')), fill = fill)
                    }
                    is PastedSegment.Pasted -> PastedMessageBlock(segment)
                }
            }

            val inline = remember(text) { inlineAttachmentShas(text) }
            val trailingFiles = files.filterNot { it.sha256 in inline }
            val trailingImages = images.filterNot { it.sha256 in inline }

            if (trailingFiles.isNotEmpty() || trailingImages.isNotEmpty()) {
                MessageAttachments(trailingFiles, trailingImages)
            }

            if (goalSentAt != null && !goalWhy.isNullOrBlank()) {
                Label("Why now: $goalWhy", style = Tokens.Type.Meta, color = colors.textMuted)
            }
        }

        delivery?.let { DeliveryLine(it, outbox) }
    }
}

class OutboxControls(val retry: (String) -> Unit, val discard: (String) -> Unit)

private const val OutgoingAlpha = 0.55f

@Composable
internal fun DeliveryLine(delivery: Delivery, outbox: OutboxControls?) {
    val colors = MyTheme.colors
    val failure = delivery.failure

    if (failure == null) {
        Label("Sending", Modifier.semantics { liveRegion = LiveRegionMode.Polite }, Tokens.Type.Meta, color = colors.textMuted)

        return
    }

    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
        Label("Not sent. $failure", Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite }, Tokens.Type.Meta, color = colors.statusFailed)

        if (outbox != null) {
            MyButton({ outbox.retry(delivery.clientId) }, text = "Retry", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
            MyButton({ outbox.discard(delivery.clientId) }, text = "Delete", muted = true, size = ButtonSize.Sm)
        }
    }
}

@Composable
private fun GoalReportBlock(report: ThreadItem.GoalReport, agent: String) {
    val colors = MyTheme.colors
    val platform = LocalPlatform.current
    val at = clockTime(report.at) { millis -> platform?.localDateTime(millis) }

    if (report.outcome == "stopped") {
        Label("You stopped the turn at $at. Mycelium did not nudge.", style = Tokens.Type.Meta, color = colors.textMuted)

        return
    }

    val done = report.outcome == "done"

    Column(
        Modifier
            .fillMaxWidth()
            .background(colors.bgPanel, BlockShape)
            .padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2)
            .semantics(mergeDescendants = true) {},
        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
    ) {
        Label(if (done) "Reported the goal done" else "Reported the goal blocked", Modifier.semantics { heading() }, Tokens.Type.Title)
        StatusMark(if (done) "Goal met" else "Needs you", if (done) Tone.Working else Tone.Attention, if (done) MyIcon.Check else MyIcon.Alert)
        Label(report.reason, style = Tokens.Type.Prose)
        Label("${agentName(agent)} at $at", style = Tokens.Type.Meta, color = colors.textMuted)
    }
}

@Composable
private fun PastedMessageBlock(pasted: PastedSegment.Pasted) {
    var expanded by remember { mutableStateOf(false) }

    Column(Modifier.padding(vertical = Tokens.Space.S1), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        Box(Modifier.background(MyTheme.colors.bgPanel, ControlShape)) {
            PastedBadge(pasted.lines, expanded, onClick = { expanded = !expanded })
        }

        if (expanded) {
            Label(pasted.text, style = Tokens.Type.Code)
        }
    }
}

@Composable
private fun QuietThinking(lastActivityAt: String?) {
    val since = lastActivityAt?.let(::instantOrNull)
    val now = tickingNow()

    if (since == null || now - since >= StreamQuiet) {
        ThinkingBlock(null, lastActivityAt)
    }
}

@Composable
private fun ThinkingBlock(text: String?, startedAt: String?) {
    val colors = MyTheme.colors
    val started = remember(startedAt) { startedAt?.let(::instantOrNull) ?: Clock.System.now() }
    val seconds = (tickingNow() - started).inWholeSeconds.coerceAtLeast(0)

    Box(Modifier.fillMaxWidth().leadingBar(colors.borderControl).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite; contentDescription = "Thinking, ${elapsedText(seconds)}" }) {
        Column(Modifier.padding(start = Tokens.Size.FocusRing + Tokens.Space.S3), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5)) {
            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                ThinkingDots()
                Label("Thinking", style = Tokens.Type.UiStrong)
                Label(elapsedText(seconds), style = Tokens.Type.Meta, color = colors.textMuted)
            }

            if (!text.isNullOrBlank()) {
                BasicText(inlineText(text.trim(), colors.textMuted), style = Tokens.Type.Prose.themed())
            }
        }
    }
}

@Composable
private fun ThoughtSummary(item: ThreadItem.Thought) {
    val colors = MyTheme.colors
    var expanded by remember(item.key) { mutableStateOf(false) }
    val seconds = thoughtSeconds(item)
    val title = if (seconds == null) "Thought" else "Thought for ${elapsedText(seconds)}"

    Box(Modifier.fillMaxWidth().leadingBar(colors.borderControl)) {
        Column(Modifier.padding(start = Tokens.Size.FocusRing + Tokens.Space.S3), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5)) {
            MyButton(
                { expanded = !expanded },
                text = title,
                trailingIcon = if (expanded) MyIcon.ChevronDown else MyIcon.ChevronRight,
                description = if (expanded) "Hide the agent's thinking" else "Show the agent's thinking",
                size = ButtonSize.Sm,
                muted = true,
            )

            if (expanded) {
                BasicText(inlineText(item.text.trim(), colors.textMuted), style = Tokens.Type.Prose.themed())
            }
        }
    }
}

@Composable
private fun ThinkingDots() {
    val colors = MyTheme.colors
    val phase = if (LocalReducedMotion.current) {
        0f
    } else {
        val moving by rememberInfiniteTransition().animateFloat(0f, 3f, infiniteRepeatable(tween(DotsMillis, easing = LinearEasing), RepeatMode.Restart))

        moving
    }

    Row(Modifier.clearAndSetSemantics {}, horizontalArrangement = Arrangement.spacedBy(3.dp), verticalAlignment = Alignment.CenterVertically) {
        for (dot in 0..2) {
            val lit = ((dot - phase) % 3f + 3f) % 3f
            val opacity = if (LocalReducedMotion.current) 1f - dot * 0.35f else 1f - lit * 0.35f

            Box(Modifier.size(5.dp).alpha(opacity).background(colors.textMuted, CircleShape))
        }
    }
}

@Composable
private fun tickingNow(): Instant {
    var now by remember { mutableStateOf(Clock.System.now()) }

    LaunchedEffect(Unit) {
        while (true) {
            delay(TickMillis)
            now = Clock.System.now()
        }
    }

    return now
}

private fun thoughtSeconds(item: ThreadItem.Thought): Long? {
    val started = item.startedAt?.let(::instantOrNull) ?: return null
    val last = item.lastAt?.let(::instantOrNull) ?: return null

    return (last - started).inWholeSeconds.coerceAtLeast(1)
}

private fun elapsedText(seconds: Long): String = if (seconds < 60) "${seconds}s" else "${seconds / 60}m ${seconds % 60}s"

private val StreamQuiet = 2.seconds
private const val TickMillis = 1_000L
private const val DotsMillis = 1_200

@Composable
private fun AgentMessage(text: String) {
    Annotatable {
        MarkdownBlocks(parsedMarkdown(text))
    }
}

internal fun Modifier.leadingBar(color: Color, width: Dp = Tokens.Size.FocusRing): Modifier = drawBehind {
    drawRect(color, size = Size(width.toPx(), size.height))
}

@Composable
internal fun MarkdownBlocks(blocks: List<MarkdownBlock>, textStyle: TextStyle = Tokens.Type.Prose, blockSpacing: Dp = Tokens.Space.S3, fill: Boolean = true, color: Color = MyTheme.colors.text) {
    val colors = MyTheme.colors
    val clipboard = LocalClipboardManager.current

    Column(if (fill) Modifier.fillMaxWidth() else Modifier, verticalArrangement = Arrangement.spacedBy(blockSpacing)) {
        for (block in blocks) {
            when (block) {
                is MarkdownBlock.Paragraph -> Prose(block.text, textStyle, color)
                is MarkdownBlock.Heading -> MarkdownText(
                    block.text,
                    Modifier.semantics { heading() },
                    style = when {
                        block.level <= 2 -> Tokens.Type.Display
                        block.level <= 4 -> Tokens.Type.Title
                        else -> Tokens.Type.UiStrong
                    },
                    color = color,
                )
                is MarkdownBlock.Code -> {
                    val generated = remember(block.text) { if (block.language == GeneratedUiLanguage) parseUiBlock(block.text) else null }

                    if (generated != null) {
                        if ((generated.sticky || generated.id != null) && generated.pinKey in LocalPinnedKeys.current) {
                            PinnedReference(generated.label)
                        } else {
                            GeneratedUiPanel(generated.node)
                        }
                    } else {
                        Column(Modifier.fillMaxWidth().background(colors.bgPanel, BlockShape)) {
                            Row(
                                Modifier.fillMaxWidth().padding(start = Tokens.Space.S3, end = Tokens.Space.S1),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Label(block.language, style = Tokens.Type.Meta, color = colors.textMuted)
                                MyButton(
                                    { clipboard.setText(AnnotatedString(block.text)) },
                                    icon = MyIcon.Copy,
                                    description = if (block.language.isBlank()) "Copy code" else "Copy ${block.language} code",
                                    size = ButtonSize.Sm,
                                    muted = true,
                                )
                            }

                            Box(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(start = Tokens.Space.S3, end = Tokens.Space.S3, bottom = Tokens.Space.S2)) {
                                BasicText(highlighted(block.language, block.text), style = Tokens.Type.Code.themed())
                            }
                        }

                        if (block.language == GeneratedUiLanguage) {
                            Label("This block could not be shown as an interface.", style = Tokens.Type.Meta, color = colors.textMuted)
                        }
                    }
                }
                is MarkdownBlock.Bullets -> ListBlock(block.items, textStyle, blockSpacing, color, null)
                is MarkdownBlock.Numbered -> ListBlock(block.items, textStyle, blockSpacing, color) { index -> "${block.start + index}." }
                is MarkdownBlock.Quote -> Box(Modifier.fillMaxWidth().leadingBar(colors.border).padding(start = Tokens.Size.FocusRing + Tokens.Space.S3)) {
                    MarkdownBlocks(block.blocks, textStyle, blockSpacing, color = color)
                }
                is MarkdownBlock.Callout -> {
                    val tone = calloutTone(block.kind)

                    Box(Modifier.fillMaxWidth().background(colors.bgPanel, BlockShape).leadingBar(tone.color).padding(start = Tokens.Size.FocusRing)) {
                        Column(Modifier.fillMaxWidth().padding(Tokens.Space.S3), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                                Icon(tone.icon, tone.color)
                                Label(block.kind.label, style = Tokens.Type.UiStrong, color = tone.color)
                            }

                            MarkdownBlocks(block.blocks, textStyle, blockSpacing, color = color)
                        }
                    }
                }
                is MarkdownBlock.Footnotes -> Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                    Hairline()

                    for (note in block.items) {
                        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                            Label(note.label, style = Tokens.Type.Meta, color = colors.textMuted)
                            BasicText(inlineText(note.text, colors.textMuted), style = Tokens.Type.Meta.themed())
                        }
                    }
                }
                is MarkdownBlock.Images -> ImagesBlock(block.images)
                is MarkdownBlock.Files -> FilesBlock(block.files)
                MarkdownBlock.Rule -> Hairline()
                is MarkdownBlock.Table -> TableBlock(block, textStyle)
            }
        }
    }
}

private data class CalloutTone(val color: Color, val icon: MyIcon)

@Composable
private fun calloutTone(kind: CalloutKind): CalloutTone {
    val colors = MyTheme.colors

    return when (kind) {
        CalloutKind.Note -> CalloutTone(colors.statusWorking, MyIcon.Info)
        CalloutKind.Tip -> CalloutTone(colors.diffAdd, MyIcon.Lightbulb)
        CalloutKind.Important -> CalloutTone(colors.accent, MyIcon.Alert)
        CalloutKind.Warning -> CalloutTone(colors.statusAttention, MyIcon.TriangleAlert)
        CalloutKind.Caution -> CalloutTone(colors.statusFailed, MyIcon.Failed)
    }
}
private const val HighlightedCodeLimit = 256

private val highlightedCode = LinkedHashMap<Pair<String, String>, List<Token>>()

private fun highlightedTokens(language: String, code: String): List<Token> {
    val key = language to code
    val tokens = highlightedCode.remove(key) ?: highlight(language, code)
    highlightedCode[key] = tokens

    if (highlightedCode.size > HighlightedCodeLimit) {
        highlightedCode.remove(highlightedCode.keys.first())
    }

    return tokens
}


@Composable
internal fun highlighted(language: String, code: String): AnnotatedString {
    val colors = MyTheme.colors

    return remember(language, code, colors) {
        buildAnnotatedString {
            withStyle(SpanStyle(color = colors.text)) {
                for (token in highlightedTokens(language, code)) {
                    val color = when (token.kind) {
                        TokenKind.Plain -> colors.text
                        TokenKind.Keyword -> colors.statusWorking
                        TokenKind.Text, TokenKind.Added -> colors.diffAdd
                        TokenKind.Comment -> colors.textMuted
                        TokenKind.Number -> colors.statusAttention
                        TokenKind.Removed -> colors.diffDel
                    }

                    withStyle(SpanStyle(color = color)) { append(token.text) }
                }
            }
        }
    }
}

@Composable
internal fun inlineText(text: String, color: Color, feedBadges: Boolean = false): AnnotatedString {
    val colors = MyTheme.colors
    val platform = LocalPlatform.current

    val mono = LocalFonts.current.mono

    val openPath = LocalPathOpener.current

    val found = LocalFoundText.current
    val marked = remember(text, color, colors.accent, colors.bgSelected, mono, platform, openPath, feedBadges) { inlineMarkup(text, color, colors.accent, mono, platform?.let { { url -> it.openUrl(url) } }, PathBadges(colors.bgSelected, openPath), feedBadges) }

    return remember(marked, found, colors.statusAttention) { found?.let { marked.markFound(it.query, foundStyle(colors.statusAttention, it.strong)) } ?: marked }
}

@Composable
internal fun MarkdownText(
    text: String,
    modifier: Modifier = Modifier,
    style: TextStyle = Tokens.Type.Ui,
    color: Color = MyTheme.colors.text,
    maxLines: Int = Int.MAX_VALUE,
    overflow: TextOverflow = if (maxLines == 1) TextOverflow.Ellipsis else TextOverflow.Clip,
) {
    val feedProjects = LocalFeedProjects.current

    if (feedProjects == null) {
        BasicText(inlineText(text, color), modifier, style.themed(), maxLines = maxLines, overflow = overflow)
        return
    }

    BasicText(inlineText(text, color, feedBadges = true), modifier, style.themed(), maxLines = maxLines, overflow = overflow, inlineContent = feedBadgeContent(text, feedProjects))
}

@Composable
private fun Prose(text: String, style: TextStyle, color: Color) {
    MarkdownText(text, style = style, color = color)
}

@Composable
internal fun TableBlock(table: MarkdownBlock.Table, textStyle: TextStyle = Tokens.Type.Prose) {
    val colors = MyTheme.colors
    val header = table.header.map { inlineText(it, colors.text) }
    val body = table.rows.map { row -> row.map { inlineText(it, colors.text) } }

    val columns = table.header.indices.map { column ->
        val align = table.aligns.getOrElse(column) { ColumnAlign.Start }

        Col("", if (align == ColumnAlign.End) 56.dp else 80.dp, weight = if (align == ColumnAlign.End) 0f else 1f, align = align, overflow = Overflow.Wrap, numeric = align == ColumnAlign.End)
    }

    Table(
        columns,
        body.size,
        { row, column -> TableCell.Rich(body[row][column], textStyle) },
        fill = false,
        lazy = false,
        centred = true,
        headerCell = { column -> TableCell.Rich(header[column], Tokens.Type.UiStrong) },
    )
}

@Composable
private fun ListBlock(items: List<MarkdownListItem>, textStyle: TextStyle, blockSpacing: Dp, color: Color, numbering: ((Int) -> String)?) {
    val colors = MyTheme.colors

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        items.forEachIndexed { index, item ->
            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                Box(Modifier.widthIn(min = Tokens.Space.S4).height(textStyle.lineHeight.value.dp), contentAlignment = Alignment.Center) {
                    val checked = item.checked

                    when {
                        checked != null -> Box(
                            Modifier
                                .size(Tokens.Size.IconMd)
                                .semantics { contentDescription = if (checked) "Done" else "Not done" }
                                .background(if (checked) colors.accent else Color.Transparent, BlockShape)
                                .controlEdge(Tokens.Size.Hairline, if (checked) colors.accent else colors.textMuted, BlockShape),
                            contentAlignment = Alignment.Center,
                        ) {
                            if (checked) {
                                Icon(MyIcon.Check, colors.onAccent, Tokens.Size.IconSm)
                            }
                        }
                        numbering != null -> Label(numbering(index), style = textStyle, color = colors.textMuted)
                        else -> Dot(colors.textMuted)
                    }
                }

                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                    if (item.text.isNotEmpty()) {
                        Prose(item.text, textStyle, color)
                    }

                    if (item.children.isNotEmpty()) {
                        MarkdownBlocks(item.children, textStyle, blockSpacing, color = color)
                    }
                }
            }
        }
    }
}

internal val InlineLink = Regex("\\[([^\\]]+)]\\(([^)\\s]+)(?:\\s+\"[^\"]*\")?\\)")
internal val InlineImage = Regex("!\\[([^\\]]*)]\\(([^)\\s]+)(?:\\s+\"[^\"]*\")?\\)")
private val FootnoteReference = Regex("\\[\\^([^\\]\\s]+)]")
internal val BareUrl = Regex("<(https?://[^>\\s]+)>|https?://[^\\s<>]+")
internal const val UrlTrailing = ".,;:!?)]}'\""
internal val InlineMarkers = listOf("***", "**", "__", "~~", "`", "*", "_", "~", "^")

class PathBadges(val background: Color, val open: ((String) -> Unit)?)

val LocalPathOpener = staticCompositionLocalOf<((String) -> Unit)?> { null }

fun inlineMarkup(text: String, color: Color, codeColor: Color, codeFont: FontFamily? = Tokens.Type.Code.fontFamily, open: ((String) -> Unit)? = null, badges: PathBadges? = null, feedBadges: Boolean = false): AnnotatedString =
    buildAnnotatedString {
        withStyle(SpanStyle(color = color)) {
            appendInline(text, codeColor, codeFont, open, badges, feedBadges)
        }
    }

private fun AnnotatedString.Builder.appendLink(url: String, codeColor: Color, open: ((String) -> Unit)?, label: AnnotatedString.Builder.() -> Unit) {
    val styles = TextLinkStyles(SpanStyle(color = codeColor, textDecoration = TextDecoration.Underline))
    val annotation = if (open == null) LinkAnnotation.Url(url, styles) else LinkAnnotation.Clickable(url, styles) { open(url) }

    withLink(annotation) { label() }
}

private fun AnnotatedString.Builder.appendInline(text: String, codeColor: Color, codeFont: FontFamily?, open: ((String) -> Unit)?, badges: PathBadges? = null, feedBadges: Boolean = false) {
    var index = 0

    while (index < text.length) {
        val previous = if (index == 0) ' ' else text[index - 1]
        val image = InlineImage.matchAt(text, index)
        val link = InlineLink.matchAt(text, index)
        val note = FootnoteReference.matchAt(text, index)
        val bare = if (previous.isLetterOrDigit()) null else BareUrl.matchAt(text, index)

        if (text[index] == '\\' && index + 1 < text.length && !text[index + 1].isLetterOrDigit()) {
            append(text[index + 1])
            index += 2
            continue
        }

        val feedBadge = if (feedBadges) parseFeedBadge(text, index) else null

        if (feedBadge != null) {
            appendInlineContent(feedBadge.token, feedBadge.label)
            index += feedBadge.token.length
            continue
        }

        if (note != null) {
            withStyle(SpanStyle(baselineShift = BaselineShift.Superscript, fontSize = 0.75.em, color = codeColor)) { append(note.groupValues[1]) }
            index += note.value.length
            continue
        }

        if (image != null) {
            val url = image.groupValues[2]

            if (image.groupValues[1].isNotBlank()) {
                append(image.groupValues[1] + " ")
            }

            appendLink(url, codeColor, open) { append(url) }
            index += image.value.length
            continue
        }

        if (link != null) {
            appendLink(link.groupValues[2], codeColor, open) { appendInline(link.groupValues[1], codeColor, codeFont, null) }
            index += link.value.length
            continue
        }

        if (bare != null) {
            val wrapped = bare.groupValues[1].isNotEmpty()
            val url = if (wrapped) bare.groupValues[1] else bare.value.trimEnd { it in UrlTrailing }

            appendLink(url, codeColor, open) { append(url) }
            index += if (wrapped) bare.value.length else url.length
            continue
        }

        val marker = InlineMarkers.firstOrNull { text.startsWith(it, index) }
        val close = if (marker == null) -1 else closingMarker(text, marker, index, previous)

        if (marker == null || close < 0) {
            append(text[index])
            index++
            continue
        }

        val inner = text.substring(index + marker.length, close)

        when (marker) {
            "`" -> if (badges != null && isFilePath(inner)) {
                val style = SpanStyle(color = codeColor, fontFamily = codeFont, fontSize = Tokens.Type.Code.fontSize, background = badges.background)
                val openPath = badges.open

                if (openPath == null) {
                    withStyle(style) { append("$BadgeGap$inner$BadgeGap") }
                } else {
                    withLink(LinkAnnotation.Clickable(inner, TextLinkStyles(style)) { openPath(inner) }) { append("$BadgeGap$inner$BadgeGap") }
                }
            } else {
                withStyle(SpanStyle(color = codeColor, fontFamily = codeFont, fontSize = Tokens.Type.Code.fontSize)) { append(inner) }
            }
            "~~" -> withStyle(SpanStyle(textDecoration = TextDecoration.LineThrough)) { appendInline(inner, codeColor, codeFont, open, feedBadges = feedBadges) }
            "^" -> withStyle(SpanStyle(baselineShift = BaselineShift.Superscript, fontSize = 0.75.em)) { appendInline(inner, codeColor, codeFont, open, feedBadges = feedBadges) }
            "~" -> withStyle(SpanStyle(baselineShift = BaselineShift.Subscript, fontSize = 0.75.em)) { appendInline(inner, codeColor, codeFont, open, feedBadges = feedBadges) }
            "*", "_" -> withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { appendInline(inner, codeColor, codeFont, open, feedBadges = feedBadges) }
            "***" -> withStyle(SpanStyle(fontWeight = FontWeight.SemiBold, fontStyle = FontStyle.Italic)) { appendInline(inner, codeColor, codeFont, open, feedBadges = feedBadges) }
            else -> withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) { appendInline(inner, codeColor, codeFont, open, feedBadges = feedBadges) }
        }

        index = close + marker.length
    }
}

internal fun closingMarker(text: String, marker: String, index: Int, previous: Char): Int {
    val opens = index + marker.length

    if (marker == "`") {
        return text.indexOf(marker, opens)
    }

    if (opens >= text.length || (marker == "^" || marker == "~") && text.indexOf(marker, opens).let { it < 0 || text.substring(opens, it).any { char -> char.isWhitespace() } }) {
        return -1
    }

    if (opens >= text.length || text[opens].isWhitespace() || (marker.startsWith("_") && previous.isLetterOrDigit())) {
        return -1
    }

    var close = text.indexOf(marker, opens)

    while (close >= 0) {
        val after = text.getOrElse(close + marker.length) { ' ' }
        val single = marker.length == 1
        val clean = !text[close - 1].isWhitespace() && !(single && after == marker[0]) && !(marker.startsWith("_") && after.isLetterOrDigit())

        if (clean && close > opens) {
            return close
        }

        close = text.indexOf(marker, close + (if (single && after == marker[0]) 2 else 1))
    }

    return -1
}

fun toolLabel(kind: String, title: String): String = when (kind) {
    "execute" -> "bash"
    "read", "edit", "search", "fetch", "delete", "move", "think" -> kind
    else -> myceliumTool(title)?.label ?: title.substringBefore(' ').lowercase()
}

@Composable
private fun ToolCall(call: ThreadItem.ToolCall, chat: Boolean) {
    val colors = MyTheme.colors
    val diff = call.diff

    if (diff != null && call.kind == "edit") {
        DiffCard(diff, call.status)
        return
    }

    val posted = postedMessage(call)

    if (posted != null) {
        AgentMessage(posted)
        return
    }

    val mycelium = myceliumCall(call)

    if (mycelium != null) {
        MyceliumCard(call, mycelium)
        return
    }

    val browserGoal = browserTaskGoal(call)

    if (browserGoal != null) {
        BrowserTaskCard(call, browserGoal)
        return
    }

    val remote = chatToolName(call.title)

    if (remote != null) {
        ChatToolCard(call, remote)
        return
    }

    if (call.kind == "execute") {
        CommandCard(call)
        return
    }

    if (call.kind == "think") {
        val output = call.output?.trim().orEmpty()
        val decision = output.removePrefix("Status: ").takeIf { it in setOf("Approved", "Rejected", "Denied") }
        var expanded by remember(call.key) { mutableStateOf(false) }

        Card(Modifier.semantics { contentDescription = call.title }) {
            CardHead {
                Icon(MyIcon.Review, colors.textMuted, Tokens.Size.IconSm)
                Label(call.title, Modifier.weight(1f), Tokens.Type.UiStrong)

                when {
                    call.status == ToolStatus.Running -> RunningMark()
                    call.status == ToolStatus.Failed -> StatusMark("Failed", Tone.Failed, MyIcon.Failed)
                    decision != null -> StatusMark(decision, Tone.Muted, if (decision == "Approved") MyIcon.Check else MyIcon.Close)
                }

                if (output.isNotBlank() && decision == null) {
                    MyButton({ expanded = !expanded }, icon = if (expanded) MyIcon.ChevronDown else MyIcon.ChevronRight, description = if (expanded) "Hide ${call.title}" else "Show ${call.title}", size = ButtonSize.Sm, muted = true)
                }
            }

            if (expanded && output.isNotBlank()) {
                Box(Modifier.padding(Tokens.Space.S3)) {
                    MarkdownBlocks(parsedMarkdown(output))
                }
            }
        }

        return
    }

    if (chat) {
        ChatToolCard(call, chatToolName(call.title))
        return
    }

    val toolSearch = toolSearchText(call)

    if (toolSearch != null) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = Tokens.Size.ControlSm),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(if (call.status == ToolStatus.Running) MyIcon.Working else MyIcon.Search, colors.textMuted, Tokens.Size.IconSm)
            Label(toolSearch, Modifier.weight(1f), Tokens.Type.Meta, colors.textMuted, maxLines = 1)

            if (call.status == ToolStatus.Failed) {
                StatusMark("Failed", Tone.Failed, MyIcon.Failed)
            }
        }

        return
    }

    Row(
        Modifier.fillMaxWidth().heightIn(min = Tokens.Size.ControlSm),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Label(toolLabel(call.kind, call.title), style = Tokens.Type.Code, color = colors.text, maxLines = 1)
        Label(call.argument.takeUnless { it == call.title && myceliumTool(it) != null }.orEmpty(), Modifier.weight(1f), Tokens.Type.Code, colors.textMuted, maxLines = 1)

        when (call.status) {
            ToolStatus.Running -> RunningMark()
            ToolStatus.Failed -> StatusMark("Failed", Tone.Failed, MyIcon.Failed)
            else -> {
                val summary = call.output?.lineSequence()?.firstOrNull()?.takeIf { it.isNotBlank() && it.length <= ShortOutputLimit }

                if (summary != null) {
                    Label(summary, style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                }
            }
        }
    }
}

@Composable
private fun DiffStat(diff: FileDiff) {
    val colors = MyTheme.colors

    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        Label("+${diff.added}", style = Tokens.Type.Code, color = colors.diffAdd)
        Label("-${diff.removed}", style = Tokens.Type.Code, color = colors.diffDel)
    }
}

@Composable
internal fun Card(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val colors = MyTheme.colors

    Column(
        modifier
            .fillMaxWidth()
            .background(colors.bgPanel, BlockShape)
    ) {
        content()
    }
}

@Composable
internal fun CardHead(content: @Composable RowScope.() -> Unit) {
    val colors = MyTheme.colors

    Column(Modifier.fillMaxWidth().background(colors.bgPanel)) {
        Row(
            Modifier.fillMaxWidth().height(Tokens.Size.DiffFile).padding(horizontal = Tokens.Space.S2),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            content()
        }
        Hairline()
    }
}

@Composable
private fun CommandCard(call: ThreadItem.ToolCall) {
    val colors = MyTheme.colors
    val output = call.output?.trimEnd().orEmpty()

    Card(Modifier.semantics { contentDescription = "Command ${call.argument}" }) {
        Row(
            Modifier.fillMaxWidth().background(colors.bgPanel).padding(Tokens.Space.S2),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BasicText(highlighted("bash", call.argument), Modifier.weight(1f), style = Tokens.Type.Code.themed())

            when (call.status) {
                ToolStatus.Running -> RunningMark()
                ToolStatus.Failed -> StatusMark("Failed", Tone.Failed, MyIcon.Failed)
                else -> {}
            }
        }

        if (output.isNotEmpty()) {
            Hairline()
            Box(Modifier.fillMaxWidth().heightIn(max = Tokens.Size.CommandOutput).verticalScrollWithBar().padding(Tokens.Space.S2)) {
                Annotatable {
                    Label(output, style = Tokens.Type.CodeSm, color = colors.textMuted)
                }
            }
        }
    }
}

@Composable
internal fun DiffCard(diff: FileDiff, status: ToolStatus) {
    val colors = MyTheme.colors

    Card(Modifier.semantics { contentDescription = "Edit to ${diff.path}, ${diff.added} added, ${diff.removed} removed" }) {
        CardHead {
            Icon(MyIcon.File, colors.textMuted, Tokens.Size.IconSm)
            Label(diff.path, Modifier.weight(1f), Tokens.Type.Code, maxLines = 1)
            DiffStat(diff)
            OpenInIdeButton(diff.path, diff.lines.firstOrNull { it.kind != DiffLine.Kind.Context }?.let { it.newNumber ?: it.oldNumber })

            if (status == ToolStatus.Failed) {
                StatusMark("Failed", Tone.Failed, MyIcon.Failed)
            }
        }

        Annotatable {
            Column(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState())) {
                for (line in diff.lines) {
                    DiffRow(line)
                }
            }
        }
    }
}

@Composable
private fun DiffRow(line: DiffLine) {
    val colors = MyTheme.colors
    val background = when (line.kind) {
        DiffLine.Kind.Added -> colors.diffAddBg
        DiffLine.Kind.Removed -> colors.diffDelBg
        DiffLine.Kind.Context -> Color.Transparent
    }
    val (sign, signColor) = when (line.kind) {
        DiffLine.Kind.Added -> "+" to colors.diffAdd
        DiffLine.Kind.Removed -> "-" to colors.diffDel
        DiffLine.Kind.Context -> "" to colors.textFaint
    }

    Row(Modifier.background(background)) {
        DisableSelection {
            Label(line.oldNumber?.toString() ?: "", Modifier.width(Tokens.Size.DiffNumber).padding(end = Tokens.Space.S2), Tokens.Type.CodeSm.copy(textAlign = TextAlign.End), colors.textFaint)
            Label(line.newNumber?.toString() ?: "", Modifier.width(Tokens.Size.DiffNumber).padding(end = Tokens.Space.S2), Tokens.Type.CodeSm.copy(textAlign = TextAlign.End), colors.textFaint)
            Label(sign, Modifier.width(Tokens.Size.DiffSign), Tokens.Type.Code, signColor)
        }

        Label(line.text, style = Tokens.Type.Code)
    }
}

@Composable
private fun PlanCard(plan: ThreadItem.Plan) {
    val colors = MyTheme.colors

    Card {
        CardHead { Label("Plan", style = Tokens.Type.UiStrong) }

        Column(Modifier.padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            for (entry in plan.entries) {
                val (icon, tint, word) = when (entry.status) {
                    PlanStatus.Done -> Triple(MyIcon.Check, colors.textMuted, "Done")
                    PlanStatus.Running -> Triple(MyIcon.Working, colors.statusWorking, "In progress")
                    PlanStatus.Pending -> Triple(MyIcon.Clock, colors.textMuted, "Waiting")
                }

                Row(
                    Modifier.semantics(mergeDescendants = true) { contentDescription = "$word: ${entry.content}" },
                    horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(icon, tint, Tokens.Size.IconSm)
                    Label(entry.content, style = Tokens.Type.Ui, color = if (entry.status == PlanStatus.Done) colors.textMuted else colors.text)
                }
            }
        }
    }
}

@Composable
private fun TurnEnd(item: ThreadItem.TurnEnd, suggestions: List<String>, onSuggest: (String) -> Unit, onCopy: (() -> Unit)?, onScrollToMessage: (() -> Unit)?, onScrollToTop: (() -> Unit)?) {
    val stopped = when (item.stopReason) {
        "end_turn" -> null
        "cancelled" -> "Stopped"
        else -> "Stopped: ${item.stopReason.replace('_', ' ')}"
    }

    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5), verticalAlignment = Alignment.CenterVertically) {
        if (stopped != null) {
            Label(stopped, Modifier.padding(end = Tokens.Space.S1), Tokens.Type.Meta, MyTheme.colors.textMuted)
        }

        Row(Modifier.weight(1f).horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            for (reply in suggestions) {
                MyButton({ onSuggest(reply) }, text = reply, description = "Reply: $reply", size = ButtonSize.Sm, variant = ButtonVariant.Outline)
            }
        }

        for ((action, icon, description) in listOf(Triple(onCopy, MyIcon.Copy, "Copy this agent response"), Triple(onScrollToMessage, MyIcon.ScrollToMessage, "Scroll to your message"), Triple(onScrollToTop, MyIcon.ScrollToTop, "Scroll to the top of this reply"))) {
            if (action != null) {
                MyButton(action, icon = icon, description = description, size = ButtonSize.Sm, muted = true)
            } else {
                Box(Modifier.size(touchMin(Tokens.Size.ControlSm)))
            }
        }
    }
}

@Composable
internal fun GeneratedUiPanel(node: UiNode) {
    val colors = MyTheme.colors

    Box(Modifier.fillMaxWidth().background(colors.bgPanel, BlockShape).padding(Tokens.Space.S3)) {
        GeneratedUi(node)
    }
}

private const val WorkflowTickMillis = 30_000L

@Composable
internal fun WorkflowCard(progress: WorkflowProgress, onStop: () -> Unit, pin: PinControls? = null) {
    val colors = MyTheme.colors
    val platform = LocalPlatform.current
    val now = rememberNow(WorkflowTickMillis, ticking = !progress.over)
    val totals = workflowTokens(progress).takeIf { progress.agents.size > 1 }
    val stalled = progress.stalled(now)
    val pausedAtLimit = LocalPausedWorkflow.current.takeIf { progress.paused }
    val quietMinutes = progress.quietFor(now)?.inWholeMinutes ?: 0
    val beforeAnyStep = progress.stopped && progress.agents.isEmpty()
    val pages = LocalConversationWorkflows.current
    val page = pages?.workflows?.firstOrNull { it.kind == WorkflowKinds.AgentRun && it.runId == progress.runId }
    val openPage = pages?.onOpen
    val title = page?.title ?: "Workflow"
    var confirmingStop by remember { mutableStateOf(false) }
    val inRail = pin != null && pin.onToggle == null
    val statusKey = when {
        progress.complete -> WorkflowStatuses.Done
        progress.stopped -> WorkflowStatuses.Stopped
        progress.failed -> WorkflowStatuses.Failed
        else -> if (progress.paused) WorkflowStatuses.Paused else WorkflowStatuses.Running
    }
    val look = workflowStatusLook(statusKey, stalled)
    val outcome = when {
        beforeAnyStep -> "Stopped before any step ran"
        progress.stopped -> "Stopped"
        progress.failed -> "Failed"
        stalled -> "No progress for $quietMinutes minutes"
        else -> null
    }
    val endedAt = progress.end?.endedAt?.let { clockTime(it.toString()) { millis -> platform?.localDateTime(millis) } }
    val explanation = when {
        beforeAnyStep -> outcome
        progress.stopped -> if (endedAt != null) "Stopped at $endedAt." else "Stopped."
        progress.failed -> progress.end?.reason
        stalled -> "$outcome."
        else -> null
    }

    if (confirmingStop) {
        StopWorkflowDialog(title, { confirmingStop = false }) {
            confirmingStop = false
            onStop()
        }
    }

    Card(Modifier.semantics { if (outcome != null) contentDescription = "Workflow ${outcome.replaceFirstChar { it.lowercase() }}" }) {
        CardHead {
            Icon(MyIcon.Workflow, colors.textMuted, Tokens.Size.IconSm)

            if (page != null && openPage != null) {
                MyButton({ openPage(page.id) }, text = title, description = "Open $title", size = ButtonSize.Sm, muted = true)
            } else {
                Label(title, Modifier.semantics { heading() }, Tokens.Type.UiStrong)
            }

            Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                if (progress.agents.isNotEmpty() && !inRail) {
                    Label("${progress.finishedCount} of ${progress.agents.size}", style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                }

                if (totals != null) {
                    Label(totals, Modifier.weight(1f, fill = false), Tokens.Type.Meta, colors.textMuted, maxLines = 1)
                }
            }

            WorkflowStatusMark(look)

            if (!progress.over) {
                MyButton({ confirmingStop = true }, text = if (inRail) null else "Stop", icon = MyIcon.Stop, description = "Stop the workflow", size = ButtonSize.Sm, muted = true)
            }

            if (pin != null) {
                PinButtons(pin)
            }
        }

        if (pin?.collapsed == true) {
            return@Card
        }

        if (progress.agents.isNotEmpty()) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(start = Tokens.Space.S3, top = Tokens.Space.S2, end = Tokens.Space.S3)
                    .semantics { contentDescription = "${progress.finishedCount} of ${progress.agents.size} agents finished" },
                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5),
            ) {
                for (agent in progress.agents) {
                    val segment = when {
                        agent.failed -> colors.statusFailed
                        agent.finished -> colors.statusDone
                        stalled -> colors.statusAttention
                        progress.ended -> colors.border
                        else -> colors.statusWorking
                    }

                    Box(Modifier.weight(1f).height(Tokens.Size.ProgressBar).background(segment, RoundedCornerShape(Tokens.Radius.Full)))
                }
            }
        }

        if (progress.limit != null && progress.paused) {
            Box(Modifier.padding(start = Tokens.Space.S3, top = Tokens.Space.S2, end = Tokens.Space.S3)) {
                LimitNote(progress.limit, pausedAtLimit?.agent.orEmpty(), pausedAtLimit?.actions)
            }
        }

        if (explanation != null) {
            Label(explanation, Modifier.padding(start = Tokens.Space.S3, top = Tokens.Space.S2, end = Tokens.Space.S3))
        }

        if (beforeAnyStep && endedAt != null) {
            Label("Stopped at $endedAt.", Modifier.padding(start = Tokens.Space.S3, end = Tokens.Space.S3), style = Tokens.Type.Meta, color = colors.textMuted)
        }

        for (phase in progress.phases) {
            val inPhase = progress.agents.filter { it.phase == phase }

            Column(Modifier.padding(top = Tokens.Space.S1_5, bottom = Tokens.Space.S0_5)) {
                Row(Modifier.padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S1), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                    Label(phase, Modifier.semantics { heading() }, Tokens.Type.MetaStrong)
                    Label(if (inPhase.isEmpty()) (if (progress.ended) "Did not run" else "Waiting") else "${inPhase.count { it.finished }} of ${inPhase.size}", style = Tokens.Type.Meta, color = colors.textMuted)
                }

                for (agent in inPhase) {
                    val open = agent.agentId?.let { LocalAgentOpener.current(it) }

                    Row(
                        Modifier
                            .fillMaxWidth()
                            .then(if (open != null) Modifier.pressable(open, shape = BlockShape, description = "Open ${agent.label}") else Modifier)
                            .padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S0_5)
                            .semantics(mergeDescendants = true) { contentDescription = "${if (agent.paused) "Paused" else if (agent.failed) "Stopped" else if (agent.finished) "Finished" else if (progress.ended) "Stopped" else if (stalled) "Stalled" else "Running"}: ${agent.label}" },
                        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (agent.paused) {
                            Icon(MyIcon.Clock, colors.statusAttention, Tokens.Size.IconSm)
                        } else if (agent.failed) {
                            Icon(MyIcon.Failed, colors.statusFailed, Tokens.Size.IconSm)
                        } else if (agent.finished) {
                            Icon(MyIcon.Check, colors.textMuted, Tokens.Size.IconSm)
                        } else if (progress.ended) {
                            Icon(MyIcon.Stop, colors.textMuted, Tokens.Size.IconSm)
                        } else if (stalled) {
                            Icon(MyIcon.Alert, colors.statusAttention, Tokens.Size.IconSm)
                        } else {
                            Icon(MyIcon.Working, colors.statusWorking, Tokens.Size.IconSm)
                        }

                        Label(agent.label, Modifier.weight(1f), maxLines = 1)

                        val stats = if (agent.paused) "Paused" else if (stalled && !agent.finished) "last line ${quietMinutes}m ago" else workflowStats(agent)

                        stats?.let { Label(it, style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1) }
                    }
                }
            }
        }
    }
}
