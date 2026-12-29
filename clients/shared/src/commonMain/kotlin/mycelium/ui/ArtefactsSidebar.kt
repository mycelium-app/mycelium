package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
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
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import mycelium.api.InstructionsCollection
import mycelium.api.KnowledgeCollection
import mycelium.state.AppState
import mycelium.state.ArtifactTabs
import mycelium.state.AllArtifacts
import mycelium.state.PageRow
import mycelium.state.Store
import mycelium.state.collectionInGroup
import mycelium.state.pageRows
import mycelium.state.titleOf

private val ChevronSize = 12.dp

private val DotsWidth = 22.dp

private val PageInset = Tokens.Space.S2 + ChevronSize + Tokens.Space.S1_5 + DotsWidth + Tokens.Space.S1_5

private val DepthInset = ChevronSize + Tokens.Space.S1_5

private sealed interface CollectionDialogOf {
    data object New : CollectionDialogOf

    data class Access(val collection: KnowledgeCollection) : CollectionDialogOf

    data class Delete(val collection: KnowledgeCollection) : CollectionDialogOf
}

@Composable
internal fun GroupDots(groupIds: List<String>, colours: Map<String?, Color>, modifier: Modifier = Modifier) {
    Row(modifier, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1 - Tokens.Size.Hairline), verticalAlignment = Alignment.CenterVertically) {
        for (id in groupIds) {
            Dot(colours[id] ?: MyTheme.colors.textMuted, size = Tokens.Space.S2)
        }
    }
}

@Composable
internal fun collectionGroupColours(store: Store, state: AppState): Map<String?, Color> {
    LaunchedEffect(state.streamOpenings) {
        if (state.swarm == null) {
            attempt { store.refreshSwarm() }
        }
    }

    return groupColours(state.swarm)
}

internal fun openedPage(route: Route): String? = when (route) {
    is Route.KnowledgePage -> route.id
    is Route.InstructionsPage -> route.layerKey
    else -> null
}

internal fun pageRoute(collection: KnowledgeCollection, pageId: String): Route = if (collection.kind == InstructionsCollection) Route.InstructionsPage(pageId) else Route.KnowledgePage(pageId)

@Composable
internal fun ArtefactsSidebar(store: Store, state: AppState, groupFilter: String, route: Route, onRoute: (Route) -> Unit, modifier: Modifier = Modifier) {
    val colors = MyTheme.colors

    if (state.artefactsApp?.homeUrl != null) {
        Column(modifier.padding(horizontal = Tokens.Space.S1_5, vertical = Tokens.Space.S2)) {
            SidebarLink("All artefacts", selected = route == Route.Artifacts(), onClick = { onRoute(Route.Artifacts()) })
        }

        return
    }

    val knowledge by store.knowledge.state.collectAsState()
    val colours = collectionGroupColours(store, state)
    val list = rememberLazyListState()
    var dialog by remember { mutableStateOf<CollectionDialogOf?>(null) }
    val collections = knowledge.collections.orEmpty().filter { collectionInGroup(it, groupFilter) }
    val opened = openedPage(route)

    LaunchedEffect(state.streamOpenings) { store.knowledge.refresh() }

    LaunchedEffect(opened, knowledge.collections == null) { opened?.let(store.knowledge::reveal) }

    LazyColumn(modifier.scrollbar(list), list, contentPadding = PaddingValues(horizontal = Tokens.Space.S1_5, vertical = Tokens.Space.S2)) {
        item(key = "search") {
            Row(
                Modifier
                    .padding(start = Tokens.Space.S1_5, end = Tokens.Space.S1_5, top = Tokens.Space.S0_5, bottom = Tokens.Space.S2_5)
                    .fillMaxWidth()
                    .heightIn(min = rowHeight())
                    .pressable({ onRoute(Route.KnowledgeSearch) }, shape = FloatShape, base = colors.bgHover, selected = route == Route.KnowledgeSearch)
                    .padding(horizontal = Tokens.Space.S2_5),
                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(MyIcon.Search, colors.textMuted, Tokens.Size.IconSm)
                Label("Search", color = colors.textMuted, maxLines = 1)
            }
        }

        item(key = "artefacts") { SidebarHeading("Artefacts") }

        for (filter in ArtifactTabs) {
            item(key = "filter-$filter") {
                SidebarLink(if (filter == AllArtifacts) "All artefacts" else filter, selected = route == Route.Artifacts(filter), onClick = { onRoute(Route.Artifacts(filter)) })
            }
        }

        item(key = "collections") {
            SidebarHeading("Collections") {
                MyButton({ dialog = CollectionDialogOf.New }, text = "New collection", size = ButtonSize.Sm, muted = true)
            }
        }

        if (knowledge.collections == null && knowledge.refused) {
            item(key = "refused") {
                Row(Modifier.padding(horizontal = Tokens.Space.S2), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                    Label("Could not load the collections.", Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite }, Tokens.Type.Meta, colors.statusFailed)
                    MyButton({ store.act { store.knowledge.refresh() } }, text = "Retry", description = "Retry loading the collections", size = ButtonSize.Sm, variant = ButtonVariant.Outline)
                }
            }
        }

        for (collection in collections) {
            val expanded = collection.id in knowledge.expanded
            val editable = collection.kind != InstructionsCollection

            item(key = collection.id) {
                SidebarLink(
                    collection.name,
                    onClick = { store.knowledge.toggle(collection.id) },
                    expanded = expanded,
                    description = (listOf(collection.name) + collection.groupIds.mapNotNull { state.groups[it]?.name }).joinToString(", "),
                    leading = { GroupDots(if (collection.restricted) collection.groupIds else emptyList(), colours, Modifier.widthIn(min = DotsWidth)) },
                    menu = if (editable) {
                        { close ->
                            MenuItem("New page", onClick = { close(); store.knowledge.createPage(collection.id, null) { onRoute(Route.KnowledgePage(it)) } }, leading = MyIcon.Plus)
                            MenuItem("Access", onClick = { close(); dialog = CollectionDialogOf.Access(collection) }, leading = MyIcon.Key)
                            MenuItem("Delete", onClick = { close(); dialog = CollectionDialogOf.Delete(collection) }, leading = MyIcon.Close, danger = true)
                        }
                    } else {
                        null
                    },
                )
            }

            if (expanded) {
                val rows = pageRows(collection, knowledge.expanded)

                for (row in rows) {
                    item(key = "${collection.id}/${row.page.id}") {
                        PageLink(row, knowledge.titleOf(row.page), selected = row.page.id == opened, open = row.page.id in knowledge.expanded) {
                            if (row.hasChildren && (row.page.id == opened || row.page.id !in knowledge.expanded)) {
                                store.knowledge.toggle(row.page.id)
                            }

                            if (row.page.id != opened) {
                                onRoute(pageRoute(collection, row.page.id))
                            }
                        }
                    }
                }

                if (rows.isEmpty() && editable) {
                    item(key = "${collection.id}/new") {
                        Box(Modifier.padding(start = PageInset + DepthInset - Tokens.Space.S1_5)) {
                            MyButton({ store.knowledge.createPage(collection.id, null) { onRoute(Route.KnowledgePage(it)) } }, text = "New page", description = "New page in ${collection.name}", size = ButtonSize.Sm, muted = true)
                        }
                    }
                }
            }
        }
    }

    when (val shown = dialog) {
        CollectionDialogOf.New -> CollectionDialog(store, state, null, colours) { dialog = null }
        is CollectionDialogOf.Access -> CollectionDialog(store, state, shown.collection, colours) { dialog = null }
        is CollectionDialogOf.Delete -> ConfirmDialog(
            "Delete ${shown.collection.name}?",
            "Its pages are deleted too. This cannot be undone.",
            "Delete collection",
            onDismiss = { dialog = null },
            onConfirm = {
                dialog = null
                store.knowledge.deleteCollection(shown.collection)

                if (shown.collection.pages.any { it.id == opened }) {
                    onRoute(Route.Artifacts())
                }
            },
        )
        null -> Unit
    }
}

@Composable
private fun PageLink(row: PageRow, title: String, selected: Boolean, open: Boolean, onClick: () -> Unit) {
    SidebarLink(title, onClick, selected, inset = PageInset + DepthInset * row.depth + if (row.hasChildren) 0.dp else DepthInset, expanded = open.takeIf { row.hasChildren })
}

@Composable
private fun SidebarLink(
    text: String,
    onClick: () -> Unit,
    selected: Boolean = false,
    inset: Dp = Tokens.Space.S2,
    expanded: Boolean? = null,
    description: String = text,
    leading: (@Composable () -> Unit)? = null,
    menu: (@Composable (close: () -> Unit) -> Unit)? = null,
) {
    val colors = MyTheme.colors
    val menuState = rememberRowMenuState()

    Box(Modifier.fillMaxWidth().then(if (menu != null) Modifier.rowContextMenu(menuState) else Modifier)) {
        Row(
            Modifier
                .fillMaxWidth()
                .heightIn(min = rowHeight())
                .pressable(onClick, shape = BlockShape, selected = selected || menuState.open, description = description, stateDescription = expanded?.let { if (it) "Expanded" else "Collapsed" })
                .semantics { this.selected = selected }
                .padding(start = inset, end = Tokens.Space.S2),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (expanded != null) {
                Box(Modifier.size(ChevronSize)) {
                    Icon(if (expanded) MyIcon.ChevronDown else MyIcon.ChevronRight, colors.textMuted, ChevronSize)
                }
            }

            leading?.invoke()
            Label(text, Modifier.weight(1f), maxLines = 1)
        }

        if (menu != null) {
            RowMenuPopup(menuState, menu)
        }
    }
}
