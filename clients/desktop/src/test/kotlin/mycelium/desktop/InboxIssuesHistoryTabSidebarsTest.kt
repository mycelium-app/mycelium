package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isHeading
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.http.HttpStatusCode
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import kotlinx.coroutines.runBlocking
import mycelium.api.Conversation
import mycelium.api.Event
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.api.MyceliumJson
import mycelium.api.StreamMessage
import mycelium.state.Store
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.After
import org.junit.Rule

private const val TabGroups = """[{"id":"g1","name":"Work","created_at":"2026-10-01T10:00:00Z"},{"id":"g2","name":"Home","created_at":"2026-10-01T10:00:00Z"}]"""

private fun tabNode(id: String, name: String) = """{"id":"$id","name":"$name","hostname":"$name","os":"linux","arch":"x86_64","version":"0.1.0","online":true,"draining":false,"agents":[],"logins":[]}"""

private val TabNodes = "[${tabNode("n1", "willow")},${tabNode("n2", "orion")}]"

private fun tabProject(id: String, name: String, group: String) = """{"id":"$id","node_id":"n1","name":"$name","path":"/work/$name","group_id":"$group","created_at":"2026-10-01T10:00:00Z"}"""

private val TabProjects = "[${tabProject("p1", "harbour", "g1")},${tabProject("p2", "atlas", "g2")}]"

private fun tabConversation(id: String, title: String, status: String, project: String?, group: String, node: String = "n1", archived: Boolean = false, extra: String = ""): String {
    val place = if (project == null) "\"cwd\":\"\"" else "\"cwd\":\"/work/$project\",\"project_id\":\"${if (project == "harbour") "p1" else "p2"}\""

    return """{"id":"$id","owner":"u","node_id":"$node","agent":"claude",$place,"title":"$title","status":"$status","group_id":"$group","created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:05:00Z"${if (archived) ",\"archived_at\":\"2026-10-22T11:00:00Z\"" else ""}$extra}"""
}

private const val TabActionItem = ""","action_items":[{"id":"i1","text":"Restart the backup drive","created_at":"2026-10-22T10:03:00Z"}]"""

private val TabConversations = "[" + listOf(
    tabConversation("c1", "Bump the UI kit", "input", "harbour", "g1"),
    tabConversation("c2", "Check the backups", "done", "atlas", "g2", node = "n2", extra = TabActionItem),
    tabConversation("c3", "Tidy the changelog", "done", "harbour", "g1"),
).joinToString(",") + "]"

private val TabArchived = "[" + listOf(
    tabConversation("c4", "Rename the buckets", "done", "atlas", "g2", node = "n2", archived = true),
    tabConversation("c5", "Compare restore strategies", "done", null, "g1", archived = true),
).joinToString(",") + "]"

private const val TabEvents = """[{"conversation_id":"c1","seq":1,"kind":"acp_update","payload":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"The lockfile is updated and the build passes."}}}},{"conversation_id":"c1","seq":2,"kind":"permission_request","payload":{"request_id":"r1","toolCall":{"title":"pnpm db:migrate"},"options":[{"optionId":"approve","name":"Approve","kind":"allow_once"},{"optionId":"deny","name":"Deny","kind":"reject_once"}]}}]"""

private const val TabFeed = """{"posts":[{"id":"f1","author":"Scribe","message":"Search finds branches.","project":"harbour","conversation_id":"c3","conversation_title":"Tidy the changelog","created_at":"2026-10-22T10:00:00Z"},{"id":"f2","author":"Archivist","message":"Backups run nightly.","project":"atlas","conversation_id":"c2","conversation_title":"Check the backups","created_at":"2026-10-22T09:00:00Z"}]}"""

private fun tabIssue(number: Int, title: String, project: String, group: String, labels: String, open: Boolean = true) =
    """{"id":"i$number","group_id":"$group","number":$number,"title":"$title","body":"","open":$open,"status":"building","labels":[$labels],"comments":1,"participants":[],"project_id":"$project","created_at":"2026-12-07T11:00:00Z","updated_at":"2026-12-07T11:52:00Z"${if (open) "" else ",\"closed_at\":\"2026-12-08T09:00:00Z\""}}"""

private val TabIssues = "[" + listOf(
    tabIssue(16, "Notes page shows an error", "p1", "g1", "\"bug\",\"needs you\""),
    tabIssue(14, "Composer has no edge", "p1", "g1", "\"needs testing\""),
    tabIssue(12, "Recorder drops its socket", "p2", "g2", "\"bug\""),
    tabIssue(9, "Export button does nothing", "p2", "g2", "", open = false),
).joinToString(",") + "]"

private const val TabViews = """[{"id":"v1","name":"Bugs","query":"is:open label:bug","position":0}]"""

@OptIn(ExperimentalTestApi::class)
class InboxIssuesHistoryTabSidebarsTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun store(): Store {
        val plane = FakeControlPlane(TabArchived) { _, path, _ ->
            HttpStatusCode.OK to when {
                path.endsWith("/groups") -> TabGroups
                path.endsWith("/nodes") -> TabNodes
                path.endsWith("/projects") -> TabProjects
                path.endsWith("/conversations/c1/events") -> TabEvents
                path.endsWith("/activity/conversations") -> (1..5).joinToString(",", "[", "]") { """{"key":"c$it","name":"","turns":$it}""" }
                path.endsWith("/conversations") -> TabConversations
                path.endsWith("/inbox/feed") -> TabFeed
                path.endsWith("/group-issues") -> TabIssues
                path.endsWith("/issue-views") -> TabViews
                path.endsWith("/group-issue-types") || path.endsWith("/events") || path.endsWith("/queue") || path.endsWith("/pending-joins") -> "[]"
                path.substringAfterLast("/") in ListEndpoints -> "[]"
                path.endsWith("/goal") || path.endsWith("/walkthrough") -> "null"
                else -> "{}"
            }
        }
        val store = Store(MyceliumApi(plane.baseUrl, "token"), scopes.create())

        planes += plane
        runBlocking { store.refresh() }
        store.start()

        return store
    }

    private fun tab(route: Route, ready: String, width: Int = 1280, then: ComposeUiTest.(Store) -> Unit) = runDesktopComposeUiTest(width = width, height = 900) {
        val store = store()
        val platform = SwarmPlatform()

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600)) {
                MyceliumTheme(true) { Shell(store, platform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) }
            }
        }
        waitUntil(timeoutMillis = 10_000) { onAllNodesWithText(ready, substring = true).fetchSemanticsNodes().isNotEmpty() || described(ready) }
        then(store)
    }

    private fun ComposeUiTest.described(text: String) = onAllNodesWithContentDescription(text).fetchSemanticsNodes().isNotEmpty()

    private fun ComposeUiTest.shows(text: String) = onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()

    private fun ComposeUiTest.waitFor(description: String) = waitUntil(timeoutMillis = 10_000) { described(description) }

    private fun entry(name: String) = hasContentDescription(name) and SemanticsMatcher.keyIsDefined(SemanticsProperties.StateDescription)

    private fun ComposeUiTest.choose(name: String) {
        onNode(entry(name)).performClick()
        waitForIdle()
    }

    private fun ComposeUiTest.openDrawer(tab: String) {
        onNodeWithContentDescription("$tab sections").performSemanticsAction(SemanticsActions.OnClick)
        waitForIdle()
    }

    private fun SemanticsNodeInteraction.isChosen() = assert(SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "Selected"))

    private fun ComposeUiTest.listsNoConversations() {
        assertEquals(0, onAllNodes(hasText("Conversations") and isHeading()).fetchSemanticsNodes().size)
        assertTrue(!shows("harbour Tidy the changelog"), "a conversation row is in the sidebar")
    }

    @Test
    fun theInboxSidebarSplitsTheInboxAndNarrowsItByProject() = tab(Route.Inbox, "Things to do, 1") {
        waitFor("Needs you, 1")
        waitFor("Feed, 2")
        onNode(entry("Needs you, 1")).isChosen()
        listsNoConversations()
        assertTrue(!shows("Token spend") && !shows("Usage") && !shows("Search finds branches."), "one section shows at a time")

        choose("Things to do, 1")
        onNodeWithText("Restart the backup drive").assertExists()
        assertTrue(!described("Approve pnpm db:migrate"))

        choose("Feed, 2")
        onNodeWithText("Search finds branches.").assertExists()
        choose("atlas, 1")
        onNodeWithText("Backups run nightly.").assertExists()
        assertTrue(!shows("Search finds branches."), "the feed narrows to the project")

        choose("atlas, 1")
        onNodeWithText("Search finds branches.").assertExists()
    }

    @Test
    fun anAnsweredRequestMovesToResolved() = tab(Route.Inbox, "Things to do, 1") { store ->
        waitFor("Approve pnpm db:migrate")
        choose("Resolved")
        onNodeWithText("Nothing resolved since you opened Mycelium").assertExists()

        store.receive(StreamMessage.EventAppended(Event("c1", 3, "permission_resolved", MyceliumJson.parseToJsonElement("""{"request_id":"r1"}"""))))
        store.receive(StreamMessage.ConversationChanged(MyceliumJson.decodeFromString(Conversation.serializer(), tabConversation("c1", "Bump the UI kit", "working", "harbour", "g1"))))

        waitFor("Resolved, 1")
        onNodeWithText("Answered").assertExists()
        onNode(entry("Needs you")).assertExists()
    }

    @Test
    fun theInboxFollowsTheGroupPicker() = tab(Route.Inbox, "Things to do, 1") {
        waitFor("Needs you, 1")
        onNodeWithText("All groups").performClick()
        onNode(hasText("Home") and SemanticsMatcher.keyIsDefined(SemanticsProperties.ToggleableState)).performClick()

        waitFor("Needs you")
        onNode(entry("Things to do, 1")).assertExists()
    }

    @Test
    fun theIssuesSidebarOpensViewsAndProjectsAndTheirFiltersLeaveThePage() = tab(Route.Issues, "Notes page shows an error") {
        waitFor("All open, 3")
        onNode(entry("All open, 3")).isChosen()
        listsNoConversations()
        assertTrue(!described("Views") && !described("Project: any"), "the moved filters are off the page")
        onNodeWithContentDescription("Label: any").assertExists()

        choose("Needs testing, 1")
        onNodeWithText("Composer has no edge").assertExists()
        assertTrue(!shows("Notes page shows an error"))

        choose("Closed")
        onNodeWithText("Export button does nothing").assertExists()
        onNode(entry("Closed")).isChosen()

        choose("Bugs")
        onNodeWithContentDescription("Search issues").assert(hasText("is:open label:bug"))
        choose("atlas, 1")
        onNodeWithText("Recorder drops its socket").assertExists()
        assertTrue(!shows("Notes page shows an error"))
        onNode(entry("Bugs")).isChosen()
        onNode(entry("atlas, 1")).isChosen()

        choose("Needs you")
        onNodeWithContentDescription("Search issues").assert(hasText("is:open label:\"needs you\" project:atlas"))
    }

    @Test
    fun aViewOpensTheListFromAnIssue() = tab(Route.NewIssue, "Create issue") {
        waitFor("Needs you, 1")

        choose("Needs you, 1")

        onNodeWithText("Notes page shows an error").assertExists()
        assertTrue(!shows("Create issue"))
    }

    @Test
    fun theHistorySidebarFiltersByStateProjectAndNodeAndTheirFiltersLeaveThePage() = tab(Route.Archive, "Open Rename the buckets") {
        waitFor("orion")
        onNode(entry("All")).isChosen()
        listsNoConversations()
        assertTrue(!described("Filter by project") && !described("Filter by node") && !described("State"), "the moved filters are off the page")

        choose("Archived")
        assertTrue(!described("Open Tidy the changelog"))
        onNodeWithContentDescription("Open Rename the buckets").assertExists()

        choose("No project")
        onNodeWithContentDescription("Open Compare restore strategies").assertExists()
        assertTrue(!described("Open Rename the buckets"))

        choose("No project")
        choose("orion")
        onNodeWithContentDescription("Open Rename the buckets").assertExists()
        assertTrue(!described("Open Compare restore strategies"))

        choose("orion")
        choose("All")
        choose("harbour")
        onNodeWithContentDescription("Open Tidy the changelog").assertExists()
        assertTrue(!described("Open Rename the buckets"))
    }

    @Test
    fun choosingInTheHistorySidebarEndsASearch() = tab(Route.Archive, "Open Rename the buckets") {
        onNodeWithContentDescription("Search conversations").performTextInput("nothing here")
        choose("Archived")

        onNodeWithContentDescription("Open Rename the buckets").assertExists()
    }

    @Test
    fun onAPhoneTheDrawerHoldsTheTabsSidebarAndWorkspacesStillReachesTheConversations() = tab(Route.Inbox, "Bump the UI kit", width = 360) {
        openDrawer("Inbox")
        waitFor("Things to do, 1")
        listsNoConversations()

        choose("Things to do, 1")
        waitUntil(timeoutMillis = 10_000) { !described("Things to do, 1") }
        onNodeWithText("Restart the backup drive").assertExists()

        openDrawer("Inbox")
        waitFor("Things to do, 1")
        onNode(sidebarMode("Workspaces")).performClick()
        waitUntil(timeoutMillis = 10_000) { onAllNodes(hasText("Conversations") and isHeading()).fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun theTabsRenderAtPhoneAndDesktopWidths() {
        for ((name, route, ready) in listOf(Triple("inbox", Route.Inbox, "Bump the UI kit"), Triple("issues", Route.Issues, "Notes page shows an error"), Triple("history", Route.Archive, "Open Rename the buckets"))) {
            tab(route, ready) { saveShot("206-$name-1280") }
            tab(route, ready, width = 360) {
                saveShot("206-$name-360")
                openDrawer(name.replaceFirstChar { it.uppercaseChar() })
                waitForIdle()
                saveShot("206-$name-drawer-360")
            }
        }
    }
}
