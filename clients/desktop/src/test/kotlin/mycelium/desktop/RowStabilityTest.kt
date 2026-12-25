package mycelium.desktop

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import mycelium.Connection
import mycelium.DeviceInfo
import mycelium.Platform
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.api.RemoteImageResult
import mycelium.state.Choice
import mycelium.state.InlineImageRef
import mycelium.state.RemoteImages
import mycelium.state.Store
import mycelium.state.ThreadImage
import mycelium.state.ThreadItem
import mycelium.ui.ImagesBlock
import mycelium.ui.LocalAttachmentBytes
import mycelium.ui.LocalRemoteImages
import mycelium.ui.MyceliumTheme
import mycelium.ui.NodesSettings
import mycelium.ui.ProjectFilter
import mycelium.ui.ProjectIcon
import mycelium.ui.Route
import mycelium.ui.Shell
import mycelium.ui.TextInput
import mycelium.ui.ThreadImageView
import mycelium.ui.ThreadView
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals

private object StablePlatform : Platform {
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
    override fun loadPreference(key: String): String? = null
    override fun savePreference(key: String, value: String) = Unit
}

private const val StableProjects = """[{"id":"p1","node_id":"n1","name":"Pipeline","path":"/work/pipeline","icon":"folder","created_at":"2026-10-22T10:00:00Z"}]"""

private const val StableNodes = """[{"id":"n1","name":"Workbench","hostname":"bench","os":"linux","arch":"x86_64","version":"1.0.0","online":true,"draining":false,"sessions":["w1"]}]"""

private fun stableRow(extra: String = "", updatedAt: String = "2026-10-22T10:00:00Z") = """{"id":"w1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/w1","title":"Steady row","status":"failed","project_id":"p1",
"acp_session_id":null,"mode":null,"model":null,"group_id":null,"created_at":"2026-10-22T10:00:00Z","updated_at":"$updatedAt","archived_at":null,"pinned_at":null$extra}"""

private fun willow(update: String = "") = """[{"id":"n3","name":"willow","hostname":"willow","os":"linux","arch":"x86_64","version":"v0.34.56"$update,"address":"192.0.2.12","online":true,"draining":false,
"agents":[{"agent":"claude","version":"@agentclientprotocol/claude-agent-acp 0.108.1","available":true}],"logins":[]}]"""

private fun SemanticsNodeInteraction.box(): Rect = getUnclippedBoundsInRoot().let { Rect(it.left.value, it.top.value, it.right.value, it.bottom.value) }

private fun startsWith(prefix: String) = SemanticsMatcher("description starts with $prefix") { node ->
    node.config.getOrNull(SemanticsProperties.ContentDescription)?.any { it.startsWith(prefix) } == true
}

class RowStabilityTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private fun mockStore(body: (String) -> String): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request -> respond(body(request.url.encodedPath), HttpStatusCode.OK, json) }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }

        return store
    }

    private var row = stableRow()

    private fun showSidebar(): Store {
        val store = mockStore { path ->
            when {
                path.endsWith("/conversations") -> "[$row]"
                path.endsWith("/projects") -> StableProjects
                path.endsWith("/nodes") -> StableNodes
                path.endsWith("/groups") || path.endsWith("/events") || path.endsWith("/assistants") -> "[]"
                else -> "{}"
            }
        }
        rule.setContent { MyceliumTheme(true) { Shell(store, StablePlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Empty) } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Pipeline Steady row").fetchSemanticsNodes().isNotEmpty() }

        return store
    }

    private fun reload(store: Store, next: String) {
        row = next
        runBlocking { store.refresh() }
        rule.waitForIdle()
    }

    private fun steadyRow() = rule.onAllNodes(startsWith("Pipeline Steady row")).onFirst()

    @Test
    fun aRowWhoseBranchArrivesLateKeepsItsHeightAndItsIcon() {
        val store = showSidebar()
        val before = steadyRow().box()
        val title = rule.onNodeWithText("Pipeline Steady row", useUnmergedTree = true).box()

        reload(store, stableRow(""","branch":"topic","pull_request_label":"PR #7","pull_request_state":"open""""))
        rule.onNodeWithText("topic  PR #7 open", useUnmergedTree = true).assertExists()

        assertEquals(before, steadyRow().box())
        assertEquals(title, rule.onNodeWithText("Pipeline Steady row", useUnmergedTree = true).box())
    }

    @Test
    fun theRowEndSlotKeepsItsWidthAsTheTimestampChangesAndWhenAResumeIsScheduled() {
        val store = showSidebar()
        val slot = rule.onNodeWithTag("row-end-slot", useUnmergedTree = true).box()

        reload(store, stableRow(updatedAt = "2026-11-30T23:59:00Z"))
        assertEquals(slot, rule.onNodeWithTag("row-end-slot", useUnmergedTree = true).box())

        reload(store, stableRow(""","resume_at":"2099-01-01T10:00:00Z"""", updatedAt = "2026-12-01T00:00:00Z"))
        val cancel = rule.onAllNodes(startsWith("Cancel the automatic resume of Steady row"), useUnmergedTree = true).onFirst().box()
        val resumeSlot = rule.onNodeWithTag("row-end-slot", useUnmergedTree = true).box()

        assertEquals(slot.left, resumeSlot.left)
        assertEquals(slot.right, resumeSlot.right)
        assertEquals(slot.width, resumeSlot.width)
        assertEquals(true, cancel.left >= resumeSlot.left && cancel.right <= resumeSlot.right, "Cancel sits inside the slot")
    }

    @Test
    fun aProjectIconWithNoProjectOrAnAvatarStillLoadingTakesItsSize() {
        rule.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalAttachmentBytes provides { CompletableDeferred<ByteArray?>().await() }) {
                    Box(Modifier.testTag("none")) { ProjectIcon(null, 22.dp) }
                }
            }
        }

        val none = rule.onNodeWithTag("none").box()

        assertEquals(22f, none.width, 0.5f)
        assertEquals(22f, none.height, 0.5f)
    }

    @Test
    fun aThreadImageKeepsItsFrameFromLoadingToShown() {
        val bytes = CompletableDeferred<ByteArray?>()
        rule.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalAttachmentBytes provides { bytes.await() }) {
                    Box(Modifier.testTag("frame")) { ThreadImageView(ThreadImage("a".repeat(64), "shot.png", "image/png"), "shot.png") }
                }
            }
        }

        rule.onNodeWithText("Loading shot.png", useUnmergedTree = true).assertExists()
        val loading = rule.onNodeWithTag("frame").box()

        bytes.complete(testPng(400, 100))
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("shot.png").fetchSemanticsNodes().isNotEmpty() }

        assertEquals(loading, rule.onNodeWithTag("frame").box())
    }

    @Test
    fun aQueuedThumbnailKeepsItsFrameFromLoadingToShown() {
        val bytes = CompletableDeferred<ByteArray?>()
        rule.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalAttachmentBytes provides { bytes.await() }) {
                    Box(Modifier.testTag("frame")) { ThreadImageView(ThreadImage("a".repeat(64), "shot.png", "image/png"), "shot.png", tileHeight = 48.dp) }
                }
            }
        }

        val loading = rule.onNodeWithTag("frame").box()

        bytes.complete(testPng(400, 100))
        rule.waitUntil(5_000) { rule.onAllNodesWithTag("queued-thumbnail").fetchSemanticsNodes().isNotEmpty() }

        assertEquals(loading, rule.onNodeWithTag("frame").box())
    }

    @Test
    fun aRemoteImageKeepsItsFrameAndCaptionFromLoadingThroughLoadToShown() {
        val fetched = CompletableDeferred<RemoteImageResult>()
        val loaded = CompletableDeferred<RemoteImageResult>()
        val ref = InlineImageRef("A heron on a post", "https://images.example.org/heron.png", "images.example.org", null)
        rule.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalRemoteImages provides RemoteImages(fetch = { fetched.await() }, load = { loaded.await() })) {
                    Box(Modifier.width(760.dp)) {
                        Box(Modifier.testTag("block")) { ImagesBlock(listOf(ref)) }
                    }
                }
            }
        }

        val block = { rule.onNodeWithTag("block").box() }
        rule.onNodeWithText("Loading image", useUnmergedTree = true).assertExists()
        val loading = block()

        fetched.complete(RemoteImageResult.NeedsClick("images.example.org"))
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Load image from images.example.org: A heron on a post").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(loading, block())

        rule.onNodeWithContentDescription("Load image from images.example.org: A heron on a post").performClick()
        rule.waitForIdle()
        assertEquals(loading, block())

        loaded.complete(RemoteImageResult.Bytes(testPng(800, 200)))
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("A heron on a post, from images.example.org. Open larger").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(loading, block())
    }

    @Test
    fun copyStaysInPlaceWhetherOrNotATurnHasItsOtherActions() {
        val items = listOf(
            ThreadItem.AgentMessage("a0", "An opening reply"),
            ThreadItem.TurnEnd("t0", "end_turn"),
            ThreadItem.UserMessage("u1", "A question"),
            ThreadItem.AgentMessage("a1", "A second reply"),
            ThreadItem.TurnEnd("t1", "end_turn"),
        )
        rule.setContent { MyceliumTheme(true) { ThreadView(items, onAnswer = { _, _ -> }, onStopWorkflow = {}, modifier = Modifier.height(600.dp), runsOnModel = false) } }

        val copies = rule.onAllNodesWithContentDescription("Copy this agent response").fetchSemanticsNodes().map { it.boundsInRoot }

        assertEquals(2, copies.size)
        assertEquals(copies[0].left, copies[1].left)
        assertEquals(copies[0].width, copies[1].width)
    }

    @Test
    fun theProjectFilterKeepsItsWidthWhicheverProjectIsChosen() {
        var selected by mutableStateOf<String?>(null)
        val projects = listOf(Choice("p1", "Pipeline"), Choice("p2", "A project with a name far too long to fit in a filter"))
        rule.setContent { MyceliumTheme(true) { Box(Modifier.size(900.dp, 200.dp)) { ProjectFilter(projects, selected, onSelect = { selected = it }) } } }

        val all = rule.onNodeWithContentDescription("Project: All projects").box()

        selected = "p1"
        rule.waitForIdle()
        assertEquals(all, rule.onNodeWithContentDescription("Project: Pipeline").box())

        selected = "p2"
        rule.waitForIdle()
        assertEquals(all, rule.onAllNodes(startsWith("Project: A project")).onFirst().box())
    }

    @Test
    fun theNodesTableKeepsItsColumnsWhenAnUpdateBecomesAvailable() {
        var nodes = willow()
        val store = mockStore { path ->
            when {
                path.endsWith("/nodes") -> nodes
                path.endsWith("/conversations") -> "[]"
                else -> "{}"
            }
        }
        rule.setContent { MyceliumTheme(true) { NodesSettings(store, StablePlatform, {}) } }
        rule.waitForIdle()

        val header = rule.onNodeWithText("Versions", useUnmergedTree = true).box()

        nodes = willow(""","update_available":"v0.34.60"""")
        runBlocking { store.refresh() }
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Update willow").fetchSemanticsNodes().isNotEmpty() }

        assertEquals(header, rule.onNodeWithText("Versions", useUnmergedTree = true).box())
    }

    @Test
    fun aRevealButtonKeepsItsWidthWhenItsLabelFlips() {
        rule.setContent { MyceliumTheme(true) { Box(Modifier.width(400.dp)) { TextInput("hunter2", {}, "API key", masked = true) } } }

        val shown = rule.onNodeWithContentDescription("Show API key").box()

        rule.onNodeWithContentDescription("Show API key").performClick()
        rule.waitForIdle()

        assertEquals(shown, rule.onNodeWithContentDescription("Hide API key").box())
    }
}
