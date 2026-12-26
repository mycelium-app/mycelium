package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import mycelium.api.ActionBlock
import mycelium.api.ActionLog
import mycelium.api.ActionRedact
import mycelium.api.FirewallAllowance
import mycelium.api.FirewallEvent
import mycelium.api.WayIncoming
import mycelium.api.WayOutgoing
import mycelium.state.AppState
import mycelium.state.FirewallFilter
import mycelium.state.FirewallMask
import mycelium.state.Store
import mycelium.state.allowanceFor
import mycelium.state.eventsFor
import mycelium.state.everyAgent
import mycelium.state.inGroup
import mycelium.state.matchParts
import mycelium.state.saved
import mycelium.state.utcStamp

private const val FirewallEventsList = "firewall-events"
private const val AnyChoice = "All"
private const val MaskTint = 0.3f
private val WayFilters = listOf(AnyChoice to null, "Outgoing" to WayOutgoing, "Incoming" to WayIncoming)
private val ActionFilters = listOf(AnyChoice to null, "Blocked" to ActionBlock, "Redacted" to ActionRedact, "Logged" to ActionLog)
private val DetailWidth = 320.dp
private val DetailBesideFrom = 840.dp
private val RoomyFrom = 1000.dp
private val FiltersInBarFrom = 640.dp

internal data class FirewallAgent(val name: String, val groupId: String?)

internal fun agentOf(assistantId: String?, conversationId: String?, state: AppState, otherwise: String = ""): FirewallAgent {
    val assistant = assistantId?.let { state.assistants[it] }
    val conversation = conversationId?.let { state.conversations[it] }

    return FirewallAgent(assistant?.name ?: conversation?.title ?: otherwise.ifEmpty { "An agent" }, assistant?.groupId ?: conversation?.groupId)
}

internal fun actionDone(action: String): String = when (action) {
    ActionBlock -> "Blocked"
    ActionRedact -> "Redacted"
    else -> "Logged"
}

private fun eventTitle(event: FirewallEvent): String {
    val matched = event.label.replace(FirewallMask, "").trim()

    return when (event.action) {
        ActionBlock -> "$matched held back"
        ActionRedact -> "$matched redacted"
        else -> "$matched logged"
    }
}

@Composable
private fun actionColour(action: String): Color? = when (action) {
    ActionBlock -> MyTheme.colors.statusFailed
    ActionRedact -> MyTheme.colors.statusAttention
    else -> null
}

@Composable
internal fun ActionBadge(action: String) = Tag(actionDone(action), colour = actionColour(action))

@Composable
private fun matchText(label: String): AnnotatedString {
    val colors = MyTheme.colors
    val (named, value) = matchParts(label)
    val code = SpanStyle(fontFamily = LocalFonts.current.mono, fontSize = Tokens.Type.Code.fontSize)

    return buildAnnotatedString {
        withStyle(SpanStyle(color = colors.text)) {
            append(named)
            value?.let { withStyle(code) { append(it) } }
        }
    }
}

@Composable
internal fun AgentName(agent: FirewallAgent, colours: Map<String?, Color>, modifier: Modifier = Modifier) {
    Row(modifier, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
        Dot(colours[agent.groupId] ?: MyTheme.colors.textMuted, size = Tokens.Space.S2)
        Label(agent.name, maxLines = 1)
    }
}

@Composable
internal fun FirewallActivityScreen(store: Store, state: AppState, groupFilter: String) {
    val firewall by store.firewall.state.collectAsState()
    val loaded by store.loaded.collectAsState()
    val loadFailures by store.loadFailures.collectAsState()
    val colours = collectionGroupColours(store, state)
    var filter by remember { mutableStateOf(FirewallFilter()) }
    var selected by remember { mutableStateOf<String?>(null) }
    var sheetOpen by remember { mutableStateOf(false) }
    val events = firewall.eventsFor(filter).filter { inGroup(agentOf(it.assistantId, it.conversationId, state).groupId, groupFilter) }
    val current = events.firstOrNull { it.id == selected } ?: events.firstOrNull()
    val load = { store.load(FirewallEventsList) { store.firewall.refreshEvents(filter) } }

    LaunchedEffect(filter, state.streamOpenings) { load() }

    LaunchedEffect(current?.id) { selected = current?.id }

    val filters = @Composable {
        Segmented(WayFilters.map { it.first }, WayFilters.first { it.second == filter.way }.first, { label -> filter = filter.copy(way = WayFilters.first { it.first == label }.second) }, groupLabel = "Way")
        Segmented(ActionFilters.map { it.first }, ActionFilters.first { it.second == filter.action }.first, { label -> filter = filter.copy(action = ActionFilters.first { it.first == label }.second) }, groupLabel = "Action")
    }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val beside = !LocalTouch.current && maxWidth >= DetailBesideFrom
        val detailWidth = if (maxWidth < RoomyFrom) Tokens.Size.SidePanelMin else DetailWidth
        val filtersInBar = maxWidth >= FiltersInBarFrom

        Column(Modifier.fillMaxSize()) {
            Bar(gap = Tokens.Space.S4) {
                OpenListButton(FirewallSections)
                BarTitle("Activity")
                Spacer(Modifier.weight(1f))

                if (filtersInBar) {
                    filters()
                }
            }

            if (!filtersInBar) {
                FlowRow(
                    Modifier.fillMaxWidth().padding(start = Tokens.Space.S4, end = Tokens.Space.S4, top = Tokens.Space.S3),
                    horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                    verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                ) {
                    filters()
                }
            }

            if (events.isEmpty()) {
                if (FirewallEventsList in loadFailures) {
                    LoadFailedState("the firewall activity", load, Modifier.weight(1f).fillMaxWidth())
                } else {
                    Label(if (FirewallEventsList in loaded) "Nothing matched." else "Loading activity.", Modifier.padding(Tokens.Space.S4), color = MyTheme.colors.textMuted)
                }

                return@Column
            }

            Row(Modifier.weight(1f).fillMaxWidth()) {
                Column(
                    Modifier.weight(1f).fillMaxHeight().verticalScrollWithBar().padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S2),
                    verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3),
                ) {
                    EventsTable(events, state, colours, if (beside) current?.id else null) { event ->
                        selected = event.id
                        sheetOpen = !beside
                    }

                    if (filter in firewall.reached && filter !in firewall.complete) {
                        MyButton({ store.act { store.firewall.loadOlderEvents(filter) } }, text = "Show older events", variant = ButtonVariant.Outline)
                    }
                }

                if (beside && current != null) {
                    Column(Modifier.width(detailWidth).fillMaxHeight().background(MyTheme.colors.bgPanel).verticalScrollWithBar().padding(Tokens.Space.S4)) {
                        EventDetail(store, current, agentOf(current.assistantId, current.conversationId, state), colours, firewall.allowanceFor(current))
                    }
                }
            }
        }

        if (sheetOpen && !beside && current != null) {
            BottomSheet({ sheetOpen = false }) {
                Column(Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S2)) {
                    EventDetail(store, current, agentOf(current.assistantId, current.conversationId, state), colours, firewall.allowanceFor(current))
                }
            }
        }
    }
}

@Composable
private fun EventsTable(events: List<FirewallEvent>, state: AppState, colours: Map<String?, Color>, selectedId: String?, onSelect: (FirewallEvent) -> Unit) {
    val colors = MyTheme.colors
    val now = LocalClock.current.now()
    val agents = events.map { agentOf(it.assistantId, it.conversationId, state) }
    val matches = events.map { matchText(it.label) }
    val times = events.map { utcStamp(it.at, now).removeSuffix(" UTC") }

    Table(
        listOf(
            Col("UTC", 40.dp, rigid = true),
            Col("Way", 28.dp, priority = 1),
            Col("Agent", 96.dp, weight = 1f),
            Col("To or from", 96.dp, max = 220.dp, priority = 1),
            Col("Matched", 120.dp, priority = 1),
            Col("Action", 64.dp, rigid = true),
        ),
        events.size,
        { row, column ->
            val event = events[row]

            when (column) {
                0 -> TableCell.Text(times[row], Tokens.Type.Meta.copy(fontFeatureSettings = "tnum"), colors.textMuted)
                1 -> TableCell.Text(if (event.way == WayOutgoing) "Out" else "In", Tokens.Type.Meta, colors.textMuted)
                2 -> TableCell.Slot(agents[row].name, Tokens.Space.S2 + Tokens.Space.S1_5) { AgentName(agents[row], colours) }
                3 -> TableCell.Text(event.destination)
                4 -> TableCell.Rich(matches[row], Tokens.Type.Ui)
                else -> TableCell.Slot(actionDone(event.action), Tokens.Space.S3) { ActionBadge(event.action) }
            }
        },
        lazy = false,
        card = false,
        rowKey = { events[it].id },
        onRow = { onSelect(events[it]) },
        rowDescription = { "${events[it].label}, ${agents[it].name}, ${times[it]} UTC" },
        rowSelected = { events[it].id == selectedId },
    )
}

@Composable
private fun Field(name: String, content: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5)) {
        Label(name, style = Tokens.Type.Meta, color = MyTheme.colors.textMuted)
        content()
    }
}

@Composable
private fun EventDetail(store: Store, event: FirewallEvent, agent: FirewallAgent, colours: Map<String?, Color>, allowance: FirewallAllowance?) {
    val colors = MyTheme.colors
    val now = LocalClock.current.now()
    val code: TextStyle = Tokens.Type.Code.themed().copy(color = colors.text)
    val excerpt = buildAnnotatedString {
        event.excerpt.split(FirewallMask).forEachIndexed { index, part ->
            if (index > 0) {
                withStyle(SpanStyle(background = (actionColour(event.action) ?: colors.textMuted).copy(alpha = MaskTint))) { append(FirewallMask) }
            }

            append(part)
        }
    }

    Column(Modifier.fillMaxWidth().semantics { contentDescription = "Event details" }, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            ActionBadge(event.action)
            Label("${utcStamp(event.at, now)} · ${if (event.way == WayOutgoing) "outgoing" else "incoming"}", style = Tokens.Type.Meta, color = colors.textMuted)
        }

        Label(eventTitle(event), Modifier.semantics { heading() }, Tokens.Type.Title)
        Field("Agent") { AgentName(agent, colours) }
        Field("Request") { Label(event.request, style = Tokens.Type.Code) }
        Field("Rule") { Label(event.ruleName) }

        if (event.exception != null) {
            Field("Exception") { Label(event.exception, style = Tokens.Type.Code) }
        }

        Field("Where it matched") { BasicText(excerpt, style = code) }

        if (allowance != null) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2), itemVerticalAlignment = Alignment.CenterVertically) {
                StatusMark(if (allowance.once) "Allowed once" else if (allowance.everyAgent) "Allowed for all agents" else "Allowed for this agent", Tone.Done, MyIcon.Check, Modifier.semantics { liveRegion = LiveRegionMode.Polite })

                if (allowance.saved) {
                    MyButton({ store.firewall.stopAllowing(event.label, allowance) }, text = "Stop allowing", size = ButtonSize.Sm, muted = true)
                }
            }
        } else if (event.action != ActionLog) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                MyButton({ store.firewall.allow(event, once = true) }, text = "Allow once", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
                MyButton({ store.firewall.allow(event, once = false) }, text = "Allow for this agent", size = ButtonSize.Sm, muted = true)
            }
        }
    }
}
