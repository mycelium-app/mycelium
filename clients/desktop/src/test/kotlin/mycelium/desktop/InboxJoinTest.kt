package mycelium.desktop

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import kotlinx.coroutines.runBlocking
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.InboxScreen
import mycelium.ui.MyceliumTheme
import org.junit.Rule
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.time.Clock
import kotlin.time.Duration.Companion.minutes

@OptIn(ExperimentalTestApi::class)
class InboxJoinTest {
    @get:Rule
    val scopes = TestScopes()

    private val posted = CopyOnWriteArrayList<String>()

    private val opened = CopyOnWriteArrayList<String>()

    private fun store(): Store {
        val now = Clock.System.now()
        val willow = """{"user_code":"KXRT-MWPD","kind":"node","label":"willow","hostname":"willow","os":"linux","arch":"x86_64","ip":"192.0.2.10","created_at":"$now","expires_at":"${now + 9.minutes - 1.minutes / 2}"}"""
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            if (request.method == HttpMethod.Post) {
                posted += path

                return@MockEngine respond("", HttpStatusCode.NoContent)
            }

            val body = when {
                path.endsWith("/device") -> "[$willow]"
                path.endsWith("/inbox/feed") -> """{"posts":[]}"""
                path.endsWith("/privacy") -> """{"voice_enabled":false}"""
                path.endsWith("/conversations") || path.endsWith("/projects") || path.endsWith("/nodes") || path.endsWith("/groups") || path.endsWith("/workflows") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, JsonHeaders)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking { store.refresh() }

        return store
    }

    private fun androidx.compose.ui.test.ComposeUiTest.showInbox() {
        val store = store()

        setContent {
            val state by store.state.collectAsState()

            MyceliumTheme(true) { InboxScreen(store, state, onOpenConversation = {}, onOpenNodes = { opened += "nodes" }, onOpenUsageHistory = {}) }
        }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Nodes willow wants to join").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun aNodeWaitingToJoinShowsItsCodeAndTheLinkOpensTheNodesPage() = runDesktopComposeUiTest(width = 1440, height = 900) {
        showInbox()

        onNodeWithText("Code KXRT-MWPD. Check it matches the code the node printed. Expires in 9 minutes").assertExists()
        onNodeWithContentDescription("Nodes willow wants to join").performClick()

        assertEquals(listOf("nodes"), opened.toList())
    }

    @Test
    fun approvingAJoinJoinsTheNodeAndTheItemLeaves() = runDesktopComposeUiTest(width = 1440, height = 900) {
        showInbox()

        onNodeWithContentDescription("Approve willow").performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Nodes willow wants to join").fetchSemanticsNodes().isEmpty() }
        assertEquals(listOf("/api/v1/device/KXRT-MWPD/approve"), posted.toList())
    }

    @Test
    fun denyingAJoinRefusesItAndTheItemLeaves() = runDesktopComposeUiTest(width = 1440, height = 900) {
        showInbox()

        onNodeWithContentDescription("Deny willow").performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Nodes willow wants to join").fetchSemanticsNodes().isEmpty() }
        assertEquals(listOf("/api/v1/device/KXRT-MWPD/deny"), posted.toList())
    }
}
