package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import mycelium.state.AllGroups
import mycelium.state.inGroupFilter
import mycelium.state.projectName
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.semantics.Role
import androidx.compose.foundation.text.BasicText
import kotlinx.coroutines.delay
import kotlinx.serialization.Serializable
import mycelium.api.ActivityRow
import mycelium.api.Conversation
import mycelium.api.ConversationStatus
import mycelium.api.SearchHit
import mycelium.state.AppState
import mycelium.state.Store
import mycelium.state.formatCost
import mycelium.state.formatTokens
import mycelium.state.readOnly
import mycelium.state.RowAction
import mycelium.state.RowSelection
import mycelium.state.hiddenRows
import mycelium.state.withoutConversations

private const val DoneConversationsShown = 200
private const val ArchivedMatchesShown = 200
private const val SearchDebounceMillis = 250L

private const val HistoryColumnsPreference = "history-columns"

private const val HistoryWidthsPreference = "history-widths"

private const val HistoryViewsPreference = "history-views"

fun usageCells(usage: ActivityRow?): List<String> {
    val reported = usage != null && usage.reportedTurns > 0

    return listOf(
        (usage?.turns ?: 0).toString(),
        when {
            !reported -> "Not reported"
            usage!!.subagentTokens > 0 -> "${formatTokens(usage.tokens)} (${formatTokens(usage.subagentTokens)} in subagents)"
            else -> formatTokens(usage.tokens)
        },
        if (usage?.costUsd == null) "Not reported" else formatCost(usage.costUsd) + if (usage.costEstimated) " (estimated)" else "",
    )
}

fun hasTurns(conversation: Conversation, usage: Map<String, ActivityRow>?): Boolean =
    usage == null || conversation.status == ConversationStatus.Working || (usage[conversation.id]?.turns ?: 0) > 0

@Serializable
enum class PastFilter(val label: String) { All("All"), Done("Done"), Archived("Archived") }

fun pastConversations(current: Collection<Conversation>, archived: Collection<Conversation>, filter: PastFilter, query: String, group: String = AllGroups): List<Conversation> {
    val doneRows = current.filter { it.status == ConversationStatus.Done && it.archivedAt == null }
    val source = when (filter) {
        PastFilter.All -> current.filter { it.archivedAt == null } + archived
        PastFilter.Done -> doneRows
        PastFilter.Archived -> archived.toList()
    }

    return source
        .distinctBy { it.id }
        .filter { !it.readOnly && inGroupFilter(it, group) }
        .filter { query.isBlank() || it.title.contains(query.trim(), ignoreCase = true) }
        .sortedByDescending { it.updatedAt }
}

private const val PastList = "past conversations"

@Composable
fun ArchiveScreen(store: Store, state: AppState, onOpen: (String) -> Unit) {
    val colors = MyTheme.colors
    var archived by remember { mutableStateOf<List<Conversation>>(emptyList()) }
    var archivedNext by remember { mutableStateOf<String?>(null) }
    var loadingArchived by remember { mutableStateOf(false) }
    var filter by remember { mutableStateOf(PastFilter.All) }
    var query by remember { mutableStateOf("") }
    var usage by remember { mutableStateOf<Map<String, ActivityRow>?>(null) }
    var deleting by remember { mutableStateOf<List<Conversation>>(emptyList()) }
    var selection by remember { mutableStateOf(RowSelection()) }
    val pending by store.rowActions.pending.collectAsState()
    val hidden = hiddenRows(pending)
    val platform = LocalPlatform.current
    var layout by remember { mutableStateOf(HistoryLayout(columns = decodeHistoryColumns(platform?.loadPreference(HistoryColumnsPreference)))) }
    var widths by remember { mutableStateOf(decodeHistoryWidths(platform?.loadPreference(HistoryWidthsPreference))) }
    var views by remember { mutableStateOf(decodeHistoryViews(platform?.loadPreference(HistoryViewsPreference))) }
    var activeView by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(layout.columns) {
        platform?.savePreference(HistoryColumnsPreference, encodeHistoryColumns(layout.columns))
    }

    LaunchedEffect(widths) {
        delay(SearchDebounceMillis)
        platform?.savePreference(HistoryWidthsPreference, encodeHistoryWidths(widths))
    }

    val loadFailures by store.loadFailures.collectAsState()
    val load = {
        store.load(PastList) {
            val page = store.api.archivedPage()
            archived = page.conversations
            archivedNext = page.next
        }
    }
    val loadMoreArchived = {
        val next = archivedNext

        if (next != null && !loadingArchived) {
            loadingArchived = true
            store.act {
                try {
                    val page = store.api.archivedPage(next)
                    val held = archived.map { it.id }.toSet()
                    archived = archived + page.conversations.filter { it.id !in held }
                    archivedNext = page.next
                } finally {
                    loadingArchived = false
                }
            }
        }
    }

    LaunchedEffect(Unit) {
        load()
        store.loadConversationsWhere(status = "done", limit = DoneConversationsShown)
        store.act { usage = store.api.conversationUsage().associateBy { it.key } }
    }

    var hits by remember { mutableStateOf<List<SearchHit>?>(null) }
    var searchProblem by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(query) {
        if (query.isBlank()) {
            hits = null
            searchProblem = null

            return@LaunchedEffect
        }

        delay(SearchDebounceMillis)

        searchProblem = attempt { hits = store.api.search(query.trim()) }
        store.act {
            val found = store.api.conversationsWhere(query = query.trim(), archived = true, limit = ArchivedMatchesShown)
            val held = archived.map { it.id }.toSet()
            archived = archived + found.filter { it.id !in held }
        }
    }

    val filters = layout.filters
    val entries = pastConversations(state.withoutConversations(hidden).conversations.values, archived.filter { it.id !in hidden }, filters.state, query, LocalGroupFilter.current)
        .filter { hasTurns(it, usage) }
        .map { HistoryEntry(it, projectName(it.cwd), state.nodes[it.nodeId]?.name.orEmpty(), usage?.get(it.id)) }
    val groups = groupHistory(sortHistory(filterHistory(entries, filters), layout.sort), layout.grouping)
    val selected = (archived + state.conversations.values).distinctBy { it.id }.filter { it.id in selection.ids && it.id !in hidden }

    val touch = LocalTouch.current
    val stamp = timestamper()

    val setArchived = { rows: List<Conversation>, archiving: Boolean ->
        selection = RowSelection()
        store.setArchived(rows, archiving) { updated ->
            archived = if (archiving) archived + updated else archived.filter { it.id != updated.id }
        }
    }
    val delete = { rows: List<Conversation> ->
        selection = RowSelection()
        store.deleteConversations(rows) { id -> archived = archived.filter { it.id != id } }
    }

    if (deleting.isNotEmpty()) {
        val doomed = deleting
        val confirm = { deleting = emptyList(); delete(doomed) }

        if (doomed.size == 1) {
            DeleteConversationDialog(doomed.single().title, onDismiss = { deleting = emptyList() }, onConfirm = confirm)
        } else {
            DeleteConversationsDialog(doomed.size, onDismiss = { deleting = emptyList() }, onConfirm = confirm)
        }
    }

    Column(
        Modifier.fillMaxSize().onPreviewKeyEvent { event ->
            val clears = event.type == KeyEventType.KeyDown && event.key == Key.Escape && selection.ids.isNotEmpty()

            if (clears) {
                selection = RowSelection()
            }

            clears
        },
    ) {
        Bar {
            OpenListButton()
            BarTitle("Past conversations")
        }

        HistoryToolbar(
            layout,
            { layout = it },
            historyOptions(entries),
            views,
            { views = it; platform?.savePreference(HistoryViewsPreference, encodeHistoryViews(it)) },
            activeView,
            { activeView = it },
            query,
            { query = it },
        )

        val found = hits

        if (query.isNotBlank() && found != null) {
            val list = rememberLazyListState()

            LazyColumn(Modifier.weight(1f).fillMaxWidth().scrollbar(list), list) {
                if (found.isEmpty()) {
                    item(key = "empty") {
                        Label("No conversations match that search.", Modifier.padding(Tokens.Space.S4), color = colors.textMuted)
                    }
                }

                items(found, key = { it.conversationId }) { hit ->
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .pressable({ onOpen(hit.conversationId) }, role = Role.Button, description = "Open ${hit.title}", shape = ControlShape)
                            .padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S2),
                        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5),
                    ) {
                        Label(hit.title, maxLines = 1)
                        Label(
                            listOf(state.nodes[hit.nodeId]?.name.orEmpty(), stamp(hit.updatedAt, false)).filter { it.isNotEmpty() }.joinToString("  ·  "),
                            style = Tokens.Type.Meta,
                            color = colors.textMuted,
                            maxLines = 1,
                        )
                        BasicText(inlineMarkup(hit.snippet, colors.textMuted, colors.accent), style = Tokens.Type.Meta.themed(), maxLines = 3)
                    }

                    Hairline()
                }
            }

            return@Column
        }

        if (query.isNotBlank() && searchProblem != null) {
            Label(searchProblem.orEmpty(), Modifier.padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S2), color = colors.textMuted)
        }

        if (PastList in loadFailures && entries.isEmpty()) {
            LoadFailedState("past conversations", load, Modifier.weight(1f).fillMaxWidth())

            return@Column
        }

        val barShown = selected.isNotEmpty() || pending.isNotEmpty()

        Box(Modifier.weight(1f).fillMaxWidth()) {
            HistoryTable(
                groups, layout, { layout = it }, widths, { widths = it }, stamp, onOpen, Modifier.fillMaxSize(),
                onNearEnd = loadMoreArchived,
                selection = selection,
                onSelection = { selection = it },
                bottomPadding = if (barShown) SelectionBarClearance else 0.dp,
            ) { row ->
                val isArchived = row.archivedAt != null

                RowMenu(row.title) { close ->
                    MenuItem(
                        if (isArchived) "Restore" else "Archive",
                        onClick = {
                            close()
                            setArchived(listOf(row), !isArchived)
                        },
                        leading = MyIcon.Archive,
                    )

                    if (isArchived) {
                        MenuItem("Delete", onClick = { close(); deleting = listOf(row) })
                    }
                }
            }

            if (barShown) {
                SelectionBar(
                    selected,
                    pending,
                    filters.state,
                    onArchive = { rows, archiving -> setArchived(rows, archiving) },
                    onDelete = { deleting = selected },
                    onClear = { selection = RowSelection() },
                    modifier = Modifier.align(Alignment.BottomCenter).padding(bottom = Tokens.Space.S4),
                )
            }
        }
    }
}

private val SelectionBarClearance = 72.dp

@Composable
private fun SelectionBar(selected: List<Conversation>, pending: List<RowAction>, filter: PastFilter, onArchive: (List<Conversation>, Boolean) -> Unit, onDelete: () -> Unit, onClear: () -> Unit, modifier: Modifier = Modifier) {
    val colors = MyTheme.colors
    val restorable = selected.filter { it.archivedAt != null }
    val archivable = selected.filter { it.archivedAt == null }

    Row(
        modifier
            .shadow(Tokens.Space.S2, FloatShape, ambientColor = colors.shadowFloat, spotColor = colors.shadowFloat)
            .background(colors.bgRaised, FloatShape)
            .border(Tokens.Size.Hairline, colors.borderControl, FloatShape)
            .padding(start = Tokens.Space.S3, top = Tokens.Space.S1_5, end = Tokens.Space.S2, bottom = Tokens.Space.S1_5)
            .semantics { contentDescription = "Selected conversations" },
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (selected.isEmpty()) {
            val running = pending.last()

            Icon(MyIcon.Working, colors.statusWorking, Tokens.Size.IconSm)
            Label("${running.verb.running} ${running.ids.size}", Modifier.semantics { liveRegion = LiveRegionMode.Polite }, Tokens.Type.UiStrong)

            return@Row
        }

        Label("${selected.size} selected", style = Tokens.Type.UiStrong)

        if (archivable.isNotEmpty() && filter != PastFilter.Archived) {
            MyButton({ onArchive(archivable, true) }, text = "Archive", icon = MyIcon.Archive, variant = ButtonVariant.Outline, size = ButtonSize.Sm)
        }

        if (restorable.isNotEmpty()) {
            MyButton({ onArchive(restorable, false) }, text = "Restore", icon = MyIcon.Restore, variant = ButtonVariant.Outline, size = ButtonSize.Sm)
        }

        MyButton(onDelete, text = "Delete", icon = MyIcon.Trash, variant = ButtonVariant.Danger, size = ButtonSize.Sm)
        MyButton(onClear, icon = MyIcon.Close, description = "Clear selection", size = ButtonSize.Sm, muted = true)
    }
}
