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
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import mycelium.api.KnowledgePage
import mycelium.api.KnowledgePageRef
import mycelium.api.KnowledgeProposal
import mycelium.state.AppState
import mycelium.state.PagePiece
import mycelium.state.Store
import mycelium.state.instructionsPageSummary
import mycelium.state.pagePieces
import mycelium.state.pageText
import mycelium.state.proposalDiff
import mycelium.state.utcStamp

private const val SaveDelayMillis = 3_000L

private val ListMarker = Regex("^\\s*(?:[-*+]|\\d+[.)])\\s+")
private val HeadingMarker = Regex("^#{1,6}\\s+")

@Stable
private class InstructionsDraft(private val store: Store, private val layer: String) {
    private val writing = Mutex()
    private var base = ""
    var page by mutableStateOf<KnowledgePage?>(null)
        private set
    var pieces by mutableStateOf<List<PagePiece>>(emptyList())
        private set
    var failure by mutableStateOf<String?>(null)
    val text: String get() = pageText(pieces)
    val dirty: Boolean get() = page != null && text != base

    private fun show(loaded: KnowledgePage) {
        page = loaded
        base = loaded.body
        pieces = pagePieces(loaded.body, loaded.proposals)
    }

    fun type(index: Int, typed: String) {
        pieces = pieces.toMutableList().also { it[index] = PagePiece.Text(typed) }
    }

    private suspend fun write() {
        val sending = text

        if (!dirty) {
            return
        }

        val saved = store.api.saveInstructionsPage(layer, sending, base)

        if (text == sending) {
            show(saved)
        } else {
            base = sending
        }
    }

    private suspend fun read() {
        val before = text
        val loaded = store.api.instructionsPage(layer)

        if (page == null || text == before) {
            show(loaded)
        }
    }

    suspend fun save() {
        failure = attempt { writing.withLock { write() } }
    }

    suspend fun refresh() {
        failure = attempt {
            writing.withLock {
                write()
                read()
            }
        }
    }

    suspend fun decide(decision: suspend () -> Unit) {
        failure = attempt {
            writing.withLock {
                write()
                decision()
                read()
            }
        }
    }
}

@Composable
fun InstructionsPage(store: Store, state: AppState, layer: String, onOpenConversation: (String) -> Unit, onRoute: (Route) -> Unit) {
    val colors = MyTheme.colors
    val platform = LocalPlatform.current
    val scope = rememberCoroutineScope()
    val draft = remember(store, layer) { InstructionsDraft(store, layer) }
    val knowledge by store.knowledge.state.collectAsState()
    val page = draft.page
    val text = draft.text
    val known = state.instructionProposals.values.filter { it.layer == layer }.map { Triple(it.id, it.state, it.outOfDate) }.toSet()

    LaunchedEffect(draft, known, knowledge.revision) {
        draft.refresh()
    }

    LaunchedEffect(draft, text) {
        if (draft.dirty) {
            delay(SaveDelayMillis)
            scope.launch { draft.save() }
        }
    }

    DisposableEffect(draft) {
        onDispose {
            if (draft.dirty) {
                store.act { draft.save() }
            }
        }
    }

    Column(Modifier.fillMaxSize()) {
        Bar {
            OpenListButton("Artefacts sections")
            BarTitle(page?.title ?: "Instructions", Modifier.weight(1f))

            if (page != null) {
                Label(if (!draft.dirty) "Saved" else if (draft.failure != null) "Not saved" else "Saving", Modifier.padding(end = Tokens.Space.S2), Tokens.Type.Meta, colors.textMuted)
            }
        }

        if (page == null) {
            if (draft.failure != null) {
                LoadFailedState("these instructions", { scope.launch { draft.refresh() } }, Modifier.weight(1f).fillMaxWidth())
            }

            return@Column
        }

        Box(Modifier.weight(1f).fillMaxWidth().verticalScrollWithBar(), contentAlignment = Alignment.TopCenter) {
            Column(
                Modifier.widthIn(max = Tokens.Size.Page + Tokens.Space.S4 * 2).fillMaxWidth().padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S6),
                verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3),
            ) {
                draft.failure?.let { ErrorBanner(it, onDismiss = { draft.failure = null }) }

                Label("Instructions", style = Tokens.Type.Meta, color = colors.textMuted)
                Label(page.title, Modifier.semantics { heading() }, Tokens.Type.PageTitle)
                Label(instructionsPageSummary(layer, page, state.assistants.values), style = Tokens.Type.Meta, color = colors.textMuted)

                val placed = draft.pieces.filterIsInstance<PagePiece.Change>().map { it.proposalId }.toSet()

                for (proposal in page.proposals.filter { it.id !in placed }) {
                    PageProposal(store, state, layer, proposal, draft, inPlace = false, onOpenConversation)
                }

                draft.pieces.forEachIndexed { index, piece ->
                    when (piece) {
                        is PagePiece.Text -> KnowledgeEditor(piece.text, { draft.type(index, it) }, label = "${page.title} instructions", onOpenLink = { openKnowledgeLink(it, platform, onRoute) })
                        is PagePiece.Change -> {
                            TrackedChange(piece)

                            if (piece.last) {
                                page.proposals.firstOrNull { it.id == piece.proposalId }?.let { PageProposal(store, state, layer, it, draft, inPlace = true, onOpenConversation) }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun TrackedChange(change: PagePiece.Change) {
    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        for (index in 0 until maxOf(change.removed.size, change.added.size)) {
            TrackedLine(change.removed.getOrNull(index), change.added.getOrNull(index))
        }
    }
}

private fun plainLine(line: String): String = line.replace(ListMarker, "").replace(HeadingMarker, "")

@Composable
private fun TrackedLine(removed: String?, added: String?) {
    val colors = MyTheme.colors
    val shown = added?.ifBlank { null } ?: removed.orEmpty()
    val old = removed?.let(::plainLine)?.ifBlank { null }
    val new = added?.let(::plainLine)?.ifBlank { null }

    if (old == null && new == null) {
        return
    }

    val style = if (HeadingMarker.containsMatchIn(shown)) Tokens.Type.Title else Tokens.Type.Prose
    val oldText = inlineText(old.orEmpty(), colors.textMuted)
    val newText = inlineText(new.orEmpty(), colors.text)
    val described = listOfNotNull(old?.let { "Removed: $it" }, new?.let { "Added: $it" }).joinToString(" ")

    Row(Modifier.clearAndSetSemantics { contentDescription = described }, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        ListMarker.find(shown)?.value?.trim()?.let { marker ->
            Box(Modifier.widthIn(min = Tokens.Space.S4).height(style.lineHeight.value.dp), contentAlignment = Alignment.Center) {
                if (marker.first().isDigit()) {
                    Label(marker, style = style, color = colors.textMuted)
                } else {
                    Dot(colors.textMuted)
                }
            }
        }

        BasicText(
            buildAnnotatedString {
                if (old != null) {
                    withStyle(SpanStyle(textDecoration = TextDecoration.LineThrough)) { append(oldText) }
                }

                if (old != null && new != null) {
                    append(" ")
                }

                if (new != null) {
                    withStyle(SpanStyle(textDecoration = TextDecoration.Underline)) { append(newText) }
                }
            },
            Modifier.weight(1f),
            style.themed(),
        )
    }
}

@Composable
private fun PageProposal(store: Store, state: AppState, layer: String, proposal: KnowledgeProposal, draft: InstructionsDraft, inPlace: Boolean, onOpenConversation: (String) -> Unit) {
    val colors = MyTheme.colors
    val scope = rememberCoroutineScope()
    val held = state.instructionProposals[proposal.id]
    val conversationId = held?.conversationId
    val outOfDate = proposal.outOfDate || held?.outOfDate == true
    val author = "${proposal.authorName} proposes"
    val quote = proposal.quote?.ifBlank { null }

    Column(Modifier.fillMaxWidth().background(colors.bgPanel, BlockShape).padding(Tokens.Space.S3), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2), itemVerticalAlignment = Alignment.CenterVertically) {
            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                if (conversationId != null) {
                    Label(author, Modifier.weight(1f, fill = false).pressable({ onOpenConversation(conversationId) }, role = Role.Button, description = "$author. Open the conversation", shape = BlockShape), Tokens.Type.UiStrong, maxLines = 1)
                } else {
                    Label(author, Modifier.weight(1f, fill = false), Tokens.Type.UiStrong, maxLines = 1)
                }

                Label(utcStamp(proposal.createdAt), style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
            }

            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                MyButton({ scope.launch { draft.decide { store.api.declineInstructionsPageProposal(layer, proposal.id) } } }, text = "Decline", size = ButtonSize.Sm, muted = true, description = "Decline the edit $author")

                if (outOfDate && held != null) {
                    MyButton({ scope.launch { draft.decide { store.declineInstructionProposal(held, null, redo = true) } } }, text = "Ask the agent to redo", size = ButtonSize.Sm, variant = ButtonVariant.Outline, description = "Decline the out of date edit and ask the agent to propose it again")
                } else if (!outOfDate) {
                    MyButton({ scope.launch { draft.decide { store.api.acceptInstructionsPageProposal(layer, proposal.id) } } }, text = "Accept", size = ButtonSize.Sm, variant = ButtonVariant.Outline, description = "Accept the edit $author")
                }
            }
        }

        Label(quote?.let { "You said: “$it”" } ?: proposal.reason, color = colors.textMuted)

        if (outOfDate) {
            Label("The page changed after this edit was proposed, so it cannot be accepted as it is.", style = Tokens.Type.Meta, color = colors.textMuted)
        }

        if (!inPlace) {
            ProposalDiff(remember(proposal.oldText, proposal.newText) { proposalDiff(proposal.oldText, proposal.newText) })
        }
    }
}

@Composable
internal fun InstructionsPageCard(page: KnowledgePageRef, onOpen: () -> Unit, change: (@Composable () -> Unit)? = null) {
    val colors = MyTheme.colors

    FlowRow(Modifier.fillMaxWidth().background(colors.bgPanel, ControlShape).padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2), horizontalArrangement = Arrangement.SpaceBetween, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2), itemVerticalAlignment = Alignment.CenterVertically) {
        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3), verticalAlignment = Alignment.CenterVertically) {
            Icon(MyIcon.File, colors.textMuted)

            Column(Modifier.weight(1f, fill = false), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5)) {
                Label(page.title, style = Tokens.Type.UiStrong)
                Label(listOfNotNull("Instructions collection", page.editedAt?.let { "edited ${utcStamp(it)}" }).joinToString(" · "), style = Tokens.Type.Meta, color = colors.textMuted)
            }
        }

        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            MyButton(onOpen, text = "Open", muted = true, description = "Open the ${page.title} instructions")
            change?.invoke()
        }
    }
}
