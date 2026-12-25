package mycelium.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import kotlin.math.ln
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.serialization.builtins.MapSerializer
import kotlinx.serialization.builtins.serializer
import mycelium.Platform
import mycelium.api.EventKinds
import mycelium.api.MyceliumJson
import mycelium.api.Swarm
import mycelium.api.SwarmAgent
import mycelium.state.AppState
import mycelium.state.MessengerKind
import mycelium.state.OverseerKind
import mycelium.state.Store
import mycelium.state.SwarmPoint
import mycelium.state.ThreadItem
import mycelium.state.buildThread
import mycelium.state.stoppable
import mycelium.state.swarmAgentPlace
import mycelium.state.swarmIn
import mycelium.state.swarmLayout
import mycelium.state.swarmSubagentPoint
import mycelium.state.swarmSummary
import mycelium.state.utcClock

private const val PositionsPreference = "swarm-positions"
private const val BoardView = "Board"
private const val GraphView = "Graph"
private const val UsageView = "Usage"
private val GroupAccents = listOf(Accent.Blue, Accent.Green, Accent.Violet, Accent.Rose)
internal val Gold = Color(0xFFE2B45F)
internal val MessengerWhite = Color(0xFFF2F2F2)

@Composable
fun SwarmScreen(store: Store, state: AppState, platform: Platform, groupFilter: String, onRoute: (Route) -> Unit, phone: Boolean) {
    LaunchedEffect(Unit) {
        store.load { store.refreshSwarm() }
        store.load { store.refreshSwarmPosts() }
        store.load { store.refreshAssistants() }
    }

    val swarm = state.swarm
    var view by rememberSaveable { mutableStateOf(GraphView) }
    var selectedId by rememberSaveable { mutableStateOf<String?>(null) }
    var usageSort by remember { mutableStateOf(loadSwarmUsageSort(platform)) }
    val shown = swarm?.let { swarmIn(it, groupFilter) }
    val colours = groupColours(swarm)

    Column(Modifier.fillMaxSize().background(MyTheme.colors.bgContent)) {
        Bar {
            OpenListButton()
            Icon(MyIcon.Swarm, MyTheme.colors.textMuted)
            BarTitle("Swarm")

            if (!phone) {
                Segmented(listOf(GraphView, UsageView), if (view == UsageView) UsageView else GraphView, { view = it }, "Swarm view")
            }

            if (!phone && view != UsageView && shown != null) {
                Label(swarmSummary(shown), Modifier.weight(1f), Tokens.Type.Meta, MyTheme.colors.textMuted, maxLines = 1)
            } else {
                Spacer(Modifier.weight(1f))
            }

            if (phone) {
                Segmented(listOf(BoardView, GraphView, UsageView), view, { view = it }, "Swarm view")
            } else if (view == UsageView) {
                Label("Sorted by ${usageSort.column.sortedBy}", style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
            } else if (swarm != null) {
                Legend(swarm, colours)
            }
        }

        if (phone && view == BoardView) {
            SwarmBoard(store, state, groupFilter, onRoute, Modifier.weight(1f).fillMaxWidth())

            return@Column
        }

        if (shown == null) {
            Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                Label("Loading the swarm", color = MyTheme.colors.textMuted)
            }

            return@Column
        }

        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth()) {
            val third = maxHeight / 3
            var expanded by rememberSaveable { mutableStateOf(false) }

            Column(Modifier.fillMaxSize()) {
                when (view) {
                    UsageView -> Box(Modifier.weight(1f).fillMaxWidth()) {
                        SwarmUsageView(store, state.swarmUsage, swarm, groupFilter, colours, usageSort, { usageSort = it; saveSwarmUsageSort(platform, it) }, selectedId, { selectedId = it }, phone)
                    }

                    else -> Box(Modifier.weight(1f).fillMaxWidth().testTag("swarm-graph")) {
                        SwarmGraph(store, state, platform, swarm, shown, colours, selectedId, { selectedId = it }, onRoute)
                    }
                }

                OverseerDock(store, state, swarm, expanded, { expanded = it }, if (expanded) Modifier.height(third) else Modifier)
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
private fun Legend(swarm: Swarm, colours: Map<String?, Color>) {
    val items: @Composable () -> Unit = {
        for (group in swarm.groups) {
            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
                Dot(colours[group.id] ?: MyTheme.colors.textMuted)
                Label(group.name, style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
            }
        }

        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
            Canvas(Modifier.size(9.dp)) { drawPath(diamond(Offset(size.width / 2, size.height / 2), size.width / 2), MessengerWhite) }
            Label("Messenger", style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
        }
    }

    Row(Modifier.semantics { contentDescription = "Legend" }, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3), verticalAlignment = Alignment.CenterVertically) { items() }
}

@Composable
private fun SwarmGraph(store: Store, state: AppState, platform: Platform, swarm: Swarm, shown: Swarm, colours: Map<String?, Color>, selectedId: String?, onSelect: (String?) -> Unit, onRoute: (Route) -> Unit) {
    val colors = MyTheme.colors
    val density = LocalDensity.current
    val saved = remember { loadPositions(platform) }
    val structure = remember(swarm.agents.map { it.id }, swarm.edges) { swarm }
    val positions = remember(structure) {
        swarmLayout(structure, saved).also { laidOut ->
            saved.putAll(laidOut)
            savePositions(platform, saved)
        }
    }
    val select by rememberUpdatedState(onSelect)
    var zoom by remember { mutableFloatStateOf(1f) }
    var pan by remember { mutableStateOf(Offset.Zero) }
    var area by remember { mutableStateOf(IntSize.Zero) }
    val chosen = shown.agents.firstOrNull { it.id == selectedId }
    val shownPoints = shown.agents.mapNotNull { agent -> positions[agent.id]?.let { agent.id to it } }.toMap()
    val measurer = rememberTextMeasurer()
    val labelStyle = Tokens.Type.Meta.copy(textAlign = TextAlign.Center)
    val labelHalves = shown.agents.filter { it.id in shownPoints }.map { agent ->
        val text = measurer.measure(agent.name, labelStyle, constraints = Constraints(maxWidth = with(density) { NodeTarget.roundToPx() }), maxLines = 2)

        shownPoints.getValue(agent.id) to (text.size.width / 2f + with(density) { Tokens.Space.S1.toPx() })
    }
    val fit = fitOf(labelHalves, area, density.density)
    val scale = fit.scale * zoom

    fun screen(point: SwarmPoint): Offset = Offset(area.width / 2f + (point.x - fit.centre.x) * scale + pan.x, area.height / 2f + (point.y - fit.centre.y) * scale + pan.y)

    val maxMessages = max(shown.edges.maxOfOrNull { it.messages } ?: 1L, 1L)
    val kinds = shown.agents.associate { it.id to it.kind }

    Box(
        Modifier
            .fillMaxSize()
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
            .semantics { contentDescription = "Swarm graph" },
    ) {
        Canvas(Modifier.fillMaxSize()) {
            for (edge in shown.edges) {
                val a = shownPoints[edge.a] ?: continue
                val b = shownPoints[edge.b] ?: continue
                val start = screen(a)
                val end = screen(b)
                val middle = (start + end) / 2f
                val along = end - start
                val bend = if ((edge.a + edge.b).hashCode() % 2 == 0) 0.18f else -0.18f
                val control = middle + Offset(-along.y, along.x) * bend
                val width = 1f + 2.5f * ln(1f + edge.messages) / ln(1f + maxMessages)
                val tint = when {
                    kinds[edge.a] == OverseerKind || kinds[edge.b] == OverseerKind -> Gold.copy(alpha = 0.75f)
                    kinds[edge.a] == MessengerKind || kinds[edge.b] == MessengerKind -> MessengerWhite.copy(alpha = 0.8f)
                    else -> colors.textFaint.copy(alpha = 0.45f)
                }
                val path = Path().apply {
                    moveTo(start.x, start.y)
                    quadraticTo(control.x, control.y, end.x, end.y)
                }

                drawPath(path, tint, style = Stroke(width * density.density))
            }

            val byParent = shown.subagents.groupBy { it.parentId }

            for ((parentId, children) in byParent) {
                val parent = shownPoints[parentId] ?: continue
                val colour = colours[shown.agents.firstOrNull { it.id == parentId }?.groupId] ?: colors.textMuted

                for (index in children.indices) {
                    val around = swarmSubagentPoint(SwarmPoint(0f, 0f), index, children.size)
                    val at = screen(parent) + Offset(around.x, around.y) * density.density

                    drawCircle(colour, 3.5f * density.density, at)
                }
            }

            for (agent in shown.agents) {
                val point = shownPoints[agent.id] ?: continue
                val at = screen(point)
                val radius = nodeRadius(agent) * density.density

                when (agent.kind) {
                    MessengerKind -> drawPath(diamond(at, radius), MessengerWhite)
                    OverseerKind -> drawCircle(Gold, radius, at)
                    else -> drawCircle(colours[agent.groupId] ?: colors.textMuted, radius, at)
                }

                if (agent.id == selectedId) {
                    drawCircle(colors.text, radius + 3 * density.density, at, style = Stroke(1.5f * density.density))
                }
            }
        }

        for (agent in shown.agents) {
            val point = shownPoints[agent.id] ?: continue
            val at = screen(point)
            val radius = nodeRadius(agent)
            val on = agent.id == selectedId
            val offset = with(density) { IntOffset((at.x - NodeTarget.toPx() / 2).roundToInt(), (at.y - radius.dp.toPx()).roundToInt()) }

            Column(
                Modifier
                    .offset { offset }
                    .widthIn(max = NodeTarget)
                    .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, role = Role.Button, onClickLabel = "Select") {
                        if (agent.kind == OverseerKind && agent.assistantId != null) {
                            onRoute(Route.Assistant(agent.assistantId))
                        } else {
                            onSelect(agent.id)
                        }
                    }
                    .semantics {
                        contentDescription = agent.name
                        selected = on
                        stateDescription = agent.status
                    },
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Spacer(Modifier.size(NodeTarget, (radius * 2 + 4).dp))
                Label(agent.name, Modifier.background(colors.bgContent, ControlShape).padding(horizontal = Tokens.Space.S1), Tokens.Type.Meta.copy(textAlign = TextAlign.Center), colors.text, maxLines = 2)
            }
        }

        if (chosen != null) {
            SelectedAgent(store, state, chosen, colours, onRoute, Modifier.align(Alignment.TopStart).padding(Tokens.Space.S3))
        }
    }
}

private val NodeTarget = 140.dp
private const val MinScale = 0.85f
private const val LabelAbove = 12f
private const val LabelBelow = 64f
private val OpeningZooms = listOf(1f, 1.05f, 1.1f, 1.15f, 1.2f, 1.25f, 1.3f)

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

private class Fit(val scale: Float, val centre: SwarmPoint)

private fun fitOf(labels: List<Pair<SwarmPoint, Float>>, area: IntSize, density: Float): Fit {
    val points = labels.map { it.first }

    if (points.isEmpty() || area.width == 0) {
        return Fit(density, SwarmPoint(0f, 0f))
    }

    val minX = points.minOf { it.x }
    val maxX = points.maxOf { it.x }
    val minY = points.minOf { it.y }
    val maxY = points.maxOf { it.y }
    val margin = 70f * density
    val width = max(maxX - minX, 1f)
    val height = max(maxY - minY, 1f)
    val fitting = min((area.width - 2 * margin) / width, (area.height - 2 * margin) / height)
    val scale = fitting.coerceIn(MinScale * density, 1.6f * density)

    val above = LabelAbove * density
    val below = LabelBelow * density

    val widest = labels.maxOf { it.second }

    if (width * scale + 2 * widest <= area.width && height * scale + above + below <= area.height) {
        return Fit(scale, SwarmPoint((minX + maxX) / 2, (minY + maxY) / 2))
    }

    val mass = SwarmPoint(points.sumOf { it.x.toDouble() }.toFloat() / points.size, points.sumOf { it.y.toDouble() }.toFloat() / points.size)

    return OpeningZooms.map { zoom ->
        val trial = scale * zoom
        val (shiftX, cutsX) = leastCuttingShift(labels.map { (point, half) -> area.width / 2f + (point.x - mass.x) * trial - half to area.width / 2f + (point.x - mass.x) * trial + half }, area.width.toFloat())
        val (shiftY, cutsY) = leastCuttingShift(points.map { area.height / 2f + (it.y - mass.y) * trial - above to area.height / 2f + (it.y - mass.y) * trial + below }, area.height.toFloat())

        (cutsX + cutsY) to Fit(trial, SwarmPoint(mass.x - shiftX / trial, mass.y - shiftY / trial))
    }.minBy { it.first }.second
}

private fun leastCuttingShift(spans: List<Pair<Float, Float>>, edge: Float): Pair<Float, Int> {
    fun cuts(shift: Float): Int = spans.count { (from, to) ->
        val start = from + shift
        val end = to + shift

        (start < 0f && end > 0f) || (start < edge && end > edge)
    }

    val reach = edge / 2
    var best = 0f
    var bestCuts = cuts(0f)
    var step = 2f

    while (step <= reach && bestCuts > 0) {
        for (shift in listOf(step, -step)) {
            val count = cuts(shift)

            if (count < bestCuts) {
                best = shift
                bestCuts = count
            }
        }

        step += 2f
    }

    return best to bestCuts
}

private fun loadPositions(platform: Platform): MutableMap<String, SwarmPoint> = platform.loadPreference(PositionsPreference)
    ?.let { runCatching { MyceliumJson.decodeFromString(MapSerializer(String.serializer(), SwarmPoint.serializer()), it) }.getOrNull() }
    .orEmpty()
    .toMutableMap()

private fun savePositions(platform: Platform, positions: Map<String, SwarmPoint>) {
    platform.savePreference(PositionsPreference, MyceliumJson.encodeToString(MapSerializer(String.serializer(), SwarmPoint.serializer()), positions))
}

@Composable
private fun SelectedAgent(store: Store, state: AppState, agent: SwarmAgent, colours: Map<String?, Color>, onRoute: (Route) -> Unit, modifier: Modifier) {
    val colors = MyTheme.colors
    val names = state.groups.mapValues { it.value.name }

    Column(
        modifier
            .widthIn(max = 320.dp)
            .background(colors.bgRaised, FloatShape)
            .padding(Tokens.Space.S3)
            .semantics { contentDescription = "Selected agent" },
        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            Dot(if (agent.kind == MessengerKind) MessengerWhite else colours[agent.groupId] ?: colors.textMuted)
            Label(agent.name, Modifier.semantics { heading() }, Tokens.Type.Title, maxLines = 1)
        }

        Label(swarmAgentPlace(agent, names), style = Tokens.Type.Meta, color = colors.textMuted)
        Label(agent.doing ?: agentStatusText(agent.status), style = Tokens.Type.Ui)

        state.swarmStopFailures[agent.id]?.let { RefusalLine(it) }

        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            agent.conversationId?.let { id ->
                MyButton({ onRoute(if (agent.assistantId != null) Route.Assistant(agent.assistantId) else Route.Chat(id)) }, text = "Open conversation", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
            }

            if (stoppable(agent)) {
                MyButton({ store.stopSwarmAgent(agent.id) }, text = "Stop", description = "Stop ${agent.name}", size = ButtonSize.Sm)
            }
        }
    }
}

private fun agentStatusText(status: String): String = when (status) {
    "working" -> "Working"
    "sleeping" -> "Sleeping"
    "waiting" -> "Waiting for spare quota"
    "paused" -> "Paused"
    "failed" -> "Stopped with an error"
    else -> "Idle"
}

@Composable
private fun OverseerDock(store: Store, state: AppState, swarm: Swarm, expanded: Boolean, onExpanded: (Boolean) -> Unit, modifier: Modifier) {
    val colors = MyTheme.colors
    val overseer = swarm.agents.firstOrNull { it.kind == OverseerKind }
    val assistant = overseer?.assistantId?.let { state.assistants[it] }
    val conversationId = assistant?.conversationId

    LaunchedEffect(conversationId) {
        conversationId?.let { store.load { store.open(it) } }
    }

    val events = conversationId?.let { state.events[it] }.orEmpty()
    val turns = remember(events) { buildThread(events).filter { it is ThreadItem.UserMessage || it is ThreadItem.AgentMessage } }
    val latest = remember(events) { events.lastOrNull { it.kind == EventKinds.TurnEnd || it.kind == EventKinds.AcpUpdate }?.createdAt }
    val reply = (turns.lastOrNull { it is ThreadItem.AgentMessage } as? ThreadItem.AgentMessage)?.text?.lineSequence()?.firstOrNull { it.isNotBlank() }

    Column(modifier.fillMaxWidth().background(colors.bgContent).semantics { contentDescription = "Overseer conversation" }) {
        Hairline()

        if (assistant == null) {
            Row(Modifier.fillMaxWidth().padding(Tokens.Space.S3), horizontalArrangement = Arrangement.Center) {
                MyButton({ store.act { store.createOverseer() } }, text = "Set up the overseer", variant = ButtonVariant.Outline)
            }

            return@Column
        }

        Column(Modifier.fillMaxWidth().widthIn(max = Tokens.Size.Measure).align(Alignment.CenterHorizontally).padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            if (expanded) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Label("Overseer", Modifier.weight(1f).semantics { heading() }, Tokens.Type.MetaStrong, colors.textMuted)
                    MyButton({ onExpanded(false) }, icon = MyIcon.ChevronDown, description = "Collapse", size = ButtonSize.Sm, muted = true)
                }

                val list = rememberLazyListState()

                LaunchedEffect(turns.size) {
                    if (turns.isNotEmpty()) {
                        list.scrollToItem(turns.size - 1)
                    }
                }

                LazyColumn(Modifier.weight(1f).fillMaxWidth(), list, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                    items(turns, key = { it.key }) { turn ->
                        when (turn) {
                            is ThreadItem.UserMessage -> Label(turn.text, Modifier.fillMaxWidth().background(colors.bgRaised, BlockShape).padding(Tokens.Space.S2), Tokens.Type.Ui)
                            is ThreadItem.AgentMessage -> Label(turn.text, Modifier.fillMaxWidth(), Tokens.Type.Ui)
                            else -> Unit
                        }
                    }
                }
            } else if (reply != null) {
                Row(Modifier.fillMaxWidth().clickable(role = Role.Button, onClickLabel = "Expand") { onExpanded(true) }, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                    Dot(Gold)
                    Label("Overseer${latest?.let { " · ${utcClock(it)} UTC" }.orEmpty()}: $reply", Modifier.weight(1f), Tokens.Type.Meta, colors.textMuted, maxLines = 1)
                }
            }

            var draft by remember { mutableStateOf(TextFieldValue("")) }
            val source = remember { MutableInteractionSource() }

            fun send() {
                if (draft.text.isBlank()) {
                    return
                }

                store.promptAssistant(assistant, draft.text)
                draft = TextFieldValue("")
                onExpanded(true)
            }

            Row(verticalAlignment = Alignment.Bottom) {
                MessageField(draft, { draft = it }, source, ::send, onPaste = { false }, onKey = { false }, Modifier.weight(1f), placeholder = "Ask the overseer to change the swarm")
                MyButton(::send, icon = MyIcon.Send, description = "Send", muted = true)
            }
        }
    }
}

@Composable
fun SwarmBoard(store: Store, state: AppState, groupFilter: String, onRoute: (Route) -> Unit, modifier: Modifier = Modifier) {
    val colors = MyTheme.colors
    val colours = groupColours(state.swarm)
    val posts = mycelium.state.swarmPostsIn(state.swarmPosts, groupFilter)
    var composing by rememberSaveable { mutableStateOf(false) }
    var draft by rememberSaveable { mutableStateOf("") }
    val list = rememberLazyListState()

    LaunchedEffect(Unit) {
        store.load { store.refreshSwarmPosts() }
    }

    LaunchedEffect(list) {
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
                    author?.kind == MessengerKind -> MessengerWhite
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

                    Label(post.text, Modifier.padding(top = Tokens.Space.S0_5), Tokens.Type.Ui)
                }
            }
        }
    }
}
