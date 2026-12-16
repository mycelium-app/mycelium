package mycelium.desktop

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.runBlocking
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.AccountsSettings
import mycelium.ui.MyceliumTheme
import mycelium.ui.NodesSettings
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals

private const val ThreeNodes = """[
{"id":"n3","name":"willow","hostname":"willow","os":"linux","arch":"x86_64","version":"v0.34.55","update_available":"v0.34.66","online":true,"draining":false,
 "agents":[{"agent":"claude","version":"@agentclientprotocol/claude-agent-acp 0.94.0","available":true,"update_available":"0.108.1"},{"agent":"codex","version":"@agentclientprotocol/codex-acp 2.2.2","available":true,"update_available":"2.7.0"},{"agent":"vibe","available":false},{"agent":"opencode","available":false}],
 "logins":[{"agent":"claude","account":"sam@example.com","method":"oauth_token","state":"signed_in","windows":[{"name":"five_hour","used_percent":2.0},{"name":"seven_day","used_percent":2.0}]},{"agent":"codex","account":"alex@example.org","method":"device_auth","state":"signed_out"},{"agent":"opencode","account":"SubQ","method":"provider","state":"signed_in"}]},
{"id":"n1","name":"atlas","hostname":"atlas","os":"linux","arch":"x86_64","version":"v0.34.66","online":true,"draining":false,
 "agents":[{"agent":"claude","version":"@agentclientprotocol/claude-agent-acp 0.108.1","available":true},{"agent":"codex","version":"@agentclientprotocol/codex-acp 2.7.0","available":true},{"agent":"vibe","version":"3.1.3","available":true},{"agent":"opencode","version":"opencode v2.5.1","available":true}],
 "logins":[{"agent":"claude","account":"sam@example.com","method":"oauth_token","state":"signed_in"},{"agent":"claude","account":"alex@example.org","method":"oauth_token","state":"signed_in","windows":[{"name":"five_hour","used_percent":100.0},{"name":"seven_day","used_percent":45.0}]},{"agent":"codex","account":"alex@example.org","method":"device_auth","state":"signed_in"},{"agent":"opencode","account":"SubQ","method":"provider","state":"signed_in"}]},
{"id":"n2","name":"orion","hostname":"orion","os":"linux","arch":"x86_64","version":"v0.34.66","online":false,"last_seen_at":"2026-11-20T10:00:00Z","draining":false,
 "agents":[{"agent":"claude","version":"@agentclientprotocol/claude-agent-acp 0.108.1","available":true},{"agent":"codex","version":"@agentclientprotocol/codex-acp 2.7.0","available":true},{"agent":"vibe","available":false},{"agent":"opencode","available":false}],
 "logins":[{"agent":"claude","account":"alex@example.org","method":"oauth_token","state":"signed_in"},{"agent":"opencode","account":"SubQ","method":"provider","state":"signed_in"}]}]"""

class AccountsAndNodesTablesTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private fun store(): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = SynchronousMockEngine { request ->
            when {
                request.url.encodedPath.endsWith("/nodes") -> respond(ThreeNodes, HttpStatusCode.OK, json)
                else -> respond("[]", HttpStatusCode.OK, json)
            }
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking { store.refresh() }

        return store
    }

    private fun clippedText(): List<String> {
        val texts = rule.onAllNodes(androidx.compose.ui.test.SemanticsMatcher.keyIsDefined(SemanticsProperties.Text), useUnmergedTree = true).fetchSemanticsNodes()

        return texts.filter { node ->
            val layouts = mutableListOf<TextLayoutResult>()
            node.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(layouts)
            layouts.any { it.multiParagraph.intrinsics.minIntrinsicWidth > it.size.width + 0.5f || it.didOverflowHeight || (0 until it.lineCount).any { line -> it.isLineEllipsized(line) || it.getLineRight(line) > it.size.width + 0.5f } }
        }.map { it.config[SemanticsProperties.Text].joinToString() }
    }

    private fun showAt(width: Int, table: @Composable (Store) -> Unit) {
        val store = store()

        rule.setContent { MyceliumTheme(true) { Box(Modifier.width(width.dp)) { table(store) } } }
        rule.waitForIdle()
    }

    private fun scrollsSideways(): Boolean =
        rule.onAllNodes(androidx.compose.ui.test.SemanticsMatcher.keyIsDefined(SemanticsProperties.HorizontalScrollAxisRange)).fetchSemanticsNodes().any { it.config[SemanticsProperties.HorizontalScrollAxisRange].maxValue() > 0f }

    private fun theNodesTableFits(width: Int) {
        showAt(width) { NodesSettings(it, QuietPlatform) {} }

        assertEquals(emptyList(), clippedText())
        assertEquals(false, scrollsSideways())
        rule.onNodeWithText("Mycelium, Claude Code and Codex are behind").assertExists()
        assertEquals(3, rule.onAllNodesWithContentDescription("Claude Code").fetchSemanticsNodes().size)
    }

    @Test
    fun theNodesTableFitsADesktopWindow() = theNodesTableFits(1280)

    @Test
    fun theNodesTableFitsAPhone() = theNodesTableFits(360)

    @Test
    fun theAccountsTableTruncatesNoTextOnADesktopWidth() {
        showAt(980) { AccountsSettings(it) }

        assertEquals(emptyList(), clippedText())
    }

    @Test
    fun theAccountsTableTruncatesNoTextInANarrowWindowAndScrollsInstead() {
        showAt(420) { AccountsSettings(it) }

        assertEquals(emptyList(), clippedText())
    }

    @Test
    fun eachNodeShowsItsAgentsAndOnlyWhatIsBehind() {
        showAt(980) { NodesSettings(it, QuietPlatform) {} }

        rule.onNodeWithContentDescription("Update willow").assertExists()
        rule.onNodeWithText("Up to date").assertExists()
        rule.onNodeWithText("Up to date when last seen").assertExists()
        assertEquals(1, rule.onAllNodesWithContentDescription("OpenCode").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithContentDescription("Update atlas").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("Install").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("0.108.1", substring = true).fetchSemanticsNodes().size)
    }

    @Test
    fun anOpencodeProviderIsReadyOnEveryNodeWithNothingToSignInTo() {
        showAt(980) { AccountsSettings(it) }

        rule.onNodeWithText("SubQ").assertExists()
        rule.onNodeWithText("Ready on every node").assertExists()
        rule.onNodeWithText("Choose providers").assertExists()
        assertEquals(0, rule.onAllNodesWithContentDescription("Add SubQ", substring = true).fetchSemanticsNodes().size)
    }
}
