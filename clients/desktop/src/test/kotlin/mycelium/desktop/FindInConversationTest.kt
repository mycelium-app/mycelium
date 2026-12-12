package mycelium.desktop

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelected
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.withKeyDown
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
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

private const val Idle = """{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/app","title":"Plan the hangars","status":"review","acp_session_id":"s1","created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z"}"""

private const val NewestTurn = 10

private fun asked(seq: Int, text: String) = """{"conversation_id":"c1","seq":$seq,"kind":"user_message","payload":{"text":"$text"},"created_at":"2026-10-22T10:00:00Z"}"""

private fun replied(seq: Int, text: String) =
    """{"conversation_id":"c1","seq":$seq,"kind":"acp_update","payload":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"$text"}}},"created_at":"2026-10-22T10:00:01Z"}"""

private fun ended(seq: Int) = """{"conversation_id":"c1","seq":$seq,"kind":"turn_end","payload":{"stop_reason":"end_turn"},"created_at":"2026-10-22T10:00:02Z"}"""

private fun turn(first: Int, question: String, answer: String) = listOf(asked(first, question), replied(first + 1, answer), ended(first + 2))

private val OldTurn = turn(1, "Where does the zeppelin sleep?", "The zeppelin sleeps in the north hangar.")

private val NewerTurns = (0 until 40).flatMap { n -> turn(NewestTurn + n * 3, "Check shelf $n", "Shelf $n is tidy.") } + turn(NewestTurn + 120, "Move the zeppelin south", "Moved it.")

private const val Found = """{"messages":[
{"seq":130,"kind":"user_message","at":"2026-10-22T10:00:00Z","text":"Move the zeppelin south"},
{"seq":3,"kind":"turn_end","at":"2026-10-22T10:00:02Z","text":"The zeppelin sleeps in the north hangar."},
{"seq":1,"kind":"user_message","at":"2026-10-22T10:00:00Z","text":"Where does the zeppelin sleep?"}],"more":false}"""

@OptIn(ExperimentalTestApi::class)
class FindInConversationTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private fun show(width: Dp = 1280.dp) {
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val before = request.url.parameters["before"]?.toLongOrNull()
            val body = when {
                path.endsWith("/conversations") -> "[$Idle]"
                path.endsWith("/conversations/c1") -> Idle
                path.endsWith("/events") && before != null && before <= NewestTurn -> OldTurn.joinToString(",", "[", "]")
                path.endsWith("/events") && before != null -> NewerTurns.joinToString(",", "[", "]")
                path.endsWith("/events") -> "[]"
                path.endsWith("/find") -> Found
                path.endsWith("/queue") || path.endsWith("/nodes") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "application/json"))
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }
        rule.setContent { MyceliumTheme(true) { Box(Modifier.size(width, 900.dp)) { Shell(store, QuietPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Chat("c1")) } } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Moved it.").fetchSemanticsNodes().isNotEmpty() }
    }

    private fun composer() = rule.onNode(hasSetTextAction() and hasContentDescription("Message"))

    private fun findField() = rule.onNode(hasSetTextAction() and hasContentDescription("Find in this conversation"))

    private fun openFind(query: String) {
        composer().performClick()
        composer().performKeyInput { withKeyDown(Key.CtrlLeft) { pressKey(Key.F) } }
        findField().performTextInput(query)
        rule.waitUntil(5_000) { rule.onAllNodesWithText("3 messages, newest first (UTC)").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun ctrlFOpensFindAndSelectsTheNewestMatch() {
        show()
        openFind("zeppelin")

        rule.onNode(isSelected() and hasText("Move the zeppelin south", substring = true)).assertExists()
        rule.captureScreen("find-1280")
    }

    @Test
    fun enterOnAnOlderMatchThatIsNotLoadedLoadsItAndJumpsToIt() {
        show()
        assertEquals(0, rule.onAllNodesWithText("Where does the zeppelin sleep?").fetchSemanticsNodes().size)
        openFind("zeppelin")

        val field = findField()
        field.performKeyInput { pressKey(Key.DirectionDown) }
        field.performKeyInput { pressKey(Key.DirectionDown) }
        field.performKeyInput { pressKey(Key.Enter) }

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Where does the zeppelin sleep?").fetchSemanticsNodes().any { node -> node.boundsInRoot.height > 0f } }
    }

    @Test
    fun escapeClosesFindAndFocusGoesBackToTheComposer() {
        show()
        openFind("zeppelin")

        findField().performKeyInput { pressKey(Key.Escape) }

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Close find").fetchSemanticsNodes().isEmpty() }
        composer().assertIsFocused()
    }

    @Test
    fun onAPhoneTheListFillsTheWidthUnderTheHeader() {
        show(360.dp)
        openFind("zeppelin")

        rule.captureScreen("find-360")
    }
}
