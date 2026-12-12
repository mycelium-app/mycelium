package mycelium

import kotlin.test.Test
import kotlin.test.assertEquals
import mycelium.state.findRanges
import mycelium.state.findSnippet
import mycelium.state.foundWhen

class FindTest {
    @Test
    fun everyWordOfTheQueryIsFoundWhateverItsCase() {
        assertEquals(listOf(0..3, 5..9, 17..21), findRanges("Move north, then NORTH again", "north  move"))
    }

    @Test
    fun aSnippetIsOneLineStartingShortlyBeforeTheFirstMatch() {
        val text = "First line of a long reply.\nIt goes on for a while about weather and maps before it finally mentions the zeppelin."

        assertEquals("…and maps before it finally mentions the zeppelin.", findSnippet(text, "zeppelin"))
        assertEquals("Short note on the zeppelin", findSnippet("Short note\non the zeppelin", "zeppelin"))
    }

    @Test
    fun aMatchSaysWhenInUtcRelativeToToday() {
        assertEquals("Today 14:02", foundWhen("2026-12-11T14:02:09Z", "2026-12-11"))
        assertEquals("Yesterday 18:12", foundWhen("2026-12-10T18:12:00Z", "2026-12-11"))
        assertEquals("3 Dec 09:30", foundWhen("2026-12-03T09:30:00Z", "2026-12-11"))
    }
}
