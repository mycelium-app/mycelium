package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import mycelium.api.KnowledgeHit
import mycelium.api.KnowledgeKinds
import mycelium.api.KnowledgeSearchResults
import mycelium.api.PagesCollection
import mycelium.state.AppState
import mycelium.state.KnowledgeSearch
import mycelium.state.Store
import mycelium.state.utcStamp
import kotlin.time.Duration.Companion.milliseconds

private val SearchWidth = 820.dp

private val SearchDelay = 200.milliseconds

private val SearchTextStyle = Tokens.Type.Ui.copy(fontSize = 15.sp, lineHeight = 20.sp)

private val ResultTitleStyle = Tokens.Type.UiStrong.copy(fontSize = 15.sp, lineHeight = 20.sp)

private const val PageHit = "page"

private const val MemoryHit = "memory"

private const val LoadMoreWithinResults = 5

private val SearchKinds = listOf(KnowledgeKinds.Everything to "Everything", KnowledgeKinds.Pages to "Pages", KnowledgeKinds.Artefacts to "Artefacts", KnowledgeKinds.Memories to "Memories")

@Composable
internal fun KnowledgeSearchScreen(store: Store, state: AppState, onOpenPage: (String) -> Unit, onOpenArtefact: (String) -> Unit, onOpenMemories: () -> Unit) {
    val knowledge by store.knowledge.state.collectAsState()
    val search = knowledge.search
    val colours = collectionGroupColours(store, state)
    val list = rememberLazyListState()
    var found by remember { mutableStateOf<KnowledgeSearchResults?>(null) }
    var refused by remember { mutableStateOf(false) }
    var attempts by remember { mutableIntStateOf(0) }
    var active by remember { mutableIntStateOf(0) }

    LaunchedEffect(state.streamOpenings) { store.knowledge.refresh() }

    LaunchedEffect(search, knowledge.revision, attempts) {
        if (search.query.isBlank()) {
            found = null
            refused = false

            return@LaunchedEffect
        }

        delay(SearchDelay)
        refused = attempt { found = store.knowledge.find(search) } != null
        active = 0
    }

    LaunchedEffect(list, found) {
        val shown = found ?: return@LaunchedEffect

        snapshotFlow { list.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0 }.collect { last ->
            if (shown.results.size < shown.total && last >= shown.results.size - LoadMoreWithinResults) {
                attempt {
                    val more = store.knowledge.find(search, shown.results.size)

                    found = KnowledgeSearchResults((shown.results + more.results).distinctBy { it.kind to it.id }, if (more.results.isEmpty()) shown.results.size else more.total)
                }
            }
        }
    }

    fun open(hit: KnowledgeHit) = when (hit.kind) {
        PageHit -> onOpenPage(hit.id)
        MemoryHit -> onOpenMemories()
        else -> onOpenArtefact(hit.id)
    }

    val results = found?.results.orEmpty()

    LaunchedEffect(active, results.size) {
        if (active in results.indices && list.layoutInfo.visibleItemsInfo.none { it.index == active }) {
            list.scrollToItem(active)
        }
    }

    Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
        Bar {
            OpenListButton("Artefacts sections")
            BarTitle("Search")
        }

        val side = if (LocalTouch.current) Tokens.Space.S3 else Tokens.Space.S6

        Column(Modifier.widthIn(max = SearchWidth).fillMaxWidth().weight(1f).padding(start = side, end = side, top = Tokens.Space.S4), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2_5)) {
            SearchField(search, { store.knowledge.lookFor(search.copy(query = it)) }, onMove = { active = (active + it).coerceIn(0, (results.size - 1).coerceAtLeast(0)) }, onOpen = { results.getOrNull(active)?.let(::open) })

            SearchFilters(search, knowledge.collections.orEmpty().filter { it.kind == PagesCollection }.map { it.id to it.name }, store.knowledge::lookFor)

            when {
                refused -> LoadFailedState("the results", { attempts++ }, Modifier.fillMaxSize())
                search.query.isNotBlank() && found?.results?.isEmpty() == true -> EmptyState("Nothing matches.", Modifier.fillMaxSize())
                search.query.isNotBlank() -> LazyColumn(Modifier.fillMaxSize().scrollbar(list), list, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5)) {
                    itemsIndexed(results, key = { _, hit -> "${hit.kind}-${hit.id}" }) { index, hit ->
                        val collection = knowledge.collections?.firstOrNull { it.id == hit.collectionId }

                        SearchResult(hit, collection?.takeIf { it.restricted }?.groupIds.orEmpty(), colours, active = index == active) { open(hit) }
                    }
                }
            }
        }
    }
}

@Composable
private fun SearchField(search: KnowledgeSearch, onQuery: (String) -> Unit, onMove: (Int) -> Unit, onOpen: () -> Unit) {
    val colors = MyTheme.colors
    val touch = LocalTouch.current
    val focus = remember { FocusRequester() }
    var value by remember { mutableStateOf(TextFieldValue(search.query, TextRange(search.query.length))) }

    LaunchedEffect(Unit) { focus.requestFocus() }

    LaunchedEffect(search.kind, search.collectionId) {
        if (!touch) {
            focus.requestFocus()
        }
    }

    BasicTextField(
        value,
        {
            value = it
            onQuery(it.text)
        },
        Modifier
            .fillMaxWidth()
            .height(touchMin(Tokens.Size.Bar))
            .focusRequester(focus)
            .background(colors.bgHover, FloatShape)
            .onPreviewKeyEvent { event ->
                val step = when (event.key) {
                    Key.DirectionDown -> 1
                    Key.DirectionUp -> -1
                    else -> 0
                }

                if (step != 0 && event.type == KeyEventType.KeyDown) {
                    onMove(step)
                }

                step != 0
            }
            .semantics { contentDescription = "Search pages, artefacts and memories" },
        singleLine = true,
        textStyle = SearchTextStyle.themed().copy(color = colors.text),
        cursorBrush = SolidColor(colors.text),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onSearch = { onOpen() }),
        decorationBox = { field ->
            Row(Modifier.padding(horizontal = Tokens.Space.S3), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                Icon(MyIcon.Search, colors.textMuted)
                Box(Modifier.weight(1f)) { field() }
            }
        },
    )
}

@Composable
private fun SearchFilters(search: KnowledgeSearch, collections: List<Pair<String, String>>, onSearch: (KnowledgeSearch) -> Unit) {
    var choosing by remember { mutableStateOf(false) }

    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        for ((kind, name) in SearchKinds) {
            val on = search.kind == kind
            val searchesPages = kind == KnowledgeKinds.Everything || kind == KnowledgeKinds.Pages

            MyButton({ onSearch(search.copy(kind = kind, collectionId = search.collectionId.takeIf { searchesPages })) }, Modifier.semantics { selected = on }, text = name, muted = !on, selected = on, role = Role.RadioButton)
        }

        Box(Modifier.padding(start = if (LocalTouch.current) 0.dp else Tokens.Space.S3)) {
            val chosen = collections.firstOrNull { it.first == search.collectionId }?.second ?: "All collections"

            MyButton({ choosing = true }, text = chosen, description = "Collection: $chosen", muted = search.collectionId == null, trailingIcon = MyIcon.ChevronDown, selected = choosing)

            if (choosing) {
                MenuPopup(onDismiss = { choosing = false }) {
                    MenuItem("All collections", onClick = { choosing = false; onSearch(search.copy(collectionId = null)) }, checked = search.collectionId == null)

                    for ((id, name) in collections) {
                        MenuItem(name, onClick = { choosing = false; onSearch(search.copy(kind = KnowledgeKinds.Pages, collectionId = id)) }, checked = search.collectionId == id)
                    }
                }
            }
        }
    }
}

@Composable
private fun SearchResult(hit: KnowledgeHit, groupIds: List<String>, colours: Map<String?, Color>, active: Boolean, onOpen: () -> Unit) {
    val colors = MyTheme.colors
    val ink = markdownInk().copy(code = colors.textMuted)
    val now = LocalClock.current.now()
    val found = foundStyle(colors.statusAttention, strong = false)
    val snippet = remember(hit.snippetHtml, ink, found) { searchSnippet(hit.snippetHtml, ink, found) }

    Column(
        Modifier
            .fillMaxWidth()
            .pressable(onOpen, shape = FloatShape, base = if (active) colors.bgHover else Color.Transparent)
            .semantics { selected = active }
            .padding(horizontal = PageHitInset, vertical = Tokens.Space.S3),
        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
    ) {
        Label(hit.title, style = ResultTitleStyle)

        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
            if (groupIds.isNotEmpty()) {
                GroupDots(groupIds, colours)
            }

            Label(hit.path.joinToString(if (hit.kind == PageHit) " / " else " · "), style = Tokens.Type.Meta, color = colors.textMuted)
        }

        BasicText(snippet, style = Tokens.Type.ProseSmall.themed().copy(color = colors.textMuted))

        hit.editedAt?.let { at ->
            Label(if (hit.kind == MemoryHit) "Remembered ${utcStamp(at, now, dateOnEarlierDays = true)}" else "Edited ${editedStamp(at, now)}", style = Tokens.Type.Meta, color = colors.textMuted)
        }
    }
}

private val PageHitInset = 14.dp
