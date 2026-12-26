package mycelium.desktop

import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.Rule
import kotlin.test.Test

private const val Flagged = ""","flagged_at":"2026-10-22T10:06:00Z","flag_reason":"Which day suits you?""""

private const val Dismissed = ""","dismissed_at":"2026-10-22T10:07:00Z""""

private const val Question = """[{"conversation_id":"c1","seq":1,"kind":"acp_update","payload":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Shall I book the table for Friday?"}}},"created_at":"2026-10-22T10:05:00Z"}]"""

private fun waitingChat(status: String, extra: String) =
    """{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/harbour","title":"Book the table","status":"$status","acp_session_id":null,"mode":null,"model":null,"created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:05:00Z","archived_at":null$extra}"""

@OptIn(ExperimentalTestApi::class)
class InboxDismissTest {
    @get:Rule
    val scopes = TestScopes()

    private val answers = ArrayDeque<CompletableDeferred<Pair<HttpStatusCode, String>>>()

    private fun answer() = CompletableDeferred<Pair<HttpStatusCode, String>>().also { answers += it }

    private fun ComposeUiTest.showInbox(chat: String) {
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            if (request.method == HttpMethod.Patch) {
                val (status, body) = answers.removeFirst().await()

                return@MockEngine respond(body, status, JsonHeaders)
            }

            val body = when {
                path.endsWith("/conversations") -> "[$chat]"
                path.endsWith("/conversations/c1/events") -> Question
                path.endsWith("/inbox/feed") -> """{"posts":[]}"""
                path.endsWith("/nodes") || path.endsWith("/projects") || path.endsWith("/groups") || path.endsWith("/workflows") || path.endsWith("/queue") || path.endsWith("/session-updates") || path.endsWith("/events") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, JsonHeaders)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking { store.refresh() }
        setContent { MyceliumTheme(true) { Shell(store, AppsPlatform(), Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Inbox) } }
        awaitCard()
    }

    private fun ComposeUiTest.awaitCard() = waitUntil(timeoutMillis = 5_000) { shown("Waiting for a reply") }

    private fun ComposeUiTest.shown(text: String) = onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()

    private fun ComposeUiTest.dismissAndExpectNoCard() {
        onNodeWithText("Dismiss").performClick()
        waitForIdle()
        onNodeWithText("Waiting for a reply").assertDoesNotExist()
    }

    private fun ComposeUiTest.expectNoCardOnceSaved(answer: CompletableDeferred<Pair<HttpStatusCode, String>>, saved: String) {
        answer.complete(HttpStatusCode.OK to saved)
        waitForIdle()
        onNodeWithText("Waiting for a reply").assertDoesNotExist()
        onNodeWithText("Try again").assertDoesNotExist()
    }

    @Test
    fun dismissOnAFlaggedCardRemovesItBeforeTheServerAnswers() = runDesktopComposeUiTest(width = 1280, height = 900) {
        val answer = answer()
        showInbox(waitingChat("done", Flagged))
        onNodeWithText("Flagged for you").assertExists()

        dismissAndExpectNoCard()
        expectNoCardOnceSaved(answer, waitingChat("done", ""))
    }

    @Test
    fun dismissOnAChatThatOnlyWaitsForInputRemovesItsCardBeforeTheServerAnswers() = runDesktopComposeUiTest(width = 1280, height = 900) {
        val answer = answer()
        showInbox(waitingChat("input", ""))

        dismissAndExpectNoCard()
        expectNoCardOnceSaved(answer, waitingChat("input", Dismissed))
    }

    @Test
    fun aRefusedDismissPutsTheCardBackAndTryAgainDismissesIt() = runDesktopComposeUiTest(width = 1280, height = 900) {
        val refused = answer()
        val accepted = answer()
        showInbox(waitingChat("input", ""))

        dismissAndExpectNoCard()
        refused.complete(HttpStatusCode.InternalServerError to """{"error":"internal","message":"The control plane could not save this."}""")
        awaitCard()
        onNodeWithText("Could not dismiss Book the table.", substring = true).assertExists()

        onNodeWithText("Try again").performClick()
        waitForIdle()
        onNodeWithText("Waiting for a reply").assertDoesNotExist()
        expectNoCardOnceSaved(accepted, waitingChat("input", Dismissed))
    }

    @Test
    fun onlyAFlaggedChatSaysFlaggedForYou() = runDesktopComposeUiTest(width = 1280, height = 900) {
        showInbox(waitingChat("input", ""))

        onNodeWithText("Shall I book the table for Friday?").assertExists()
        onNodeWithText("Flagged for you").assertDoesNotExist()
        saveShot("218-waiting-1280")
    }

    @Test
    fun theFlaggedCardIsWholeAtDesktopWidth() = runDesktopComposeUiTest(width = 1280, height = 900) {
        showInbox(waitingChat("done", Flagged))
        saveShot("218-flagged-1280")
    }

    @Test
    fun theWaitingCardIsWholeAtPhoneWidth() = runDesktopComposeUiTest(width = 360, height = 780) {
        showInbox(waitingChat("input", ""))
        saveShot("218-waiting-360")
        textIsWhole(listOf("Send reply", "Open conversation", "Dismiss", "Waiting for a reply"))
    }

    @Test
    fun theFlaggedCardIsWholeAtPhoneWidth() = runDesktopComposeUiTest(width = 360, height = 780) {
        showInbox(waitingChat("done", Flagged))
        saveShot("218-flagged-360")
        textIsWhole(listOf("Send reply", "Open conversation", "Dismiss", "Waiting for a reply"))
    }
}
