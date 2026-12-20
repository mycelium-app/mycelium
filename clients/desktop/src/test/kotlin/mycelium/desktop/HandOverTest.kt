package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.graphics.toAwtImage
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.runDesktopComposeUiTest
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.rightClick
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import mycelium.ui.NodePage
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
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
import java.io.File
import javax.imageio.ImageIO
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.text.TextLayoutResult

private const val OfflineNodes = """[{"id":"n1","name":"willow","hostname":"willow","os":"linux","arch":"x86_64","version":"v0.1.10","address":"10.0.0.5","online":false,"draining":false,"last_seen_at":"2026-10-22T13:02:40Z","sessions":[],"agents":[{"agent":"claude","available":true}],"logins":[]},
{"id":"n2","name":"build-01","hostname":"build-01","os":"linux","arch":"x86_64","version":"v0.1.10","address":"10.0.0.6","online":true,"draining":false,"sessions":[],"agents":[{"agent":"claude","available":true}],"logins":[]},
{"id":"n3","name":"atlas","hostname":"atlas","os":"linux","arch":"x86_64","version":"v0.1.10","address":"10.0.0.7","online":true,"draining":false,"sessions":[],"agents":[{"agent":"claude","available":true}],"logins":[]}]"""

private const val OfflineChat = """{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/backups","title":"Backups","status":"done","acp_session_id":"s","created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z"}"""

private const val Copy = """{"node_id":"n1","branch":"main","changed_files":2,"taken_at":"2026-10-22T13:02:39Z","bytes":1500000,"ignored_files":[".env"],"ready":[{"node_id":"n2","taken_at":"2026-10-22T13:02:39Z"}],"left_behind":[]}"""

private const val RunningTest = """[{"conversation_id":"c1","seq":1,"kind":"acp_update","created_at":"2026-10-22T13:01:00Z","payload":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"pnpm -r test","kind":"execute","status":"in_progress","rawInput":{"command":"pnpm -r test"}}}}]"""

private const val HandedOver = """[{"conversation_id":"c1","seq":1,"kind":"handed_over","created_at":"2026-10-22T13:02:44Z","payload":{"reason":"offline","from_node_id":"n1","from_node_name":"willow","to_node_id":"n2","to_node_name":"build-01","copied_at":"2026-10-22T13:02:39Z","ignored_files":[".env"]}}]"""

private const val LeftBehind = """[{"conversation_id":"c1","seq":1,"kind":"left_behind","created_at":"2026-10-22T13:41:02Z","payload":{"from_node_id":"n1","from_node_name":"willow","branch":"mycelium/left/c1-20261022T134100Z","changed_files":3,"left_at":"2026-10-22T13:41:00Z","copied_at":"2026-10-22T13:02:39Z","commit":"89abcdef0123456789abcdef0123456789abcdef"}}]"""

private val OnlineNodes = OfflineNodes.replace("\"online\":false", "\"online\":true")

private val HarbourChat = OfflineChat.replace("\"cwd\":\"/work/backups\"", "\"cwd\":\"/work/backups\",\"project_id\":\"p1\"")

private const val HarbourProjects = """[{"id":"p1","node_id":"n1","name":"harbour","path":"/work/backups","created_at":"2026-10-22T10:00:00Z"}]"""

private const val PausedCopy = """{"node_id":"n1","branch":"main","changed_files":2,"taken_at":"2026-10-22T12:48:03Z","bytes":1500000,"ignored_files":[],"ready":[{"node_id":"n2","taken_at":"2026-10-22T12:48:03Z"}],"left_behind":[],"paused":{"at":"2026-10-22T12:48:30Z","bytes":74448896,"limit":67108864,"largest":[{"path":"fixtures/dump.sqlite","bytes":54525952},{"path":"vendor/pdfium.tar","bytes":14680064}]}}"""

private val AssistantChat = OfflineChat.replace("\"cwd\":\"/work/backups\"", "\"cwd\":\".mycelium-assistants/a1\",\"assistant_id\":\"a1\"")

private const val NodeCopies = """[{"conversation_id":"c1","title":"Backups","taken_at":"2026-10-22T13:02:39Z","goes_to":"n2","ready":[{"node_id":"n2","taken_at":"2026-10-22T13:02:39Z"}],"bytes":3500000},
{"conversation_id":"c9","title":"Release checklist","taken_at":null,"goes_to":null,"ready":[],"bytes":0}]"""

private val ListEndpoints = setOf("assistants", "groups", "projects", "model-providers", "workflows", "api-access-requests", "artifact-access-requests", "ssh-access-requests", "assistant-changes", "chat-tool-servers", "group-issues", "instruction-proposals", "message-proposals", "start-proposals", "watches")

private object HandOverPlatform : Platform {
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

class HandOverTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val requests = java.util.concurrent.CopyOnWriteArrayList<Pair<String, String>>()

    private var refusesApply = false

    private fun store(events: String = "[]", nodes: String = OfflineNodes, copy: String = Copy, chat: String = OfflineChat): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val body = String(request.body.toByteArray())
            val reply = when {
                path.endsWith("/experiments") -> EnabledExperiments
                path.endsWith("/working-copy") -> copy
                path.endsWith("/working-copies") -> NodeCopies
                path.endsWith("/hand-over") -> """{"handing_over":1}"""
                path.endsWith("/left-behind/apply") -> if (refusesApply) """{"error":"left_behind_refused","message":"The changes left behind do not apply to this folder."}""" else """{"applied_files":3}"""
                path.endsWith("/move") && request.method == HttpMethod.Post -> """{"conversation_id":"c1","node_id":"n2","state":"moving"}"""
                path.endsWith("/move") -> "null"
                path.endsWith("/nodes") -> nodes
                path.endsWith("/conversations") -> "[$chat]"
                path.endsWith("/projects") -> HarbourProjects
                path.endsWith("/conversations/c1") -> chat
                path.endsWith("/events") -> events
                path.endsWith("/queue") -> "[]"
                else -> "{}"
            }

            requests += "${request.method.value} $path" to body

            respond(reply, if (refusesApply && path.endsWith("/left-behind/apply")) HttpStatusCode.Conflict else HttpStatusCode.OK, json)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }

        return store
    }

    private fun open(events: String = "[]", nodes: String = OfflineNodes, copy: String = Copy, chat: String = OfflineChat) {
        val store = store(events, nodes, copy, chat)
        rule.setContent { MyceliumTheme(true) { Shell(store, HandOverPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Chat("c1")) } }
    }

    private fun waitForText(text: String) {
        rule.waitUntil(5_000) { rule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty() }
    }

    private fun movedTo(): String? = requests.lastOrNull { it.first == "POST /api/v1/conversations/c1/move" }?.second

    @Test
    fun theOfflineNodeChipListsTheNodeWithAReadyCopyFirstAndHandsOverToIt() {
        open()
        waitForText("Continue on build-01")

        rule.onNodeWithContentDescription("willow is offline, open the node menu").performClick()

        rule.onNodeWithText("Ready now, with the copy from", substring = true).assertIsDisplayed()
        rule.onNodeWithText("Downloads the copy first, about 1 s").assertIsDisplayed()
        rule.onNodeWithText("Hand over to build-01").performClick()

        rule.waitUntil(5_000) { movedTo() != null }
        assertEquals("""{"node_id":"n2"}""", movedTo())
    }

    @Test
    fun aConversationRowOnAnOfflineNodeSaysWhenItLastSyncedAndHandsOverFromItsMenu() {
        val store = store()
        rule.setContent { MyceliumTheme(true) { Shell(store, HandOverPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}) } }
        waitForText("Settled (1)")
        rule.onNodeWithContentDescription("Settled, 1 conversations, collapsed").performClick()
        waitForText("offline · 22 Oct")

        rule.onNodeWithText("offline · 22 Oct").performMouseInput { rightClick() }

        rule.onNodeWithText("Ready now").assertIsDisplayed()
        rule.onNodeWithText("About 2 s").assertIsDisplayed()
        rule.onNodeWithText("Hand over to atlas").performClick()

        rule.waitUntil(5_000) { movedTo() != null }
        assertEquals("""{"node_id":"n3"}""", movedTo())
    }

    @Test
    fun anOfflineNodesPageListsWhereEachConversationGoesAndHandsThemAllOver() {
        val store = store()
        rule.setContent { MyceliumTheme(true) { val state by store.state.collectAsState(); NodePage(store, state, "n1", HandOverPlatform, onBack = {}, onOpenConversation = {}) } }
        waitForText("Never synced")

        rule.onNodeWithText("Offline since 22 Oct 13:02 UTC", substring = true).assertExists()
        rule.onNodeWithText("Conversations on willow").assertExists()
        rule.onNodeWithText("13:02:39 UTC", substring = true).assertExists()
        rule.onNodeWithText("build-01, ready").assertExists()
        rule.onNodeWithText("Stays on willow").assertExists()
        rule.onNodeWithContentDescription("Hand over all conversations on willow").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/nodes/n1/hand-over" } }
    }

    @Test
    fun choosingAnotherNodeHandsOverThere() {
        open()
        waitForText("Continue on build-01")

        rule.onNodeWithContentDescription("willow is offline, open the node menu").performClick()
        rule.onNodeWithText("atlas").performClick()
        rule.onNodeWithText("Hand over to atlas").performClick()

        rule.waitUntil(5_000) { movedTo() != null }
        assertEquals("""{"node_id":"n3"}""", movedTo())
    }

    @Test
    fun handOverByItselfIsOffUntilTurnedOnAndThenSavedOnTheConversation() {
        open()
        waitForText("Continue on build-01")

        rule.onNodeWithContentDescription("willow is offline, open the node menu").performClick()
        rule.onNodeWithContentDescription("Hand over by itself").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "PATCH /api/v1/conversations/c1" } }
        assertEquals("""{"hand_over_by_itself":true}""", requests.last { it.first == "PATCH /api/v1/conversations/c1" }.second)
    }

    @Test
    fun theThreadSaysWhatStayedBehindAndContinuesOnTheFreshestNode() {
        open(RunningTest)
        waitForText("Continue on build-01")

        rule.onNodeWithText("pnpm -r test stopped, and .env stays on willow.", substring = true).assertIsDisplayed()
        rule.onNodeWithText("Stopped when willow went offline").assertIsDisplayed()
        assertEquals(true, rule.onAllNodesWithText("Your message continues on build-01").fetchSemanticsNodes().isNotEmpty())

        rule.onNodeWithText("Continue on build-01").performClick()

        rule.waitUntil(5_000) { movedTo() != null }
        assertEquals("""{"node_id":"n2"}""", movedTo())
    }

    @Test
    fun theOtherNodesAreBehindTheContinueChevron() {
        open()
        waitForText("Continue on build-01")

        rule.onNodeWithContentDescription("Choose another node").performClick()
        rule.onNodeWithText("Continue on atlas").performClick()

        rule.waitUntil(5_000) { movedTo() != null }
        assertEquals("""{"node_id":"n3"}""", movedTo())
    }

    @Test
    fun aConversationThatMovedByItselfSaysWhereWhenAndWhy() {
        open(HandedOver, OfflineNodes.replace("\"online\":false", "\"online\":true"))
        waitForText("because willow went offline")

        rule.onNodeWithText("Moved to build-01 at", substring = true).assertIsDisplayed()
        rule.onNodeWithText("Copy from", substring = true).assertIsDisplayed()
        rule.onNodeWithText(".env stays on willow.", substring = true).assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithContentDescription("willow is offline, open the node menu").fetchSemanticsNodes().size)
    }

    @Test
    fun changesLeftOnTheOldNodeCanBeAppliedHere() {
        open(LeftBehind, OfflineNodes.replace("\"online\":false", "\"online\":true"))
        waitForText("Changes left on willow")

        rule.onNodeWithText("willow came back at 22 Oct 13:41 UTC with 3 files changed after 22 Oct 13:02:39 UTC. They're kept in mycelium/left/c1-20261022T134100Z.", substring = true).assertIsDisplayed()
        rule.onNodeWithContentDescription("Apply the changes left on willow here").performClick()

        rule.onNodeWithText("Applied here").assertIsDisplayed()
        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/conversations/c1/left-behind/apply" } }
        assertEquals("""{"branch":"mycelium/left/c1-20261022T134100Z"}""", requests.last { it.first == "POST /api/v1/conversations/c1/left-behind/apply" }.second)
    }

    @Test
    fun changesLeftBehindThatAreRefusedOfferApplyAgain() {
        refusesApply = true
        open(LeftBehind, OfflineNodes.replace("\"online\":false", "\"online\":true"))
        waitForText("Changes left on willow")

        rule.onNodeWithContentDescription("Apply the changes left on willow here").performClick()

        waitForText("do not apply to this folder")
        rule.onNodeWithContentDescription("Apply the changes left on willow here").assertIsDisplayed()
    }

    @Test
    fun viewOpensTheChangesLeftBehindInTheGitPanel() {
        open(LeftBehind, OfflineNodes.replace("\"online\":false", "\"online\":true"))
        waitForText("Changes left on willow")

        rule.onNodeWithContentDescription("View the changes left on willow").performClick()

        waitForText("Left on willow")
        rule.onNodeWithContentDescription("Close git").assertIsDisplayed()
    }

    @Test
    fun theNodeChipOfAnOnlineConversationSaysWhenItSyncedAndHandsOverToAReadyNode() {
        open(nodes = OnlineNodes)
        waitForText("Backups")

        rule.onNodeWithContentDescription("Running on willow, open the node menu").performClick()

        rule.onNodeWithText("Online. Synced", substring = true).assertIsDisplayed()
        rule.onNodeWithText("Ready now, with the copy from", substring = true).assertIsDisplayed()
        rule.onNodeWithText("Move").assertIsDisplayed()
        rule.onNodeWithText("Hand over to build-01").performClick()

        rule.waitUntil(5_000) { movedTo() != null }
        assertEquals("""{"node_id":"n2"}""", movedTo())
        assertEquals(0, rule.onAllNodesWithText("went offline", substring = true).fetchSemanticsNodes().size)
    }

    @Test
    fun aPausedSyncShowsOnTheChipAndTheMenuNamesTheLimitAndTheLargestFiles() {
        open(nodes = OnlineNodes, copy = PausedCopy, chat = HarbourChat)
        waitForText("Backups")

        rule.onNodeWithContentDescription("Running on willow, sync paused, open the node menu").performClick()

        rule.onNodeWithText("Sync paused at", substring = true).assertIsDisplayed()
        rule.onNodeWithText("The copy is 71 MB, over the 64 MB limit. Largest: fixtures/dump.sqlite 52 MB, vendor/pdfium.tar 14 MB.").assertIsDisplayed()
        rule.onNodeWithText("Ready, with the copy from", substring = true).assertIsDisplayed()
        rule.onNodeWithText("Open harbour settings").performClick()

        waitForText("Sync size limit")
    }

    @Test
    fun anAssistantsNodeMenuSaysItsTranscriptAndStorageAreSynced() {
        open(nodes = OnlineNodes, chat = AssistantChat)
        waitForText("Backups")

        rule.onNodeWithContentDescription("Running on willow, open the node menu").performClick()

        rule.onNodeWithText("Online. Transcript and storage synced", substring = true).assertIsDisplayed()
        rule.onNodeWithText("Hand over to build-01").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("No project").fetchSemanticsNodes().size)
    }
}

@OptIn(ExperimentalTestApi::class)
class HandOverRenderTest {
    @get:org.junit.Rule
    val scopes = TestScopes()

    private fun store(events: String, nodes: String, copy: String = Copy, chat: String = OfflineChat): Store {
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val reply = when {
                path.endsWith("/experiments") -> EnabledExperiments
                path.endsWith("/working-copy") -> copy
                path.endsWith("/working-copies") -> NodeCopies
                path.endsWith("/move") -> "null"
                path.endsWith("/nodes") -> nodes
                path.endsWith("/conversations") -> "[$chat]"
                path.endsWith("/projects") -> HarbourProjects
                path.endsWith("/conversations/c1") -> chat
                path.endsWith("/events") -> events
                path.endsWith("/queue") -> "[]"
                path.substringAfterLast('/') in ListEndpoints -> "[]"
                else -> "{}"
            }

            respond(reply, HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "application/json"))
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }

        return store
    }

    private fun render(width: Int, events: String, nodes: String, opensMenu: Boolean, name: String, waitFor: String = "went offline", check: ComposeUiTest.() -> Unit = {}) = runDesktopComposeUiTest(width = width, height = 800) {
        val store = store(events, nodes)

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600)) {
                MyceliumTheme(true) { Shell(store, HandOverPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Chat("c1")) }
            }
        }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(waitFor, substring = true).fetchSemanticsNodes().isNotEmpty() }

        if (opensMenu) {
            waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Continue on build-01").fetchSemanticsNodes().isNotEmpty() }
            onNodeWithContentDescription("willow is offline, open the node menu").performClick()
        }

        save("$name-$width")
        check()
    }

    private fun ComposeUiTest.save(name: String) {
        waitForIdle()
        val out = File("build/screens/hand-over/$name.png")
        out.parentFile.mkdirs()
        ImageIO.write(onAllNodes(isRoot()).onLast().captureToImage().toAwtImage(), "png", out)
    }

    private fun ComposeUiTest.menuTextIsWhole() = textIsWhole(listOf("willow is offline", "Since ", "Hand over to", "build-01", "Ready now, with the copy from", "atlas", "Downloads the copy first", "Hand over to build-01", "Hand over by itself", "When its node goes offline"))

    private fun ComposeUiTest.textIsWhole(texts: List<String>) {
        for (text in texts) {
            for (node in onAllNodesWithText(text, substring = true, useUnmergedTree = true).fetchSemanticsNodes()) {
                val layouts = mutableListOf<TextLayoutResult>()
                node.config[SemanticsActions.GetTextLayoutResult].action?.invoke(layouts)

                val layout = layouts.single()
                val wider = !layout.layoutInput.softWrap && layout.multiParagraph.intrinsics.maxIntrinsicWidth > layout.size.width + 1

                assertFalse(wider || layout.didOverflowHeight || (0 until layout.lineCount).any(layout::isLineEllipsized), "\"${layout.layoutInput.text}\" is cut off")
            }
        }
    }

    @Test
    fun everyLineOfTheHandOverMenuIsWholeAtDesktopWidth() = render(1280, RunningTest, OfflineNodes, opensMenu = true, "menu", check = { menuTextIsWhole() })

    @Test
    fun everyLineOfTheHandOverMenuIsWholeAtPhoneWidth() = render(360, RunningTest, OfflineNodes, opensMenu = true, "menu", check = { menuTextIsWhole() })

    @Test
    fun rendersTheOfflineConversationAtDesktopWidth() = render(1280, RunningTest, OfflineNodes, opensMenu = false, "offline")

    @Test
    fun rendersTheOfflineConversationAtPhoneWidth() = render(360, RunningTest, OfflineNodes, opensMenu = false, "offline")

    @Test
    fun rendersTheHandOverMenuAtDesktopWidth() = render(1280, RunningTest, OfflineNodes, opensMenu = true, "menu")

    @Test
    fun rendersTheHandOverMenuAtPhoneWidth() = render(360, RunningTest, OfflineNodes, opensMenu = true, "menu")

    @Test
    fun rendersTheMovedMarkerAtDesktopWidth() = render(1280, HandedOver, OfflineNodes.replace("\"online\":false", "\"online\":true"), opensMenu = false, "moved")

    @Test
    fun rendersTheMovedMarkerAtPhoneWidth() = render(360, HandedOver, OfflineNodes.replace("\"online\":false", "\"online\":true"), opensMenu = false, "moved")

    @Test
    fun theChangesLeftCardIsWholeAtDesktopWidth() = render(1280, LeftBehind, OfflineNodes.replace("\"online\":false", "\"online\":true"), opensMenu = false, "left", waitFor = "Changes left on", check = { textIsWhole(listOf("Changes left on willow", "willow came back at", "View", "Apply here")) })

    @Test
    fun theChangesLeftCardIsWholeAtPhoneWidth() = render(360, LeftBehind, OfflineNodes.replace("\"online\":false", "\"online\":true"), opensMenu = false, "left", waitFor = "Changes left on", check = { textIsWhole(listOf("Changes left on willow", "willow came back at", "View", "Apply here")) })

    private fun renderRowMenu(width: Int) = runDesktopComposeUiTest(width = width, height = 800) {
        val store = store("[]", OfflineNodes)
        setContent { CompositionLocalProvider(LocalTouch provides (width < 600)) { MyceliumTheme(true) { Shell(store, HandOverPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}) } } }

        if (width < 600) {
            waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Conversations").fetchSemanticsNodes().isNotEmpty() }
            onNodeWithContentDescription("Conversations").performClick()
        }

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Settled (1)").fetchSemanticsNodes().isNotEmpty() }
        onNodeWithContentDescription("Settled, 1 conversations, collapsed").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("offline · 22 Oct").fetchSemanticsNodes().isNotEmpty() }
        val layouts = mutableListOf<TextLayoutResult>()
        onNodeWithText("offline · 22 Oct", useUnmergedTree = true).fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action?.invoke(layouts)
        assertFalse((0 until layouts.single().lineCount).any(layouts.single()::isLineEllipsized), "the offline line is cut off")

        if (width >= 600) {
            assertEquals(1, layouts.single().lineCount, "the offline line wraps, so the row is more than two lines")
            assertEquals(0, onAllNodesWithTag("row-end-slot", useUnmergedTree = true).fetchSemanticsNodes().size)
        }

        onNodeWithText("offline · 22 Oct").performMouseInput { rightClick() }
        save("row-menu-$width")
    }

    private fun renderNodePage(width: Int) = runDesktopComposeUiTest(width = width, height = 800) {
        val store = store("[]", OfflineNodes)
        setContent { CompositionLocalProvider(LocalTouch provides (width < 600)) { MyceliumTheme(true) { Shell(store, HandOverPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Settings) } } }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Accounts and nodes").fetchSemanticsNodes().isNotEmpty() }
        onAllNodesWithText("Accounts and nodes")[0].performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Open willow").fetchSemanticsNodes().isNotEmpty() }
        onNodeWithContentDescription("Open willow").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Never synced").fetchSemanticsNodes().isNotEmpty() }
        save("node-page-$width")
    }

    @Test
    fun rendersTheOfflineRowMenuAtDesktopWidth() = renderRowMenu(1280)

    @Test
    fun rendersTheOfflineRowMenuAtPhoneWidth() = renderRowMenu(360)

    @Test
    fun rendersTheOfflineNodePageAtDesktopWidth() = renderNodePage(1280)

    @Test
    fun rendersTheOfflineNodePageAtPhoneWidth() = renderNodePage(360)

    private fun renderNodeMenu(width: Int, copy: String, chat: String, description: String, name: String, nodes: String = OnlineNodes, events: String = "[]") = runDesktopComposeUiTest(width = width, height = 800) {
        val store = store(events, nodes, copy, chat)
        setContent { CompositionLocalProvider(LocalTouch provides (width < 600)) { MyceliumTheme(true) { Shell(store, HandOverPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Chat("c1")) } } }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription(description).fetchSemanticsNodes().isNotEmpty() }
        onNodeWithContentDescription(description).performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Hand over to build-01").fetchSemanticsNodes().isNotEmpty() }
        if (copy == PausedCopy) {
            waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Open harbour settings").fetchSemanticsNodes().isNotEmpty() }
        }

        save("$name-$width")

        if (width < 600) {
            assertEquals(1, onAllNodesWithText("willow").fetchSemanticsNodes().size + onAllNodesWithText("willow is offline").fetchSemanticsNodes().size, "the sheet names the node more than once")
            assertEquals(0, onAllNodesWithText("Running on").fetchSemanticsNodes().size)
        }

        textIsWhole(listOf("Online.", "Sync paused at", "The copy is", "Open harbour settings", "Ready", "Downloads the copy first", "Hand over to build-01", "Hand over by itself", "is offline", "Since ", "Move", "All nodes"))
    }

    @Test
    fun rendersTheSyncedNodeMenuAtDesktopWidth() = renderNodeMenu(1280, Copy, OfflineChat, "Running on willow, open the node menu", "synced")

    @Test
    fun rendersThePausedNodeMenuAtDesktopWidth() = renderNodeMenu(1280, PausedCopy, HarbourChat, "Running on willow, sync paused, open the node menu", "paused")

    @Test
    fun rendersTheAssistantNodeMenuAtDesktopWidth() = renderNodeMenu(1280, Copy, AssistantChat, "Running on willow, open the node menu", "assistant")

    @Test
    fun rendersTheSyncedNodeSheetAtPhoneWidth() = renderNodeMenu(360, Copy, OfflineChat, "Running on willow", "synced")

    @Test
    fun rendersThePausedNodeSheetAtPhoneWidth() = renderNodeMenu(360, PausedCopy, HarbourChat, "Running on willow, sync paused", "paused")

    @Test
    fun rendersTheOfflineNodeSheetAtPhoneWidth() = renderNodeMenu(360, Copy, OfflineChat, "willow is offline, open the node menu", "offline-sheet", nodes = OfflineNodes, events = RunningTest)

    @Test
    fun rendersTheAssistantNodeSheetAtPhoneWidth() = renderNodeMenu(360, Copy, AssistantChat, "Running on willow", "assistant")
}
