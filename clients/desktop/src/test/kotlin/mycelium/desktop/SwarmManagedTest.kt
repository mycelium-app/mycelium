package mycelium.desktop

import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.http.HttpStatusCode
import kotlinx.coroutines.runBlocking
import mycelium.api.Conversation
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.api.MyceliumJson
import mycelium.api.StreamMessage
import mycelium.state.Store
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.After
import org.junit.Rule
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.test.Test
import kotlin.test.assertEquals

private const val Manager = """"managed_by":"m1","""
private const val Flag = """"flagged_at":"2026-12-24T10:06:00Z","flag_reason":"Choose the export format","""

private fun listed(id: String, title: String, extra: String = "", agent: String = "claude", cwd: String = "/work/harbour", status: String = "review") =
    """{"id":"$id","owner":"u","node_id":"n1","agent":"$agent","cwd":"$cwd","title":"$title","status":"$status",$extra"created_at":"2026-12-24T10:00:00Z","updated_at":"2026-12-24T10:05:00Z"}"""

private val Direct = listed("c0", "Plan the release")
private val DirectChat = listed("c2", "Name the boat", agent = "chat", cwd = "")
private val ManagedChat = listed("c3", "Compare the hulls", Manager, agent = "chat", cwd = "")

@OptIn(ExperimentalTestApi::class)
class SwarmManagedTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()
    private val requests = CopyOnWriteArrayList<Pair<String, String>>()

    @After
    fun closePlanes() = planes.forEach { it.close() }

    private fun ComposeUiTest.show(managed: String, route: Route = Route.New, takeOverStatus: HttpStatusCode = HttpStatusCode.OK): Store {
        val plane = FakeControlPlane { method, path, body ->
            requests += "$method $path" to body

            when {
                path.endsWith("/experiments") -> HttpStatusCode.OK to EnabledExperiments
                path.endsWith("/conversations/c1/prompt") -> HttpStatusCode.NoContent to ""
                method == "PATCH" && path.endsWith("/conversations/c1") -> takeOverStatus to if (takeOverStatus == HttpStatusCode.OK) listed("c1", "Release notes") else """{"error":"internal"}"""
                path.endsWith("/conversations/c1") -> HttpStatusCode.OK to managed
                path.endsWith("/conversations") -> HttpStatusCode.OK to "[$Direct,$DirectChat,$ManagedChat,$managed]"
                path.endsWith("/events") || path.endsWith("/queue") || path.endsWith("/nodes") || path.substringAfterLast("/") in ListEndpoints -> HttpStatusCode.OK to "[]"
                path.endsWith("/goal") || path.endsWith("/walkthrough") -> HttpStatusCode.OK to "null"
                else -> HttpStatusCode.OK to "{}"
            }
        }
        val store = Store(MyceliumApi(plane.baseUrl, "token"), scopes.create())

        planes += plane
        runBlocking { store.refresh() }
        setContent { MyceliumTheme(true) { Shell(store, SwarmPlatform(), Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) } }

        return store
    }

    private fun ComposeUiTest.rows(title: String) = onAllNodesWithContentDescription("$title,", substring = true).fetchSemanticsNodes().size

    @Test
    fun aManagedConversationIsNotInWorkspacesOrChats() = runDesktopComposeUiTest(width = 1440, height = 900) {
        show(listed("c1", "Release notes", Manager))

        waitUntil(timeoutMillis = 5_000) { rows("Plan the release") == 1 }
        assertEquals(0, rows("Release notes"))
        assertEquals(0, onAllNodesWithText("Managed by assistant").fetchSemanticsNodes().size)

        onNode(sidebarMode("Chats")).performClick()

        waitUntil(timeoutMillis = 5_000) { rows("Name the boat") == 1 }
        assertEquals(0, rows("Compare the hulls"))
    }

    @Test
    fun aPinnedManagedConversationIsNotInWorkspaces() = runDesktopComposeUiTest(width = 1440, height = 900) {
        show(listed("c1", "Release notes", """$Manager"pinned_at":"2026-12-24T10:01:00Z","""))

        waitUntil(timeoutMillis = 5_000) { rows("Plan the release") == 1 }
        assertEquals(0, rows("Release notes"))
    }

    @Test
    fun flaggingAManagedConversationBringsItToWorkspaces() = runDesktopComposeUiTest(width = 1440, height = 900) {
        val store = show(listed("c1", "Release notes", Manager))
        waitUntil(timeoutMillis = 5_000) { rows("Plan the release") == 1 }
        assertEquals(0, rows("Release notes"))

        store.receive(StreamMessage.ConversationChanged(MyceliumJson.decodeFromString<Conversation>(listed("c1", "Release notes", Manager + Flag))))

        waitUntil(timeoutMillis = 5_000) { rows("Release notes") == 1 }
        onNodeWithText("Choose the export format").assertExists()
    }

    @Test
    fun aSwarmAgentsConversationOpensInTheSwarmTab() = runDesktopComposeUiTest(width = 1440, height = 900) {
        show(listed("c1", "Release notes", Manager), Route.Chat("c1"))

        waitForIdle()
        onNode(sidebarMode("Swarm")).assertIsSelected()
    }

    @Test
    fun writingInASwarmAgentsConversationTakesItOverAndBringsItToWorkspaces() = runDesktopComposeUiTest(width = 1440, height = 900) {
        val store = show(listed("c1", "Release notes", Manager), Route.Chat("c1"))
        waitForIdle()
        assertEquals(0, rows("Release notes"))

        store.send("c1", "Use CSV")

        waitUntil(timeoutMillis = 5_000) { rows("Release notes") == 1 }
        onNode(sidebarMode("Workspaces")).assertIsSelected()
        waitUntil(timeoutMillis = 5_000) { requests.any { it.first.endsWith("/conversations/c1/prompt") } }
        assertEquals(listOf("""{"take_over":true}"""), requests.filter { it.first.startsWith("PATCH") }.map { it.second })
    }

    @Test
    fun answeringAFlaggedConversationKeepsItInWorkspaces() = runDesktopComposeUiTest(width = 1440, height = 900) {
        val store = show(listed("c1", "Release notes", Manager + Flag))
        waitUntil(timeoutMillis = 5_000) { rows("Release notes") == 1 }

        store.send("c1", "Use CSV")

        waitUntil(timeoutMillis = 5_000) { requests.any { it.first.endsWith("/conversations/c1/prompt") } }
        assertEquals(listOf("""{"take_over":true}"""), requests.filter { it.first.startsWith("PATCH") }.map { it.second })
        assertEquals(1, rows("Release notes"))
    }

    @Test
    fun aRefusedTakeOverReturnsTheConversationToTheSwarmAndSendsNothing() = runDesktopComposeUiTest(width = 1440, height = 900) {
        val store = show(listed("c1", "Release notes", Manager), takeOverStatus = HttpStatusCode.UnprocessableEntity)
        waitUntil(timeoutMillis = 5_000) { rows("Plan the release") == 1 }

        store.send("c1", "Use CSV")

        waitUntil(timeoutMillis = 5_000) { store.state.value.outbox["c1"]?.singleOrNull()?.failure != null }
        waitForIdle()
        assertEquals("m1", store.state.value.conversations["c1"]?.managedBy)
        assertEquals(0, rows("Release notes"))
        assertEquals(emptyList(), requests.filter { it.first.endsWith("/prompt") })
    }
}
