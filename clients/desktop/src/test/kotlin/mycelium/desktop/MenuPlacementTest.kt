package mycelium.desktop

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.runDesktopComposeUiTest
import androidx.compose.ui.unit.dp
import mycelium.ui.MenuItem
import mycelium.ui.MenuPopup
import mycelium.ui.MyButton
import mycelium.ui.MyIcon
import mycelium.ui.MyceliumTheme
import kotlin.test.Test
import kotlin.test.assertTrue

@OptIn(ExperimentalTestApi::class)
class MenuPlacementTest {
    private fun longMenuLeavesItsButtonVisible(above: Int) = runDesktopComposeUiTest(width = 1280, height = 900) {
        setContent {
            MyceliumTheme(true) {
                Column {
                    Spacer(Modifier.height(above.dp))

                    Box {
                        var open by remember { mutableStateOf(false) }

                        MyButton({ open = true }, icon = MyIcon.Restore, description = "Sessions")

                        if (open) {
                            MenuPopup(onDismiss = { open = false }) {
                                for (item in 1..40) {
                                    MenuItem("Session $item", onClick = {})
                                }
                            }
                        }
                    }
                }
            }
        }
        onNodeWithContentDescription("Sessions").performClick()
        waitForIdle()

        val button = onNodeWithContentDescription("Sessions").fetchSemanticsNode().boundsInWindow
        val covering = onAllNodesWithText("Session ", substring = true).fetchSemanticsNodes().map { it.boundsInWindow }.filter { it.overlaps(button) }

        assertTrue(covering.isEmpty(), "menu items $covering cover their button at $button")
    }

    @Test
    fun aLongMenuFromAHeaderButtonOpensBelowItAndScrolls() = longMenuLeavesItsButtonVisible(above = 40)

    @Test
    fun aLongMenuFromAButtonNearTheBottomOpensAboveItAndScrolls() = longMenuLeavesItsButtonVisible(above = 820)
}
