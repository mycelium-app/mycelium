package mycelium.ui

import androidx.compose.animation.core.animate
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitTouchSlopOrCancellation
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import kotlin.math.ln
import kotlin.math.max
import kotlin.math.min
import kotlin.time.Instant
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.dropWhile
import kotlinx.coroutines.flow.first
import mycelium.Platform
import mycelium.api.Assistant
import mycelium.api.Conversation
import mycelium.api.EventKinds
import mycelium.api.Swarm
import mycelium.api.SwarmAgent
import mycelium.state.AppState
import mycelium.state.EdgeLitMillis
import mycelium.state.MessengerKind
import mycelium.state.OverseerKind
import mycelium.state.QueueFailure
import mycelium.state.Store
import mycelium.state.SubagentOrbit
import mycelium.state.SwarmBody
import mycelium.state.SwarmBox
import mycelium.state.SwarmFit
import mycelium.state.SwarmPoint
import mycelium.state.SwarmScene
import mycelium.state.SwarmShape
import mycelium.state.SwarmTimeline
import mycelium.state.SwarmTraffic
import mycelium.state.ThreadItem
import mycelium.state.TokensAMinuteCeiling
import mycelium.state.advanceSwarmTraffic
import mycelium.state.agentIsWorking
import mycelium.state.awaitingPickUp
import mycelium.state.buildThread
import mycelium.state.firstMarkdownLine
import mycelium.state.fitSwarm
import mycelium.state.holdSwarm
import mycelium.state.parsedMarkdown
import mycelium.state.other
import mycelium.state.receiveSwarmMessages
import mycelium.state.releaseSwarm
import mycelium.state.reshapeSwarm
import mycelium.state.runsOnModel
import mycelium.state.sessionOptions
import mycelium.state.settleSwarm
import mycelium.state.slashCommands
import mycelium.state.stepSwarm
import mycelium.state.swarmEdgeOpacity
import mycelium.state.swarmEdgesFade
import mycelium.state.swarmHistoryIn
import mycelium.state.swarmIn
import mycelium.state.swarmSubagentPoint
import mycelium.state.swarmSummary
import mycelium.state.swarmTokensAMinute
import mycelium.state.utcClock
import mycelium.state.waitingMessages
import mycelium.state.withoutReturned

private const val BoardView = "Board"
private const val GraphView = "Graph"
private const val UsageView = "Usage"
private const val TimelineView = "History"
private val GroupAccents = listOf(Accent.Blue, Accent.Green, Accent.Violet, Accent.Rose)
internal val Gold = Color(0xFFE2B45F)
private val FailedBadge = Color(0xFFC0392B)
private val MessengerWhite = Color(0xFFF2F2F2)
private val LinkBlue = Color(0xFFB8C8EA)

@Composable
fun SwarmScreen(store: Store, state: AppState, platform: Platform, groupFilter: String, onRoute: (Route) -> Unit, phone: Boolean, creating: Boolean = false, onOpenSettings: () -> Unit = {}) {
    LaunchedEffect(Unit) {
        store.load { store.refreshSwarm() }
        store.load { store.refreshSwarmPosts() }
        store.load { store.refreshAssistants() }
    }

    val swarm = state.swarm
    var view by rememberSaveable { mutableStateOf(GraphView) }
    var selectedId by rememberSaveable { mutableStateOf<String?>(null) }
    var usageSort by remember { mutableStateOf(loadSwarmUsageSort(platform)) }
    val motion = remember { mutableStateOf(SwarmScene()) }
    val showsHistory = view == TimelineView
    var labels by rememberSaveable { mutableStateOf(true) }
    var jumps by remember { mutableIntStateOf(0) }
    var historyTries by remember { mutableIntStateOf(0) }
    var historyFailed by remember { mutableStateOf(false) }
    val timeline = remember(state.swarmHistory, groupFilter, showsHistory) { state.swarmHistory?.takeIf { showsHistory }?.let { SwarmTimeline(swarmHistoryIn(it, groupFilter)) } }
    val moment = store.swarmMoment.collectAsState()
    val at = remember(timeline) { derivedStateOf { moment.value ?: timeline?.until ?: 0L } }
    val replay = timeline?.let { rememberSwarmReplay(it, at, jumps) }
    val shown = replay?.swarm ?: swarm?.let { swarmIn(it, groupFilter) }
    val colours = groupColours(swarm)

    if (showsHistory) {
        LaunchedEffect(historyTries) {
            historyFailed = false
            historyFailed = attempt { store.openSwarmHistory() } != null
        }

        LaunchedEffect(Unit) {
            store.swarmMoment.dropWhile { it == null }.first { it == null }
            view = GraphView
        }

        DisposableEffect(Unit) { onDispose { store.closeSwarmHistory() } }
    }

    Column(Modifier.fillMaxSize().background(MyTheme.colors.bgContent)) {
        Bar {
            OpenListButton()
            Icon(MyIcon.Swarm, MyTheme.colors.textMuted)
            BarTitle("Swarm")

            if (!phone) {
                Segmented(listOf(GraphView, UsageView, TimelineView), if (view == BoardView) GraphView else view, { view = it }, "Swarm view")
            }

            if (!phone && view != UsageView && shown != null) {
                Label(swarmSummary(shown), Modifier.weight(1f), Tokens.Type.Meta, MyTheme.colors.textMuted, maxLines = 1)
            } else {
                Spacer(Modifier.weight(1f))
            }

            MyButton({ onRoute(Route.NewAgent) }, text = "New agent".takeUnless { phone }, icon = MyIcon.Plus, description = "New agent", variant = if (phone) ButtonVariant.Ghost else ButtonVariant.Outline)

            if (phone) {
                return@Bar
            }

            if (view == UsageView) {
                Label("Sorted by ${usageSort.column.sortedBy}", style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
            } else if (swarm != null) {
                Legend(swarm, colours)
            } else {
                SwarmLegendSkeleton()
            }
        }

        if (phone) {
            Segmented(listOf(BoardView, GraphView, UsageView, TimelineView), view, { view = it }, "Swarm view", Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S1_5), stretch = true)
        }

        if (creating && swarm != null) {
            NewAgentDialog(store, state, swarm, onOpenSettings = onOpenSettings, onDismiss = { onRoute(Route.Swarm) }, onCreated = { onRoute(Route.Assistant(it.id)) })
        }

        if (phone && view == BoardView) {
            SwarmBoard(store, state, groupFilter, onRoute, Modifier.weight(1f).fillMaxWidth())

            return@Column
        }

        val history: @Composable () -> Unit = {
            if (timeline != null && historyFailed) {
                Box(Modifier.fillMaxWidth().background(MyTheme.colors.bgPanel).padding(start = if (phone) Tokens.Space.S3 else Tokens.Space.S6, top = Tokens.Space.S2, end = if (phone) Tokens.Space.S3 else Tokens.Space.S6)) {
                    RefusalLine(QueueFailure("Could not bring the history up to date. Check your connection, then try again.") { historyTries++ })
                }
            }

            when {
                timeline == null && historyFailed -> SwarmHistoryNotice { LoadFailedState("the history", { historyTries++ }) }
                timeline?.began == false -> SwarmHistoryNotice { Label("Nothing has happened in the swarm yet", color = MyTheme.colors.textMuted) }
                else -> SwarmHistoryPanel(timeline, at, { store.swarmMoment.value ?: timeline?.until ?: 0L }, colours, labels, { labels = it }, store::showSwarmAt, { jumps++; store.showSwarmAt(it) }, { view = GraphView }, phone)
            }
        }

        if (shown == null || swarm == null) {
            if (view == UsageView) {
                Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                    Label("Loading the swarm", color = MyTheme.colors.textMuted)
                }
            } else {
                SwarmGraphSkeleton(Modifier.weight(1f).fillMaxWidth())
            }

            if (showsHistory) {
                history()
            } else if (view != UsageView) {
                OverseerDockSkeleton()
            }

            return@Column
        }

        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth()) {
            val threadHeight = minOf(DockThreadHeight, maxHeight / 2)
            val sheetBelow = maxWidth < AgentSheetWidth * 2
            var expanded by rememberSaveable { mutableStateOf(false) }

            Column(Modifier.fillMaxSize()) {
                when (view) {
                    UsageView -> Box(Modifier.weight(1f).fillMaxWidth()) {
                        SwarmUsageView(store, state.swarmUsage, swarm, groupFilter, colours, usageSort, { usageSort = it; saveSwarmUsageSort(platform, it) }, selectedId, { selectedId = it }, phone)
                    }

                    else -> {
                        val graph: @Composable (Modifier) -> Unit = { place ->
                            Box(place.testTag("swarm-graph")) { SwarmGraph(store, state, motion, shown, colours, selectedId, { selectedId = it }, replay, labels || !showsHistory) }
                        }
                        val sheet: @Composable (Modifier) -> Unit = { place ->
                            shown.agents.firstOrNull { it.id == selectedId }?.let { chosen ->
                                key(chosen.id) {
                                    AgentSheet(store, state, replay, chosen, colours, (replay?.tokensAMinute ?: swarmTokensAMinute(state.swarmUsage))[chosen.id], onRoute, onClose = { selectedId = null }, place)
                                }
                            }
                        }

                        if (sheetBelow) {
                            Column(Modifier.weight(1f).fillMaxWidth()) {
                                graph(Modifier.weight(1f).fillMaxWidth())
                                sheet(Modifier.weight(1f).fillMaxWidth())
                            }
                        } else {
                            Row(Modifier.weight(1f).fillMaxWidth()) {
                                graph(Modifier.weight(1f).fillMaxHeight())
                                sheet(Modifier.width(AgentSheetWidth).fillMaxHeight())
                            }
                        }
                    }
                }

                if (showsHistory) {
                    history()
                } else {
                    OverseerDock(store, state, swarm, expanded, { expanded = it }, threadHeight, onRoute)
                }
            }
        }
    }
}

@Composable
internal fun groupColours(swarm: Swarm?): Map<String?, Color> {
    val dark = LocalAppearance.current.dark
    val order = swarm?.groups.orEmpty()

    return remember(order, dark) {
        order.withIndex().associate { (index, group) ->
            val accent = GroupAccents.firstOrNull { it.name.lowercase() == group.colour } ?: GroupAccents[index % GroupAccents.size]

            group.id to if (dark) accent.dark else accent.light
        }
    }
}

@Composable
internal fun messengerColour(): Color = if (LocalAppearance.current.dark) MessengerWhite else MyTheme.colors.text

@Composable
internal fun MessengerMark() {
    val colour = messengerColour()

    Canvas(Modifier.size(9.dp)) { drawPath(diamond(Offset(size.width / 2, size.height / 2), size.width / 2), colour) }
}

@Composable
private fun Legend(swarm: Swarm, colours: Map<String?, Color>) {
    val items: @Composable () -> Unit = {
        for (group in swarm.groups) {
            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
                Dot(colours[group.id] ?: MyTheme.colors.textMuted)
                Label(group.name, style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
            }
        }

        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
            MessengerMark()
            Label("Messenger", style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
        }
    }

    Row(Modifier.semantics { contentDescription = "Legend" }, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3), verticalAlignment = Alignment.CenterVertically) { items() }
}

@Composable
private fun SwarmGraph(store: Store, state: AppState, motion: MutableState<SwarmScene>, shown: Swarm, colours: Map<String?, Color>, selectedId: String?, onSelect: (String?) -> Unit, replay: SwarmReplay?, labels: Boolean) {
    val colors = MyTheme.colors
    val density = LocalDensity.current
    val reducedMotion = LocalReducedMotion.current
    val measurer = rememberTextMeasurer()
    val labelStyle = NodeLabel.themed()
    var scene by motion
    var zoom by remember { mutableFloatStateOf(1f) }
    var pan by remember { mutableStateOf(Offset.Zero) }
    var fit by remember { mutableStateOf<SwarmFit?>(null) }
    var area by remember { mutableStateOf(IntSize.Zero) }
    val shape = remember(shown.agents.map { Triple(it.id, it.name, it.groupId) }, shown.subagents.map { it.parentId }, area, density, measurer, labelStyle) {
        area.takeIf { it.width > 0 && it.height > 0 }?.let { swarmShape(shown, measurer, labelStyle, density, it) }
    }
    val drawnIds by remember { derivedStateOf { scene.bodies.keys } }
    val moving by remember { derivedStateOf { scene.moving } }
    val held by remember { derivedStateOf { scene.hold != null } }
    val known = remember { mutableMapOf<String, SwarmAgent>() }
    val select by rememberUpdatedState(onSelect)
    val chosen = selectedId != null

    known.putAll(shown.agents.associateBy { it.id })

    LaunchedEffect(chosen) {
        if (chosen) {
            zoom = 1f
            pan = Offset.Zero
        }
    }

    LaunchedEffect(shape, held, reducedMotion) {
        if (shape == null) {
            return@LaunchedEffect
        }

        scene = reshapeSwarm(scene, shape).let { if (reducedMotion) settleSwarm(it) else it }

        val from = fit
        val movedByHand = zoom != 1f || pan != Offset.Zero

        if (from != null && (held || movedByHand)) {
            return@LaunchedEffect
        }

        val next = fitSwarm(settleSwarm(scene))

        if (from == null || reducedMotion) {
            fit = next
        } else {
            animate(0f, 1f) { progress, _ -> fit = SwarmFit(lerp(from.scale, next.scale, progress), lerp(from.x, next.x, progress), lerp(from.y, next.y, progress)) }
        }
    }

    LaunchedEffect(moving, reducedMotion) {
        if (!moving || reducedMotion) {
            return@LaunchedEffect
        }

        var last = withFrameNanos { it }

        while (scene.moving) {
            val now = withFrameNanos { it }
            val steps = ((now - last) / StepNanos).toInt()

            last += steps * StepNanos
            repeat(steps.coerceAtMost(StepsPerFrame)) { scene = stepSwarm(scene) }
        }
    }

    val currentShape by rememberUpdatedState(shape)
    val stillMotion by rememberUpdatedState(reducedMotion)

    fun scale(): Float = zoom * (fit?.scale ?: 1f)

    fun markScale(): Float = min(scale(), 1f)

    fun origin(): Offset = Offset(area.width / 2f, area.height / 2f) + pan + Offset(fit?.x ?: 0f, fit?.y ?: 0f) * (zoom * density.density)

    fun screen(body: SwarmBody): Offset = origin() + Offset(body.x, body.y) * (scale() * density.density)

    fun world(at: Offset): SwarmPoint = ((at - origin()) / (scale() * density.density)).let { SwarmPoint(it.x, it.y) }

    fun agentAt(at: Offset): String? = currentShape?.boxes?.lastOrNull { box ->
        val from = scene.bodies[box.id]?.let { at - screen(it) } ?: return@lastOrNull false
        val unit = markScale() * density.density

        from.x in -box.halfWidth * unit..box.halfWidth * unit && from.y in -box.above * unit..box.below * unit
    }?.id

    val clock = LocalClock.current
    var now by remember { mutableStateOf(clock.now()) }
    var traffic by remember { mutableStateOf(SwarmTraffic()) }
    var rings by remember { mutableStateOf(emptyMap<String, Float>()) }
    var trafficJumps by remember { mutableStateOf(replay?.jumps) }
    val swarm = replay?.swarm ?: state.swarm
    val edges = swarm?.edges.orEmpty()
    val rates = replay?.tokensAMinute ?: swarmTokensAMinute(state.swarmUsage)
    val filled = rates.mapValues { (_, tokens) -> min(tokens / TokensAMinuteCeiling, 1f) }
    val travelling by remember { derivedStateOf { traffic.moving } }

    LaunchedEffect(Unit) { store.followSwarmUsage() }

    LaunchedEffect(edges, replay?.jumps) {
        traffic = receiveSwarmMessages(if (replay?.jumps == trafficJumps) traffic else SwarmTraffic(), edges)
        trafficJumps = replay?.jumps
    }

    LaunchedEffect(edges, replay == null) {
        if (replay != null) {
            return@LaunchedEffect
        }

        now = clock.now()

        while (swarmEdgesFade(edges, now)) {
            delay(ActivityTickMillis)
            now = clock.now()
        }
    }

    LaunchedEffect(travelling, reducedMotion) {
        if (!travelling) {
            return@LaunchedEffect
        }

        if (reducedMotion) {
            delay(EdgeLitMillis)
            traffic = SwarmTraffic(traffic.newest)

            return@LaunchedEffect
        }

        var last = withFrameNanos { it }

        while (traffic.moving) {
            val frame = withFrameNanos { it }

            traffic = advanceSwarmTraffic(traffic, (frame - last) / 1_000_000f)
            last = frame
        }
    }

    LaunchedEffect(filled, reducedMotion) {
        val from = rings

        if (!reducedMotion && from != filled) {
            animate(0f, 1f) { progress, _ -> rings = (from.keys + filled.keys).associateWith { lerp(from[it] ?: 0f, filled[it] ?: 0f, progress) } }
        }

        rings = filled
    }

    val dark = LocalAppearance.current.dark
    val dotColour = if (dark) Color.White else colors.text
    val messenger = messengerColour()
    val maxMessages = max(shown.edges.maxOfOrNull { it.messages } ?: 1L, 1L)
    val kinds = shown.agents.associate { it.id to it.kind }
    val linkColour = if (dark) LinkBlue else Accent.Blue.light
    var hoveredId by remember { mutableStateOf<String?>(null) }
    var focusedId by remember { mutableStateOf<String?>(null) }
    var pressedId by remember { mutableStateOf<String?>(null) }
    val focusShownId = focusedId?.takeIf { it != pressedId && it in kinds }
    val pointedId = hoveredId?.takeIf { it in kinds } ?: focusShownId
    val linked = pointedId?.let { id -> shown.edges.filter { it.a == id || it.b == id }.map { it.other(id) }.toSet() + id }

    fun strength(lit: Boolean): Float = if (linked == null || lit) 1f else UnlinkedOpacity

    Box(
        Modifier
            .fillMaxSize()
            .clipToBounds()
            .onSizeChanged { area = it }
            .pointerInput(Unit) { detectTapGestures { select(null) } }
            .pointerInput(Unit) { detectTransformGestures { centroid, move, factor, _ -> zoom = (zoom * factor).coerceIn(0.3f, 4f); pan += move + (centroid - Offset(area.width / 2f, area.height / 2f) - pan) * (1 - factor) } }
            .pointerInput(Unit) {
                awaitPointerEventScope {
                    while (true) {
                        val event = awaitPointerEvent()

                        if (event.type == PointerEventType.Scroll) {
                            val change = event.changes.first()
                            val factor = if (change.scrollDelta.y < 0) 1.1f else 1f / 1.1f
                            val next = (zoom * factor).coerceIn(0.3f, 4f)
                            val applied = next / zoom
                            val towards = change.position - Offset(area.width / 2f, area.height / 2f)

                            pan = towards - (towards - pan) * applied
                            zoom = next
                            change.consume()
                        }
                    }
                }
            }
            .pointerInput(Unit) {
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false)
                    pressedId = agentAt(down.position)
                    val id = pressedId ?: return@awaitEachGesture
                    val body = scene.bodies[id] ?: return@awaitEachGesture
                    val grip = world(down.position).let { Offset(body.x - it.x, body.y - it.y) }
                    val hold = { change: PointerInputChange ->
                        val at = world(change.position)

                        scene = holdSwarm(scene, id, SwarmPoint(at.x + grip.x, at.y + grip.y))
                        change.consume()
                    }
                    val start = awaitTouchSlopOrCancellation(down.id) { change, _ -> hold(change) } ?: return@awaitEachGesture

                    try {
                        drag(start.id) { hold(it) }
                    } finally {
                        scene = releaseSwarm(scene).let { if (stillMotion) settleSwarm(it) else it }
                    }
                }
            }
            .semantics { contentDescription = "Swarm graph" },
    ) {
        Canvas(Modifier.fillMaxSize()) {
            val unit = markScale() * density.density
            val shownAt = replay?.now ?: now
            val dots = if (reducedMotion) emptyMap() else traffic.dots.associateBy { it.link }

            for (edge in shown.edges) {
                val a = scene.bodies[edge.a] ?: continue
                val b = scene.bodies[edge.b] ?: continue
                val start = screen(a)
                val end = screen(b)
                val middle = (start + end) / 2f
                val along = end - start
                val bend = if ((edge.a + edge.b).hashCode() % 2 == 0) 0.18f else -0.18f
                val control = middle + Offset(-along.y, along.x) * bend
                val width = 1f + 2.5f * ln(1f + edge.messages) / ln(1f + maxMessages)
                val ends = setOf(kinds[edge.a], kinds[edge.b])
                val pointed = pointedId != null && (edge.a == pointedId || edge.b == pointedId)
                val hue = when {
                    OverseerKind in ends -> Gold
                    MessengerKind in ends -> messenger
                    pointed -> linkColour
                    else -> colors.textFaint
                }
                val lit = pointed || reducedMotion && (edge.a to edge.b) in traffic.waiting
                val tint = hue.copy(alpha = if (lit) 1f else swarmEdgeOpacity(edge, shownAt))
                val dash = if (!dark && hue == messenger) dashes(unit) else null
                val path = Path().apply {
                    moveTo(start.x, start.y)
                    quadraticTo(control.x, control.y, end.x, end.y)
                }

                drawPath(path, tint, alpha = min(a.presence, b.presence) * strength(pointed), style = Stroke(width * unit, pathEffect = dash))

                dots[edge.a to edge.b]?.let { dot ->
                    val t = dot.along
                    val at = start * ((1 - t) * (1 - t)) + control * (2 * t * (1 - t)) + end * (t * t)

                    drawCircle(dotColour, 7f * unit, at, alpha = 0.18f * strength(pointed))
                    drawCircle(dotColour, 3.5f * unit, at, alpha = strength(pointed))
                }
            }

            val byParent = shown.subagents.groupBy { it.parentId }

            for ((parentId, children) in byParent) {
                val parent = scene.bodies[parentId] ?: continue
                val colour = colours[known[parentId]?.groupId] ?: colors.textMuted

                for (index in children.indices) {
                    val around = swarmSubagentPoint(SwarmPoint(0f, 0f), index, children.size)

                    drawCircle(colour, 3.5f * unit, screen(parent) + Offset(around.x, around.y) * unit, alpha = parent.presence * strength(parentId == pointedId))
                }
            }

            for ((id, body) in scene.bodies) {
                val agent = known[id] ?: continue
                val at = screen(body)
                val radius = nodeRadius(agent) * unit * body.presence
                val opacity = strength(linked?.contains(id) == true)

                rings[id]?.takeIf { it > 0f }?.let { fraction ->
                    val reach = radius + RingGap * unit
                    val colour = when (agent.kind) {
                        MessengerKind -> messenger
                        OverseerKind -> Gold
                        else -> colours[agent.groupId] ?: colors.textMuted
                    }

                    drawCircle(colors.border, reach, at, alpha = body.presence * opacity, style = Stroke(RingWidth * unit))
                    drawArc(lerp(colour, Color.White, RingTint), -90f, 360f * fraction, false, at - Offset(reach, reach), Size(reach * 2, reach * 2), alpha = body.presence * opacity, style = Stroke(RingWidth * unit, cap = StrokeCap.Round))
                }

                when (agent.kind) {
                    MessengerKind -> drawPath(diamond(at, radius), messenger, alpha = opacity)
                    OverseerKind -> drawCircle(Gold, radius, at, alpha = opacity)
                    else -> drawCircle(colours[agent.groupId] ?: colors.textMuted, radius, at, alpha = opacity)
                }

                if (id == selectedId) {
                    drawCircle(colors.text, radius + SelectionGap * unit, at, alpha = opacity, style = Stroke(1.5f * unit))
                }

                if (id == focusShownId) {
                    drawCircle(colors.text, radius + FocusGap * unit, at, style = Stroke(FocusWidth * unit))
                }
            }
        }

        for (agent in drawnIds.mapNotNull { known[it] }) {
            key(agent.id) {
                val radius = nodeRadius(agent)
                val on = agent.id == selectedId
                val listed = agent.id in kinds
                val source = remember { MutableInteractionSource() }
                val hovered by source.collectIsHoveredAsState()
                val focused by source.collectIsFocusedAsState()
                val labelGap = if (agent.id == focusShownId) FocusGap + LabelGap - RingGap + FocusWidth else LabelGap

                DisposableEffect(hovered) {
                    if (hovered) {
                        hoveredId = agent.id
                    }

                    onDispose {
                        if (hoveredId == agent.id) {
                            hoveredId = null
                        }
                    }
                }

                DisposableEffect(focused) {
                    if (!focused) {
                        return@DisposableEffect onDispose {}
                    }

                    focusedId = agent.id

                    onDispose {
                        if (focusedId == agent.id) {
                            focusedId = null
                        }

                        if (pressedId == agent.id) {
                            pressedId = null
                        }
                    }
                }

                Column(
                    Modifier
                        .graphicsLayer {
                            val body = scene.bodies[agent.id] ?: return@graphicsLayer
                            val at = screen(body)

                            translationX = at.x - size.width / 2
                            translationY = at.y - radius.dp.toPx() * markScale()
                            scaleX = markScale()
                            scaleY = markScale()
                            alpha = body.presence * strength(linked?.contains(agent.id) == true)
                            transformOrigin = TransformOrigin(0.5f, 0f)
                        }
                        .widthIn(max = NodeTarget)
                        .then(
                            if (listed) {
                                Modifier
                                    .hoverable(source)
                                    .clickable(interactionSource = source, indication = null, role = Role.Button, onClickLabel = "Select") { onSelect(agent.id) }
                                    .semantics {
                                        contentDescription = agent.name
                                        selected = on
                                        stateDescription = agent.status
                                    }
                            } else {
                                Modifier.clearAndSetSemantics {}
                            },
                        ),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Box(Modifier.size((radius * 2).dp, (radius * 2 + labelGap).dp)) {
                        if (agent.onDuty) {
                            DutyBadge(agent.lastRunFailed, Modifier.offset((radius * (1 + BadgeReach)).dp - DutyBadgeSize / 2, (radius * (1 - BadgeReach)).dp - DutyBadgeSize / 2))
                        }
                    }

                    if (labels) {
                        Label(agent.name, Modifier.background(colors.bgContent, ControlShape).padding(horizontal = Tokens.Space.S1), NodeLabel, colors.text, maxLines = 2)
                    }
                }
            }
        }
    }
}

private val DutyBadgeSize = 16.dp
private val DutyBadgeEdge = 2.dp
private val DutyBadgeIcon = 10.dp
private const val BadgeReach = 0.63f
private val DockThreadHeight = 260.dp
private const val PersonBubbleShare = 0.8f
private const val OverseerBubbleShare = 0.85f
private val NodeTarget = 140.dp
private val NodeLabel = Tokens.Type.Meta.copy(textAlign = TextAlign.Center)
private const val LabelGap = 9f
private const val SelectionGap = 6f
private const val FocusGap = 13f
private const val FocusWidth = 2f
private const val UnlinkedOpacity = 0.18f
private const val RingGap = 7f
private const val RingWidth = 3f
private const val RingTint = 0.2f
private const val ActivityTickMillis = 10_000L
private const val StepNanos = 1_000_000_000L / 60
private const val StepsPerFrame = 4

@Composable
private fun DutyBadge(failed: Boolean, modifier: Modifier) {
    val colors = MyTheme.colors

    Box(
        modifier
            .size(DutyBadgeSize)
            .background(colors.bgContent, CircleShape)
            .padding(DutyBadgeEdge)
            .background(if (failed) FailedBadge else colors.bgSelected, CircleShape)
            .semantics { contentDescription = if (failed) "Duty, last run failed" else "Duty" },
        contentAlignment = Alignment.Center,
    ) {
        Icon(MyIcon.Clock, if (failed) Color.White else colors.text, DutyBadgeIcon)
    }
}

private fun swarmShape(shown: Swarm, measurer: TextMeasurer, labelStyle: TextStyle, density: Density, area: IntSize): SwarmShape {
    val parents = shown.subagents.map { it.parentId }.toSet()
    val textWidth = with(density) { (NodeTarget - Tokens.Space.S1 * 2).roundToPx() }

    val boxes = shown.agents.map { agent ->
        val text = measurer.measure(agent.name, labelStyle, constraints = Constraints(maxWidth = textWidth), maxLines = 2).size
        val radius = nodeRadius(agent)
        val reach = if (agent.id in parents) max(radius, SubagentOrbit) else radius

        SwarmBox(agent.id, agent.groupId, max(text.width / density.density / 2 + Tokens.Space.S1.value, reach), reach, radius + LabelGap + text.height / density.density)
    }

    return SwarmShape(boxes, shown.edges, area.width / density.density, area.height / density.density)
}

private fun nodeRadius(agent: SwarmAgent): Float = when (agent.kind) {
    OverseerKind -> 22f
    MessengerKind -> 13f
    else -> 13f
}

private fun diamond(centre: Offset, radius: Float): Path = Path().apply {
    moveTo(centre.x, centre.y - radius)
    lineTo(centre.x + radius, centre.y)
    lineTo(centre.x, centre.y + radius)
    lineTo(centre.x - radius, centre.y)
    close()
}

@Composable
private fun OverseerDock(store: Store, state: AppState, swarm: Swarm, expanded: Boolean, onExpanded: (Boolean) -> Unit, threadHeight: Dp, onRoute: (Route) -> Unit) {
    val colors = MyTheme.colors
    val overseer = swarm.agents.firstOrNull { it.kind == OverseerKind }
    val assistant = overseer?.assistantId?.let { state.assistants[it] }
    val conversationId = assistant?.conversationId

    LaunchedEffect(conversationId) {
        conversationId?.let {
            store.load {
                store.loadConversationWithAncestors(it)
                store.open(it)
            }
        }
    }

    LaunchedEffect(assistant?.id) {
        assistant?.let { store.load { store.refreshActionProposals(it.id) } }
        store.load { store.refreshSchedules() }
    }

    val events = conversationId?.let { state.events[it] }.orEmpty()
    val target = conversationId ?: assistant?.id.orEmpty()
    val thread = remember(events) { buildThread(events) }
    val waiting = state.waitingMessages(target, thread)
    val turns = awaitingPickUp(withoutReturned(thread, waiting.undelivered), state.agentIsWorking(target)).filter { it is ThreadItem.UserMessage || it is ThreadItem.AgentMessage } + waiting.asThreadItems
    val outbox = OutboxControls(retry = { store.retry(target, it) }, discard = { store.discard(target, it) })
    val latest = remember(events) { events.lastOrNull { it.kind == EventKinds.TurnEnd || it.kind == EventKinds.AcpUpdate }?.createdAt }
    val reply = (turns.lastOrNull { it is ThreadItem.AgentMessage } as? ThreadItem.AgentMessage)?.text?.ifBlank { null }
    val firstLine = remember(reply) { reply?.let { firstMarkdownLine(parsedMarkdown(it)) } }

    Column(Modifier.fillMaxWidth().background(colors.bgContent).semantics { contentDescription = "Overseer conversation" }) {
        Hairline()

        if (assistant == null && overseer?.assistantId != null) {
            DockReply { OverseerReplySkeleton() }
            OverseerComposerSkeleton()

            return@Column
        }

        if (assistant == null) {
            Row(Modifier.fillMaxWidth().padding(Tokens.Space.S3), horizontalArrangement = Arrangement.Center) {
                MyButton({ store.act { store.createOverseer() } }, text = "Set up the overseer", variant = ButtonVariant.Outline)
            }

            return@Column
        }

        val requests = conversationRequests(state, target, thread)
        val proposals = proposalsOf(state, target)
        val asks = requests.isNotEmpty() || !proposals.isEmpty
        val loading = conversationId != null && conversationId !in state.events

        if (expanded || reply != null || asks || loading) {
            DockReply {
                if (expanded) {
                    val list = rememberLazyListState()

                    rememberFollowNewest(list, listOf(turns.size, turns.lastOrNull(), waiting.queue, waiting.parked))

                    LazyColumn(
                        Modifier.fillMaxWidth().heightIn(max = threadHeight).semantics { contentDescription = "Overseer messages" },
                        list,
                        contentPadding = PaddingValues(bottom = Tokens.Space.S3),
                        reverseLayout = true,
                        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3),
                    ) {
                        if (waiting.queue.isNotEmpty() || waiting.parked.isNotEmpty()) {
                            item(key = "queued") {
                                QueuedMessages(
                                    queue = waiting.queue,
                                    failures = state.queueFailures,
                                    onSendNow = { store.sendQueuedNow(target, it) },
                                    onEdit = null,
                                    onMove = { queueId, index -> store.moveQueued(target, queueId, waiting.undelivered.indexOfFirst { it.id == waiting.queue[index].id }) },
                                    onRemove = { store.removeQueued(target, it) },
                                    parked = waiting.parked,
                                    outbox = outbox,
                                )
                            }
                        }

                        items(turns.asReversed(), key = { it.key }) { turn ->
                            when (turn) {
                                is ThreadItem.UserMessage -> Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) {
                                    Box(Modifier.fillMaxWidth(PersonBubbleShare), contentAlignment = Alignment.CenterEnd) {
                                        UserMessage(turn.text, turn.files, turn.images, turn.goalSentAt, turn.goalNudge, turn.goalWhy, turn.spoken, turn.spokenAt, state.conversations[conversationId]?.agent.orEmpty(), turn.delivery, outbox, turn.waiting, fill = false)
                                    }
                                }

                                is ThreadItem.AgentMessage -> Box(Modifier.fillMaxWidth(OverseerBubbleShare)) {
                                    MessageBubble(if (LocalAppearance.current.dark) colors.bgRaised else colors.bgChrome, Tokens.Space.S1, fill = false) {
                                        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                                            Dot(Gold)
                                            Label("Overseer${turn.startedAt?.let { " · ${utcClock(it)} UTC" }.orEmpty()}", style = Tokens.Type.Meta, color = colors.textMuted)
                                        }

                                        MarkdownBlocks(parsedMarkdown(turn.text), blockSpacing = Tokens.Space.S1_5, fill = false)
                                    }
                                }

                                else -> Unit
                            }
                        }
                    }
                } else if (reply != null) {
                    Row(Modifier.fillMaxWidth().clickable(role = Role.Button, onClickLabel = "Expand") { onExpanded(true) }, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                        Dot(Gold)
                        MarkdownText("Overseer${latest?.let { " · ${utcClock(it)} UTC" }.orEmpty()}${firstLine?.let { ": $it" }.orEmpty()}", Modifier.weight(1f), Tokens.Type.Meta, colors.textMuted, maxLines = 1)
                    }
                } else if (loading) {
                    OverseerReplySkeleton()
                }

                if (asks) {
                    Column(Modifier.heightIn(max = threadHeight).verticalScroll(rememberScrollState()).semantics { contentDescription = "Waiting for your approval" }, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                        WaitingProposals(store, state, proposals, onManageActions = { onRoute(Route.AssistantSettings(assistant.id)) })

                        for (request in requests) {
                            RequestCard(store, state, target, request, onOpenConversation = { onRoute(Route.Chat(it)) })
                        }
                    }
                }
            }
        }

        val conversation = conversationId?.let { state.conversations[it] }

        CompositionLocalProvider(LocalComposerPlaceholder provides OverseerPlaceholder) {
            when {
                conversation != null -> OverseerComposer(store, state, conversation, expanded, onExpanded, onRoute)
                conversationId == null -> FirstOverseerMessage(store, assistant, onSent = { onExpanded(true) })
                else -> OverseerComposerSkeleton()
            }
        }
    }
}

private const val OverseerPlaceholder = "Ask the overseer to change the swarm"
private val DockControls = setOf(BarControl.Attach, BarControl.Stop, BarControl.Send)

@Composable
private fun ColumnScope.OverseerComposer(store: Store, state: AppState, conversation: Conversation, expanded: Boolean, onExpanded: (Boolean) -> Unit, onRoute: (Route) -> Unit) {
    val id = conversation.id
    val draft = store.composerDrafts[id]
    val attached = rememberKeptAttachments(store, id)
    var stopping by remember(id) { mutableStateOf(false) }
    val working = state.agentIsWorking(id)

    LaunchedEffect(working) {
        stopping = false
    }

    Composer(
        conversation = conversation,
        modifier = Modifier.align(Alignment.CenterHorizontally),
        working = working,
        stopping = stopping,
        queue = emptyList(),
        onSend = { text ->
            store.send(id, text, attached.drafts.map { it.file })
            attached.clear()
            onExpanded(true)
        },
        onStop = {
            stopping = true
            store.act {
                try {
                    store.api.cancel(id)
                } catch (failure: Exception) {
                    stopping = false
                    throw failure
                }
            }
        },
        onEditQueued = {},
        attachments = attached.controls(),
        initialText = TextFieldValue(draft.text, TextRange(draft.cursor)),
        onTextChange = { typed -> store.composerDrafts.update(id) { copy(text = typed.text, cursor = typed.selection.end) } },
        initialImages = draft.images,
        onImagesChange = { held -> store.composerDrafts.update(id) { copy(images = held) } },
        options = remember(conversation, state.events[id], state.sessionUpdates[id]) { sessionOptions(conversation, state.events[id].orEmpty(), state.sessionUpdates[id].orEmpty()) },
        commands = remember(state.events[id], state.sessionUpdates[id]) { slashCommands(state.events[id].orEmpty(), state.sessionUpdates[id].orEmpty()) },
        onSetMode = {},
        onSetModel = {},
        onSetSetting = { _, _ -> },
        onSearchFiles = { query -> store.api.files(id, query) },
        onSideChat = { kind, text -> store.act { onRoute(Route.Chat(store.api.startSideChat(id, if (conversation.runsOnModel) "side" else kind, text.ifEmpty { null }).id)) } },
        shownControls = DockControls,
        beforeSend = {
            if (expanded) {
                MyButton({ onExpanded(false) }, icon = MyIcon.ChevronDown, description = "Collapse", muted = true)
            }
        },
    )
}

@Composable
private fun ColumnScope.FirstOverseerMessage(store: Store, assistant: Assistant, onSent: () -> Unit) {
    var message by remember(assistant.id) { mutableStateOf(TextFieldValue("")) }
    var problem by remember(assistant.id) { mutableStateOf<String?>(null) }

    ComposerCard(
        value = message,
        onValueChange = { message = it },
        placeholder = OverseerPlaceholder,
        onSubmit = {
            if (message.text.isNotBlank()) {
                store.promptAssistant(assistant, message.text)
                message = TextFieldValue("")
                onSent()
            }
        },
        attachments = AttachmentControls(emptyList(), problem, { problem = FirstMessageHasNoFiles }, {}),
        subject = BarSubject.NewAssistantSession,
        modifier = Modifier.align(Alignment.CenterHorizontally).widthIn(max = Tokens.Size.Measure).padding(Tokens.Space.S3),
    )
}

@Composable
fun SwarmBoard(store: Store, state: AppState, groupFilter: String, onRoute: (Route) -> Unit, modifier: Modifier = Modifier) {
    val colors = MyTheme.colors
    val colours = groupColours(state.swarm)
    val moment = store.swarmMoment.collectAsState()
    val replaying by remember { derivedStateOf { moment.value != null } }
    val past = remember(state.swarmHistory, replaying) { state.swarmHistory?.takeIf { replaying }?.posts?.map { it to Instant.parse(it.createdAt).toEpochMilliseconds() } }
    val later by remember(past) { derivedStateOf { moment.value?.let { at -> past?.count { (_, postedAt) -> postedAt > at } } ?: 0 } }
    val posts = mycelium.state.swarmPostsIn(past?.drop(later)?.map { it.first } ?: state.swarmPosts, groupFilter)
    var composing by rememberSaveable { mutableStateOf(false) }
    var draft by rememberSaveable { mutableStateOf("") }
    val list = rememberLazyListState()

    LaunchedEffect(Unit) {
        store.load { store.refreshSwarmPosts() }
    }

    LaunchedEffect(later) {
        if (past != null) {
            list.scrollToItem(0)
        }
    }

    LaunchedEffect(list, past == null) {
        if (past != null) {
            return@LaunchedEffect
        }

        androidx.compose.runtime.snapshotFlow { list.layoutInfo.visibleItemsInfo.lastOrNull()?.index to list.layoutInfo.totalItemsCount }.collect { (last, total) ->
            if (last != null && total > 0 && last >= total - 3) {
                store.load { store.loadOlderSwarmPosts() }
            }
        }
    }

    Column(modifier) {
        Row(Modifier.fillMaxWidth().padding(start = Tokens.Space.S3, end = Tokens.Space.S1_5, top = Tokens.Space.S2, bottom = Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
            Label("Swarm board", Modifier.weight(1f).semantics { heading() }, Tokens.Type.Ui, colors.textMuted)
            MyButton({ composing = !composing }, text = "Post", size = ButtonSize.Sm, muted = true, selected = composing)
        }

        if (composing) {
            Column(Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S1), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5)) {
                fun post() {
                    val group = mycelium.state.chosenGroups(groupFilter).singleOrNull()?.takeIf { it in state.groups }

                    store.closeSwarmHistory()
                    store.postToSwarm(draft, group)
                    draft = ""
                    composing = false
                }

                TextInput(draft, { draft = it }, "Post to the swarm board", Modifier.fillMaxWidth(), showLabel = false, placeholder = "Post to the swarm board", onSubmit = ::post)
            }
        }

        state.swarmPostFailure?.let { failure ->
            Box(Modifier.padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S1)) { RefusalLine(failure) }
        }

        LazyColumn(Modifier.weight(1f).fillMaxWidth().scrollbar(list), list, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            items(posts, key = { it.id }) { post ->
                val author = state.swarm?.agents?.firstOrNull { it.id == post.assistantId || (it.conversationId != null && it.conversationId == post.conversationId) }
                val dot = when {
                    author?.kind == OverseerKind -> Gold
                    author?.kind == MessengerKind -> messengerColour()
                    post.authorKind == "person" -> colors.text
                    else -> colours[post.groupId] ?: colors.textMuted
                }
                val opens = post.assistantId?.let { Route.Assistant(it) } ?: post.conversationId?.let { Route.Chat(it) }

                Column(
                    Modifier
                        .fillMaxWidth()
                        .then(if (opens != null) Modifier.clickable(role = Role.Button, onClickLabel = "Open ${post.authorName}") { onRoute(opens) } else Modifier)
                        .padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S1_5),
                ) {
                    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                        Dot(dot)
                        Label(post.authorName, Modifier.weight(1f), Tokens.Type.UiStrong, maxLines = 1)
                        Label("${utcClock(post.createdAt)} UTC", style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                    }

                    mycelium.state.swarmPostPlace(post).takeIf { it.isNotEmpty() }?.let {
                        Label(it, style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                    }

                    Box(Modifier.padding(top = Tokens.Space.S0_5)) {
                        MarkdownBlocks(parsedMarkdown(post.text), Tokens.Type.Ui, Tokens.Space.S1, color = if (post.authorKind == "person") colors.text else colors.textMuted)
                    }
                }
            }
        }
    }
}
