package mycelium.desktop

import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.runBlocking
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals

private fun conversation(status: String, agentActive: Boolean) =
    """{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/app","title":"Plan the rollout","status":"$status","acp_session_id":"s1","created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z","agent_active":$agentActive}"""

private const val RunningTurn = """[{"conversation_id":"c1","seq":1,"kind":"user_message","payload":{"text":"go"}}]"""

private const val FailedTurn = """[{"conversation_id":"c1","seq":1,"kind":"user_message","payload":{"text":"go"}},{"conversation_id":"c1","seq":2,"kind":"error","payload":{"message":"Authentication required"}}]"""

private const val EndedTurn = """[{"conversation_id":"c1","seq":1,"kind":"user_message","payload":{"text":"go"}},{"conversation_id":"c1","seq":2,"kind":"turn_end","payload":{"stopReason":"end_turn"}}]"""

class ComposerWorkingTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val posted = java.util.concurrent.CopyOnWriteArrayList<String>()

    private fun show(conversation: String, events: String = EndedTurn) {
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            if (request.method == io.ktor.http.HttpMethod.Post) {
                posted += path

                return@MockEngine respond("", HttpStatusCode.NoContent)
            }
            val body = when {
                path.endsWith("/conversations") -> "[$conversation]"
                path.endsWith("/conversations/c1") -> conversation
                path.endsWith("/events") -> events
                path.endsWith("/queue") || path.endsWith("/nodes") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "application/json"))
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }
        rule.setContent { MyceliumTheme(true) { Shell(store, QuietPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Chat("c1")) } }
    }

    @Test
    fun theComposerOffersStopWhileTheAgentStreamsAnUnpromptedReplyInAReviewConversation() {
        show(conversation("working", agentActive = true))

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Stop the agent").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun theComposerDoesNotOfferStopWhileOnlyBackgroundAgentsRun() {
        show(conversation("working", agentActive = false))

        rule.waitUntil(5_000) { rule.onAllNodes(hasSetTextAction()).fetchSemanticsNodes().isNotEmpty() }
        assertEquals(0, rule.onAllNodesWithContentDescription("Stop the agent").fetchSemanticsNodes().size)
    }

    @Test
    fun theComposerDoesNotOfferStopWhenTheTurnHasEndedAndTheAgentWaitsForAnAnswer() {
        show(conversation("input", agentActive = true))

        rule.waitUntil(5_000) { rule.onAllNodes(hasSetTextAction()).fetchSemanticsNodes().isNotEmpty() }
        assertEquals(0, rule.onAllNodesWithContentDescription("Stop the agent").fetchSemanticsNodes().size)
        assertEquals(1, rule.onAllNodesWithContentDescription("Send").fetchSemanticsNodes().size)
        rule.captureScreen("composer-ended")
    }

    @Test
    fun pressingStopShowsStoppingAtOnce() {
        show(conversation("working", agentActive = true), RunningTurn)

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Stop the agent").fetchSemanticsNodes().isNotEmpty() }
        rule.captureScreen("composer-running")
        rule.onNodeWithContentDescription("Stop the agent").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Stopping").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(0, rule.onAllNodesWithContentDescription("Stop the agent").fetchSemanticsNodes().size)
        rule.captureScreen("composer-stopping")
    }

    @Test
    fun aStopTheNodeNeverAcknowledgesEndsInAFailureWithAWayOutInsteadOfSpinning() {
        show(conversation("working", agentActive = true), RunningTurn)

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Stop the agent").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Stop the agent").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Stopping").fetchSemanticsNodes().isNotEmpty() }

        rule.mainClock.advanceTimeBy(16_000)
        rule.waitForIdle()

        assertEquals(0, rule.onAllNodesWithContentDescription("Stopping").fetchSemanticsNodes().size)
        rule.onNodeWithContentDescription("Error: The agent didn't stop. Close the session to end it.").assertExists()
        rule.onNodeWithText("Close session").performClick()

        rule.waitUntil(5_000) { "/api/v1/conversations/c1/close" in posted }
        assertEquals(listOf("/api/v1/conversations/c1/cancel", "/api/v1/conversations/c1/close"), posted.filter { it.endsWith("/cancel") || it.endsWith("/close") })
    }

    @Test
    fun aCloseTheNodeNeverConfirmsEndsInTheSameFailureInsteadOfKeepingStop() {
        show(conversation("done", agentActive = true), RunningTurn)

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Stopping").fetchSemanticsNodes().isNotEmpty() }

        rule.mainClock.advanceTimeBy(16_000)
        rule.waitForIdle()

        assertEquals(0, rule.onAllNodesWithContentDescription("Stopping").fetchSemanticsNodes().size)
        rule.onNodeWithContentDescription("Error: The agent didn't stop. Close the session to end it.").assertExists()
    }

    @Test
    fun aTurnThatEndedInAnErrorDoesNotOfferStop() {
        show(conversation("failed", agentActive = false), FailedTurn)

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Authentication required", substring = true).fetchSemanticsNodes().isNotEmpty() }

        assertEquals(0, rule.onAllNodesWithContentDescription("Stop the agent").fetchSemanticsNodes().size)
    }
}
