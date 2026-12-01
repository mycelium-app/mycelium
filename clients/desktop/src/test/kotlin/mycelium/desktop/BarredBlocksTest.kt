package mycelium.desktop

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import mycelium.state.ThreadItem
import mycelium.state.ToolStatus
import mycelium.ui.MyceliumTheme
import mycelium.ui.ThreadView
import org.junit.Rule
import kotlin.test.Test

class BarredBlocksTest {
    @get:Rule
    val rule = createComposeRule()

    @Test
    fun aTurnWithAQuotedTableACommandsTableAndLiveThinkingShowsThemAll() {
        val steps = "1. Check the services\n   - the gateway\n   - the proxy\n2. Report back\n\n> | Service | URL |\n> |---|---|\n> | Outline | https://docs.example.com |\n\n> [!NOTE]\n> | Check | Result |\n> |---|---|\n> | build | passed |"
        val command = ThreadItem.ToolCall("t1", "call1", "Bash", "execute", "cat services.md", ToolStatus.Done, null, "| Service | URL |\n|---|---|\n| Grafana | https://grafana.example.com |")
        val items = listOf(ThreadItem.AgentMessage("m1", steps), command, ThreadItem.Thought("th1", "Looking at the services", startedAt = "2026-12-01T16:00:55Z"))

        rule.setContent { MyceliumTheme(true) { ThreadView(items, onAnswer = { _, _ -> }, onStopWorkflow = {}, runsOnModel = false, working = true) } }

        rule.onNodeWithText("the proxy", useUnmergedTree = true).assertIsDisplayed()
        rule.onNodeWithText("Outline", useUnmergedTree = true).assertIsDisplayed()
        rule.onNodeWithText("passed", useUnmergedTree = true).assertIsDisplayed()
        rule.onNodeWithContentDescription("Thinking", substring = true).assertIsDisplayed()
    }
}
