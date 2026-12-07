package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.graphics.toAwtImage
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import javax.imageio.ImageIO
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import mycelium.Connection
import mycelium.DeviceInfo
import mycelium.Platform
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.Rule

private const val IssueNode = "aaaaaaaa-0000-0000-0000-000000000001"
private const val ManagerThread = "77777777-7777-7777-7777-777777777777"

private const val IssueNodes = """[{"id":"$IssueNode","name":"atlas","hostname":"atlas","os":"linux","arch":"x86_64","version":"0.1.0","online":true,"draining":false,"agents":[{"agent":"claude","version":"2.1.308","available":true}],"logins":[]}]"""

private const val IssueGroups = """[{"id":"g2","name":"Slop","folders":[],"created_at":"2026-10-01T10:00:00Z"}]"""

private const val Manager = """{"id":"pm","name":"Project Manager","group_id":"g2","preferences":{"models":[{"agent":"claude"}],"nodes":[]},"conversation_id":"$ManagerThread","state":"idle","last_active_at":"2026-12-07T11:00:00Z","session_count":3,"created_at":"2026-10-01T10:00:00Z","secrets":[]}"""

private const val ManagerConversation = """{"id":"$ManagerThread","owner":"u","node_id":"$IssueNode","agent":"claude","cwd":"/home/sam/.mycelium-assistants/pm","title":"Project Manager","status":"done","assistant_id":"pm","group_id":"g2","created_at":"2026-12-07T10:00:00Z","updated_at":"2026-12-07T11:00:00Z"}"""

private fun issue(id: String, number: Int, title: String, labels: List<String>, status: String, comments: Int, open: Boolean = true, unread: Boolean = false, minute: Int = 31) =
    """{"id":"$id","group_id":"g2","number":$number,"title":"$title","body":"The composer sheet has no edge in dark mode since the shadow came off.\n\nKeep it without the shadow.","open":$open,"status":"$status","labels":[${labels.joinToString(",") { "\"$it\"" }}],"comments":$comments,"participants":["Jackdaw owner"],"unread":$unread,"release_estimate":"14:30 UTC, The Platform combined release","owner_conversation_id":"$ManagerThread","owner_conversation_title":"Jackdaw owner","created_at":"2026-12-07T11:${minute.toString().padStart(2, '0')}:00Z","updated_at":"2026-12-07T11:52:00Z"${if (open) "" else ",\"closed_at\":\"2026-12-06T09:00:00Z\""}}"""

private val Composer = issue("i14", 14, "Composer sheet has no edge in dark mode", listOf("UX", "Jackdaw"), "building", 2)

private val IssuesJson = "[" + listOf(
    issue("i16", 16, "Notes page shows 500 Internal Error", listOf("bug", "Index"), "building", 2, unread = true, minute = 48),
    Composer,
    issue("i12", 12, "Location recorder: check the MQTT WebSocket upgrades", listOf("Health"), "reported", 1, minute = 5),
    issue("i9", 9, "Old export button does nothing", listOf("UX"), "live", 0, open = false, minute = 1),
).joinToString(",") + "]"

private const val Entries = """[
{"id":"e1","issue_id":"i14","kind":"status","author":"Project Manager","author_is_assistant":true,"from":"reported","to":"building","created_at":"2026-12-07T11:33:00Z"},
{"id":"e2","issue_id":"i14","kind":"comment","author":"Jackdaw owner","author_is_assistant":true,"body":"The sheet used `--page`, the same as the page. It now has its own surface, a step lighter, with no shadow.","created_at":"2026-12-07T11:52:00Z"},
{"id":"e3","issue_id":"i14","kind":"branch","author":"Jackdaw owner","author_is_assistant":true,"to":"jackdaw-ux-reports","created_at":"2026-12-07T11:52:30Z"}
]"""

private class IssuePlatform : Platform {
    val preferences = ConcurrentHashMap<String, String>()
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
    override fun loadPreference(key: String): String? = preferences[key]
    override fun savePreference(key: String, value: String) {
        preferences[key] = value
    }
}

@OptIn(ExperimentalTestApi::class)
class GroupIssuesTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val sent = CopyOnWriteArrayList<Pair<String, String>>()
    private var answers = CompletableDeferred(Unit)
    private var refuseComments = false

    private fun store(): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            if (request.method != HttpMethod.Get) {
                sent += "${request.method.value} $path" to String(request.body.toByteArray())
            }

            when {
                path.endsWith("/group-issues/i14/comments") && request.method == HttpMethod.Post -> {
                    answers.await()

                    return@MockEngine if (refuseComments) {
                        respond("""{"error":"busy","message":"The control plane is restarting."}""", HttpStatusCode.ServiceUnavailable, json)
                    } else {
                        respond("""{"id":"e9","issue_id":"i14","kind":"comment","body":"Check the chips on the 360 too.","created_at":"2026-12-07T12:00:00Z"}""", HttpStatusCode.Created, json)
                    }
                }
                path.endsWith("/group-issues/i14") && request.method == HttpMethod.Patch -> {
                    answers.await()

                    return@MockEngine respond(Composer.replace("\"open\":true", "\"open\":false"), HttpStatusCode.OK, json)
                }
                path.endsWith("/group-issues") && request.method == HttpMethod.Post -> {
                    answers.await()

                    return@MockEngine respond(issue("i20", 17, "Chips clip on the phone", emptyList(), "reported", 0), HttpStatusCode.Created, json)
                }
            }

            val body = when {
                path.endsWith("/group-issues/i14/read") -> Composer
                path.endsWith("/group-issues/i20") -> """{"issue":${issue("i20", 17, "Chips clip on the phone", emptyList(), "reported", 0)},"entries":[]}"""
                path.endsWith("/group-issues/i14") -> """{"issue":$Composer,"entries":$Entries}"""
                path.endsWith("/group-issues") -> IssuesJson
                path.endsWith("/groups") -> IssueGroups
                path.endsWith("/assistants") -> "[$Manager]"
                path.endsWith("/nodes") -> IssueNodes
                path.endsWith("/conversations/$ManagerThread") -> ManagerConversation
                path.endsWith("/conversations") -> "[$ManagerConversation]"
                path.endsWith("/events") || path.endsWith("/queue") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, json)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking { store.refresh() }

        return store
    }

    private fun show(route: Route, platform: IssuePlatform = IssuePlatform()): Store {
        val store = store()
        rule.setContent { MyceliumTheme(true) { Shell(store, platform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Composer sheet has no edge in dark mode").fetchSemanticsNodes().isNotEmpty() }

        return store
    }

    @Test
    fun theSidebarShowsIssuesBelowInboxWithTheOpenCount() {
        show(Route.Issues)

        assertEquals(2, rule.onAllNodesWithText("Issues").fetchSemanticsNodes().size)
        rule.waitUntil(5_000) { rule.onAllNodesWithText("3", useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun theTopLinksCollapseToIconsAndTheChoiceIsKept() {
        val platform = IssuePlatform()
        show(Route.Issues, platform)

        rule.onNodeWithContentDescription("Collapse to icons").performClick()

        rule.onNodeWithContentDescription("Expand to labels").assertExists()
        rule.onNodeWithContentDescription("Wellness & Learning").assertExists()
        assertEquals(0, rule.onAllNodesWithText("Wellness & Learning").fetchSemanticsNodes().size)
        assertEquals("true", platform.preferences["sidebar-links-collapsed"])

        rule.onNodeWithContentDescription("Expand to labels").performClick()
        rule.onNodeWithText("Wellness & Learning").assertExists()
        assertEquals("false", platform.preferences["sidebar-links-collapsed"])
    }

    @Test
    fun theListFiltersByStateAndLabel() {
        show(Route.Issues)

        rule.onNodeWithText("3 Open").assertExists()
        rule.onNodeWithText("1 Closed").performClick()
        rule.onNodeWithText("Old export button does nothing").assertExists()
        assertEquals(0, rule.onAllNodesWithText("Composer sheet has no edge in dark mode").fetchSemanticsNodes().size)

        rule.onNodeWithContentDescription("Search issues").performTextReplacement("is:open label:Health")
        rule.onNodeWithText("Location recorder: check the MQTT WebSocket upgrades").assertExists()
        assertEquals(0, rule.onAllNodesWithText("Notes page shows 500 Internal Error").fetchSemanticsNodes().size)
    }

    @Test
    fun theIssueShowsItsTimelineAndSideColumn() {
        show(Route.Issue("i14"))

        rule.waitUntil(5_000) { rule.onAllNodesWithText("jackdaw-ux-reports").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("moved this from").assertExists()
        assertEquals(2, rule.onAllNodesWithContentDescription("Status: Building", useUnmergedTree = true).fetchSemanticsNodes().size)
        rule.onNodeWithText("Estimated 14:30 UTC, The Platform combined release").assertExists()
        assertTrue(sent.none { it.first.endsWith("/read") })
    }

    @Test
    fun aCommentShowsAtOnceAndStaysWhenTheServerAccepts() {
        answers = CompletableDeferred()
        show(Route.Issue("i14"))
        rule.waitUntil(5_000) { rule.onAllNodesWithText("jackdaw-ux-reports").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Comment").performTextInput("Check the chips on the 360 too.")
        rule.onNodeWithText("Comment").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Commenting").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Check the chips on the 360 too.").assertExists()

        answers.complete(Unit)
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Commenting").fetchSemanticsNodes().isEmpty() }
        rule.onNodeWithText("Check the chips on the 360 too.").assertExists()
    }

    @Test
    fun aRefusedCommentRollsBackAndOffersRetry() {
        refuseComments = true
        show(Route.Issue("i14"))
        rule.waitUntil(5_000) { rule.onAllNodesWithText("jackdaw-ux-reports").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Comment").performTextInput("Check the chips on the 360 too.")
        rule.onNodeWithText("Comment").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Could not comment on #14 Composer sheet has no edge in dark mode. The control plane is restarting.", substring = true).fetchSemanticsNodes().isNotEmpty() }
        assertEquals(0, rule.onAllNodesWithText("Check the chips on the 360 too.").fetchSemanticsNodes().size)
        rule.onNodeWithText("Retry").assertExists()
    }

    @Test
    fun closingAnIssueShowsClosedBeforeTheServerAnswers() {
        answers = CompletableDeferred()
        show(Route.Issue("i14"))
        rule.waitUntil(5_000) { rule.onAllNodesWithText("jackdaw-ux-reports").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithText("Close issue").performClick()

        rule.onNodeWithText("Closed").assertExists()
        rule.onNodeWithText("Reopen issue").assertExists()
        answers.complete(Unit)
    }

    @Test
    fun aNewIssueNeedsATitleThenOpensAtOnce() {
        answers = CompletableDeferred()
        show(Route.Issues)
        rule.onNodeWithText("New issue").performClick()

        rule.onNodeWithText("Create issue").performClick()
        rule.onNodeWithText("Enter a title for the issue.").assertExists()

        rule.onNodeWithContentDescription("Title", substring = true).performTextInput("Chips clip on the phone")
        rule.onNodeWithContentDescription("Group: Choose").performClick()
        rule.onNodeWithText("Slop").performClick()
        rule.onNodeWithText("Create issue").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Chips clip on the phone").fetchSemanticsNodes().isNotEmpty() }
        answers.complete(Unit)
        rule.waitUntil(5_000) { rule.onAllNodesWithText("#17").fetchSemanticsNodes().isNotEmpty() }
        assertTrue(sent.any { it.first == "POST /api/v1/group-issues" && it.second.contains("\"group_id\":\"g2\"") })
    }

    @Test
    fun thePanelButtonDocksTheGroupsAssistantWithTheIssue() {
        show(Route.Issue("i14"))
        rule.waitUntil(5_000) { rule.onAllNodesWithText("jackdaw-ux-reports").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Ask an assistant about this issue").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("reading #14").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Ask an assistant about this issue").performClick()
        rule.onNodeWithContentDescription("Ask an assistant about this issue").assert(SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "Hidden"))
        assertEquals(0, rule.onAllNodesWithText("reading #14").fetchSemanticsNodes().size)
    }

    private fun render(name: String, route: Route, width: Int, collapsed: Boolean = false, docked: Boolean = false) = runDesktopComposeUiTest(width = width, height = 900) {
        val store = store()
        val platform = IssuePlatform()

        if (collapsed) {
            platform.preferences["sidebar-links-collapsed"] = "true"
        }

        if (docked) {
            platform.preferences["issue-dock"] = "true"
        }

        setContent { CompositionLocalProvider(LocalTouch provides (width < 600)) { MyceliumTheme(true) { Shell(store, platform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) } } }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(if (route == Route.NewIssue) "Create issue" else "Composer sheet has no edge in dark mode").fetchSemanticsNodes().isNotEmpty() }

        if (route is Route.Issue) {
            waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("jackdaw-ux-reports").fetchSemanticsNodes().isNotEmpty() }
        }

        save("$name-$width")
    }

    private fun ComposeUiTest.save(name: String) {
        waitForIdle()
        ImageIO.write(onAllNodes(isRoot()).onLast().captureToImage().toAwtImage(), "png", File("build/screens/issues/$name.png").also { it.parentFile.mkdirs() })
    }

    @Test
    fun rendersTheListAtDesktopWidth() = render("list", Route.Issues, 1280)

    @Test
    fun rendersTheListAtPhoneWidth() = render("list", Route.Issues, 360)

    @Test
    fun rendersTheIssueWithIconsAtDesktopWidth() = render("issue", Route.Issue("i14"), 1280, collapsed = true)

    @Test
    fun rendersTheIssueAtPhoneWidth() = render("issue", Route.Issue("i14"), 360)

    @Test
    fun rendersTheDockedAssistantAtDesktopWidth() = render("docked", Route.Issue("i14"), 1280, collapsed = true, docked = true)

    @Test
    fun rendersTheNewIssueAtDesktopWidth() = render("new", Route.NewIssue, 1280)

    @Test
    fun rendersTheNewIssueAtPhoneWidth() = render("new", Route.NewIssue, 360)
}
