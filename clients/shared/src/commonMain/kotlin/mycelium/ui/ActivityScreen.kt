package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import mycelium.api.Activity
import mycelium.api.ActivityRow
import mycelium.state.ActivityRanges
import mycelium.state.AppState
import mycelium.state.Store
import mycelium.state.EstimateNote
import mycelium.state.agentName
import mycelium.state.estimateUsage
import mycelium.state.formatCo2
import mycelium.state.formatEnergy
import mycelium.state.formatTreeDays
import mycelium.state.formatWater
import mycelium.state.dayLabel
import mycelium.state.inGroup
import mycelium.state.formatCost
import mycelium.state.formatDuration
import mycelium.state.formatTokens
import mycelium.state.tokensPerHourSummary
import mycelium.state.tokensPerHourTitle
import mycelium.state.usageNotice

private val Columns = listOf(TableColumn("", 2f), TableColumn("Turns", 0.7f, numeric = true), TableColumn("Tokens", 0.9f, numeric = true), TableColumn("API equivalent", 1.1f, numeric = true), TableColumn("Time working", 1.1f, numeric = true))

private fun rowCells(row: ActivityRow, name: String = row.name): List<String> =
    listOf(name, row.turns.toString(), if (row.reportedTurns == 0L) "Not reported" else formatTokens(row.tokens), formatCost(row.costUsd), formatDuration(row.workingMs))

@Composable
@OptIn(ExperimentalLayoutApi::class)
fun ActivityScreen(store: Store, state: AppState, section: ActivitySection, onOpenConversation: (String) -> Unit) {
    val colors = MyTheme.colors
    var range by remember { mutableStateOf(ActivityRanges[1].second) }
    var activity by remember { mutableStateOf<Activity?>(null) }
    val latestChange = state.conversations.values.maxOfOrNull { it.updatedAt }
    val groupFilter = LocalGroupFilter.current

    LaunchedEffect(range, latestChange) {
        store.act { activity = store.api.activity(range) }
    }

    Column(Modifier.fillMaxSize()) {
        Bar {
            OpenListButton("Activity sections")
            BarTitle("Activity")
            Box(Modifier.weight(1f))
            Segmented(ActivityRanges.map { it.first }, ActivityRanges.first { it.second == range }.first, { label -> range = ActivityRanges.first { it.first == label }.second }, groupLabel = "Time range")
        }

        val loaded = activity

        if (loaded == null) {
            Label("Loading activity.", Modifier.padding(Tokens.Space.S4), color = colors.textMuted)

            return@Column
        }

        Column(Modifier.weight(1f).fillMaxWidth().verticalScrollWithBar().padding(Tokens.Space.S4), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
            if (loaded.totals.turns == 0L) {
                Label("No turns in this range yet.", color = colors.textMuted)

                return@Column
            }

            when (section) {
                ActivitySection.Overview -> {
                    val estimate = estimateUsage(loaded.totals)
                    val reported = loaded.totals.reportedTurns > 0

                    FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
                        Kpi("Tokens", if (reported) formatTokens(loaded.totals.tokens) else "Not reported", kpiSlot(), caption = "${loaded.totals.turns} turns, ${formatDuration(loaded.totals.workingMs)} working")
                        Kpi("API equivalent", formatCost(loaded.totals.costUsd), kpiSlot(), caption = if (loaded.totals.costEstimated) "partly estimated from list prices, not billed on a subscription" else "as the agents report it, not billed on a subscription")
                        Kpi("Energy and water", if (reported) formatEnergy(estimate.energyWh) else "Not reported", kpiSlot(), caption = if (reported) formatWater(estimate.waterMl) else null)
                        Kpi("Forest", if (reported) formatTreeDays(estimate.treeDays) else "Not reported", kpiSlot(), caption = if (reported) formatCo2(estimate.co2Grams) else null)
                    }

                    Label(EstimateNote, style = Tokens.Type.Meta, color = colors.textMuted)

                    usageNotice(loaded)?.let { Label(it, color = colors.textMuted) }

                    Column(Modifier.fillMaxWidth().background(colors.bgPanel, BlockShape).padding(Tokens.Space.S3), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                        Label(tokensPerHourTitle(loaded.range), Modifier.semantics { heading() }, Tokens.Type.Meta, colors.textMuted)
                        BarChart((if (loaded.range == "all") loaded.days else loaded.hours).map { it.tokens }, "${tokensPerHourTitle(loaded.range)}. ${tokensPerHourSummary(loaded)}")
                        Label(tokensPerHourSummary(loaded), style = Tokens.Type.Meta, color = colors.textMuted)
                    }

                    val busyDays = loaded.days.filter { it.turns > 0 }.reversed()

                    DataTable("Days", Columns.withTitle("Day"), busyDays.map { rowCells(it, dayLabel(it.key)) }, "No turns on these days.")
                    DataTable("Agents", Columns.withTitle("Agent"), loaded.agents.map { rowCells(it, agentName(it.name)) }, "No agents in this range.")
                    DataTable("Models", Columns.withTitle("Model").let { listOf(it.first().copy(rigid = true)) + it.drop(1) }, loaded.models.map { rowCells(it) }, "No models in this range.")
                }
                ActivitySection.Projects -> DataTable("Projects", Columns.withTitle("Project"), loaded.projects.filter { inGroup(state.projects[it.key]?.groupId, groupFilter) }.map { rowCells(it) }, "No projects in this range.")
                ActivitySection.Nodes -> DataTable("Nodes", Columns.withTitle("Node"), loaded.nodes.map { rowCells(it) }, "No nodes in this range.")
                ActivitySection.Conversations -> {
                    val shown = loaded.conversations.filter { inGroup(state.conversations[it.key]?.groupId, groupFilter) }

                    DataTable(
                        "Conversations",
                        Columns.withTitle("Conversation"),
                        shown.map { rowCells(it) },
                        "No conversations in this range.",
                        onRow = { onOpenConversation(shown[it].key) },
                        rowDescription = { "Open ${shown[it].name}" },
                    )
                }
            }
        }
    }
}

private fun List<TableColumn>.withTitle(title: String): List<TableColumn> = listOf(first().copy(title = title)) + drop(1)
