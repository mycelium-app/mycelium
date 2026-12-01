package mycelium.desktop

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import mycelium.ui.Dialog
import mycelium.ui.Label
import mycelium.ui.MyButton
import mycelium.ui.MyceliumTheme
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals

class DialogStabilityTest {
    @get:Rule
    val rule = createComposeRule()

    @Test
    fun aDialogThatGrowsKeepsItsTitleAndButtonsWhereTheyAre() {
        var grown by mutableStateOf(false)

        rule.setContent {
            MyceliumTheme {
                Dialog(onDismiss = {}) {
                    Label("Share the artefact")
                    MyButton({}, text = "Add access")

                    if (grown) {
                        repeat(6) { Label("Access request $it") }
                    }
                }
            }
        }

        val title = rule.onNodeWithText("Share the artefact").getUnclippedBoundsInRoot()
        val button = rule.onNodeWithText("Add access").getUnclippedBoundsInRoot()
        grown = true
        rule.waitForIdle()

        assertEquals(title, rule.onNodeWithText("Share the artefact").getUnclippedBoundsInRoot())
        assertEquals(button, rule.onNodeWithText("Add access").getUnclippedBoundsInRoot())
    }
}
