package mycelium.desktop

import androidx.compose.foundation.layout.height
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onLast
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.unit.dp
import mycelium.state.ThreadItem
import mycelium.ui.MyceliumTheme
import mycelium.ui.ThreadView
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals

class ThreadFollowTest {
    @get:Rule
    val rule = createComposeRule()

    private fun messages(count: Int) = (1..count).map { ThreadItem.AgentMessage("m$it", "Message $it") }

    @Test
    fun aNewMessageScrollsIntoViewWhenTheNewestIsShowing() {
        val items = mutableStateOf<List<ThreadItem>>(messages(30))
        rule.setContent { MyceliumTheme(true) { ThreadView(items.value, onAnswer = { _, _ -> }, onStopWorkflow = {}, modifier = Modifier.height(300.dp), runsOnModel = false) } }

        rule.runOnIdle { items.value = messages(31) }

        rule.onNodeWithText("Message 31").assertIsDisplayed()
    }

    @Test
    fun aReaderScrolledUpStaysPutAndTheButtonTakesThemToTheNewest() {
        val items = mutableStateOf<List<ThreadItem>>(messages(30))
        rule.setContent { MyceliumTheme(true) { ThreadView(items.value, onAnswer = { _, _ -> }, onStopWorkflow = {}, modifier = Modifier.height(300.dp).testTag("thread"), runsOnModel = false) } }
        rule.onNodeWithContentDescription("Conversation").performTouchInput { swipeDown() }

        rule.runOnIdle { items.value = messages(31) }

        rule.onNodeWithContentDescription("Scroll to the newest message").performClick()
        rule.onNodeWithText("Message 31").assertIsDisplayed()
    }

    @Test
    fun aGrowingReplyStaysAtItsEndUntilTheReaderScrollsUpAndThenTheTextStaysPut() {
        fun reply(lines: Int) = listOf(ThreadItem.AgentMessage("a", (1..lines).joinToString("\n\n") { "Line $it" }))
        val items = mutableStateOf<List<ThreadItem>>(reply(5))
        rule.setContent { MyceliumTheme(true) { ThreadView(items.value, onAnswer = { _, _ -> }, onStopWorkflow = {}, modifier = Modifier.height(300.dp), runsOnModel = false) } }

        rule.runOnIdle { items.value = reply(40) }
        rule.onNodeWithText("Line 40").assertIsDisplayed()

        rule.onNodeWithContentDescription("Conversation").performTouchInput { swipeDown() }
        rule.waitForIdle()
        val before = rule.onNodeWithText("Line 30").getUnclippedBoundsInRoot().top

        rule.runOnIdle { items.value = reply(60) }

        rule.onNodeWithText("Line 60").assertIsNotDisplayed()
        assertEquals(before.value, rule.onNodeWithText("Line 30").getUnclippedBoundsInRoot().top.value, 1f)
    }

    @Test
    fun scrollingToTheTopOfAReplyShowsItsFirstMessageNotTheStartOfTheChat() {
        val earlier = listOf(ThreadItem.UserMessage("u0", "First question"), ThreadItem.AgentMessage("a0", "First answer"), ThreadItem.TurnEnd("t0", "end_turn"))
        val reply = (1..30).map { ThreadItem.AgentMessage("r$it", "Reply part $it") }
        val items = earlier + ThreadItem.UserMessage("u1", "Second question") + reply + ThreadItem.TurnEnd("t1", "end_turn")
        rule.setContent { MyceliumTheme(true) { ThreadView(items, onAnswer = { _, _ -> }, onStopWorkflow = {}, modifier = Modifier.height(300.dp).testTag("thread"), runsOnModel = false) } }

        rule.onAllNodesWithContentDescription("Scroll to the top of this reply").onLast().performClick()
        rule.waitForIdle()

        rule.onNodeWithText("Reply part 1").assertIsDisplayed()
        rule.onNodeWithText("First answer").assertDoesNotExist()
    }
}
