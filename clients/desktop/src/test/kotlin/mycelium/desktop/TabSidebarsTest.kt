package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isHeading
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.http.HttpStatusCode
import kotlinx.coroutines.runBlocking
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Shell
import org.junit.After
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals

private const val AppsJson = """{"apps":[
{"uuid":"a1","name":"harbour-status","status":"running","address":"https://harbour-status.apps.example.com"},
{"uuid":"a2","name":"listens","status":"deploying","address":"https://listens.apps.example.com"},
{"uuid":"a3","name":"jackdaw","status":"failed","address":"https://jackdaw.apps.example.com"},
{"uuid":"a4","name":"old-wiki","status":"stopped"}]}"""

private const val SidebarNodes = """[{"id":"n1","name":"willow","hostname":"willow","os":"linux","arch":"x86_64","version":"v0.1.10","online":true,"draining":false,"agents":[],"logins":[]}]"""

private const val SidebarConversation = """{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/harbour","title":"Fix the harbour retry","status":"review","acp_session_id":"s","created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z"}"""

private fun activityRow(key: String, name: String, tokens: Long, cost: String) =
    """{"key":"$key","name":"$name","turns":4,"reported_turns":4,"working_ms":11520000,"input_tokens":$tokens,"output_tokens":0,"cache_read_tokens":0,"cache_write_tokens":0,"cost_usd":$cost}"""

private val ActivityJson = """{"range":"7d","totals":${activityRow("", "", 182_000_000, "1940.2")},
"hours":[${(8..20).joinToString(",") { activityRow("2026-10-02T${it.toString().padStart(2, '0')}", "", it * 1_000_000L, "10.0") }}],
"days":[${activityRow("2026-10-02", "2026-10-02", 182_000_000, "1940.2")}],
"conversations":[${activityRow("c9", "Move the ledger to Postgres", 182_000_000, "1940.2")}],
"nodes":[${activityRow("n1", "willow", 121_000_000, "1200.0")},${activityRow("n2", "atlas", 61_000_000, "740.2")}],
"agents":[${activityRow("claude", "claude", 182_000_000, "1940.2")}],
"projects":[${activityRow("p1", "orion", 182_000_000, "1940.2")}],
"models":[${activityRow("claude-opus-5-5", "claude-opus-5-5", 182_000_000, "1940.2")}],
"unreported_agents":[]}"""

private const val SidebarExercise = """{"id":"e1","kind":"language","name":"Kotlin","title":"Debounce the sidebar group filter","brief":"Make the filter wait 150 ms.","minutes":20,"state":"suggested","reviewing":false,"created_at":"2026-10-23T10:00:00Z"}"""

@OptIn(ExperimentalTestApi::class)
class TabSidebarsTest {
    @get:Rule
    val scopes = TestScopes()

    private val selectedItem = SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "Selected")
    private val planes = mutableListOf<FakeControlPlane>()

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun shell(width: Int = 1280, then: ComposeUiTest.() -> Unit) = runDesktopComposeUiTest(width = width, height = if (width < 600) 800 else 900) {
        val plane = FakeControlPlane { _, path, _ ->
            HttpStatusCode.OK to when {
                path.endsWith("/apps") -> AppsJson
                path.endsWith("/apps/a1") -> AppDetailJson
                path.endsWith("/chat-tool-servers") -> "[$CoolifyAccount]"
                path.endsWith("/usage/history") -> HistoryAccounts
                path.endsWith("/activity") -> ActivityJson
                path.endsWith("/wellness/overview") -> WellnessOverviewJson
                path.endsWith("/wellness/settings") -> WellnessSettingsJson.replace("\"always_open\":false", "\"always_open\":true")
                path.endsWith("/wellness/puzzles") -> WellnessPuzzlesJson
                path.endsWith("/wellness/activity/day") -> ActivityTodayJson
                path.endsWith("/wellness/activity/hours") -> ActivityHoursJson
                path.endsWith("/skills") -> SkillsJson
                path.endsWith("/exercises") || path.endsWith("/exercises/suggested") -> "[$SidebarExercise]"
                path.endsWith("/wellness/learned") || path.endsWith("/reflections") -> "[]"
                path.endsWith("/groups") -> """[{"id":"g-slop","name":"Slop","created_at":"2026-10-01T10:00:00Z"}]"""
                path.endsWith("/nodes") -> SidebarNodes
                path.endsWith("/conversations") -> "[$SidebarConversation]"
                path.endsWith("/deployments") || path.endsWith("/events") || path.endsWith("/queue") || path.substringAfterLast("/") in ListEndpoints -> "[]"
                else -> "{}"
            }
        }
        val store = Store(MyceliumApi(plane.baseUrl, "token"), scopes.create())

        planes += plane
        runBlocking { store.refresh() }
        store.start()
        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600)) {
                MyceliumTheme(true) { Shell(store, SwarmPlatform(), Me("u", "sam@example.com", "Sam"), onSignOut = {}) }
            }
        }
        waitUntil(timeoutMillis = 5_000) { store.state.value.connected && store.state.value.chatToolServers.isNotEmpty() }
        then()
    }

    private fun ComposeUiTest.await(matcher: SemanticsMatcher) = waitUntil(timeoutMillis = 5_000) { onAllNodes(matcher).fetchSemanticsNodes().isNotEmpty() }

    private fun ComposeUiTest.awaitText(text: String) = await(hasText(text))

    private fun ComposeUiTest.openTab(name: String) {
        onNodeWithContentDescription(name).performClick()
        waitForIdle()
    }

    private fun ComposeUiTest.select(row: String) {
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription(row).fetchSemanticsNodes().isNotEmpty() }
        onNodeWithContentDescription(row).performClick()
        waitForIdle()
        onNodeWithContentDescription(row).assert(selectedItem)
    }

    @Test
    fun appsListsEveryAppWithItsHealthAndOpensOneInPlace() = shell {
        openTab("Apps")

        for (row in listOf("harbour-status, Running", "listens, Deploying", "jackdaw, Failed", "old-wiki, Stopped")) {
            waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription(row).fetchSemanticsNodes().isNotEmpty() }
        }

        select("harbour-status, Running")

        awaitText("harbour-status.apps.example.com")
        onNodeWithContentDescription("Open in browser").assertExists()
        onNodeWithContentDescription("listens, Deploying").assertExists()
    }

    @Test
    fun deployAnAppStartsAConversation() = shell {
        openTab("Apps")
        onNodeWithText("Deploy an app").performClick()

        waitForIdle()
        onNodeWithContentDescription("New conversation").assertIsSelected()
    }

    @Test
    fun usageListsEachAccountWithItsPlanInsteadOfAMenuInTheHeader() = shell {
        openTab("Usage")

        select("example.com, Max 20x")
        select("example.org")
        select("All accounts")
        assertEquals(0, onAllNodesWithContentDescription("Choose accounts").fetchSemanticsNodes().size)
    }

    @Test
    fun activityOpensOverviewProjectsNodesAndConversationsAsPages() = shell {
        openTab("Activity")
        awaitText("Tokens per hour, last 7 days")
        onNodeWithContentDescription("Overview").assert(selectedItem)
        assertEquals(0, onAllNodesWithText("orion").fetchSemanticsNodes().size)
        assertEquals(0, onAllNodesWithContentDescription("Choose nodes").fetchSemanticsNodes().size)

        select("Projects")
        awaitText("orion")
        assertEquals(0, onAllNodesWithText("Tokens per hour, last 7 days").fetchSemanticsNodes().size)

        select("Nodes")
        awaitText("atlas")

        select("Conversations")
        awaitText("Move the ledger to Postgres")
    }

    @Test
    fun wellnessOpensItsSectionsFromTheSidebarAndHasNoTabs() = shell {
        openTab("Wellness & Learning")
        awaitText("With agents today")
        onNodeWithContentDescription("Overview").assert(selectedItem)
        assertEquals(0, onAllNodes(SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)).fetchSemanticsNodes().size)

        onAllNodesWithContentDescription("Activity").onLast().performClick().assert(selectedItem)
        awaitText("What was on screen")

        select("Skills")
        awaitText("Areas of the codebase")

        select("Reflections")
        awaitText("Recent breaks")

        select("Puzzles")
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Open Daily Orbs").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun noneOfTheseTabsListsConversations() = shell {
        onNodeWithContentDescription("Workspaces").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Fix the harbour retry", substring = true).fetchSemanticsNodes().isNotEmpty() }

        for (tab in listOf("Apps", "Usage", "Activity", "Wellness & Learning")) {
            openTab(tab)
            assertEquals(0, onAllNodesWithContentDescription("Fix the harbour retry", substring = true).fetchSemanticsNodes().size, "$tab lists a conversation")
            assertEquals(0, onAllNodes(hasText("Conversations") and isHeading()).fetchSemanticsNodes().size, "$tab has a Conversations section")
        }
    }

    @Test
    fun onAPhoneTheDrawerHoldsTheTabsOwnSidebar() = shell(360) {
        onNodeWithContentDescription("Inbox sections").performClick()
        openTab("Activity")
        awaitText("Tokens per hour, last 7 days")

        onNodeWithContentDescription("Activity sections").performClick()
        waitForIdle()
        onNodeWithContentDescription("Nodes").performClick()

        awaitText("atlas")
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Projects").fetchSemanticsNodes().isEmpty() }
    }

    private fun render(tab: String, shot: String, row: String, shown: String) {
        shell {
            openTab(tab)
            select(row)
            awaitText(shown)
            saveShot("206-$shot-1280")
        }
        shell(360) {
            onNodeWithContentDescription("Inbox sections").performClick()
            openTab(tab)

            if (tab == "Usage") {
                onNodeWithContentDescription("Usage history").performClick()
                waitForIdle()
            }

            onNodeWithContentDescription("${tab.substringBefore(" ")} sections").performClick()
            waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription(row).fetchSemanticsNodes().isNotEmpty() }
            saveShot("206-$shot-360")
            onNodeWithContentDescription(row).performClick()
            awaitText(shown)
            saveShot("206-$shot-page-360")
        }
    }

    @Test
    fun theAppsTabRendersAtBothWidths() = render("Apps", "apps", "harbour-status, Running", "harbour-status.apps.example.com")

    @Test
    fun theUsageTabRendersAtBothWidths() = render("Usage", "usage", "All accounts", "~$1,310 this month")

    @Test
    fun theActivityTabRendersAtBothWidths() = render("Activity", "activity", "Overview", "Tokens per hour, last 7 days")

    @Test
    fun theWellnessTabRendersAtBothWidths() = render("Wellness & Learning", "wellness", "Skills", "Areas of the codebase")
}
