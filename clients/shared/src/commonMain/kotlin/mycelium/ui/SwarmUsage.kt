package mycelium.ui

import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt
import mycelium.Platform
import mycelium.api.Swarm
import mycelium.api.SwarmFlag
import mycelium.api.SwarmUsage
import mycelium.api.SwarmUsageRow
import mycelium.state.MessengerKind
import mycelium.state.OverseerKind
import mycelium.state.Store
import mycelium.state.formatTokens
import mycelium.state.inGroup
import mycelium.state.percentOf
import mycelium.state.swarmAgentsIn

private const val SortPreference = "swarm-usage-sort"
private const val AttentionPercent = 80
private const val NeverFailed = Int.MAX_VALUE
private const val None = "–"
private val FailedFlags = setOf("repeated_error", "hot_loop")
private val GroupDot = 10.dp
private val FlagDot = 8.dp
private val MeterMin = 200.dp
private val NarrowTable = 760.dp

enum class SwarmUsageColumn(val title: String, val sortedBy: String, val col: Col) {
    Agent("Agent", "name", Col("Agent", 140.dp, weight = 1f)),
    Runner("Runner", "runner", Col("Runner", 72.dp)),
    State("State", "state", Col("State", 56.dp)),
    FiveMinutes("5 min", "tokens in the last 5 minutes", Col("5 min", 40.dp, numeric = true, priority = 1)),
    Hour("1 h", "tokens in the last hour", Col("1 h", 40.dp, numeric = true)),
    Day("24 h", "tokens in the last 24 hours", Col("24 h", 40.dp, numeric = true, priority = 1)),
    Turn("Turn", "length of the current turn", Col("Turn", 48.dp, numeric = true)),
    Commits("Commits 1 h", "commits in the last hour", Col("Commits 1 h", 40.dp, numeric = true, priority = 1)),
    Attention("Attention", "what needs attention", Col("Attention", 96.dp)),
}

data class SwarmUsageSort(val column: SwarmUsageColumn = SwarmUsageColumn.Hour, val direction: SortDirection = SortDirection.Descending) {
    fun toggled(clicked: SwarmUsageColumn): SwarmUsageSort =
        SwarmUsageSort(clicked, if (column == clicked && direction == SortDirection.Ascending) SortDirection.Descending else SortDirection.Ascending)
}

fun loadSwarmUsageSort(platform: Platform): SwarmUsageSort {
    val parts = platform.loadPreference(SortPreference)?.split(' ').orEmpty()
    val column = SwarmUsageColumn.entries.firstOrNull { it.name == parts.getOrNull(0) }
    val direction = SortDirection.entries.firstOrNull { it.name == parts.getOrNull(1) }

    return if (column == null || direction == null) SwarmUsageSort() else SwarmUsageSort(column, direction)
}

fun saveSwarmUsageSort(platform: Platform, sort: SwarmUsageSort) = platform.savePreference(SortPreference, "${sort.column.name} ${sort.direction.name}")

private fun severity(row: SwarmUsageRow): Int = when {
    row.flags.isEmpty() -> 0
    row.flags.any { it.kind in FailedFlags } -> 2
    else -> 1
}

private fun sorted(rows: List<SwarmUsageRow>, sort: SwarmUsageSort): List<SwarmUsageRow> {
    val byColumn: Comparator<SwarmUsageRow> = when (sort.column) {
        SwarmUsageColumn.Agent -> compareBy { it.name.lowercase() }
        SwarmUsageColumn.Runner -> compareBy { it.runner.label.lowercase() }
        SwarmUsageColumn.State -> compareBy { it.state }
        SwarmUsageColumn.FiveMinutes -> compareBy { it.tokensFiveMinutes }
        SwarmUsageColumn.Hour -> compareBy { it.tokensHour }
        SwarmUsageColumn.Day -> compareBy { it.tokensDay }
        SwarmUsageColumn.Turn -> compareBy { it.turnSeconds }
        SwarmUsageColumn.Commits -> compareBy { it.commitsHour }
        SwarmUsageColumn.Attention -> compareBy { severity(it) }
    }
    val directed = if (sort.direction == SortDirection.Descending) byColumn.reversed() else byColumn

    return rows.sortedWith(directed.thenBy { it.name.lowercase() })
}

private fun rowsIn(rows: List<SwarmUsageRow>, swarm: Swarm, filter: String): List<SwarmUsageRow> {
    val known = swarm.agents.map { it.id }.toSet()
    val shown = swarmAgentsIn(swarm, filter).map { it.id }.toSet()

    return rows.filter { if (it.agentId in known) it.agentId in shown else inGroup(it.groupId, filter) }
}

private fun stateText(state: String): String = state.replaceFirstChar { it.uppercase() }

private fun turnText(seconds: Long?): String = when {
    seconds == null -> None
    seconds < 3600 -> "${seconds / 60} min"
    else -> "${seconds / 3600} h ${seconds % 3600 / 60} min"
}

private class RowOrder(var ids: List<String> = emptyList())

@Composable
fun SwarmUsageView(store: Store, usage: SwarmUsage?, swarm: Swarm, groupFilter: String, colours: Map<String?, Color>, sort: SwarmUsageSort, onSort: (SwarmUsageSort) -> Unit, selectedId: String?, onSelect: (String) -> Unit, phone: Boolean) {
    LaunchedEffect(Unit) { store.followSwarmUsage() }

    if (usage == null) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Label("Loading usage", color = MyTheme.colors.textMuted)
        }

        return
    }

    val source = remember { MutableInteractionSource() }
    val hovered by source.collectIsHoveredAsState()
    val order = remember(sort) { RowOrder() }
    val latest = sorted(rowsIn(usage.rows, swarm, groupFilter), sort)
    val places = if (hovered) order.ids.withIndex().associate { it.value to it.index } else emptyMap()
    val rows = latest.sortedBy { places[it.agentId] ?: places.size }
    val groupNames = swarm.groups.associate { it.id to it.name }

    SideEffect { order.ids = rows.map { it.agentId } }

    fun place(row: SwarmUsageRow): String = when (row.kind) {
        MessengerKind -> "Messengers"
        OverseerKind -> "Swarm"
        else -> groupNames[row.groupId] ?: "No group"
    }

    fun describe(row: SwarmUsageRow): String =
        (listOf(row.name, place(row), row.runner.label, stateText(row.state), "${formatTokens(row.tokensHour)} tokens in the last hour") + row.flags.map { it.text }).joinToString(", ")

    val edge = if (phone) Tokens.Space.S3 else Tokens.Space.S4

    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = edge, vertical = Tokens.Space.S3).testTag("swarm-usage"),
        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3),
    ) {
        Meters(usage)

        when {
            rows.isEmpty() -> Label("No agents", color = MyTheme.colors.textMuted)
            phone -> for (row in rows) {
                AgentCard(row, colours, describe(row), row.agentId == selectedId) { onSelect(row.agentId) }
            }

            else -> Table(
                SwarmUsageColumn.entries.map { it.col },
                rows.size,
                { index, position -> usageCell(rows[index], SwarmUsageColumn.entries[position], ::place, colours) },
                Modifier.fillMaxWidth().hoverable(source),
                lazy = false,
                onRow = { onSelect(rows[it].agentId) },
                rowDescription = { describe(rows[it]) },
                rowSelected = { rows[it].agentId == selectedId },
                narrowBreakpoint = NarrowTable,
                headerCell = { position ->
                    val column = SwarmUsageColumn.entries[position]

                    TableCell.Slot(column.title, Tokens.Size.IconSm + Tokens.Space.S1) {
                        SortHeader(column.title, sort.direction.takeIf { sort.column == column }, column.col.numeric, { onSort(sort.toggled(column)) }, Modifier.height(rowHeight()))
                    }
                },
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Meters(usage: SwarmUsage) {
    val budget = usage.budget
    val windows = usage.windows.mapNotNull { window ->
        window.fiveHourPercent?.roundToInt()?.let { Triple("${window.label} · 5-hour", "$it%", it) }
    }

    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S6), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
        for ((title, value, percent) in listOf(Triple("Swarm today", "${formatTokens(budget.usedToday)} of ${formatTokens(budget.dailyTokens)}", percentOf(budget.usedToday, budget.dailyTokens))) + windows) {
            Column(Modifier.weight(1f).widthIn(min = MeterMin), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5)) {
                Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                    Label(title, Modifier.weight(1f), Tokens.Type.Meta, maxLines = 1)
                    Label(value, style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
                }

                Meter(percent, "$title, $value", attention = percent >= AttentionPercent, failedFrom = NeverFailed)
            }
        }
    }
}

private fun usageCell(row: SwarmUsageRow, column: SwarmUsageColumn, place: (SwarmUsageRow) -> String, colours: Map<String?, Color>): TableCell = when (column) {
    SwarmUsageColumn.Agent -> TableCell.Slot(maxOf(row.name, place(row), compareBy { it.length }), GroupDot + Tokens.Space.S2) {
        Row(Modifier.padding(vertical = Tokens.Space.S1_5), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            Dot(agentColour(row, colours), size = GroupDot)

            Column {
                Label(row.name, maxLines = 1)
                Label(place(row), style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
            }
        }
    }

    SwarmUsageColumn.Runner -> TableCell.Text(row.runner.label, Tokens.Type.Meta)
    SwarmUsageColumn.State -> TableCell.Text(stateText(row.state), Tokens.Type.Meta)
    SwarmUsageColumn.FiveMinutes -> TableCell.Text(formatTokens(row.tokensFiveMinutes))
    SwarmUsageColumn.Hour -> TableCell.Text(formatTokens(row.tokensHour))
    SwarmUsageColumn.Day -> TableCell.Text(formatTokens(row.tokensDay))
    SwarmUsageColumn.Turn -> TableCell.Text(turnText(row.turnSeconds))
    SwarmUsageColumn.Commits -> TableCell.Text(row.commitsHour?.toString() ?: None)
    SwarmUsageColumn.Attention -> TableCell.Slot(row.flags.maxByOrNull { it.text.length }?.text.orEmpty(), FlagDot + Tokens.Space.S1_5) { Flags(row.flags) }
}

@Composable
private fun agentColour(row: SwarmUsageRow, colours: Map<String?, Color>): Color = when (row.kind) {
    MessengerKind -> messengerColour()
    OverseerKind -> Gold
    else -> colours[row.groupId] ?: MyTheme.colors.textMuted
}

@Composable
private fun Flags(flags: List<SwarmFlag>) {
    Column {
        for (flag in flags) {
            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
                Dot(if (flag.kind in FailedFlags) MyTheme.colors.statusFailed else MyTheme.colors.statusAttention, size = FlagDot)
                Label(flag.text, style = Tokens.Type.Meta, maxLines = 1)
            }
        }
    }
}

@Composable
private fun AgentCard(row: SwarmUsageRow, colours: Map<String?, Color>, description: String, on: Boolean, onSelect: () -> Unit) {
    Column(
        Modifier
            .fillMaxWidth()
            .pressable(onSelect, description = description, shape = BlockShape, base = MyTheme.colors.bgPanel, selected = on)
            .semantics { selected = on }
            .padding(Tokens.Space.S3),
        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            Dot(agentColour(row, colours), size = GroupDot)
            Label(row.name, Modifier.weight(1f), Tokens.Type.UiStrong, maxLines = 1)
            Label("${formatTokens(row.tokensHour)} in 1 h", maxLines = 1)
        }

        Label(stateText(row.state), Modifier.padding(start = GroupDot + Tokens.Space.S2), Tokens.Type.Meta, MyTheme.colors.textMuted, maxLines = 1)

        if (row.flags.isNotEmpty()) {
            Box(Modifier.padding(start = GroupDot + Tokens.Space.S2)) { Flags(row.flags) }
        }
    }
}
