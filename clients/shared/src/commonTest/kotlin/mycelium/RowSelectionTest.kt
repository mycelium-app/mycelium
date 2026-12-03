package mycelium

import kotlin.test.Test
import kotlin.test.assertEquals
import mycelium.state.KeepState
import mycelium.state.RowSelection

class RowSelectionTest {
    private val order = listOf("c1", "c2", "c3", "c4", "c5")

    @Test
    fun aRangeSelectsEveryRowBetweenTheLastToggledRowAndTheOneShiftClicked() {
        val picked = RowSelection().toggle("c2").toggleRange(order, "c4")

        assertEquals(setOf("c2", "c3", "c4"), picked.ids)
    }

    @Test
    fun aRangeUpwardsSelectsTheSameRows() {
        val picked = RowSelection().toggle("c4").toggleRange(order, "c2")

        assertEquals(setOf("c2", "c3", "c4"), picked.ids)
    }

    @Test
    fun aRangeEndingOnASelectedRowClearsTheRange() {
        val picked = RowSelection(setOf("c1", "c2", "c3", "c4")).toggle("c1").toggleRange(order, "c3")

        assertEquals(setOf("c4"), picked.ids)
    }

    @Test
    fun aRangeWithoutAnEarlierToggleSelectsOnlyThatRow() {
        val picked = RowSelection().toggleRange(order, "c3")

        assertEquals(setOf("c3"), picked.ids)
    }

    @Test
    fun selectAllSelectsEveryShownRowAndKeepsRowsSelectedUnderAnotherFilter() {
        val shown = listOf("c2", "c3")
        val picked = RowSelection(setOf("c5")).toggleAll(shown)

        assertEquals(setOf("c2", "c3", "c5"), picked.ids)
        assertEquals(KeepState.All, picked.state(shown))
    }

    @Test
    fun selectAllClearsTheShownRowsWhenAllAreSelected() {
        val shown = listOf("c2", "c3")
        val cleared = RowSelection(setOf("c2", "c3", "c5")).toggleAll(shown)

        assertEquals(setOf("c5"), cleared.ids)
        assertEquals(KeepState.None, cleared.state(shown))
    }

    @Test
    fun selectAllIsMixedWhenSomeShownRowsAreSelected() {
        val picked = RowSelection(setOf("c2"))

        assertEquals(KeepState.Some, picked.state(listOf("c2", "c3")))
        assertEquals(setOf("c2", "c3"), picked.toggleAll(listOf("c2", "c3")).ids)
    }
}
