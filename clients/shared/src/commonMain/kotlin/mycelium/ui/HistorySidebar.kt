package mycelium.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import mycelium.Platform
import mycelium.state.AppState
import mycelium.state.Store

private const val HistoryMemoryOwner = "history"

class HistoryMemory(columns: List<HistoryColumn>) {
    var layout by mutableStateOf(HistoryLayout(columns = columns))
    var query by mutableStateOf("")
    var options by mutableStateOf(HistoryOptions(emptyList(), emptyList(), emptyList()))
}

fun historyMemory(store: Store, platform: Platform?): HistoryMemory =
    store.heldState.of(HistoryMemoryOwner) { HistoryMemory(decodeHistoryColumns(platform?.loadPreference(HistoryColumnsPreference))) }

private val PastFilter.icon: MyIcon
    get() = when (this) {
        PastFilter.All -> MyIcon.Chat
        PastFilter.Done -> MyIcon.CircleCheck
        PastFilter.Archived -> MyIcon.Archive
    }

@Composable
fun HistorySidebar(store: Store, state: AppState, onRoute: (Route) -> Unit, modifier: Modifier = Modifier) {
    val memory = historyMemory(store, LocalPlatform.current)
    val filters = memory.layout.filters
    val projects = (memory.options.projects + listOfNotNull(filters.project)).distinct()
    val nodes = (memory.options.nodes + listOfNotNull(filters.node)).distinct()

    fun show(chosen: HistoryFilters) {
        memory.layout = memory.layout.copy(filters = chosen)
        memory.query = ""
        onRoute(Route.Archive)
    }

    TabSidebar(modifier) {
        for (past in PastFilter.entries) {
            SidebarItem(past.label, past.icon, filters.state == past, { show(filters.copy(state = past)) })
        }

        if (projects.isNotEmpty()) {
            SidebarHeading("Projects")
        }

        for (project in projects) {
            val selected = filters.project == project

            SidebarProject(project, state.projects.values, selected, { show(filters.copy(project = project.takeUnless { selected })) })
        }

        if (nodes.isNotEmpty()) {
            SidebarHeading("Nodes")
        }

        for (node in nodes) {
            val selected = filters.node == node

            SidebarItem(node, MyIcon.Desktop, selected, { show(filters.copy(node = node.takeUnless { selected })) })
        }
    }
}
