package mycelium.desktop

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isHeading
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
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

private object ModePlatform : Platform {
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

class SidebarModeTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    @Test
    fun switchingModesReopensWhatWasLastOpenInEach() {
        val conversation = """{"id":"w1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/app","title":"Fix the build","status":"review",
"acp_session_id":null,"mode":null,"model":null,"created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z","archived_at":null}"""
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val body = when {
                path.endsWith("/conversations") -> "[$conversation]"
                path.endsWith("/conversations/w1") -> conversation
                path.endsWith("/nodes") || path.endsWith("/events") || path.endsWith("/groups") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "application/json"))
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }
        rule.setContent { MyceliumTheme(true) { Shell(store, ModePlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Empty) } }

        rule.onNodeWithText("Fix the build").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Fix the build").fetchSemanticsNodes().size == 2 }

        rule.onNode(sidebarMode("Chats")).performClick()
        rule.onAllNodesWithText("Fix the build").assertCountEquals(0)

        rule.onNode(sidebarMode("Workspaces")).performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Fix the build").fetchSemanticsNodes().size == 2 }
    }

    @Test
    fun openingAnAgentChatInAScratchFolderStaysInChats() {
        val conversation = """{"id":"s1","owner":"u","node_id":"n1","agent":"claude","cwd":"/tmp/scratch-s1","title":"Plan the trip","status":"review",
"acp_session_id":null,"mode":null,"model":"claude-opus-5-5","scratch":true,"created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z","archived_at":null}"""
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val body = when {
                path.endsWith("/conversations") -> "[$conversation]"
                path.endsWith("/conversations/s1") -> conversation
                path.endsWith("/nodes") || path.endsWith("/events") || path.endsWith("/groups") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "application/json"))
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }
        rule.setContent { MyceliumTheme(true) { Shell(store, ModePlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Empty) } }

        rule.onNode(sidebarMode("Chats")).performClick()
        rule.onNodeWithText("Plan the trip").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Plan the trip").fetchSemanticsNodes().size == 2 }

        rule.onNode(sidebarMode("Chats")).assertIsSelected()
    }

    @Test
    fun workspacesListsAssistantsAboveConversationsAndChatsDoesNot() {
        val assistant = """{"id":"as1","name":"Garden helper","state":"idle","session_count":0,"created_at":"2026-10-01T10:00:00Z","secrets":[]}"""
        val conversation = """{"id":"w1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/app","title":"Fix the build","status":"review",
"acp_session_id":null,"mode":null,"model":null,"created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z","archived_at":null}"""
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val body = when {
                path.endsWith("/assistants") -> "[$assistant]"
                path.endsWith("/conversations") -> "[$conversation]"
                path.endsWith("/nodes") || path.endsWith("/events") || path.endsWith("/groups") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "application/json"))
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }
        rule.setContent { MyceliumTheme(true) { Shell(store, ModePlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Empty) } }
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Garden helper, Idle").fetchSemanticsNodes().isNotEmpty() }

        val assistants = rule.onNode(hasText("Assistants") and isHeading()).getBoundsInRoot()
        val helper = rule.onNodeWithContentDescription("Garden helper, Idle").getBoundsInRoot()
        val conversations = rule.onNode(hasText("Conversations") and isHeading()).getBoundsInRoot()
        val build = rule.onNodeWithText("Fix the build").getBoundsInRoot()
        assertTrue(assistants.top < helper.top && helper.top < conversations.top && conversations.top < build.top, "Assistants, then Conversations")

        rule.onNode(sidebarMode("Chats")).performClick()
        rule.onAllNodesWithContentDescription("Garden helper, Idle").assertCountEquals(0)
        rule.onAllNodes(hasText("Conversations") and isHeading()).assertCountEquals(0)
    }

    @Test
    fun theSidebarModesAreWorkspacesAndChatsAndChatsHasNoGroupPicker() {
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val body = when {
                path.endsWith("/groups") -> """[{"id":"g1","name":"Work","created_at":"2026-10-22T10:00:00Z"}]"""
                path.endsWith("/conversations") || path.endsWith("/nodes") || path.endsWith("/events") || path.endsWith("/assistants") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "application/json"))
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }
        rule.setContent { MyceliumTheme(true) { Shell(store, ModePlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Inbox) } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("All groups").fetchSemanticsNodes().isNotEmpty() }

        rule.onAllNodes(sidebarMode("Assistants")).assertCountEquals(0)
        rule.onNode(sidebarMode("Workspaces")).assertIsNotSelected()
        rule.onNode(sidebarMode("Chats")).performClick()
        rule.onAllNodesWithText("All groups").assertCountEquals(0)
        rule.onNode(sidebarMode("Workspaces")).performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("All groups").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun theAssistantsPageHighlightsWorkspaces() {
        val assistant = """{"id":"as1","name":"Garden helper","state":"idle","session_count":0,"created_at":"2026-10-01T10:00:00Z","secrets":[]}"""
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val body = when {
                path.endsWith("/assistants") -> "[$assistant]"
                path.endsWith("/conversations") || path.endsWith("/nodes") || path.endsWith("/events") || path.endsWith("/groups") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "application/json"))
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }
        rule.setContent { MyceliumTheme(true) { Shell(store, ModePlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Empty) } }
        rule.onNode(sidebarMode("Chats")).performClick()
        rule.onNode(sidebarMode("Workspaces")).performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Show all assistants").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Show all assistants").performClick()

        rule.onNode(sidebarMode("Workspaces")).assertIsSelected()
        rule.onNode(sidebarMode("Chats")).assertIsNotSelected()
    }
}
