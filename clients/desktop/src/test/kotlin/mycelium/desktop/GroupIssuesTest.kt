package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.graphics.toAwtImage
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.rightClick
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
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
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.printToString
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.plus
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestCoroutineScheduler
import mycelium.Connection
import mycelium.DeviceInfo
import mycelium.Platform
import mycelium.api.IssueReplier
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.api.StreamMessage
import mycelium.state.PickedFile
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

private fun issue(id: String, number: Int, title: String, labels: List<String>, status: String, comments: Int, open: Boolean = true, unread: Boolean = false, minute: Int = 31, extra: String = "") =
    """{"id":"$id","group_id":"g2","number":$number,"title":"$title","body":"The composer sheet has no edge in dark mode since the shadow came off.\n\nKeep it without the shadow.","open":$open,"status":"$status","labels":[${labels.joinToString(",") { "\"$it\"" }}],"comments":$comments,"participants":["Jackdaw owner"],"unread":$unread,"release_estimate":"14:30 UTC, The Platform combined release","owner_conversation_id":"$ManagerThread","owner_conversation_title":"Jackdaw owner","created_at":"2026-12-07T11:${minute.toString().padStart(2, '0')}:00Z","updated_at":"2026-12-07T11:52:00Z"${if (open) "" else ",\"closed_at\":\"2026-12-06T09:00:00Z\""}$extra}"""

private const val IssueTypes = """[{"id":"t1","group_id":"g2","name":"Bug","colour":"rose","position":0},{"id":"t2","group_id":"g2","name":"Feature","colour":"violet","position":1},{"id":"t3","group_id":"g2","name":"Task","colour":"blue","position":2}]"""

private fun reference(id: String, number: Int, title: String) = """{"id":"$id","group_id":"g2","number":$number,"title":"$title","open":true,"status":"reported"}"""

private const val CollapseDraft = "Collapse the draft issue"

private const val IssueBoard = "artifact:6f1c2d4e-0000-4000-8000-000000000002#a1"
private const val AgentChoice = """{"id":"e4","issue_id":"i14","kind":"comment","author":"Jackdaw owner","author_is_assistant":true,"body":"Two layouts for the list:\n\n![Layout A, the project line sits above the title]($IssueBoard)\n\n```mycelium-ui\n{\"type\":\"row\",\"children\":[{\"type\":\"button\",\"label\":\"Pick layout A\",\"action\":{\"type\":\"send_message\",\"text\":\"Go with layout A\"}},{\"type\":\"button\",\"label\":\"Pick layout B\",\"action\":{\"type\":\"send_message\",\"text\":\"Go with layout B\"}}]}\n```","created_at":"2026-12-07T11:55:00Z"}"""
private val EntriesWithAChoice = Entries.trimEnd().removeSuffix("]") + ",\n$AgentChoice\n]"

private const val DraftJson = """{"group_id":"g2","title":"Chips clip on the phone","body":"On the 360 the chips clip.","labels":["UX"]}"""

private val UploadedSha = "c".repeat(64)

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

private class IssuePlatform(private val connection: Connection? = null, private val picked: List<PickedFile> = emptyList()) : Platform {
    val preferences = ConcurrentHashMap<String, String>()
    val downloads = CopyOnWriteArrayList<Pair<String, String>>()
    override val originUrl: String? = null
    override val signsInThroughTheBrowser = false
    override fun loadConnection(): Connection? = connection
    override fun pickFiles(onPicked: (List<PickedFile>) -> Unit) = onPicked(picked)
    override fun download(url: String, name: String) {
        downloads += url to name
    }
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
    private var refuseViews = false
    private var viewsJson = """[{"id":"v1","name":"Calendar bugs","query":"is:open label:UX","position":0}]"""
    private val fetched = CopyOnWriteArrayList<String>()
    private var draftJson = "{}"
    private var draftGate = CompletableDeferred(Unit)
    private var projectsJson = "[]"
    private var groupsJson = IssueGroups
    private var entriesJson = Entries
    private var replyingJson = "[]"
    private var issuesJson = IssuesJson
    private var typesJson = IssueTypes
    private var composerJson = Composer
    private var movedTo: String? = null
    private var uploadGate = CompletableDeferred(Unit)

    private fun store(scope: CoroutineScope = scopes.create()): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            if (request.method == HttpMethod.Get) {
                fetched += path
            } else {
                sent += "${request.method.value} $path" to String(request.body.toByteArray())
            }

            if (path.endsWith("/artifact-images") && request.url.parameters["url"] == IssueBoard) {
                return@MockEngine respond(testPng(640, 400), HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "image/png"))
            }

            if (path.endsWith("/group-issues/images") && request.method == HttpMethod.Post) {
                uploadGate.await()
                val name = request.url.parameters["name"].orEmpty()
                val type = request.body.contentType?.toString() ?: "application/octet-stream"

                return@MockEngine respond("""{"sha256":"$UploadedSha","name":"$name","media_type":"$type","size":${request.body.toByteArray().size}}""", HttpStatusCode.Created, json)
            }

            when {
                path.endsWith("/group-issue-draft") && request.method == HttpMethod.Put -> {
                    draftGate.await()
                    draftJson = String(request.body.toByteArray())

                    return@MockEngine respond("", HttpStatusCode.NoContent)
                }
                path.endsWith("/group-issue-draft") && request.method == HttpMethod.Delete -> {
                    draftJson = "{}"

                    return@MockEngine respond("", HttpStatusCode.NoContent)
                }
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

                    val patch = sent.last { it.first == "PATCH /api/v1/group-issues/i14" }.second
                    val answer = when {
                        patch.contains("\"pinned\":true") -> Composer.replace("\"labels\"", "\"pinned_at\":\"2026-12-07T12:00:00Z\",\"labels\"")
                        patch.contains("\"pinned\":false") -> Composer
                        patch.contains("\"collapsed\":true") -> composerJson.replace("\"labels\"", "\"collapsed\":true,\"labels\"")
                        else -> Composer.replace("\"open\":true", "\"open\":false")
                    }

                    return@MockEngine respond(answer, HttpStatusCode.OK, json)
                }
                path.endsWith("/issue-views") && request.method == HttpMethod.Post -> {
                    answers.await()
                    val name = Regex("\"name\":\"([^\"]*)\"").find(String(request.body.toByteArray()))!!.groupValues[1]

                    return@MockEngine if (refuseViews) {
                        respond("""{"error":"busy","message":"The control plane is restarting."}""", HttpStatusCode.ServiceUnavailable, json)
                    } else {
                        respond("""{"id":"v2","name":"$name","query":"is:open","position":0}""", HttpStatusCode.Created, json)
                    }
                }
                path.contains("/issue-views/") && request.method == HttpMethod.Delete -> {
                    answers.await()

                    return@MockEngine if (refuseViews) {
                        respond("""{"error":"busy","message":"The control plane is restarting."}""", HttpStatusCode.ServiceUnavailable, json)
                    } else {
                        respond("", HttpStatusCode.NoContent)
                    }
                }
                path.endsWith("/group-issue-types") && request.method == HttpMethod.Post -> {
                    val created = """{"id":"t4","group_id":"g2","name":"Chore","colour":"green","position":3}"""
                    typesJson = typesJson.removeSuffix("]") + ",$created]"

                    return@MockEngine respond(created, HttpStatusCode.Created, json)
                }
                path.contains("/group-issue-types/") && request.method == HttpMethod.Delete -> {
                    movedTo = request.url.parameters["move_to"]

                    return@MockEngine respond("", HttpStatusCode.NoContent)
                }
                path.endsWith("/group-issues/read") && request.method == HttpMethod.Post -> return@MockEngine respond("[]", HttpStatusCode.OK, json)
                path.endsWith("/group-issues/i14/links") && request.method == HttpMethod.Post -> {
                    return@MockEngine respond(composerJson.replace("\"labels\"", "\"blocked_by\":[${reference("i16", 16, "Notes page shows 500 Internal Error")}],\"labels\""), HttpStatusCode.OK, json)
                }
                path.endsWith("/group-issues") && request.method == HttpMethod.Post -> {
                    answers.await()

                    return@MockEngine respond(issue("i20", 17, "Chips clip on the phone", emptyList(), "reported", 0), HttpStatusCode.Created, json)
                }
            }

            val body = when {
                path.endsWith("/group-issues/i14/read") -> composerJson
                path.endsWith("/group-issues/i20") -> """{"issue":${issue("i20", 17, "Chips clip on the phone", emptyList(), "reported", 0)},"entries":[]}"""
                path.endsWith("/group-issues/i14") -> """{"issue":$composerJson,"entries":$entriesJson,"replying":$replyingJson}"""
                path.endsWith("/group-issue-draft") -> draftJson
                path.endsWith("/group-issue-types") -> typesJson
                path.endsWith("/issue-views") -> viewsJson
                path.endsWith("/projects") -> projectsJson
                path.endsWith("/group-issues") -> issuesJson.replace(Composer, composerJson)
                path.endsWith("/groups") -> groupsJson
                path.endsWith("/assistants") -> "[$Manager]"
                path.endsWith("/nodes") -> IssueNodes
                path.endsWith("/conversations/$ManagerThread") -> ManagerConversation
                path.endsWith("/conversations") -> "[$ManagerConversation]"
                path.endsWith("/events") || path.endsWith("/queue") -> "[]"
                path.endsWith("-requests") || path.endsWith("-proposals") || path.endsWith("/chat-tool-servers") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, json)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scope)

        runBlocking { store.refresh() }

        return store
    }

    private fun show(route: Route, platform: IssuePlatform = IssuePlatform(), shows: String = "Composer sheet has no edge in dark mode"): Store {
        val store = store()
        rule.setContent { MyceliumTheme(true) { Shell(store, platform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText(shows).fetchSemanticsNodes().isNotEmpty() }

        return store
    }

    @Test
    fun theRailOpensIssues() {
        show(Route.Inbox, shows = "Inbox")

        rule.onNodeWithContentDescription("Issues").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Composer sheet has no edge in dark mode").fetchSemanticsNodes().isNotEmpty() }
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
    fun theIssueHeaderShowsTheNumberAndTitle() {
        show(Route.Issue("i14"))

        rule.onNodeWithText("/ #14 Composer sheet has no edge in dark mode").assertExists()
        rule.onNodeWithContentDescription("#14 Composer sheet has no edge in dark mode").assertExists()
    }

    private fun replyRow(name: String) = rule.onAllNodes(hasText(name) and hasText("is replying…"))

    private fun waitShowingTheScreen(condition: () -> Boolean) {
        runCatching { rule.waitUntil(5_000, condition) }.onFailure { throw AssertionError(rule.onAllNodes(isRoot(), useUnmergedTree = true).printToString(maxDepth = Int.MAX_VALUE), it) }
    }

    @Test
    fun anAgentReplyingShowsAWorkingRowAfterTheLastEntryAndAboveTheCommentBox() {
        replyingJson = """[{"conversation_id":"c-jackdaw","name":"Jackdaw owner"}]"""
        show(Route.Issue("i14"))

        rule.waitUntil(5_000) { replyRow("Jackdaw owner").fetchSemanticsNodes().isNotEmpty() }
        val row = replyRow("Jackdaw owner").fetchSemanticsNodes().single().boundsInRoot
        val branch = rule.onNodeWithText("jackdaw-ux-reports").fetchSemanticsNode().boundsInRoot
        val comment = rule.onNodeWithContentDescription("Comment").fetchSemanticsNode().boundsInRoot

        assertTrue(row.top >= branch.bottom && row.bottom <= comment.top, "the row sits between the last entry and the comment box")
    }

    @Test
    fun eachReplyingAgentHasItsOwnRowThatClearsWhenItStopsReplying() {
        val store = show(Route.Issue("i14"))
        val jackdaw = IssueReplier("c-jackdaw", "Jackdaw owner")
        val manager = IssueReplier("c-manager", "Project Manager")

        store.receive(StreamMessage.IssueReplying("i14", listOf(jackdaw, manager)))
        rule.waitUntil(5_000) { replyRow("Project Manager").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(1, replyRow("Jackdaw owner").fetchSemanticsNodes().size)

        store.receive(StreamMessage.IssueReplying("i14", listOf(manager)))
        rule.waitUntil(5_000) { replyRow("Jackdaw owner").fetchSemanticsNodes().isEmpty() }
        assertEquals(1, replyRow("Project Manager").fetchSemanticsNodes().size)

        store.receive(StreamMessage.IssueReplying("i14", emptyList()))
        rule.waitUntil(5_000) { rule.onAllNodesWithText("is replying…", substring = true).fetchSemanticsNodes().isEmpty() }
    }

    @Test
    fun scrollToBottomTakesTheIssueToItsLatestCommentAndCommentBox() = runDesktopComposeUiTest(width = 1280, height = 560) {
        val store = store()
        setContent { MyceliumTheme(true) { Shell(store, IssuePlatform(), Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Issue("i14")) } }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("jackdaw-ux-reports").fetchSemanticsNodes().isNotEmpty() }

        onNodeWithContentDescription("Scroll to the newest comment").performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Scroll to the newest comment").fetchSemanticsNodes().isEmpty() }
        onNodeWithContentDescription("Comment").assertIsDisplayed()
        onNodeWithText("It now has its own surface", substring = true).assertIsDisplayed()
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
    fun aFileAddedToACommentGoesInAsAChipThatDownloadsUnderItsName() {
        val platform = IssuePlatform(Connection("https://mycelium.test", "token"), listOf(PickedFile("device-report.pdf", "application/pdf", ByteArray(2048))))
        show(Route.Issue("i14"), platform)
        rule.waitUntil(5_000) { rule.onAllNodesWithText("jackdaw-ux-reports").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Add files").performClick()
        waitShowingTheScreen { rule.onAllNodes(hasContentDescription("Comment") and hasText(UploadedSha, substring = true)).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Preview").performClick()
        rule.onNodeWithContentDescription("Download device-report.pdf").performClick()

        assertEquals(listOf("https://mycelium.test/api/v1/attachments/$UploadedSha?download=device-report.pdf" to "device-report.pdf"), platform.downloads.toList())
    }

    @Test
    fun filesAddedTogetherAllGoIntoTheComment() {
        val files = listOf(PickedFile("device-report.pdf", "application/pdf", ByteArray(2048)), PickedFile("crash-log.txt", "text/plain", ByteArray(512)))
        show(Route.Issue("i14"), IssuePlatform(Connection("https://mycelium.test", "token"), files))
        rule.waitUntil(5_000) { rule.onAllNodesWithText("jackdaw-ux-reports").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Add files").performClick()
        waitShowingTheScreen { rule.onAllNodesWithText("Uploading, ", substring = true).fetchSemanticsNodes().isEmpty() }
        rule.waitForIdle()

        for (name in listOf("device-report.pdf", "crash-log.txt")) {
            assertEquals(1, rule.onAllNodes(hasContentDescription("Comment") and hasText(name, substring = true)).fetchSemanticsNodes().size, "$name is missing from the comment: ${rule.onAllNodes(isRoot(), useUnmergedTree = true).printToString(maxDepth = Int.MAX_VALUE)}")
        }
    }

    @Test
    fun anUploadShowsItsProgressAndCancellingTakesItBackOut() {
        uploadGate = CompletableDeferred()
        show(Route.Issue("i14"), IssuePlatform(picked = listOf(PickedFile("device-report.pdf", "application/pdf", ByteArray(2048)))))
        rule.waitUntil(5_000) { rule.onAllNodesWithText("jackdaw-ux-reports").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Add files").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Uploading, ", substring = true).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Cancel upload of device-report.pdf").performClick()

        waitShowingTheScreen { rule.onAllNodesWithText("Uploading, ", substring = true).fetchSemanticsNodes().isEmpty() }
        assertEquals(0, rule.onAllNodes(hasContentDescription("Comment") and hasText("device-report.pdf", substring = true)).fetchSemanticsNodes().size)
    }

    @Test
    fun aVideoInACommentPlaysInThePlayerWithItsNameAndSize() {
        show(Route.Issue("i14"), IssuePlatform(Connection("https://mycelium.test", "token")))
        rule.waitUntil(5_000) { rule.onAllNodesWithText("jackdaw-ux-reports").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Comment").performTextInput("[composer-flicker.mp4](/api/v1/attachments/$UploadedSha \"video/mp4 4404020\")")
        rule.onNodeWithText("Preview").performClick()

        rule.onNodeWithContentDescription("Video: composer-flicker.mp4, 4.2 MB", useUnmergedTree = true).assertExists()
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
        rule.onNode(hasText("Try again") and hasAnyAncestor(hasContentDescription("Could not comment on #14", substring = true))).assertExists()
    }

    @Test
    fun closingAnIssueShowsClosedBeforeTheServerAnswers() {
        answers = CompletableDeferred()
        show(Route.Issue("i14"))
        rule.waitUntil(5_000) { rule.onAllNodesWithText("jackdaw-ux-reports").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithText("Close issue").performClick()

        rule.onNode(hasText("Closed") and hasClickAction().not()).assertExists()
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
        rule.onNodeWithText("Choose a type for the issue.").assertExists()

        rule.onNodeWithContentDescription("Type: Choose").performClick()
        rule.onNodeWithText("Task").performClick()
        rule.onNodeWithText("Create issue").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Chips clip on the phone").fetchSemanticsNodes().isNotEmpty() }
        answers.complete(Unit)
        rule.waitUntil(5_000) { rule.onAllNodesWithText("#17").fetchSemanticsNodes().isNotEmpty() }
        assertTrue(sent.any { it.first == "POST /api/v1/group-issues" && it.second.contains("\"group_id\":\"g2\"") && it.second.contains("\"type_id\":\"t3\"") })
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

    @Test
    fun onlyIssuesThatChangedSinceTheyWereLastOpenedAreMarkedUnread() {
        show(Route.Issues)

        rule.onNodeWithContentDescription("#16 Notes page shows 500 Internal Error, unread").assertExists()
        rule.onNodeWithContentDescription("#14 Composer sheet has no edge in dark mode").assertExists()
    }

    @Test
    fun anEmptyFilterIsAnnouncedAsAny() {
        show(Route.Issues)

        for (name in listOf("Author", "Label", "Type", "Status")) {
            rule.onNodeWithContentDescription("$name: any").assertExists()
        }
    }

    @Test
    fun choosingAProjectInTheSidebarNarrowsTheList() {
        val names = listOf("alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta")
        projectsJson = names.mapIndexed { index, name -> """{"id":"p$index","node_id":"$IssueNode","name":"$name","path":"/work/$name","group_id":"g2","created_at":"2026-10-22T10:00:00Z"}""" }.joinToString(",", "[", "]")
        issuesJson = (listOf(Composer) + names.mapIndexed { index, name -> issue("x$index", 30 + index, "Issue in $name", emptyList(), "reported", 0).replace("\"labels\"", "\"project_id\":\"p$index\",\"labels\"") }).joinToString(",", "[", "]")
        show(Route.Issues)

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("theta, 1").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("theta, 1").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Issue in beta").fetchSemanticsNodes().isEmpty() }
        rule.onNodeWithText("Issue in theta").assertExists()
    }

    @Test
    fun theNewIssueProjectPickerOpensWithItsSearchFocused() {
        projectsJson = (0 until 8).map { """{"id":"p$it","node_id":"$IssueNode","name":"project-$it","path":"/work/project-$it","group_id":"g2","created_at":"2026-10-22T10:00:00Z"}""" }.joinToString(",", "[", "]")
        show(Route.Issues)
        rule.onNodeWithText("New issue").performClick()
        rule.onNodeWithContentDescription("Project: None").performClick()

        rule.onNodeWithContentDescription("Search project").assertIsFocused()
    }

    @Test
    fun aHalfWrittenIssueIsKeptOnTheServerAndComesBackInNewIssue() {
        show(Route.Issues)
        rule.onNodeWithText("New issue").performClick()

        rule.onNodeWithContentDescription("Title", substring = true).performTextInput("Chips clip on the phone")
        rule.onNodeWithText("Cancel").performClick()
        rule.waitUntil(5_000) { sent.any { it.first == "PUT /api/v1/group-issue-draft" && it.second.contains("Chips clip on the phone") } }

        rule.onNode(hasText("New issue") and hasClickAction()).performClick()
        rule.onNodeWithText("Chips clip on the phone").assertExists()
    }

    @Test
    fun aDraftSavedOnAnotherDeviceOpensInNewIssueUntilItIsDiscarded() {
        draftJson = DraftJson
        show(Route.Issues)
        rule.onNodeWithText("New issue").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Chips clip on the phone").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("On the 360 the chips clip.").assertExists()

        rule.onNodeWithText("Discard draft").performScrollTo().performClick()
        rule.waitUntil(5_000) { sent.any { it.first == "DELETE /api/v1/group-issue-draft" } }
        rule.onNodeWithText("New issue").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Create issue").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(0, rule.onAllNodesWithText("Chips clip on the phone").fetchSemanticsNodes().size)
    }

    @Test
    fun theDescriptionPreviewShowsAttachedImages() {
        show(Route.Issues)
        rule.onNodeWithText("New issue").performClick()

        rule.onNodeWithContentDescription("Description").performTextInput("The chips clip:\n\n![chips](/api/v1/attachments/ab12)")
        rule.onNodeWithText("Preview").performClick()

        rule.waitUntil(5_000) { fetched.any { it.endsWith("/attachments/ab12") } }
    }

    @Test
    fun aDraftOnAPhoneShowsItsGroupWithoutTheSidebarOpen() = runDesktopComposeUiTest(width = 360, height = 900) {
        draftJson = DraftJson
        val store = store()

        setContent { CompositionLocalProvider(LocalTouch provides true) { MyceliumTheme(true) { Shell(store, IssuePlatform(), Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.NewIssue) } } }

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("New issue in Slop").fetchSemanticsNodes().isNotEmpty() }
    }

    private fun leaveNewIssueWithTheDraft(): Store {
        draftJson = DraftJson
        val store = show(Route.Issues)
        rule.onNodeWithText("New issue").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("On the 360 the chips clip.").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Cancel").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription(CollapseDraft).fetchSemanticsNodes().isNotEmpty() }

        return store
    }

    @Test
    fun leavingNewIssueWithADraftKeepsItWritingInAFloatingWindow() {
        leaveNewIssueWithTheDraft()

        rule.onNodeWithText("3 Open").assertExists()
        rule.onNodeWithText("Chips clip on the phone").assertExists()
        rule.onNodeWithText("On the 360 the chips clip.").assertExists()
        rule.onNodeWithText("Discard draft").assertExists()
    }

    @Test
    fun leavingAnEmptyNewIssueFloatsNothing() {
        show(Route.Issues)
        rule.onNodeWithText("New issue").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Create issue").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Cancel").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("3 Open").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(0, rule.onAllNodesWithContentDescription(CollapseDraft).fetchSemanticsNodes().size)
    }

    @Test
    fun theFloatingDraftCollapsesToItsTitleAndExpandsAgain() {
        leaveNewIssueWithTheDraft()

        rule.onNodeWithContentDescription(CollapseDraft).performClick()
        assertEquals(0, rule.onAllNodesWithText("On the 360 the chips clip.").fetchSemanticsNodes().size)
        rule.onNodeWithText("Chips clip on the phone").assertExists()

        rule.onNodeWithContentDescription("Show the draft issue", substring = true).performClick()
        rule.onNodeWithText("On the 360 the chips clip.").assertExists()

        rule.onNodeWithContentDescription("Open the draft issue as a page").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("New issue in Slop").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(0, rule.onAllNodesWithContentDescription(CollapseDraft).fetchSemanticsNodes().size)
    }

    @Test
    fun closingTheFloatingDraftKeepsItForNewIssue() {
        leaveNewIssueWithTheDraft()

        rule.onNodeWithContentDescription("Hide the draft issue").performClick()
        assertEquals(0, rule.onAllNodesWithText("On the 360 the chips clip.").fetchSemanticsNodes().size)
        assertTrue(sent.none { it.first == "DELETE /api/v1/group-issue-draft" })

        rule.onNodeWithText("New issue").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("On the 360 the chips clip.").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun whileADraftSaveIsRunningOnlyTheNewestTextIsSentAfterIt() {
        val clock = TestCoroutineScheduler()
        val store = store(scopes.create() + StandardTestDispatcher(clock))
        val saves = { sent.filter { it.first == "PUT /api/v1/group-issue-draft" }.map { it.second } }
        val type = { title: String ->
            store.editIssueDraft { it.copy(groupId = "g2", title = title) }
            clock.advanceTimeBy(1_000)
        }
        draftGate = CompletableDeferred()

        type("Chips")
        rule.waitUntil(5_000) { clock.runCurrent(); saves().size == 1 }
        type("Chips clip")
        type("Chips clip on the phone")
        draftGate.complete(Unit)
        rule.waitUntil(5_000) { clock.runCurrent(); saves().any { "Chips clip on the phone" in it } }

        assertEquals(listOf("Chips", "Chips clip on the phone"), saves().map { Regex("\"title\":\"([^\"]*)\"").find(it)!!.groupValues[1] })
    }

    @Test
    fun discardingTheFloatingDraftRemovesTheWindow() {
        leaveNewIssueWithTheDraft()

        rule.onNodeWithText("Discard draft").performScrollTo().performClick()

        rule.waitUntil(5_000) { sent.any { it.first == "DELETE /api/v1/group-issue-draft" } }
        assertEquals(0, rule.onAllNodesWithContentDescription(CollapseDraft).fetchSemanticsNodes().size)
    }

    @Test
    fun pickingAProjectInAGroupSetsTheGroup() {
        groupsJson = """[{"id":"g1","name":"Index","folders":[],"created_at":"2026-10-01T10:00:00Z"},{"id":"g2","name":"Slop","folders":[],"created_at":"2026-10-01T10:00:00Z"}]"""
        projectsJson = """[{"id":"p1","node_id":"$IssueNode","name":"Jackdaw","path":"/work/Jackdaw","group_id":"g2","created_at":"2026-10-22T10:00:00Z"}]"""
        val store = show(Route.NewIssue, shows = "Create issue")
        rule.onNodeWithText("New issue in Slop").assertDoesNotExist()

        rule.onNode(hasText("None") and hasClickAction()).performClick()
        rule.onNodeWithText("Jackdaw").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("New issue in Slop").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(mycelium.api.GroupIssueDraft(groupId = "g2", projectId = "p1"), store.state.value.issueDraft)
    }

    @Test
    fun createAndNewKeepsTheGroupAndProjectAndClearsTheRest() {
        projectsJson = """[{"id":"p1","node_id":"$IssueNode","name":"Jackdaw","path":"/work/Jackdaw","group_id":"g2","created_at":"2026-10-22T10:00:00Z"}]"""
        draftJson = """{"group_id":"g2","title":"Chips clip on the phone","body":"On the 360 the chips clip.","labels":["UX"],"project_id":"p1","type_id":"t3"}"""
        val store = show(Route.Issues)
        rule.onNodeWithText("New issue").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("On the 360 the chips clip.").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("More ways to create issue").performClick()
        rule.onNodeWithText("Create and new").performClick()

        rule.waitUntil(5_000) { sent.any { it.first == "POST /api/v1/group-issues" } }
        assertTrue(sent.single { it.first == "POST /api/v1/group-issues" }.second.contains("\"title\":\"Chips clip on the phone\""))
        rule.waitUntil(5_000) { rule.onAllNodesWithText("On the 360 the chips clip.").fetchSemanticsNodes().isEmpty() }
        rule.onNodeWithText("New issue in Slop").assertExists()
        rule.onNodeWithText("Add labels").assertExists()
        rule.onNodeWithText("Jackdaw").assertExists()
        assertEquals(mycelium.api.GroupIssueDraft(groupId = "g2", projectId = "p1", typeId = "t3"), store.state.value.issueDraft)
        rule.waitUntil(5_000) { sent.any { it.first == "PUT /api/v1/group-issue-draft" && it.second.contains("\"project_id\":\"p1\"") } }
    }

    private val NeedsIssuesJson = "[" + listOf(
        issue("i16", 16, "Notes page shows 500 Internal Error", listOf("bug", "needs you"), "building", 2, minute = 48),
        Composer,
        issue("i12", 12, "Location recorder: check the MQTT WebSocket upgrades", listOf("needs testing"), "reported", 1, minute = 5),
    ).joinToString(",") + "]"

    @Test
    fun aNeedsViewFiltersTheListAndShowsSelectedOnlyWhileTheQueryMatches() {
        issuesJson = NeedsIssuesJson
        show(Route.Issues)

        rule.onNodeWithContentDescription("Needs you, 1").performClick()

        rule.onNodeWithContentDescription("Search issues").assert(hasText("is:open label:\"needs you\""))
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Composer sheet has no edge in dark mode").fetchSemanticsNodes().isEmpty() }
        rule.onNodeWithText("Notes page shows 500 Internal Error").assertExists()
        rule.onNodeWithContentDescription("Needs you, 1").assert(SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "Selected"))
        rule.onNodeWithContentDescription("All open", substring = true).assert(SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "Not selected"))

        rule.onNodeWithContentDescription("Search issues").performTextReplacement("is:open label:\"needs you\" notes")

        rule.onNodeWithContentDescription("Needs you, 1").assert(SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "Not selected"))
    }

    @Test
    fun saveViewSavesTheCurrentQueryUnderTheNameGiven() {
        answers = CompletableDeferred()
        show(Route.Issues)
        rule.onNodeWithContentDescription("Search issues").performTextReplacement("is:open label:Health")

        rule.onNodeWithText("Save view").performClick()
        rule.onNodeWithText("Save").performClick()
        rule.onNodeWithText("Enter a name for the view", substring = true).assertExists()
        rule.onNodeWithContentDescription("View name").performTextInput("Health checks")
        rule.onNodeWithText("Save").performClick()

        rule.onNodeWithContentDescription("Health checks").assert(SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "Saving"))
        answers.complete(Unit)
        rule.waitUntil(5_000) { sent.any { it.first == "POST /api/v1/issue-views" } }
        assertEquals("""{"name":"Health checks","query":"is:open label:Health"}""", sent.last { it.first == "POST /api/v1/issue-views" }.second)
    }

    @Test
    fun aBuiltInViewHasNoMenu() {
        show(Route.Issues)

        rule.onNodeWithContentDescription("All open", substring = true).performMouseInput { rightClick() }

        assertEquals(0, rule.onAllNodesWithText("Delete view").fetchSemanticsNodes().size)
    }

    @Test
    fun deletingASavedViewRemovesItAtOnceAndUndoRestoresIt() {
        answers = CompletableDeferred()
        show(Route.Issues)
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Calendar bugs").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Calendar bugs").performMouseInput { rightClick() }
        rule.onNodeWithText("Delete view").performClick()

        assertEquals(0, rule.onAllNodesWithContentDescription("Calendar bugs").fetchSemanticsNodes().size)
        answers.complete(Unit)
        rule.waitUntil(5_000) { sent.any { it.first == "DELETE /api/v1/issue-views/v1" } }
        rule.onNode(hasText("Undo") and hasAnyAncestor(hasContentDescription("Deleted view Calendar bugs"))).performClick()

        rule.waitUntil(5_000) { sent.any { it.first == "POST /api/v1/issue-views" } }
        assertEquals("""{"name":"Calendar bugs","query":"is:open label:UX","position":0}""", sent.last { it.first == "POST /api/v1/issue-views" }.second)
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Calendar bugs").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun aRefusedDeleteRollsBackAndOffersRetry() {
        refuseViews = true
        show(Route.Issues)
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Calendar bugs").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Calendar bugs").performMouseInput { rightClick() }
        rule.onNodeWithText("Delete view").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Could not delete Calendar bugs. The control plane is restarting.").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Calendar bugs").assertExists()
        assertEquals(0, rule.onAllNodesWithText("Undo").fetchSemanticsNodes().size)
        rule.onNode(hasText("Try again") and hasAnyAncestor(hasContentDescription("Could not delete Calendar bugs", substring = true))).assertExists()
    }

    @Test
    fun theSavedViewMenuOpensAtTheBottomOfAShortWindowAndItsLastItemWorks() = runDesktopComposeUiTest(width = 360, height = 230) {
        val store = store()
        setContent { CompositionLocalProvider(LocalTouch provides true) { MyceliumTheme(true) { Shell(store, IssuePlatform(), Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Issues) } } }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Issues sections").fetchSemanticsNodes().isNotEmpty() }
        onNodeWithContentDescription("Issues sections").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Calendar bugs").fetchSemanticsNodes().isNotEmpty() }

        onNodeWithContentDescription("Calendar bugs").performScrollTo().performMouseInput { rightClick() }
        onNodeWithText("Delete view").assertIsDisplayed().performClick()

        waitUntil(timeoutMillis = 5_000) { sent.any { it.first == "DELETE /api/v1/issue-views/v1" } }
    }

    @Test
    fun returningFromAnIssueKeepsTheQueryAndScrollPosition() = runDesktopComposeUiTest(width = 1280, height = 560) {
        issuesJson = "[" + (1..30).joinToString(",") { issue("n$it", 100 + it, "Long list issue $it", listOf("UX"), "reported", 0, minute = it) } + "," + Composer + "]"
        val store = store()
        setContent { MyceliumTheme(true) { Shell(store, IssuePlatform(), Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Issues) } }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Long list issue 1").fetchSemanticsNodes().isNotEmpty() }

        onNodeWithContentDescription("Search issues").performTextReplacement("is:open label:UX")
        onNodeWithText("Long list issue 1").performScrollTo()
        onNodeWithText("Long list issue 1").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Back to issues").fetchSemanticsNodes().isNotEmpty() }
        onNodeWithContentDescription("Back to issues").performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Long list issue 1").fetchSemanticsNodes().isNotEmpty() }
        onNodeWithContentDescription("Search issues").assert(hasText("is:open label:UX"))
        onNodeWithText("Long list issue 1").assertIsDisplayed()
        onNodeWithText("Long list issue 30").assertIsNotDisplayed()
    }

    private fun render(name: String, route: Route, width: Int, collapsed: Boolean = false, docked: Boolean = false, shows: String? = null, then: (ComposeUiTest.() -> Unit)? = null) = runDesktopComposeUiTest(width = width, height = 900) {
        val store = store()
        val platform = IssuePlatform()

        if (collapsed) {
            platform.preferences["sidebar-links-collapsed"] = "true"
        }

        if (docked) {
            platform.preferences["issue-dock"] = "true"
        }

        setContent { CompositionLocalProvider(LocalTouch provides (width < 600)) { MyceliumTheme(true) { Shell(store, platform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) } } }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(shows ?: if (route == Route.NewIssue) "Create issue" else "Composer sheet has no edge in dark mode").fetchSemanticsNodes().isNotEmpty() }

        if (route is Route.Issue) {
            waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("jackdaw-ux-reports").fetchSemanticsNodes().isNotEmpty() }
        }

        if (shows != null) {
            waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(shows).fetchSemanticsNodes().isNotEmpty() }
        }

        then?.invoke(this)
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

    @Test
    fun rendersADraftIssueAtDesktopWidth() {
        draftJson = DraftJson
        render("new-draft", Route.NewIssue, 1280, shows = "Discard draft")
    }

    @Test
    fun rendersADraftIssueAtPhoneWidth() {
        draftJson = DraftJson
        render("new-draft", Route.NewIssue, 360, shows = "Discard draft")
    }

    private fun ComposeUiTest.leaveForTheList() {
        onNodeWithText("Cancel").performScrollTo().performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription(CollapseDraft).fetchSemanticsNodes().isNotEmpty() }
    }

    private fun ComposeUiTest.collapseTheDraft() {
        leaveForTheList()
        onNodeWithContentDescription(CollapseDraft).performClick()
    }

    @Test
    fun rendersTheFloatingDraftAtDesktopWidth() {
        draftJson = DraftJson
        render("floating", Route.NewIssue, 1280, shows = "Discard draft") { leaveForTheList() }
    }

    @Test
    fun rendersTheFloatingDraftAtPhoneWidth() {
        draftJson = DraftJson
        render("floating", Route.NewIssue, 360, shows = "Discard draft") { leaveForTheList() }
    }

    @Test
    fun rendersTheCollapsedDraftAtDesktopWidth() {
        draftJson = DraftJson
        render("floating-collapsed", Route.NewIssue, 1280, shows = "Discard draft") { collapseTheDraft() }
    }

    @Test
    fun rendersTheCollapsedDraftAtPhoneWidth() {
        draftJson = DraftJson
        render("floating-collapsed", Route.NewIssue, 360, shows = "Discard draft") { collapseTheDraft() }
    }

    @Test
    fun anAgentCommentShowsItsArtboardAndItsButtonPostsAComment() {
        entriesJson = EntriesWithAChoice
        show(Route.Issue("i14"))
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Pick layout A").fetchSemanticsNodes().isNotEmpty() }

        rule.waitUntil(5_000) { fetched.any { it.endsWith("/artifact-images") } }
        assertEquals(0, rule.onAllNodesWithText("Not shown", substring = true).fetchSemanticsNodes().size)
        rule.onNodeWithText("Layout A, the project line sits above the title").assertExists()

        rule.onNode(hasText("Pick layout A") and hasClickAction()).performScrollTo().performClick()

        rule.waitUntil(5_000) { sent.any { it.first == "POST /api/v1/group-issues/i14/comments" } }
        assertTrue(sent.single { it.first == "POST /api/v1/group-issues/i14/comments" }.second.contains("Go with layout A"))
    }

    @Test
    fun rendersAnAgentCommentWithAChoiceAtDesktopWidth() {
        entriesJson = EntriesWithAChoice
        render("agent-comment", Route.Issue("i14"), 1280, shows = "Pick layout A") { onNode(hasText("Pick layout B") and hasClickAction()).performScrollTo() }
    }

    @Test
    fun rendersAnAgentCommentWithAChoiceAtPhoneWidth() {
        entriesJson = EntriesWithAChoice
        render("agent-comment", Route.Issue("i14"), 360, shows = "Pick layout A") { onNode(hasText("Pick layout B") and hasClickAction()).performScrollTo() }
    }

    private fun inProject(json: String, project: String, group: String = "g2") = json.replace("\"group_id\":\"g2\"", "\"group_id\":\"$group\"").replace("\"labels\"", "\"project_id\":\"$project\",\"labels\"")

    private fun twoGroupsWithAProjectEach() {
        groupsJson = """[{"id":"g1","name":"Index","folders":[],"created_at":"2026-10-01T10:00:00Z"},{"id":"g2","name":"Slop","folders":[],"created_at":"2026-10-01T10:00:00Z"}]"""
        projectsJson = """[{"id":"p1","node_id":"$IssueNode","name":"Jackdaw","path":"/work/Jackdaw","group_id":"g2","created_at":"2026-10-22T10:00:00Z"},{"id":"p2","node_id":"$IssueNode","name":"Ledger","path":"/work/Ledger","group_id":"g1","created_at":"2026-10-22T10:00:00Z"}]"""
        issuesJson = "[" + inProject(issue("x1", 21, "Chips clip on the phone", emptyList(), "building", 1), "p1") + "," + inProject(issue("x2", 22, "Ledger totals are off by a day", emptyList(), "reported", 0), "p2", "g1") + "]"
    }

    @Test
    fun aRowSaysWhereTheIssueLivesAboveItsTitle() {
        twoGroupsWithAProjectEach()
        show(Route.Issues, shows = "Chips clip on the phone")

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Slop / Jackdaw").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("#21").assertExists()
        rule.onNodeWithText("Index / Ledger").assertExists()
    }

    @Test
    fun theGroupFilterNarrowsTheListAndTheProjectOptions() {
        twoGroupsWithAProjectEach()
        show(Route.Issues, shows = "Chips clip on the phone")
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Chips clip on the phone").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Group: any").performClick()
        rule.onNode(hasText("Index") and hasClickAction()).performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Chips clip on the phone").fetchSemanticsNodes().isEmpty() }
        rule.onNodeWithText("Ledger totals are off by a day").assertExists()

        rule.onNodeWithContentDescription("Ledger, 1").assertExists()
        rule.onNode(hasText("Jackdaw") and hasClickAction()).assertDoesNotExist()
    }

    @Test
    fun nothingInTheListOverflowsSidewaysOnAPhone() = runDesktopComposeUiTest(width = 360, height = 900) {
        twoGroupsWithAProjectEach()
        issuesJson = issuesJson.replace("Chips clip on the phone", "Chips clip on the phone when the composer has more labels than the row can hold")
        val store = store()

        setContent { CompositionLocalProvider(LocalTouch provides true) { MyceliumTheme(true) { Shell(store, IssuePlatform(), Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Issues) } } }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Index / Ledger").fetchSemanticsNodes().isNotEmpty() }

        val overflowing = onAllNodes(SemanticsMatcher("anything") { true }, useUnmergedTree = true).fetchSemanticsNodes().filter { it.boundsInRoot.right > 360.5f }
        assertEquals(emptyList(), overflowing.map { it.config.toString() })
    }

    @Test
    fun rendersLayoutAAtDesktopWidth() {
        twoGroupsWithAProjectEach()
        render("list-a", Route.Issues, 1280, shows = "Index / Ledger")
    }

    @Test
    fun rendersLayoutAAtPhoneWidth() {
        twoGroupsWithAProjectEach()
        render("list-a", Route.Issues, 360, shows = "Index / Ledger")
    }

    private fun pinTheComposerIssue() {
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Composer sheet has no edge in dark mode").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("#14 Composer sheet has no edge in dark mode").performMouseInput { rightClick() }
        rule.onNodeWithText("Pin").performClick()
    }

    private fun firstRowAfterPinned(): String? {
        val headings = rule.onAllNodesWithText("Pinned").fetchSemanticsNodes()
        val heading = headings.singleOrNull() ?: return null
        val rows = rule.onAllNodes(hasClickAction() and hasContentDescription("#", substring = true)).fetchSemanticsNodes()

        return rows.filter { it.boundsInRoot.top > heading.boundsInRoot.bottom }.minByOrNull { it.boundsInRoot.top }?.config?.getOrNull(androidx.compose.ui.semantics.SemanticsProperties.ContentDescription)?.firstOrNull()
    }

    @Test
    fun pinningMovesAnIssueUnderPinnedBeforeTheServerAnswersAndUnpinningMovesItBack() {
        answers = CompletableDeferred()
        show(Route.Issues)

        pinTheComposerIssue()

        rule.waitUntil(5_000) { firstRowAfterPinned() != null }
        assertEquals("#14 Composer sheet has no edge in dark mode", firstRowAfterPinned())
        answers.complete(Unit)
        rule.waitUntil(5_000) { sent.any { it.first == "PATCH /api/v1/group-issues/i14" && it.second.contains("\"pinned\":true") } }

        rule.onNodeWithContentDescription("#14 Composer sheet has no edge in dark mode").performMouseInput { rightClick() }
        rule.onNodeWithText("Unpin").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Pinned").fetchSemanticsNodes().isEmpty() }
        assertTrue(sent.any { it.first == "PATCH /api/v1/group-issues/i14" && it.second.contains("\"pinned\":false") })
    }

    @Test
    fun aPinnedIssueThatTheFiltersExcludeIsHidden() {
        show(Route.Issues)
        pinTheComposerIssue()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Pinned").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Search issues").performTextReplacement("is:open label:Health")

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Composer sheet has no edge in dark mode").fetchSemanticsNodes().isEmpty() }
        rule.onNodeWithText("Pinned").assertDoesNotExist()
    }

    @Test
    fun rendersAPinnedIssueAtDesktopWidth() {
        issuesJson = issuesJson.replace("\"id\":\"i14\",", "\"id\":\"i14\",\"pinned_at\":\"2026-12-07T12:00:00Z\",")
        render("pinned", Route.Issues, 1280, shows = "Pinned")
    }

    @Test
    fun rendersAPinnedIssueAtPhoneWidth() {
        issuesJson = issuesJson.replace("\"id\":\"i14\",", "\"id\":\"i14\",\"pinned_at\":\"2026-12-07T12:00:00Z\",")
        render("pinned", Route.Issues, 360, shows = "Pinned")
    }

    @Test
    fun theIssuePageMenuPinsTheIssue() {
        show(Route.Issue("i14"))
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("More for #14 Composer sheet has no edge in dark mode").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("More for #14 Composer sheet has no edge in dark mode").performClick()
        rule.onNodeWithText("Pin").performClick()

        rule.waitUntil(5_000) { sent.any { it.first == "PATCH /api/v1/group-issues/i14" && it.second.contains("\"pinned\":true") } }
    }

    private fun aComposerBugWithABlockedSubIssue() {
        composerJson = Composer.replace("\"labels\"", "\"type_id\":\"t1\",\"sub_issues\":1,\"sub_issues_done\":0,\"labels\"")
        issuesJson = "[" + listOf(
            issue("i16", 16, "Notes page shows 500 Internal Error", listOf("bug", "Index"), "building", 2, unread = true, minute = 48, extra = ",\"type_id\":\"t1\""),
            composerJson,
            issue("i12", 12, "Location recorder: check the MQTT WebSocket upgrades", listOf("Health"), "reported", 1, minute = 5, extra = ",\"type_id\":\"t3\",\"parent\":${reference("i14", 14, "Composer sheet has no edge in dark mode")},\"blocked_by\":[${reference("i16", 16, "Notes page shows 500 Internal Error")}]"),
        ).joinToString(",") + "]"
    }

    private fun rowTop(description: String) = rule.onNodeWithContentDescription(description).fetchSemanticsNode().boundsInRoot.top

    @Test
    fun aSubIssueSitsUnderItsParentWithItsTypeAndBlockerAndTheParentShowsItsProgress() {
        aComposerBugWithABlockedSubIssue()
        show(Route.Issues)
        rule.waitUntil(5_000) { rule.onAllNodesWithText("0 of 1").fetchSemanticsNodes().isNotEmpty() }

        val child = "#12 Location recorder: check the MQTT WebSocket upgrades, Task, Blocked by #16"
        rule.onNodeWithContentDescription(child).assertExists()
        assertTrue(rowTop(child) > rowTop("#14 Composer sheet has no edge in dark mode, Bug"))
        rule.onNodeWithText("Blocked by #16").assertExists()
    }

    @Test
    fun hidingSubIssuesFoldsThemAwayAndIsSaved() {
        aComposerBugWithABlockedSubIssue()
        answers = CompletableDeferred()
        show(Route.Issues)
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Hide the sub-issues of #14").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Hide the sub-issues of #14").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Location recorder: check the MQTT WebSocket upgrades").fetchSemanticsNodes().isEmpty() }
        rule.onNodeWithContentDescription("Show the sub-issues of #14").assertExists()
        answers.complete(Unit)
        rule.waitUntil(5_000) { sent.any { it.first == "PATCH /api/v1/group-issues/i14" && it.second.contains("\"collapsed\":true") } }
    }

    @Test
    fun anIssueChangedSinceItWasLastOpenedShowsTheUnreadDotBesideItsTitle() {
        show(Route.Issues)

        val dots = { row: String -> rule.onAllNodes(hasTestTag("unread-dot") and hasAnyAncestor(hasContentDescription(row)), useUnmergedTree = true).fetchSemanticsNodes().size }
        assertEquals(1, dots("#16 Notes page shows 500 Internal Error, unread"))
        assertEquals(0, dots("#14 Composer sheet has no edge in dark mode"))
    }

    @Test
    fun selectedIssuesAreMarkedAsReadTogether() {
        show(Route.Issues)

        rule.onNodeWithContentDescription("Select #16 Notes page shows 500 Internal Error").performClick()
        rule.onNodeWithContentDescription("Select #14 Composer sheet has no edge in dark mode").performClick()
        rule.onNodeWithText("2 selected").assertExists()
        rule.onNodeWithText("Mark as read").performClick()

        rule.onNodeWithContentDescription("#16 Notes page shows 500 Internal Error").assertExists()
        rule.onNodeWithText("2 selected").assertDoesNotExist()
        rule.waitUntil(5_000) { sent.any { it.first == "POST /api/v1/group-issues/read" && it.second.contains("i16") } }
    }

    @Test
    fun selectAllSelectsEveryShownIssue() {
        show(Route.Issues)

        rule.onNodeWithContentDescription("Select all shown issues").performClick()

        rule.onNodeWithText("3 selected").assertExists()
    }

    @Test
    fun theTypeKeywordAndTheTypeFilterNarrowTheList() {
        aComposerBugWithABlockedSubIssue()
        show(Route.Issues)
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Task").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Search issues").performTextReplacement("is:open type:task")
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Composer sheet has no edge in dark mode").fetchSemanticsNodes().isEmpty() }
        rule.onNodeWithText("Location recorder: check the MQTT WebSocket upgrades").assertExists()

        rule.onNodeWithContentDescription("Type: task").performClick()
        rule.onAllNodesWithText("Bug").onLast().performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Location recorder: check the MQTT WebSocket upgrades").fetchSemanticsNodes().isEmpty() }
        rule.onNodeWithText("Notes page shows 500 Internal Error").assertExists()
    }

    private fun openTypes() {
        rule.onNodeWithText("Labels and types").performClick()
        rule.onNodeWithText("Types").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("More for Task").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun theLabelsAndTypesDialogAddsAType() {
        show(Route.Issues)
        openTypes()

        rule.onNodeWithContentDescription("New type", substring = true).performTextInput("Chore")
        rule.onNodeWithText("Add type").performClick()

        rule.waitUntil(5_000) { sent.any { it.first == "POST /api/v1/group-issue-types" && it.second.contains("\"name\":\"Chore\"") } }
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("More for Chore").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun deletingATypeAsksWhereItsIssuesGo() {
        aComposerBugWithABlockedSubIssue()
        show(Route.Issues)
        openTypes()

        rule.onNodeWithContentDescription("More for Bug").performClick()
        rule.onNodeWithText("Delete").performClick()

        rule.onNodeWithText("2 issues are Bug. Move them to:").assertExists()
        rule.onNodeWithText("Delete type").performClick()
        rule.waitUntil(5_000) { movedTo != null }
        assertEquals("t3", movedTo)
    }

    @Test
    fun theRowMenuOpensAtTheRow() {
        show(Route.Issues)
        val row = rule.onNodeWithContentDescription("#14 Composer sheet has no edge in dark mode").fetchSemanticsNode().boundsInWindow

        rule.onNodeWithContentDescription("#14 Composer sheet has no edge in dark mode").performMouseInput { rightClick() }

        val pin = rule.onNodeWithText("Pin").fetchSemanticsNode().boundsInWindow
        assertTrue(pin.top >= row.top && pin.top <= row.bottom + 16f, "Pin at ${pin.top}, row from ${row.top} to ${row.bottom}")
    }

    @Test
    fun theIssuePageShowsTheTypeAndRelationsAndLinksAnIssue() {
        composerJson = Composer.replace("\"labels\"", "\"type_id\":\"t2\",\"blocks\":[${reference("i12", 12, "Location recorder: check the MQTT WebSocket upgrades")}],\"labels\"")
        show(Route.Issue("i14"))
        waitShowingTheScreen { rule.onAllNodesWithText("Feature").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Open #12 Location recorder: check the MQTT WebSocket upgrades").assertExists()
        rule.onNodeWithText("Link issue").performScrollTo().performClick()
        rule.onNodeWithContentDescription("Blocked by #16 Notes page shows 500 Internal Error in Slop").performClick()

        rule.waitUntil(5_000) { sent.any { it.first == "POST /api/v1/group-issues/i14/links" && it.second.contains("\"relation\":\"blocked_by\"") && it.second.contains("\"issue_id\":\"i16\"") } }
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Open #16 Notes page shows 500 Internal Error").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun nothingInATreeWithTypesOverflowsSidewaysOnAPhone() = runDesktopComposeUiTest(width = 360, height = 900) {
        aComposerBugWithABlockedSubIssue()
        val store = store()

        setContent { CompositionLocalProvider(LocalTouch provides true) { MyceliumTheme(true) { Shell(store, IssuePlatform(), Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Issues) } } }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Blocked by #16").fetchSemanticsNodes().isNotEmpty() }

        val overflowing = onAllNodes(SemanticsMatcher("anything") { true }, useUnmergedTree = true).fetchSemanticsNodes().filter { it.boundsInRoot.right > 360.5f }
        assertEquals(emptyList(), overflowing.map { it.config.toString() })
    }
}
