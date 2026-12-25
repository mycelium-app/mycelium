package mycelium.state

import mycelium.api.Assistant
import mycelium.api.InstructionsCollection
import mycelium.api.KnowledgeCollection
import mycelium.api.KnowledgePage
import mycelium.api.KnowledgePageRef
import mycelium.api.KnowledgeProposal
import kotlin.time.Clock
import kotlin.time.Instant

const val GlobalLayer = "global"

private const val AssistantLayerPrefix = "assistant:"

sealed interface PagePiece {
    data class Text(val text: String) : PagePiece

    data class Change(val proposalId: String, val removed: List<String>, val added: List<String>, val last: Boolean) : PagePiece
}

private data class Hunk(val start: Int, val removed: Int, val added: List<String>)

private data class PlacedHunk(val start: Int, val end: Int, val change: PagePiece.Change)

fun assistantLayer(assistantId: String): String = AssistantLayerPrefix + assistantId

fun instructionsLayerOf(assistant: Assistant): String = assistant.instructionsLayer ?: assistantLayer(assistant.id)

fun instructionsPages(collections: List<KnowledgeCollection>): List<KnowledgePageRef> =
    collections.firstOrNull { it.kind == InstructionsCollection }?.pages.orEmpty()

private fun hunksOf(oldText: String, newText: String): List<Hunk> {
    val hunks = mutableListOf<Hunk>()
    var position = 0
    var start = 0
    var removed = 0
    val added = mutableListOf<String>()

    fun close() {
        if (removed > 0 || added.isNotEmpty()) {
            hunks += Hunk(start, removed, added.toList())
        }

        removed = 0
        added.clear()
    }

    for (line in diffLines(oldText, newText)) {
        when (line.kind) {
            DiffLine.Kind.Context -> {
                close()
                position++
                start = position
            }
            DiffLine.Kind.Removed -> {
                removed++
                position++
            }
            DiffLine.Kind.Added -> added += line.text
        }
    }

    close()

    return hunks
}

private fun placed(body: String, lines: List<String>, proposal: KnowledgeProposal): List<PlacedHunk>? {
    val hunks = hunksOf(proposal.oldText, proposal.newText)
    val positions = diffLines(proposal.oldText, body).filter { it.kind == DiffLine.Kind.Context }.associate { it.oldNumber!! - 1 to it.newNumber!! - 1 }

    return hunks.mapIndexed { index, hunk ->
        val start = when {
            hunk.removed > 0 -> positions[hunk.start]
            hunk.start > 0 -> positions[hunk.start - 1]?.plus(1)
            else -> 0
        } ?: return null
        val end = start + hunk.removed
        val untouched = (0 until hunk.removed).all { positions[hunk.start + it] == start + it }

        if (!untouched) {
            return null
        }

        PlacedHunk(start, end, PagePiece.Change(proposal.id, lines.subList(start, end), hunk.added, last = index == hunks.lastIndex))
    }.ifEmpty { null }
}

private fun overlaps(a: PlacedHunk, b: PlacedHunk): Boolean = a.start == b.start || (a.start < b.end && b.start < a.end)

fun pagePieces(body: String, proposals: List<KnowledgeProposal>): List<PagePiece> {
    val lines = if (body.isEmpty()) emptyList() else body.split("\n")
    val taken = mutableListOf<PlacedHunk>()

    for (proposal in proposals) {
        val hunks = placed(body, lines, proposal) ?: continue

        if (hunks.none { hunk -> taken.any { overlaps(it, hunk) } }) {
            taken += hunks
        }
    }

    val pieces = mutableListOf<PagePiece>()
    var position = 0

    for (hunk in taken.sortedBy { it.start }) {
        if (hunk.start > position) {
            pieces += PagePiece.Text(lines.subList(position, hunk.start).joinToString("\n"))
        }

        pieces += hunk.change
        position = hunk.end
    }

    if (position < lines.size) {
        pieces += PagePiece.Text(lines.subList(position, lines.size).joinToString("\n"))
    }

    if (body.isEmpty()) {
        pieces.add(0, PagePiece.Text(""))
    }

    return pieces
}

fun pageText(pieces: List<PagePiece>): String = pieces.mapNotNull { piece ->
    when (piece) {
        is PagePiece.Text -> piece.text
        is PagePiece.Change -> piece.removed.takeIf { it.isNotEmpty() }?.joinToString("\n")
    }
}.joinToString("\n")

fun instructionsUsedBy(layer: String, title: String, assistants: Collection<Assistant>): String {
    val names = assistants.filter { it.archivedAt == null && instructionsLayerOf(it) == layer }.map { it.name }.sortedBy { it.lowercase() }
    val listed = if (names.size > 1) "${names.dropLast(1).joinToString(", ")} and ${names.last()}" else names.firstOrNull()

    return when {
        layer.startsWith(AssistantLayerPrefix) -> listed?.let { "Used by $it" } ?: "Not used by any assistant"
        layer == GlobalLayer -> "Used by every conversation"
        else -> "Used by every $title conversation${listed?.let { " and by $it" }.orEmpty()}"
    }
}

fun instructionsPageSummary(layer: String, page: KnowledgePage, assistants: Collection<Assistant>, now: Instant = Clock.System.now()): String {
    val by = page.editedBy?.let { if (it == "You") " by you" else " by $it" }.orEmpty()

    return listOfNotNull(instructionsUsedBy(layer, page.title, assistants), page.editedAt?.let { "edited ${utcStamp(it, now)}$by" }).joinToString(" · ")
}
