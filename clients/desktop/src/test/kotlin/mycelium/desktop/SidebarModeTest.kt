package mycelium.desktop

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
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
import mycelium.ui.Shell
import org.junit.Rule
import kotlin.test.Test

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
        rule.setContent { MyceliumTheme(true) { Shell(store, ModePlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}) } }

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
        rule.setContent { MyceliumTheme(true) { Shell(store, ModePlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}) } }

        rule.onNode(sidebarMode("Chats")).performClick()
        rule.onNodeWithText("Plan the trip").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Plan the trip").fetchSemanticsNodes().size == 2 }

        rule.onNode(sidebarMode("Chats")).assertIsSelected()
    }

    @Test
    fun assistantsHaveTheirOwnTabAndAreNotListedInWorkspacesOrChats() {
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
        rule.setContent { MyceliumTheme(true) { Shell(store, ModePlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}) } }
        rule.waitUntil(5_000) { store.state.value.assistants.isNotEmpty() }

        rule.onAllNodesWithContentDescription("Garden helper, Idle").assertCountEquals(0)

        rule.onNode(sidebarMode("Chats")).performClick()
        rule.onAllNodesWithContentDescription("Garden helper, Idle").assertCountEquals(0)

        rule.onNode(sidebarMode("Assistants")).performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Garden helper, Idle").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Show all assistants").assertExists()
    }

    @Test
    fun theSidebarTabsAreAssistantsWorkspacesAndChatsAndChatsHasNoGroupPicker() {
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
        rule.setContent { MyceliumTheme(true) { Shell(store, ModePlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}) } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("All groups").fetchSemanticsNodes().isNotEmpty() }

        rule.onNode(sidebarMode("Workspaces")).assertIsNotSelected()
        rule.onNode(sidebarMode("Chats")).performClick()
        rule.onAllNodesWithText("All groups").assertCountEquals(0)
        rule.onNode(sidebarMode("Assistants")).performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("All groups").fetchSemanticsNodes().isNotEmpty() }
    }
}
