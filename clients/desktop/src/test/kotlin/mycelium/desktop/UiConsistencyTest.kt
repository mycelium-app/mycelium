package mycelium.desktop

import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.rightClick
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import mycelium.Connection
import mycelium.DeviceInfo
import mycelium.Platform
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private object ConsistencyPlatform : Platform {
    override val originUrl: String? = null
    override val signsInThroughTheBrowser = false
    override fun loadConnection(): Connection? = null
    override fun saveConnection(connection: Connection?) = Unit
    override fun device() = DeviceInfo("Desktop", "host", "linux", "x86_64")
    override fun approveCode(): String? = null
    override fun currentPath() = "/"
    override fun navigate(url: String) = Unit
    override fun openUrl(url: String) = Unit
    override fun copyToClipboard(text: String) = Unit
}

private const val AssistantWithThread = """{"id":"a1","name":"Stand-up","preferences":{},"state":"idle","session_count":1,"conversation_id":"c1","created_at":"2026-10-22T10:00:00Z"}"""

private const val FailureEvent = """[{"conversation_id":"c1","seq":1,"kind":"error","payload":{"message":"The agent could not start a session: Authentication required."}}]"""

private fun thread(status: String) = """{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/c1","title":"Daily summary","status":"$status",
"acp_session_id":null,"mode":null,"model":null,"group_id":null,"assistant_id":"a1","created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z","archived_at":null,"pinned_at":null}"""

class UiConsistencyTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val posts = CopyOnWriteArrayList<String>()

    private fun show(status: String, route: Route) {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            if (request.method == HttpMethod.Post) {
                posts += path
            }

            val reply = when {
                path.endsWith("/experiments") -> EnabledExperiments
                path.endsWith("/assistants") -> "[$AssistantWithThread]"
                path.endsWith("/conversations") -> "[${thread(status)}]"
                path.endsWith("/nodes") -> """[{"id":"n1","name":"atlas","hostname":"atlas","os":"linux","arch":"x86_64","version":"0.1.0","address":"192.0.2.10","online":true,"draining":false,"agents":[],"logins":[],"sessions":["c1"]}]"""
                path.endsWith("/groups") || path.endsWith("/projects") || path.endsWith("/queue") || path.endsWith("/model-providers") -> "[]"
                path.endsWith("/events") -> if (status == "failed") FailureEvent else "[]"
                else -> "{}"
            }

            respond(reply, HttpStatusCode.OK, json)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }

        rule.setContent { MyceliumTheme(true) { Shell(store, ConsistencyPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) } }
    }

    private fun appears(description: String) = rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription(description).fetchSemanticsNodes().isNotEmpty() }

    private fun assistantRow() = rule.onNode(hasContentDescription("Stand-up, ", substring = true))

    private fun assertAssistantMenuItems() {
        for (item in listOf("Pin", "Close session", "Clear", "Settings", "Archive")) {
            assertEquals(1, rule.onAllNodesWithText(item).fetchSemanticsNodes().size, item)
        }
    }

    @Test
    fun theSidebarAssistantRowMenuClosesItsSession() {
        show("done", Route.Empty)
        rule.onNode(sidebarMode("Assistants")).performClick()
        rule.waitUntil(5_000) { rule.onAllNodes(hasContentDescription("Stand-up, ", substring = true)).fetchSemanticsNodes().isNotEmpty() }

        assistantRow().performMouseInput { rightClick() }
        assertAssistantMenuItems()

        rule.onNodeWithText("Close session").performClick()

        rule.waitUntil(5_000) { "/api/v1/conversations/c1/close" in posts }
    }

    @Test
    fun shiftF10OnTheFocusedSidebarRowOpensTheSameMenu() {
        show("done", Route.Empty)
        rule.onNode(sidebarMode("Assistants")).performClick()
        rule.waitUntil(5_000) { rule.onAllNodes(hasContentDescription("Stand-up, ", substring = true)).fetchSemanticsNodes().isNotEmpty() }

        assistantRow().requestFocus()
        assistantRow().performKeyInput {
            keyDown(Key.ShiftLeft)
            pressKey(Key.F10)
            keyUp(Key.ShiftLeft)
        }

        assertAssistantMenuItems()
    }

    @Test
    fun theAssistantThreadOffersRetryAndDismissInTheErrorWhenTheSessionFailed() {
        show("failed", Route.Assistant("a1"))
        appears("Retry this conversation")

        assertEquals(1, rule.onAllNodesWithContentDescription("Retry", substring = true).fetchSemanticsNodes().size)

        rule.onNode(hasContentDescription("Dismiss").and(hasAnyAncestor(hasContentDescription("Error: The agent could not start", substring = true)))).performClick()

        rule.waitUntil(5_000) { "/api/v1/conversations/c1/dismiss" in posts }
    }

    @Test
    fun theAssistantThreadHeaderMenuClosesTheSessionAndKeepsTheHeader() {
        show("working", Route.Assistant("a1"))
        appears("More for Daily summary")

        assertTrue(rule.onAllNodesWithText("Stand-up").fetchSemanticsNodes().isNotEmpty())

        rule.onNodeWithContentDescription("More for Daily summary").performClick()
        rule.onNodeWithText("Close session").performClick()

        rule.waitUntil(5_000) { "/api/v1/conversations/c1/close" in posts }
    }

    @Test
    fun theAssistantThreadHasTheEnvironmentPanelLikeAnyOtherConversation() {
        show("working", Route.Assistant("a1"))
        appears("Open environment")

        rule.onNodeWithContentDescription("Open environment").performClick()

        appears("Close the environment panel")
    }
}
