package mycelium.desktop

import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.test.performTouchInput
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
import androidx.compose.ui.unit.dp
import mycelium.ui.BottomSheet
import mycelium.ui.Dialog
import mycelium.ui.Label
import mycelium.ui.LocalTouch
import mycelium.ui.MyButton
import mycelium.ui.MyceliumTheme
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class DialogStabilityTest {
    @get:Rule
    val rule = createComposeRule()

    @Test
    fun swipingATouchDialogDownClosesIt() {
        var dismissed by mutableStateOf(false)

        rule.setContent {
            MyceliumTheme {
                CompositionLocalProvider(LocalTouch provides true) {
                    Dialog(onDismiss = { dismissed = true }) {
                        Label("Rename the conversation")
                        MyButton({}, text = "Rename")
                    }
                }
            }
        }

        rule.onNodeWithText("Rename the conversation").performTouchInput { swipeDown(startY = centerY, endY = centerY + 400f) }
        rule.waitForIdle()

        assertTrue(dismissed)
    }

    @Test
    fun swipingDownOnAScrolledSheetScrollsItBackBeforeClosingIt() {
        var dismissed by mutableStateOf(false)

        rule.setContent {
            MyceliumTheme {
                CompositionLocalProvider(LocalTouch provides true) {
                    BottomSheet(onDismiss = { dismissed = true }) {
                        repeat(40) { MyButton({}, text = "Person ${it + 1}") }
                    }
                }
            }
        }

        rule.onNodeWithText("Person 40").performScrollTo()
        rule.onNode(hasScrollAction()).performTouchInput { swipeDown(startY = centerY, endY = centerY + 200f) }
        rule.waitForIdle()

        assertEquals(false, dismissed)
    }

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
    fun aLoadingTouchSheetKeepsItsBoundsAndShowsSeveralLoadedRows() {
        var loading by mutableStateOf(true)

        rule.setContent {
            MyceliumTheme {
                CompositionLocalProvider(LocalTouch provides true) {
                    BottomSheet(onDismiss = {}, loading = loading) {
                        if (loading) {
                            Label("Loading people")
                        } else {
                            repeat(20) { MyButton({}, text = "Person ${it + 1}") }
                        }
                    }
                }
            }
        }

        val sheet = rule.onNode(hasScrollAction())
        val sheetBounds = sheet.getUnclippedBoundsInRoot()
        rule.runOnIdle { loading = false }
        rule.onNodeWithText("Person 20").assertExists()

        assertEquals(sheetBounds, sheet.getUnclippedBoundsInRoot())

        for (person in 1..4) {
            val row = rule.onNodeWithText("Person $person").assertIsDisplayed()

            assertTrue(row.getUnclippedBoundsInRoot().bottom <= sheetBounds.bottom)
        }

        rule.onNodeWithText("Person 20").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun aTouchSheetWithAllItsContentOpensAtItsNaturalHeight() {
        rule.setContent {
            MyceliumTheme {
                CompositionLocalProvider(LocalTouch provides true) {
                    BottomSheet(onDismiss = {}) {
                        MyButton({}, text = "Sam")
                    }
                }
            }
        }

        val bounds = rule.onNode(hasScrollAction()).getUnclippedBoundsInRoot()

        assertTrue(bounds.bottom - bounds.top < 120.dp)
        rule.onNodeWithText("Sam").assertIsDisplayed()
    }
}
