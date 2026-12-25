package mycelium

import mycelium.api.KnowledgeProposal
import mycelium.state.PagePiece
import mycelium.state.pagePieces
import mycelium.state.pageText
import kotlin.test.Test
import kotlin.test.assertEquals

class InstructionsPageTest {
    private fun proposal(id: String, old: String, new: String) = KnowledgeProposal(id = id, authorName = "Harbour owner", createdAt = "2026-10-24T23:12:00Z", oldText = old, newText = new)

    @Test
    fun aChangedLineSplitsThePageAroundIt() {
        val pieces = pagePieces("a\nb\nc", listOf(proposal("p1", "a\nb\nc", "a\nB\nc")))

        assertEquals(listOf(PagePiece.Text("a"), PagePiece.Change("p1", listOf("b"), listOf("B"), last = true), PagePiece.Text("c")), pieces)
    }

    @Test
    fun theTextOfThePageLeavesProposedLinesOut() {
        val body = "a\nb\n\nc"

        assertEquals(body, pageText(pagePieces(body, listOf(proposal("p1", body, "a\nnew\nb\n\nC")))))
    }

    @Test
    fun aProposalMadeBeforeAnUnrelatedEditStillFindsItsLine() {
        val pieces = pagePieces("intro\na\nb", listOf(proposal("p1", "a\nb", "a\nB")))

        assertEquals(listOf(PagePiece.Text("intro\na"), PagePiece.Change("p1", listOf("b"), listOf("B"), last = true)), pieces)
    }

    @Test
    fun aProposalWhoseLineIsGoneHasNoPlace() {
        assertEquals(listOf<PagePiece>(PagePiece.Text("a\nx")), pagePieces("a\nx", listOf(proposal("p1", "a\nb", "a\nB"))))
    }

    @Test
    fun ofTwoProposalsForTheSameLineOnlyTheFirstIsPlaced() {
        val pieces = pagePieces("a", listOf(proposal("p1", "a", "b"), proposal("p2", "a", "c")))

        assertEquals(listOf<PagePiece>(PagePiece.Change("p1", listOf("a"), listOf("b"), last = true)), pieces)
    }

    @Test
    fun onlyTheLastChangeOfAProposalCarriesItsDecision() {
        val pieces = pagePieces("a\nb\nc", listOf(proposal("p1", "a\nb\nc", "A\nb\nC")))

        assertEquals(listOf(false, true), pieces.filterIsInstance<PagePiece.Change>().map { it.last })
    }

    @Test
    fun anEmptyPageCanStillBeTypedInto() {
        assertEquals(listOf<PagePiece>(PagePiece.Text("")), pagePieces("", emptyList()))
    }
}
