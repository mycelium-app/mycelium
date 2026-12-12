package mycelium.desktop

import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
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
import kotlin.test.assertTrue

private object RailPlatform : Platform {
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

private fun railStore(scopes: TestScopes): Store {
    val conversation = """{"id":"w1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/app","title":"Fix the build","status":"review",
"acp_session_id":null,"mode":null,"model":null,"created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z","archived_at":null}"""
    val engine = MockEngine { request ->
        val path = request.url.encodedPath
        val body = when {
            path.endsWith("/conversations") -> "[$conversation]"
            path.endsWith("/conversations/w1") -> conversation
            path.endsWith("/nodes") || path.endsWith("/events") || path.endsWith("/groups") || path.endsWith("issues") || path.endsWith("/assistants") -> "[]"
            else -> "{}"
        }

        respond(body, HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "application/json"))
    }
    val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
    runBlocking { store.refresh() }

    return store
}

private const val Placeholder = "Choose a conversation or start a new one."

class RailActiveStateTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private fun show() {
        val store = railStore(scopes)
        rule.setContent { MyceliumTheme(true) { Shell(store, RailPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}) } }
    }

    private fun openTheConversation() {
        rule.onNodeWithText("Fix the build").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Fix the build").fetchSemanticsNodes().size == 2 }
    }

    private fun pressEscapeIn(field: androidx.compose.ui.test.SemanticsNodeInteraction) {
        field.requestFocus()
        field.performKeyInput { pressKey(Key.Escape) }
        rule.waitForIdle()
    }

    @Test
    fun onlyInboxIsHighlightedWhileTheInboxIsOpen() {
        show()

        rule.onNodeWithContentDescription("Inbox").assertIsSelected()
        rule.onNode(sidebarMode("Workspaces")).assertIsNotSelected()
        rule.onNode(sidebarMode("Assistants")).assertIsNotSelected()
        rule.onNode(sidebarMode("Chats")).assertIsNotSelected()
    }

    @Test
    fun aModeWithNothingOpenShowsThePlaceholderAndNeverAPageFromAnotherRailItem() {
        show()

        rule.onNodeWithContentDescription("Issues").performClick()
        rule.onNode(sidebarMode("Workspaces")).performClick()

        rule.onNodeWithText(Placeholder).assertExists()
        rule.onNode(sidebarMode("Workspaces")).assertIsSelected()
        rule.onNodeWithContentDescription("Issues").assertIsNotSelected()
        rule.onNodeWithContentDescription("Inbox").assertIsNotSelected()
    }

    @Test
    fun aModeReopensItsOwnItemAfterAVisitToTheInbox() {
        show()
        openTheConversation()

        rule.onNodeWithContentDescription("Inbox").performClick()
        rule.onNode(sidebarMode("Workspaces")).assertIsNotSelected()

        rule.onNode(sidebarMode("Workspaces")).performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Fix the build").fetchSemanticsNodes().size == 2 }
        rule.onNodeWithContentDescription("Inbox").assertIsNotSelected()
    }

    @Test
    fun escapeClosesTheOpenConversationAndShowsThePlaceholder() {
        show()
        openTheConversation()

        pressEscapeIn(rule.onNode(hasSetTextAction()))

        rule.onNodeWithText(Placeholder).assertExists()
        rule.onAllNodesWithText("Fix the build").assertCountEquals(1)
        rule.onNode(sidebarMode("Workspaces")).assertIsSelected()

        rule.onNode(sidebarMode("Chats")).performClick()
        rule.onNode(sidebarMode("Workspaces")).performClick()
        rule.onNodeWithText(Placeholder).assertExists()
    }

    @Test
    fun escapeInAFieldWithTextKeepsTheConversationOpen() {
        show()
        openTheConversation()

        val field = rule.onNode(hasSetTextAction())
        field.performTextInput("half a thought")
        pressEscapeIn(field)

        rule.onAllNodesWithText("Fix the build").assertCountEquals(2)
        rule.onAllNodesWithText(Placeholder).assertCountEquals(0)
    }
}

class RailActiveStateRenderTest {
    @get:Rule
    val scopes = TestScopes()

    @Test
    fun nothingOpenAndTheInboxRenderAtDesktopAndPhoneWidths() {
        for ((name, route) in listOf("nothing-open" to Route.Empty, "inbox-only-active" to Route.Inbox)) {
            val store = railStore(scopes)

            assertTrue(renderAt("$name-1280", dark = true, phone = false, width = 1280) { Shell(store, RailPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) }.length() > 3_000)
            assertTrue(renderAt("$name-360", dark = true, phone = true, width = 360) { Shell(store, RailPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) }.length() > 3_000)
        }
    }
}
