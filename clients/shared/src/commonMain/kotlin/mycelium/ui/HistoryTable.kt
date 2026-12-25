package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import mycelium.api.Conversation
import mycelium.state.ColumnAlign
import mycelium.state.KeepState
import mycelium.state.RowSelection

private val ActionWidth = 48.dp
private val SelectColumn = Col("", 40.dp, preferred = 40.dp)

private val MinColumnWidth = 56.dp

private val MaxColumnWidth = 600.dp

private val DefaultResizeStart = 120.dp

private val DefaultMaxColumnWidth = 240.dp

private enum class Naming { Save, Rename }

private fun shownColumns(layout: HistoryLayout): List<HistoryColumn> =
    HistoryColumn.entries.filter { it == HistoryColumn.Title || it in layout.columns }

private fun cellText(entry: HistoryEntry, column: HistoryColumn, stamp: (String, Boolean) -> String): String = when (column) {
    HistoryColumn.Title -> entry.conversation.title
    HistoryColumn.Project -> entry.project
    HistoryColumn.Node -> entry.node
    HistoryColumn.Agent -> entry.agent
    HistoryColumn.Model -> entry.conversation.model.orEmpty()
    HistoryColumn.Started -> stamp(entry.conversation.createdAt, false)
    HistoryColumn.LastActive -> stamp(entry.conversation.updatedAt, false)
    HistoryColumn.Turns -> usageCells(entry.usage)[0]
    HistoryColumn.Tokens -> usageCells(entry.usage)[1]
    HistoryColumn.Cost -> usageCells(entry.usage)[2]
    HistoryColumn.State -> entry.state
}

@Composable
private fun ToolbarMenu(text: String?, icon: MyIcon?, description: String, content: @Composable (close: () -> Unit) -> Unit) {
    var open by remember { mutableStateOf(false) }

    Box {
        MyButton(
            { open = true },
            text = text,
            icon = icon,
            description = description,
            trailingIcon = if (text != null) MyIcon.ChevronDown else null,
            size = ButtonSize.Sm,
            muted = true,
            selected = open,
        )

        if (open) {
            MenuPopup(onDismiss = { open = false }) {
                content { open = false }
            }
        }
    }
}

@Composable
private fun FilterMenu(allLabel: String, description: String, options: List<String>, selected: String?, onSelect: (String?) -> Unit) {
    if (options.size < 2 && selected == null) {
        return
    }

    ToolbarMenu(selected ?: allLabel, null, description) { close ->
        MenuItem(allLabel, onClick = { close(); onSelect(null) }, checked = selected == null)

        for (option in options) {
            MenuItem(option, onClick = { close(); onSelect(option) }, checked = option == selected)
        }
    }
}

@Composable
fun HistoryToolbar(
    layout: HistoryLayout,
    onLayout: (HistoryLayout) -> Unit,
    options: HistoryOptions,
    views: List<HistoryView>,
    onViews: (List<HistoryView>) -> Unit,
    activeView: String?,
    onActiveView: (String?) -> Unit,
    query: String,
    onQuery: (String) -> Unit,
) {
    var naming by remember { mutableStateOf<Naming?>(null) }
    val filters = layout.filters

    Column {
        FlowRow(
            Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
            verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            ListSearch(query, onQuery, "conversations")

            if (query.isNotBlank()) {
                return@FlowRow
            }

            Segmented(PastFilter.entries.map { it.label }, filters.state.label, { picked -> onLayout(layout.copy(filters = filters.copy(state = PastFilter.entries.first { it.label == picked }))) }, groupLabel = "State")
            FilterMenu("All projects", "Filter by project", options.projects, filters.project) { onLayout(layout.copy(filters = filters.copy(project = it))) }
            FilterMenu("All nodes", "Filter by node", options.nodes, filters.node) { onLayout(layout.copy(filters = filters.copy(node = it))) }
            FilterMenu("All agents", "Filter by agent", options.agents, filters.agent) { onLayout(layout.copy(filters = filters.copy(agent = it))) }

            ToolbarMenu(layout.grouping.label, null, "Group conversations") { close ->
                for (grouping in HistoryGrouping.entries) {
                    MenuItem(grouping.choice, onClick = { close(); onLayout(layout.copy(grouping = grouping)) }, checked = grouping == layout.grouping)
                }
            }

            ToolbarMenu(null, MyIcon.Sliders, "Choose columns") {
                for (column in HistoryColumn.entries.filter { it != HistoryColumn.Title }) {
                    val shown = column in layout.columns

                    MenuItem(
                        column.title,
                        onClick = { onLayout(layout.copy(columns = if (shown) layout.columns - column else layout.columns + column)) },
                        checked = shown,
                    )
                }
            }

            ToolbarMenu(activeView ?: "Views", null, "Views") { close ->
                for (view in views) {
                    MenuItem(
                        view.name,
                        onClick = {
                            close()
                            onLayout(view.layout)
                            onActiveView(view.name)
                        },
                        checked = view.name == activeView,
                    )
                }

                if (views.isNotEmpty()) {
                    Hairline()
                }

                MenuItem("Save view", onClick = { close(); naming = Naming.Save })

                if (activeView != null) {
                    MenuItem("Rename", onClick = { close(); naming = Naming.Rename })
                    MenuItem(
                        "Delete",
                        onClick = {
                            close()
                            onViews(deleteHistoryView(views, activeView))
                            onActiveView(null)
                        },
                    )
                }
            }
        }

        Hairline()
    }

    naming?.let { mode ->
        var name by remember(mode) { mutableStateOf(activeView.orEmpty()) }
        var problem by remember(mode) { mutableStateOf<String?>(null) }
        val confirm = {
            problem = historyViewNameProblem(views, name, activeView)

            if (problem == null) {
                val saved = name.trim()
                onViews(if (mode == Naming.Rename && activeView != null) renameHistoryView(views, activeView, saved) else saveHistoryView(views, saved, layout))
                onActiveView(saved)
                naming = null
            }
        }

        Dialog(onDismiss = { naming = null }) {
            Label(if (mode == Naming.Save) "Name this view" else "Rename view", Modifier.semantics { heading() }, Tokens.Type.Title)
            TextInput(name, { name = it; problem = null }, label = "View name", error = problem, onSubmit = confirm)

            FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                MyButton({ naming = null }, text = "Cancel", muted = true)
                MyButton(confirm, text = if (mode == Naming.Save) "Save view" else "Rename", variant = ButtonVariant.Primary)
            }
        }
    }
}

@Composable
internal fun SortHeader(title: String, direction: SortDirection?, numeric: Boolean, onSort: () -> Unit, modifier: Modifier = Modifier) {
    val colors = MyTheme.colors

    Row(
        modifier.pressable(
            onSort,
            description = "Sort by $title",
            shape = ControlShape,
            stateDescription = when (direction) {
                SortDirection.Ascending -> "Sorted ascending"
                SortDirection.Descending -> "Sorted descending"
                null -> null
            },
        ),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1, if (numeric) Alignment.End else Alignment.Start),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Label(title, Modifier.weight(1f, fill = false), Tokens.Type.MetaStrong, colors.textMuted, maxLines = 1)

        if (direction != null) {
            Icon(if (direction == SortDirection.Ascending) MyIcon.ArrowUp else MyIcon.ArrowDown, colors.textMuted, Tokens.Size.IconSm)
        }
    }
}

@Composable
private fun HeaderCell(column: HistoryColumn, sort: HistorySort, numeric: Boolean, onSort: () -> Unit, onResize: (Dp) -> Unit, onWidth: (Dp) -> Unit) {
    val density = LocalDensity.current

    Row(Modifier.fillMaxWidth().height(rowHeight()).onSizeChanged { onWidth(with(density) { it.width.toDp() }) }) {
        SortHeader(column.title, if (sort.column == column) sort.direction else null, numeric, onSort, Modifier.weight(1f).fillMaxHeight())

        ResizeHandle("Resize ${column.title} column", onMove = onResize)
    }
}

private sealed interface HistoryItem {
    class Heading(val group: HistoryGroup, val collapsed: Boolean) : HistoryItem

    class Row(val entry: HistoryEntry) : HistoryItem
}

private val NumericColumns = setOf(HistoryColumn.Turns, HistoryColumn.Tokens, HistoryColumn.Cost)
private val NarrowHidden = setOf(HistoryColumn.Node, HistoryColumn.Agent)
private val NarrowWidth = 900.dp

@Composable
fun HistoryTable(
    groups: List<HistoryGroup>,
    layout: HistoryLayout,
    onLayout: (HistoryLayout) -> Unit,
    widths: Map<HistoryColumn, Float>,
    onWidths: (Map<HistoryColumn, Float>) -> Unit,
    stamp: (String, Boolean) -> String,
    onOpen: (String) -> Unit,
    modifier: Modifier = Modifier,
    onNearEnd: (() -> Unit)? = null,
    selection: RowSelection? = null,
    onSelection: (RowSelection) -> Unit = {},
    bottomPadding: Dp = 0.dp,
    rowMenu: @Composable (Conversation) -> Unit,
) {
    val colors = MyTheme.colors
    val touch = LocalTouch.current
    val shown = shownColumns(layout)
    val measured = remember { mutableStateMapOf<HistoryColumn, Dp>() }
    var collapsed by remember(layout.grouping) { mutableStateOf(emptySet<String>()) }

    val items = groups.flatMap { group ->
        val isCollapsed = group.key in collapsed
        val heading = if (layout.grouping != HistoryGrouping.None) listOf(HistoryItem.Heading(group, isCollapsed)) else emptyList()

        heading + if (isCollapsed) emptyList() else group.rows.map { HistoryItem.Row(it) }
    }

    val order = items.mapNotNull { (it as? HistoryItem.Row)?.entry?.conversation?.id }
    val lead = if (selection != null) 1 else 0
    val dataColumns = if (touch) {
        listOf(Col(HistoryColumn.Title.title, 120.dp, weight = 1f), ActionColumn)
    } else {
        shown.map { column ->
            val stored = widths[column]?.dp

            when {
                column == HistoryColumn.Title -> Col(column.title, stored ?: 120.dp, weight = 1f)
                stored != null -> Col(column.title, stored, preferred = stored, numeric = column in NumericColumns, priority = if (column in NarrowHidden) 1 else 0)
                else -> Col(column.title, MinColumnWidth, max = DefaultMaxColumnWidth, numeric = column in NumericColumns, priority = if (column in NarrowHidden) 1 else 0)
            }
        } + Col("", ActionWidth, preferred = ActionWidth, align = ColumnAlign.End)
    }
    val columns = (if (selection != null) listOf(SelectColumn) else emptyList()) + dataColumns

    Column(modifier) {
        Table(
            columns,
            items.size,
            { index, position ->
                when (val item = items[index]) {
                    is HistoryItem.Heading -> TableCell.Text("")
                    is HistoryItem.Row -> {
                        val entry = item.entry
                        val row = entry.conversation

                        val column = position - lead

                        if (position == columns.lastIndex) {
                            TableCell.Slot { rowMenu(row) }
                        } else if (selection != null && position == 0) {
                            TableCell.Slot("", Tokens.Size.ControlMd) {
                                Checkbox(
                                    row.id in selection.ids,
                                    "Select ${row.title}",
                                    { onSelection(selection.toggle(row.id)) },
                                    checkedState = "Selected",
                                    uncheckedState = "Not selected",
                                    onRangeToggle = { onSelection(selection.toggleRange(order, row.id)) },
                                )
                            }
                        } else if (column == 0) {
                            TableCell.Slot(if (row.archivedAt != null) "${row.title} Archived" else row.title) {
                                Column(
                                    Modifier
                                        .pressable({ onOpen(row.id) }, role = Role.Button, description = "Open ${row.title}", shape = ControlShape)
                                        .padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1),
                                    verticalArrangement = Arrangement.Center,
                                ) {
                                    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                                        Label(row.title, Modifier.weight(1f, fill = false), maxLines = 1)

                                        if (row.archivedAt != null) {
                                            Tag("Archived")
                                        }
                                    }

                                    if (touch) {
                                        Label(
                                            (listOf(entry.project, entry.agent, entry.node, stamp(row.updatedAt, false)) + usageCells(entry.usage).drop(1)).filter { it.isNotEmpty() && it != "Not reported" }.joinToString("  ·  "),
                                            style = Tokens.Type.Meta,
                                            color = colors.textMuted,
                                            maxLines = 1,
                                        )
                                    }
                                }
                            }
                        } else {
                            TableCell.Text(cellText(entry, shown[column], stamp), color = colors.textMuted)
                        }
                    }
                }
            },
            modifier = Modifier.weight(1f, fill = false),
            header = !touch,
            lazy = true,
            fill = true,
            card = false,
            rowKey = { index ->
                when (val item = items[index]) {
                    is HistoryItem.Heading -> "group:${item.group.key}"
                    is HistoryItem.Row -> item.entry.conversation.id
                }
            },
            headerCell = { position ->
                val column = shown.getOrNull(position - lead)

                if (selection != null && position == 0) {
                    val all = selection.state(order)

                    TableCell.Slot("", Tokens.Size.ControlMd) {
                        Checkbox(
                            all == KeepState.All,
                            "Select all shown",
                            { onSelection(selection.toggleAll(order)) },
                            checkedState = "Selected",
                            uncheckedState = "Not selected",
                            partly = all == KeepState.Some,
                            partlyState = "Some selected",
                        )
                    }
                } else if (column == null) {
                    TableCell.Text("")
                } else {
                    TableCell.Slot(column.title, Tokens.Size.IconSm + Tokens.Space.S1 + Tokens.Space.S2) {
                        HeaderCell(
                            column,
                            layout.sort,
                            numeric = column in NumericColumns,
                            onSort = { onLayout(layout.copy(sort = layout.sort.after(column))) },
                            onResize = { delta ->
                                val current = widths[column] ?: (measured[column] ?: DefaultResizeStart).value
                                onWidths(widths + (column to (current + delta.value).coerceIn(MinColumnWidth.value, MaxColumnWidth.value)))
                            },
                            onWidth = { if (measured[column] != it) measured[column] = it },
                        )
                    }
                }
            },
            rowSpan = { index ->
                val item = items[index]

                if (item is HistoryItem.Heading) {
                    @Composable { GroupHeading(item.group, item.collapsed) { collapsed = if (item.collapsed) collapsed - item.group.key else collapsed + item.group.key } }
                } else {
                    null
                }
            },
            rowModifier = { index ->
                when (val item = items[index]) {
                    is HistoryItem.Row -> Modifier.hoverHighlight(selected = selection != null && item.entry.conversation.id in selection.ids)
                    else -> Modifier
                }
            },
            narrowBreakpoint = NarrowWidth,
            onNearEnd = onNearEnd,
            bottomPadding = bottomPadding,
        )

        if (items.isEmpty()) {
            Label("No past conversations match.", Modifier.padding(Tokens.Space.S4), color = colors.textMuted)
        }
    }
}

@Composable
private fun GroupHeading(group: HistoryGroup, isCollapsed: Boolean, onToggle: () -> Unit) {
    val colors = MyTheme.colors

    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = rowHeight())
            .background(colors.bgPanel)
            .pressable(
                onToggle,
                description = "${if (isCollapsed) "Expand" else "Collapse"} ${group.label}",
                shape = ControlShape,
                stateDescription = if (isCollapsed) "Collapsed" else "Expanded",
            )
            .padding(horizontal = Tokens.Space.S3),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(if (isCollapsed) MyIcon.ChevronRight else MyIcon.ChevronDown, colors.textMuted, Tokens.Size.IconSm)
        Label(group.label, style = Tokens.Type.UiStrong, maxLines = 1)

        if (group.rows.size > 1) {
            Label(group.rows.size.toString(), style = Tokens.Type.Meta, color = colors.textMuted)
        }
    }
}
