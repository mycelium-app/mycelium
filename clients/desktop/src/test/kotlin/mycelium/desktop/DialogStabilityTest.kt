package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import mycelium.ui.BottomSheet
import mycelium.ui.Dialog
import mycelium.ui.Label
import mycelium.ui.LocalTouch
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

    @Test
    fun aTouchSheetKeepsItsBoundsWhenMoreChoicesLoad() {
        var loaded by mutableStateOf(false)

        rule.setContent {
            MyceliumTheme {
                CompositionLocalProvider(LocalTouch provides true) {
                    BottomSheet(onDismiss = {}) {
                        Label("Share with")
                        MyButton({}, text = "Sam")

                        if (loaded) {
                            MyButton({}, text = "Alex")
                        }
                    }
                }
            }
        }

        val sheet = rule.onNode(hasScrollAction())
        val title = rule.onNodeWithText("Share with")
        val sheetBounds = sheet.getUnclippedBoundsInRoot()
        val titleBounds = title.getUnclippedBoundsInRoot()
        rule.runOnIdle { loaded = true }
        rule.onNodeWithText("Alex").assertExists()

        assertEquals(sheetBounds, sheet.getUnclippedBoundsInRoot())
        assertEquals(titleBounds, title.getUnclippedBoundsInRoot())
        rule.onNodeWithText("Alex").performScrollTo().assertIsDisplayed()
    }
}
