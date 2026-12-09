package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.foundation.layout.Row
import mycelium.ui.HeaderSlots
import mycelium.ui.Label
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import mycelium.Connection
import mycelium.DeviceInfo
import mycelium.Platform
import mycelium.api.Conversation
import mycelium.api.MyceliumApi
import mycelium.api.MyceliumJson
import mycelium.api.NodeSummary
import mycelium.api.Project
import mycelium.api.StreamMessage
import mycelium.api.Watch
import mycelium.api.parseStreamMessage
import mycelium.state.AppState
import mycelium.state.Store
import mycelium.ui.AnnotateActions
import mycelium.ui.ConversationScreen
import mycelium.ui.EnvironmentPanel
import mycelium.ui.LocalAnnotate
import mycelium.ui.LocalPlatform
import mycelium.ui.LocalTouch
import mycelium.ui.MainTab
import mycelium.ui.MainTabStrip
import mycelium.ui.MyIcon
import mycelium.ui.MyTheme
import mycelium.ui.MyceliumTheme
import mycelium.ui.NodePage
import mycelium.ui.ProjectPage
import mycelium.ui.TerminalPanel
import mycelium.ui.WatchingButton
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val ShortTitle = "Fix the build"

private const val LongTitle = "Fix the build on every node after the toolchain bump and check the release pipeline publishes the new artefacts"

private const val ConversationJson = """{"id":"c1","owner":"u","node_id":"n","agent":"claude","cwd":"/work/mycelium","title":"$ShortTitle","status":"done",
"acp_session_id":"s1","mode":null,"model":null,"created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z","archived_at":null}"""

private fun nodeJson(id: String, name: String, online: Boolean = true) = """{"id":"$id","name":"$name","hostname":"$name","os":"linux","arch":"x86_64","version":"v0.1.10","online":$online,"draining":false,"agents":[],"logins":[]}"""

private const val TimerWatch = """{"id":"w1","kind":"timer","note":"Check the release run finished","due_at":"2026-10-23T09:00:00Z"}"""

private const val EnvironmentNode = """{"id":"n1","name":"atlas-box","hostname":"atlas-box","os":"linux","arch":"x86_64","version":"v0.14.0","online":true,"draining":false,"environment":{"available":true}}"""

private fun environmentJson(controller: String) =
    """{"type":"environment","conversation_id":"c1","state":"running","controller":"$controller","node_id":"n1","node_name":"atlas-box","size":{"width":1280,"height":800},"started_at":"2026-10-28T10:00:00Z","browser":"Chromium 141"}"""

private object StabilityPlatform : Platform {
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

class HeaderStabilityTest {
    @get:Rule
    val scopes = TestScopes()

    @get:Rule
    val compose = createComposeRule()

    private val requests = CopyOnWriteArrayList<String>()
    private val watches = CopyOnWriteArrayList<String>()
    private var title by mutableStateOf(ShortTitle)

    private fun bounds(node: SemanticsNodeInteraction): DpRect {
        compose.waitForIdle()

        return node.getUnclippedBoundsInRoot().let { DpRect(it.left, it.top, it.right, it.bottom) }
    }

    private fun store(): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            requests += "${request.method.value} $path"

            when {
                path.endsWith("/conversations") -> respond("[$ConversationJson]", HttpStatusCode.OK, json)
                path.endsWith("/conversations/c1") -> respond(ConversationJson, HttpStatusCode.OK, json)
                path.endsWith("/conversations/c1/watches") -> respond(watches.joinToString(",", "[", "]"), HttpStatusCode.OK, json)
                path.endsWith("/nodes") -> respond("[${nodeJson("n", "willow")}]", HttpStatusCode.OK, json)
                path.endsWith("/conversations/c1/terminal") -> respond("""{"terminal_id":"t1"}""", HttpStatusCode.OK, json)
                path.endsWith("/terminal-layout") -> respond("{}", HttpStatusCode.OK, json)
                path.endsWith("/events") || path.endsWith("/queue") || path.endsWith("/terminals") || path.endsWith("/projects") || path.endsWith("/groups") -> respond("[]", HttpStatusCode.OK, json)
                else -> respond("{}", HttpStatusCode.OK, json)
            }
        }

        return Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
    }

    private fun showConversation(touch: Boolean = false, header: HeaderSlots? = null): Store {
        val store = store()

        runBlocking { store.refresh(); store.open("c1") }
        compose.setContent {
            MyceliumTheme(true) {
                val state by store.state.collectAsState()
                val titled = state.copy(conversations = state.conversations.mapValues { (id, it) -> if (id == "c1") it.copy(title = title) else it })

                CompositionLocalProvider(LocalTouch provides touch) {
                    Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent)) {
                        ConversationScreen(store, titled, "c1", onArchived = {}, panels = false, header = header)
                    }
                }
            }
        }
        compose.waitUntil(5_000) { requests.any { it.endsWith("/c1/watches") } }
        compose.waitUntil(5_000) { compose.onAllNodesWithText("willow").fetchSemanticsNodes().isNotEmpty() || touch }
        compose.waitForIdle()

        return store
    }

    private fun startWatching(store: Store) {

        watches += TimerWatch
        store.receive(StreamMessage.WatchesChanged("c1"))
        compose.waitUntil(5_000) { compose.onAllNodesWithContentDescription("Watching 1", substring = true).fetchSemanticsNodes().isNotEmpty() }
        compose.waitForIdle()
    }

    private val nodeButton get() = compose.onNodeWithContentDescription("Running on willow, open the node menu")

    @Test
    fun theConversationHeaderKeepsThePlaceControlsWhereTheyAreWhenTheTitleGrows() {
        showConversation()
        val before = bounds(nodeButton)

        title = LongTitle

        assertEquals(before, bounds(nodeButton))
    }

    @Test
    fun anAssistantHeaderKeepsThePlaceControlsBesideItsMenu() {
        showConversation(header = HeaderSlots({ Row(Modifier.weight(1f)) { Label("Release captain") } }, {}, {}))
        val node = bounds(nodeButton)
        val more = bounds(compose.onNodeWithContentDescription("More for $ShortTitle"))

        assertTrue(more.left - node.right < 24.dp, "the node button sits beside the menu, not mid-bar")
    }

    @Test
    fun renamingTheConversationLeavesThePlaceControlsWhereTheyAre() {
        showConversation()
        val before = bounds(nodeButton)

        compose.onNodeWithContentDescription("Rename conversation $ShortTitle").performClick()
        compose.onNodeWithText("Save").assertExists()

        assertEquals(before, bounds(nodeButton))
    }

    @Test
    fun aWatchThatArrivesLateLeavesTheNodeButtonWhereItIs() {
        val store = showConversation()
        title = LongTitle
        val before = bounds(nodeButton)

        startWatching(store)
        compose.onNodeWithContentDescription("Watching 1, show the list").assertExists()

        assertEquals(before, bounds(nodeButton))
    }

    @Test
    fun onATouchScreenAWatchThatArrivesLateLeavesTheHeaderButtonsWhereTheyAre() {
        val store = showConversation(touch = true)
        val node = compose.onNodeWithContentDescription("Running on willow")
        val terminal = compose.onNodeWithContentDescription("Show terminal")
        val nodeBefore = bounds(node)
        val terminalBefore = bounds(terminal)

        startWatching(store)
        compose.onNodeWithContentDescription("Watching 1").assertExists()

        assertEquals(nodeBefore, bounds(node))
        assertEquals(terminalBefore, bounds(terminal))
    }

    @Test
    fun theWatchingCountKeepsItsWidthWhenItGainsADigit() {
        var count by mutableStateOf(9)
        compose.setContent {
            MyceliumTheme(true) {
                WatchingButton(List(count) { Watch("w$it", "timer", note = "Wake up $it") }, { null }, {}, {})
            }
        }
        val before = bounds(compose.onNodeWithContentDescription("Watching 9, show the list"))

        count = 10

        val after = bounds(compose.onNodeWithContentDescription("Watching 10, show the list"))
        assertEquals(before, after)
    }

    @Test
    fun aTerminalTabKeepsTheTabsAfterItInPlaceWhenTheAgentStartsTyping() {
        var typing by mutableStateOf(false)
        compose.setContent {
            MyceliumTheme(true) {
                MainTabStrip(
                    listOf(MainTab("t1", "zsh", "Close zsh", badge = MyIcon.Keyboard.takeIf { typing }, badgeLabel = "Agent is typing in this terminal"), MainTab("t2", "logs", "Close logs")),
                    "t1",
                    {},
                    {},
                    "Terminals",
                    badges = true,
                )
            }
        }
        val before = bounds(compose.onNodeWithText("logs"))

        typing = true
        compose.onNodeWithContentDescription("Agent is typing in this terminal").assertExists()

        assertEquals(before, bounds(compose.onNodeWithText("logs")))
    }

    @Test
    fun aLongTabTitleIsCutShortSoTheTabsAfterItStayInReach() {
        compose.setContent {
            MyceliumTheme(true) {
                MainTabStrip(listOf(MainTab("t1", LongTitle, "Close"), MainTab("t2", "logs", "Close logs")), "t1", {}, {}, "Terminals", badges = true)
            }
        }

        val tab = bounds(compose.onNodeWithText(LongTitle))
        assertTrue(tab.right - tab.left <= 240.dp, "the tab is ${tab.right - tab.left} wide")
    }

    @Test
    fun aLongProjectNameLeavesNewConversationAndTheMenuWhereTheyAre() {
        var name by mutableStateOf("backups")
        val store = store()
        compose.setContent {
            MyceliumTheme(true) {
                val project = Project("p1", "n", name, "/work/backups", repository = "acme-org/backups", createdAt = "2026-10-22T10:00:00Z")
                ProjectPage(store, AppState(projects = mapOf("p1" to project)), "p1", onBack = {}, onNewConversation = {})
            }
        }
        val button = compose.onNodeWithText("New conversation")
        val before = bounds(button)
        val menuBefore = bounds(compose.onNodeWithContentDescription("More for backups"))

        name = LongTitle

        assertEquals(before, bounds(button))
        assertEquals(menuBefore, bounds(compose.onNodeWithContentDescription("More for $LongTitle")))
    }

    @Test
    fun aLongNodeNameLeavesTheNodeMenuWhereItIs() {
        var name by mutableStateOf("willow")
        val store = store()
        compose.setContent {
            MyceliumTheme(true) {
                val node = MyceliumJson.decodeFromString(NodeSummary.serializer(), nodeJson("n", name, online = false))
                NodePage(store, AppState(nodes = mapOf("n" to node)), "n", StabilityPlatform, onBack = {}, onOpenConversation = {})
            }
        }
        val before = bounds(compose.onNodeWithContentDescription("More for willow"))

        name = LongTitle

        assertEquals(before, bounds(compose.onNodeWithContentDescription("More for $LongTitle")))
    }

    @Test
    fun takingOverTheEnvironmentKeepsTheControlButtonsSize() {
        var controller by mutableStateOf("agent")
        val store = store()
        val conversation = MyceliumJson.decodeFromString(Conversation.serializer(), ConversationJson)
        val node = MyceliumJson.decodeFromString(NodeSummary.serializer(), EnvironmentNode)
        compose.setContent {
            MyceliumTheme(true) {
                val environment = (parseStreamMessage(environmentJson(controller)) as StreamMessage.EnvironmentChanged).environment
                val state = AppState(conversations = mapOf("c1" to conversation), nodes = mapOf("n1" to node), environments = mapOf("c1" to environment))

                CompositionLocalProvider(LocalPlatform provides StabilityPlatform) {
                    EnvironmentPanel(store, state, conversation, false, {}, {}, {}, {}, {})
                }
            }
        }
        val before = bounds(compose.onNodeWithText("Take over"))

        controller = "person"

        assertEquals(before, bounds(compose.onNodeWithText("Hand back")))
    }

    @Test
    fun selectingTerminalOutputKeepsTheToggleButtonsSize() {
        val store = store()
        val conversation = MyceliumJson.decodeFromString(Conversation.serializer(), ConversationJson)
        compose.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalAnnotate provides AnnotateActions({}, { _, _ -> })) {
                    TerminalPanel(store, AppState(), conversation, Modifier.width(440.dp).fillMaxHeight())
                }
            }
        }
        compose.waitUntil(5_000) { compose.onAllNodesWithText("Select output").fetchSemanticsNodes().isNotEmpty() }
        val before = bounds(compose.onNodeWithText("Select output"))

        compose.onNodeWithText("Select output").performClick()

        assertEquals(before, bounds(compose.onNodeWithText("Back to terminal")))
    }
}
