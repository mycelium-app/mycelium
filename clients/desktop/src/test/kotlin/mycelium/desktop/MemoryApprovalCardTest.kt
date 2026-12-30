package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.runDesktopComposeUiTest
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpStatusCode
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.serializer
import mycelium.api.Event
import mycelium.api.MemoryApproval
import mycelium.api.MyceliumApi
import mycelium.api.StreamMessage
import mycelium.state.Store
import mycelium.state.buildThread
import mycelium.ui.InboxScreen
import mycelium.ui.LocalMemoryApprovals
import mycelium.ui.MyTheme
import mycelium.ui.MyceliumTheme
import mycelium.ui.ThreadView
import mycelium.ui.memoryApprovals
import org.junit.Rule
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.test.Test
import kotlin.test.assertEquals

private const val RequestId = "99999999-9999-9999-9999-999999999999"

private const val Shared = "The harbour gate opens at noon"

private const val Title = "Asked to share a memory with every conversation"

private const val AskingConversation = """[{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/harbour","title":"Gate hours","status":"done","acp_session_id":null,"mode":null,"model":null,"created_at":"2026-12-30T10:00:00Z","updated_at":"2026-12-30T10:05:00Z","archived_at":null}]"""

private fun rememberEvents(): List<Event> {
    val output = Json.encodeToString(serializer<String>(), "Nothing is stored yet. The person is asked whether every conversation may know this (request $RequestId), and you will be told.")

    return listOf(
        Event("c1", 1, "acp_update", Json.parseToJsonElement("""{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"mcp__mycelium__remember","kind":"other","status":"pending","rawInput":{}}}""")),
        Event("c1", 2, "acp_update", Json.parseToJsonElement("""{"sessionId":"s","update":{"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed","rawInput":{"text":"$Shared","scope":"global"},"content":[{"type":"content","content":{"type":"text","text":$output}}]}}""")),
    )
}

private fun approval(state: String) = """{"id":"$RequestId","conversation_id":"c1","text":"$Shared","state":"$state","created_at":"2026-12-30T10:00:00Z"}"""

@OptIn(ExperimentalTestApi::class)
class MemoryApprovalCardTest {
    @get:Rule
    val scopes = TestScopes()

    private val sent = CopyOnWriteArrayList<String>()

    private fun store(): Store {
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            sent += "${request.method.value} $path"
            val body = when {
                path.endsWith("/approve") -> approval("approved")
                path.endsWith("/decline") -> approval("declined")
                path.endsWith("/memory-approvals") -> "[${approval("requested")}]"
                path.endsWith("/conversations") -> AskingConversation
                path.endsWith("/inbox/feed") -> """{"posts":[]}"""
                path.endsWith("/privacy") -> """{}"""
                path.endsWith("/projects") || path.endsWith("/nodes") || path.endsWith("/groups") || path.endsWith("/workflows") || path.endsWith("/events") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, JsonHeaders)
        }

        return Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
    }

    private fun ComposeUiTest.showChat(store: Store) {
        val items = buildThread(rememberEvents())

        setContent {
            MyceliumTheme(true) {
                val state by store.state.collectAsState()

                CompositionLocalProvider(LocalMemoryApprovals provides memoryApprovals(store, state)) {
                    Box(Modifier.width(640.dp).background(MyTheme.colors.bgContent).padding(16.dp)) { ThreadView(items, onAnswer = { _, _ -> }, onStopWorkflow = {}, runsOnModel = false) }
                }
            }
        }
        await("Approve")
    }

    private fun ComposeUiTest.showNeedsYou(store: Store) {
        runBlocking { store.refresh() }

        setContent {
            val state by store.state.collectAsState()

            MyceliumTheme(true) {
                CompositionLocalProvider(LocalMemoryApprovals provides memoryApprovals(store, state)) {
                    InboxScreen(store, state, onOpenConversation = {}, onOpenNodes = {})
                }
            }
        }
        await("Approve")
    }

    private fun ComposeUiTest.await(text: String) = waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }

    @Test
    fun theCardInTheChatShowsTheMemoryAndApproves() = runDesktopComposeUiTest(width = 1440, height = 900) {
        showChat(store())

        onNodeWithText(Title).assertExists()
        onNodeWithText(Shared).assertExists()
        onNodeWithText("Approve").performClick()

        await("Approved")
        onNodeWithText("Decline").assertDoesNotExist()
        assertEquals(1, sent.count { it == "POST /api/v1/memory-approvals/$RequestId/approve" })
    }

    @Test
    fun theCardInTheChatDeclines() = runDesktopComposeUiTest(width = 1440, height = 900) {
        showChat(store())

        onNodeWithText("Decline").performClick()

        await("Declined")
        onNodeWithText("Approve").assertDoesNotExist()
        assertEquals(1, sent.count { it == "POST /api/v1/memory-approvals/$RequestId/decline" })
    }

    @Test
    fun aRequestDecidedOnAnotherDeviceLosesItsButtons() = runDesktopComposeUiTest(width = 1440, height = 900) {
        val store = store()
        showChat(store)

        store.receive(StreamMessage.MemoryApprovalChanged(MemoryApproval(RequestId, "c1", Shared, "approved", "2026-12-30T10:00:00Z")))

        await("Approved")
        onNodeWithText("Approve").assertDoesNotExist()
    }

    @Test
    fun needsYouApproves() = runDesktopComposeUiTest(width = 1440, height = 900) {
        showNeedsYou(store())

        onNodeWithText("Approve").performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Approve").fetchSemanticsNodes().isEmpty() }
        assertEquals(1, sent.count { it == "POST /api/v1/memory-approvals/$RequestId/approve" })
    }

    @Test
    fun needsYouDeclines() = runDesktopComposeUiTest(width = 1440, height = 900) {
        showNeedsYou(store())

        onNodeWithText("Decline").performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Decline").fetchSemanticsNodes().isEmpty() }
        assertEquals(1, sent.count { it == "POST /api/v1/memory-approvals/$RequestId/decline" })
    }
}
