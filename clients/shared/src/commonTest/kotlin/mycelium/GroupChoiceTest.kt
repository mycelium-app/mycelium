package mycelium

import mycelium.state.AllGroups
import mycelium.state.NoGroup
import mycelium.state.chosenGroups
import mycelium.state.groupScope
import mycelium.state.inGroup
import mycelium.state.toggledGroup
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class GroupChoiceTest {
    @Test
    fun aCombinationHoldsEveryChosenGroupAndNothingElse() {
        val choice = toggledGroup(toggledGroup("w", "i"), NoGroup)

        assertEquals(setOf("w", "i", NoGroup), chosenGroups(choice))
        assertEquals(listOf(true, true, true, false), listOf("w", "i", null, "p").map { inGroup(it, choice) })
    }

    @Test
    fun allGroupsClearsTheOthersAndUntickingTheLastOneReturnsToIt() {
        assertEquals(AllGroups, toggledGroup("w,i", AllGroups))
        assertEquals(AllGroups, toggledGroup("w", "w"))
        assertEquals("w", toggledGroup(AllGroups, "w"))
    }

    @Test
    fun aClosedGroupIsLeftOutOfACombinationUntilNothingElseIsChosen() {
        val scope = groupScope("w,i", setOf("w"))

        assertFalse(inGroup("w", scope))
        assertTrue(inGroup("i", scope))
        assertEquals(setOf("w"), chosenGroups(groupScope("w", setOf("w"))))
    }
}
