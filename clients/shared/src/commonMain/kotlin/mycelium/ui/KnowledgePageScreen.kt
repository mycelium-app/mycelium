package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import mycelium.Platform
import mycelium.api.KnowledgePage
import mycelium.state.AppState
import mycelium.state.ArtefactImagePrefix
import mycelium.state.PageLinkPrefix
import mycelium.state.PageSave
import mycelium.state.Store
import mycelium.state.UntitledPage
import mycelium.state.ago
import mycelium.state.instantOrNull
import mycelium.state.pageAncestors
import mycelium.state.shownPageTitle
import mycelium.state.utcStamp
import kotlin.time.Instant

private val PageMinHeight = 320.dp

private val PageBlockGap = 14.dp

private const val DayMillis = 86_400_000L

internal fun editedStamp(iso: String, now: Instant): String {
    val at = instantOrNull(iso) ?: return iso
    val today = at.toEpochMilliseconds().floorDiv(DayMillis) == now.toEpochMilliseconds().floorDiv(DayMillis)

    return if (today) utcStamp(iso, now) else ago(iso, now)
}

@Composable
internal fun KnowledgePageScreen(store: Store, state: AppState, id: String, onRoute: (Route) -> Unit) {
    val knowledge by store.knowledge.state.collectAsState()
    val scope = rememberCoroutineScope()
    var problem by remember(id) { mutableStateOf<String?>(null) }
    val page = knowledge.pages[id]
    val load: suspend () -> Unit = { problem = attempt { store.knowledge.loadPage(id) } }

    LaunchedEffect(id, state.streamOpenings) { load() }

    if (page != null) {
        key(id) { PageView(store, state, page, knowledge.saves[id], onRoute) }

        return
    }

    Column(Modifier.fillMaxSize()) {
        Bar {
            OpenListButton("Artefacts sections")
            BarTitle("Page")
        }

        problem?.let { message ->
            EmptyState(message, Modifier.fillMaxSize(), alert = true) {
                MyButton({ scope.launch { load() } }, text = "Retry", variant = ButtonVariant.Outline, description = "Retry loading the page")
            }
        }
    }
}

@Composable
private fun PageView(store: Store, state: AppState, page: KnowledgePage, save: PageSave?, onRoute: (Route) -> Unit) {
    val colors = MyTheme.colors
    val platform = LocalPlatform.current
    val now = LocalClock.current.now()
    val knowledge by store.knowledge.state.collectAsState()
    val colours = collectionGroupColours(store, state)
    val collection = knowledge.collections?.firstOrNull { it.id == page.collectionId }
    val body = remember { FocusRequester() }
    val title = remember { FocusRequester() }
    var deleting by remember { mutableStateOf(false) }
    val shownTitle = shownPageTitle(page.title)

    LaunchedEffect(Unit) {
        if (page.title == UntitledPage && page.body.isEmpty()) {
            runCatching { title.requestFocus() }
        }
    }

    LaunchedEffect(state.streamOpenings) {
        if (knowledge.collections == null) {
            store.knowledge.refresh()
        }
    }

    fun newPage(parentId: String?) = store.knowledge.createPage(page.collectionId, parentId) { onRoute(Route.KnowledgePage(it)) }

    Column(Modifier.fillMaxSize()) {
        Bar {
            OpenListButton("Artefacts sections")
            BarTitle(shownTitle, Modifier.weight(1f))
            Label(
                when (save) {
                    null -> "Saved"
                    PageSave.Saving -> "Saving"
                    PageSave.Refused, PageSave.EditedElsewhere -> "Not saved"
                },
                style = Tokens.Type.Meta,
                color = if (save == null || save == PageSave.Saving) colors.textMuted else colors.statusFailed,
                maxLines = 1,
            )
            RowMenu(shownTitle) { close ->
                MenuItem("New page", onClick = { close(); newPage(page.parentId) }, leading = MyIcon.Plus)
                MenuItem("New page inside", onClick = { close(); newPage(page.id) }, leading = MyIcon.Plus)
                MenuItem("Copy link", onClick = { close(); platform?.copyToClipboard("[$shownTitle]($PageLinkPrefix${page.id})") }, leading = MyIcon.Copy)
                MenuItem("Delete", onClick = { close(); deleting = true }, leading = MyIcon.Close, danger = true)
            }
        }

        if (save == PageSave.EditedElsewhere) {
            FlowRow(Modifier.fillMaxWidth().padding(Tokens.Space.S3), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2), itemVerticalAlignment = Alignment.CenterVertically) {
                Label("This page was edited elsewhere while you were typing. Choose which version to keep: the other one is lost.", Modifier.semantics { liveRegion = LiveRegionMode.Assertive }, color = colors.statusFailed)
                MyButton({ store.knowledge.keepMine(page.id) }, text = "Keep mine", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
                MyButton({ store.knowledge.takeTheirs(page.id) }, text = "Use the other version", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
            }

            Hairline()
        }

        Box(Modifier.weight(1f).fillMaxWidth().verticalScrollWithBar(), contentAlignment = Alignment.TopCenter) {
            val side = if (LocalTouch.current) Tokens.Space.S4 else Tokens.Space.S8

            Column(Modifier.widthIn(max = Tokens.Size.Measure).fillMaxWidth().padding(start = side, end = side, top = Tokens.Space.S6 + Tokens.Space.S1, bottom = Tokens.Size.Bar), verticalArrangement = Arrangement.spacedBy(PageBlockGap)) {
                if (collection != null) {
                    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
                        if (collection.restricted) {
                            GroupDots(collection.groupIds, colours)
                        }

                        Label((listOf(collection.name) + pageAncestors(collection, page.id).map { shownPageTitle(it.title) }).joinToString(" / "), style = Tokens.Type.Meta, color = colors.textMuted)
                    }
                }

                PageTitleField(page.title, { store.knowledge.editPage(page.id, title = it) }, title, onDone = { body.requestFocus() })

                page.editedAt?.let { editedAt ->
                    Label("Edited ${editedStamp(editedAt, now)}${page.editedBy?.let { " by $it" }.orEmpty()}", style = Tokens.Type.Meta, color = colors.textMuted)
                }

                KnowledgeEditor(page.body, { store.knowledge.editPage(page.id, body = it) }, "Page text", { openKnowledgeLink(it, platform, onRoute) }, Modifier.heightIn(min = PageMinHeight), placeholder = "Write in Markdown", focus = body)
            }
        }
    }

    if (deleting) {
        ConfirmDialog(
            "Delete $shownTitle?",
            "Pages inside it are deleted too. This cannot be undone.",
            "Delete page",
            onDismiss = { deleting = false },
            onConfirm = {
                deleting = false
                store.knowledge.deletePage(page.id)
                onRoute(page.parentId?.let { Route.KnowledgePage(it) } ?: Route.Artifacts())
            },
        )
    }
}

internal fun openKnowledgeLink(url: String, platform: Platform?, onRoute: (Route) -> Unit) = when {
    url.startsWith(PageLinkPrefix) -> onRoute(Route.KnowledgePage(url.removePrefix(PageLinkPrefix)))
    url.startsWith(ArtefactImagePrefix) -> onRoute(Route.Artefact(url.removePrefix(ArtefactImagePrefix).substringBefore('#')))
    else -> openWebLink(platform, url)
}

@Composable
private fun PageTitleField(text: String, onText: (String) -> Unit, focus: FocusRequester, onDone: () -> Unit) {
    val colors = MyTheme.colors
    val typed = rememberTypedText(text)

    LaunchedEffect(Unit) {
        if (text == UntitledPage) {
            typed.type(typed.value.copy(selection = TextRange(0, text.length)), onText)
        }
    }

    BasicTextField(
        typed.value,
        { typed.type(it.copy(text = it.text.replace('\n', ' ')), onText) },
        Modifier
            .fillMaxWidth()
            .focusRequester(focus)
            .onPreviewKeyEvent { event ->
                val done = event.type == KeyEventType.KeyDown && event.key == Key.Enter

                if (done) {
                    onDone()
                }

                done
            }
            .semantics { contentDescription = "Page title" },
        textStyle = Tokens.Type.PageTitle.themed().copy(color = colors.text),
        cursorBrush = SolidColor(colors.text),
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
        decorationBox = { field ->
            Box {
                if (typed.value.text.isEmpty()) {
                    Label(UntitledPage, style = Tokens.Type.PageTitle, color = colors.textFaint)
                }

                field()
            }
        },
    )
}
