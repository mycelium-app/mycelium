package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PixelMap
import androidx.compose.ui.graphics.isSpecified
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.runDesktopComposeUiTest
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.height
import io.ktor.http.HttpStatusCode
import kotlinx.coroutines.runBlocking
import mycelium.Connection
import mycelium.DeviceInfo
import mycelium.Platform
import mycelium.api.Event
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.api.MyceliumJson
import mycelium.api.QueuedPrompt
import mycelium.api.StreamMessage
import mycelium.state.PickedFile
import mycelium.state.Store
import mycelium.ui.Accent
import mycelium.ui.Appearance
import mycelium.ui.LocalAppearance
import mycelium.ui.LocalClock
import mycelium.ui.LocalReducedMotion
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import mycelium.ui.Tokens
import org.junit.After
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import kotlin.time.Clock
import kotlin.time.Instant

private const val SlopGroup = """{"id":"g-slop","name":"Slop","created_at":"2026-10-01T10:00:00Z"}"""
private const val InfraGroup = """{"id":"g-infra","name":"Infrastructure","created_at":"2026-10-02T10:00:00Z"}"""
private const val PersonalGroup = """{"id":"g-home","name":"Personal","created_at":"2026-10-03T10:00:00Z"}"""

private fun agent(id: String, name: String, group: String?, kind: String = "agent", status: String = "working", doing: String? = null, assistant: String? = null, connection: String? = null) =
    """{"id":"$id","kind":"$kind","name":"$name",${group?.let { "\"group_id\":\"$it\"," }.orEmpty()}"conversation_id":"c-$id","status":"$status"${doing?.let { ",\"doing\":\"$it\"" }.orEmpty()}${assistant?.let { ",\"assistant_id\":\"$it\"" }.orEmpty()}${connection.orEmpty()}}"""

internal val SwarmJson = """{
  "agents":[
    ${agent("ov", "Overseer", null, kind = "overseer", assistant = "ov")},
    ${agent("scout", "Patch scout", "g-slop", doing = "Preparing a patch for #212 on harbour", assistant = "scout")},
    ${agent("harbour", "Harbour owner", "g-slop", status = "sleeping")},
    ${agent("ledger", "Ledger owner", "g-slop")},
    ${agent("rollout", "Rollout agent", "g-infra")},
    ${agent("dns", "DNS agent", "g-infra", status = "idle")},
    ${agent("wellness", "Wellness", "g-home", status = "sleeping")},
    ${agent("manager", "Manager", "g-slop")},
    ${agent("kestrel", "Kestrel owner", "g-slop")},
    ${agent("gardener", "Gardener", "g-slop", status = "sleeping")},
    ${agent("flake", "Flake hunter", "g-slop")},
    ${agent("backup", "Backup checker", "g-infra", status = "sleeping")},
    ${agent("infra", "Infrastructure", "g-infra")},
    ${agent("archivist", "Archivist", "g-home", status = "idle")},
    ${agent("certs", "Certificate watcher", "g-infra", status = "sleeping")},
    ${agent("travel", "Travel planner", "g-home", status = "idle")},
    ${agent("reader", "Paper reader", "g-research")},
    ${agent("bench", "Benchmark runner", "g-research")},
    ${agent("courier", "Slop to Infrastructure messenger", null, kind = "messenger", status = "sleeping", connection = ",\"connection\":{\"a_group\":\"g-slop\",\"b_group\":\"g-infra\"}")}
  ],
  "subagents":[{"id":"sub-1","parent_id":"scout","title":"Run the specs","status":"working"},{"id":"sub-2","parent_id":"scout","title":"Read the logs","status":"working"}],
  "edges":[{"a":"scout","b":"harbour","messages":14},{"a":"harbour","b":"ledger","messages":3},{"a":"ov","b":"scout","messages":6},{"a":"courier","b":"harbour","messages":4},{"a":"courier","b":"rollout","messages":4},{"a":"rollout","b":"dns","messages":9},{"a":"ov","b":"wellness","messages":1},{"a":"manager","b":"scout","messages":8},{"a":"manager","b":"kestrel","messages":11},{"a":"manager","b":"harbour","messages":7},{"a":"gardener","b":"manager","messages":2},{"a":"flake","b":"ledger","messages":5},{"a":"ov","b":"manager","messages":9},{"a":"ov","b":"infra","messages":6},{"a":"infra","b":"rollout","messages":12},{"a":"infra","b":"backup","messages":3},{"a":"infra","b":"dns","messages":4},{"a":"courier","b":"infra","messages":5},{"a":"wellness","b":"archivist","messages":3},{"a":"ov","b":"reader","messages":2},{"a":"reader","b":"bench","messages":6}],
  "groups":[{"id":"g-slop","name":"Slop"},{"id":"g-infra","name":"Infrastructure"},{"id":"g-home","name":"Personal"},{"id":"g-research","name":"Research"}],
  "messages_today":128,
  "overseer_id":"ov",
  "cap":{"daily_tokens":5000000,"used_today":1200000}
}"""

internal val SwarmAgentNames = listOf("Overseer", "Patch scout", "Harbour owner", "Ledger owner", "Rollout agent", "DNS agent", "Wellness", "Manager", "Kestrel owner", "Gardener", "Flake hunter", "Backup checker", "Infrastructure", "Archivist", "Certificate watcher", "Travel planner", "Paper reader", "Benchmark runner", "Slop to Infrastructure messenger")

private fun post(id: String, author: String, group: String?, groupName: String?, text: String, at: String, assistant: String? = null) =
    """{"id":"$id","author_kind":"agent","author_name":"$author",${assistant?.let { "\"assistant_id\":\"$it\"," }.orEmpty()}${group?.let { "\"group_id\":\"$it\",\"group_name\":\"$groupName\"," }.orEmpty()}"text":"$text","created_at":"$at"}"""

private val PostsJson = listOf(
    post("p3", "Harbour owner", "g-slop", "Slop", "Upload retry fix is live.", "2026-12-24T20:57:00Z"),
    post("p2", "Overseer", null, null, "Started Flake hunter for ledger: CI failed 6 times this week.", "2026-12-24T20:30:00Z", assistant = "ov"),
    post("p1", "Rollout agent", "g-infra", "Infrastructure", "harbour 0.4.2 rolled out. readyz 200.", "2026-12-24T20:12:00Z"),
).joinToString(prefix = "[", postfix = "]")

private val OverseerAssistant = """{"id":"ov","name":"Overseer","state":"idle","session_count":1,"conversation_id":"c-ov","duty":{"state":"sleeping","paused":false,"sleep_until":"${java.time.LocalDate.now(java.time.ZoneOffset.UTC)}T10:58:00Z"},"created_at":"2026-10-22T10:00:00Z"}"""

private const val OverseerDuty = """{"text":"Keep the swarm running","state":"sleeping","sleep_until":"2026-12-24T22:58:00Z","wake_every_seconds":7200,"five_hour_limit":50.0,"weekly_limit":70.0,"daily_token_cap":3000000}"""

private const val PlainReply = "Started Flake hunter for ledger. 12 agents running, 4 sleeping."

private const val MarkdownReply = """## **Done**: 12 agents running\n\nStarted **Flake hunter** for `ledger`.\n\n- *Harbour owner* is sleeping\n- Manager is working\n\n| Agent | State |\n| --- | --- |\n| Gardener | Sleeping |"""

private val LongReply = "## Done" + (1..40).joinToString("") { "\\n\\nLine $it is **ready**" }

private fun overseerEvents(reply: String) = """[{"conversation_id":"c-ov","seq":1,"kind":"user_message","payload":{"text":"How busy is the **swarm**?"},"created_at":"2026-12-24T20:29:00Z"},{"conversation_id":"c-ov","seq":2,"kind":"acp_update","payload":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"$reply"}}},"created_at":"2026-12-24T20:30:00Z"},{"conversation_id":"c-ov","seq":3,"kind":"turn_end","payload":{"stop_reason":"end_turn"},"created_at":"2026-12-24T20:30:00Z"}]"""

private const val OverseerChat = """{"id":"c-ov","owner":"u","node_id":"n1","agent":"claude","cwd":"","title":"Overseer","status":"review","assistant_id":"ov","created_at":"2026-12-24T10:00:00Z","updated_at":"2026-12-24T20:30:00Z"}"""

private val PastedSha = "a".repeat(64)

private val ProposedInstructions = (1..200).joinToString("\\n") { "Step $it: read the next change." }

internal fun proposedAssistant(conversation: String) = """[{"id":"ch1","conversation_id":"$conversation","kind":"create","name":"Reviewer","description":"Reads merge requests.","instructions":"$ProposedInstructions","state":"proposed","created_at":"2026-12-24T20:31:00Z"}]"""

internal fun swarmStore(scopes: TestScopes, planes: MutableList<FakeControlPlane>, requests: MutableList<Pair<String, String>>, refusePost: () -> Boolean = { false }, refuseStop: () -> Boolean = { false }, usage: () -> String = { "{}" }, refuseSettings: () -> Boolean = { false }, reply: String = PlainReply, refusePrompt: () -> Boolean = { false }, changes: String = "[]", refuseDecision: () -> Boolean = { false }, swarm: () -> String = { SwarmJson }, posts: () -> String = { PostsJson }, history: () -> String? = { null }, answer: (method: String, path: String, body: String) -> Pair<HttpStatusCode, String>? = { _, _, _ -> null }): Store {
    var proposed = changes
    var settings = """{"daily_token_cap":5000000,"five_hour_limit":50.0,"weekly_limit":70.0,"enabled_groups":["g-slop"],"group_budgets":[]}"""

    val plane = FakeControlPlane { method, path, body ->
        requests += "$method $path" to body

        answer(method, path, body) ?: when {
            path.endsWith("/experiments") -> HttpStatusCode.OK to EnabledExperiments
            path.contains("/assistant-changes/") -> if (refuseDecision()) {
                HttpStatusCode.InternalServerError to """{"error":"internal","message":"The control plane had a problem."}"""
            } else {
                proposed = proposed.replace("\"proposed\"", if (path.endsWith("/approve")) "\"approved\"" else "\"declined\"")
                HttpStatusCode.OK to proposed.removeSurrounding("[", "]")
            }
            path.endsWith("/assistant-changes") -> HttpStatusCode.OK to proposed
            path.endsWith("/attachments") && method == "POST" -> HttpStatusCode.Created to """{"sha256":"$PastedSha","name":"pasted-image.png","media_type":"image/png","size":64}"""
            path.endsWith("/swarm/posts") && method == "POST" -> if (refusePost()) HttpStatusCode.InternalServerError to """{"error":"internal"}""" else HttpStatusCode.Created to post("p9", "You", null, null, Regex("\"text\":\"([^\"]*)\"").find(body)!!.groupValues[1], "2026-12-24T21:05:00Z").replace("\"agent\"", "\"person\"")
            path.endsWith("/swarm/posts") -> HttpStatusCode.OK to if (path.contains("before")) "[]" else posts()
            path.endsWith("/stop") -> if (refuseStop()) HttpStatusCode.InternalServerError to """{"error":"internal"}""" else HttpStatusCode.NoContent to ""
            path.endsWith("/swarm/history") -> history()?.let { HttpStatusCode.OK to it } ?: (HttpStatusCode.InternalServerError to """{"error":"internal"}""")
            path.endsWith("/swarm/usage") -> HttpStatusCode.OK to usage()
            path.endsWith("/settings/swarm") && method == "PUT" -> if (refuseSettings()) HttpStatusCode.InternalServerError to """{"error":"internal"}""" else HttpStatusCode.OK to body.also { settings = it }
            path.endsWith("/settings/swarm") -> HttpStatusCode.OK to settings
            path.endsWith("/swarm") -> HttpStatusCode.OK to swarm()
            path.endsWith("/assistants") -> HttpStatusCode.OK to "[$OverseerAssistant]"
            path.endsWith("/groups") -> HttpStatusCode.OK to "[$SlopGroup,$InfraGroup,$PersonalGroup]"
            path.endsWith("/conversations/c-ov/events") -> HttpStatusCode.OK to overseerEvents(reply)
            path.endsWith("/conversations/c-ov") -> HttpStatusCode.OK to OverseerChat
            path.endsWith("/conversations/c-ov/prompt") -> if (refusePrompt()) HttpStatusCode.Conflict to """{"error":"conversation_moving","message":"The conversation is moving."}""" else HttpStatusCode.OK to "{}"
            path.endsWith("/assistants/ov/prompt") -> HttpStatusCode.OK to OverseerChat
            path.endsWith("/assistants/ov/duty") -> HttpStatusCode.OK to OverseerDuty
            path.endsWith("/events") || path.endsWith("/queue") || path.endsWith("/nodes") || path.endsWith("/conversations") || path.endsWith("/projects") -> HttpStatusCode.OK to "[]"
            path.substringAfterLast("/") in ListEndpoints -> HttpStatusCode.OK to "[]"
            path.endsWith("/goal") || path.endsWith("/walkthrough") -> HttpStatusCode.OK to "null"
            else -> HttpStatusCode.OK to "{}"
        }
    }
    val store = Store(MyceliumApi(plane.baseUrl, "token"), scopes.create())

    planes += plane
    runBlocking { store.refresh() }
    store.start()

    return store
}

internal val SwarmClock = object : Clock {
    override fun now() = Instant.parse("2026-12-24T20:31:00Z")
}

private const val QuietEdge = """{"a":"scout","b":"harbour","messages":14}"""

private const val MessagedEdge = """{"a":"scout","b":"harbour","messages":15,"today":9,"latest":[{"id":"m1","from":"harbour","at":"2026-12-24T20:30:40Z"}]}"""

private val LinkedEdge = Color(0xFFB8C8EA)

private const val MessengerName = "Slop to Infrastructure messenger"

private const val MessengerUsage = """{"rows":[{"agent_id":"courier","conversation_id":"c-courier","name":"Courier","kind":"messenger","runner":{"agent":"claude","label":"Claude"},"tokens_per_minute":2000}]}"""

private const val QuietMessengerEdge = """{"a":"courier","b":"harbour","messages":4}"""

private const val MessagedMessengerEdge = """{"a":"courier","b":"harbour","messages":4,"today":1,"latest":[{"id":"m2","from":"harbour","at":"2026-12-24T20:31:00Z"}]}"""

private const val ScoutUsage = """{"rows":[{"agent_id":"scout","conversation_id":"c-scout","name":"Patch scout","kind":"agent","runner":{"agent":"claude","label":"Claude"},"tokens_per_minute":1240}]}"""

internal class SwarmPlatform(private val clipboard: List<PickedFile> = emptyList()) : Platform {
    private val preferences = java.util.concurrent.ConcurrentHashMap<String, String>()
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
    override fun clipboardFiles(): List<PickedFile> = clipboard
    override fun loadPreference(key: String): String? = preferences[key]
    override fun savePreference(key: String, value: String) {
        preferences[key] = value
    }
}

@OptIn(ExperimentalTestApi::class)
class SwarmTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()
    private val requests = java.util.concurrent.CopyOnWriteArrayList<Pair<String, String>>()
    private var refusePost = false
    private var refuseStop = false
    private var refusePrompt = false
    private var refuseDecision = false
    private var swarmJson = SwarmJson
    private var usageJson = "{}"
    private var postsJson = PostsJson

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun swarm(width: Int = 1280, reply: String = PlainReply, changes: String = "[]", clipboard: List<PickedFile> = emptyList(), dark: Boolean = true, reducedMotion: Boolean = false, then: ComposeUiTest.(Store) -> Unit) = runDesktopComposeUiTest(width = width, height = 900) {
        val store = swarmStore(scopes, planes, requests, { refusePost }, { refuseStop }, reply = reply, refusePrompt = { refusePrompt }, changes = changes, refuseDecision = { refuseDecision }, usage = { usageJson }, swarm = { swarmJson }, posts = { postsJson })
        val platform = SwarmPlatform(clipboard)

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600), LocalClock provides SwarmClock, LocalReducedMotion provides reducedMotion, LocalAppearance provides Appearance(dark, Accent.Neutral, emptyList(), {})) {
                MyceliumTheme(dark) { Shell(store, platform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Swarm) }
            }
        }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Patch scout").fetchSemanticsNodes().isNotEmpty() }
        then(store)
    }

    @Test
    fun selectingAnAgentShowsWhatItIsDoingAndEmptySpaceClearsIt() = swarm {
        onNodeWithContentDescription("Patch scout").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Preparing a patch for #212 on harbour").fetchSemanticsNodes().isNotEmpty() }
        onNodeWithContentDescription("Open Patch scout").assertExists()
        onNodeWithContentDescription("Stop Patch scout").assertExists()

        onNodeWithContentDescription("Swarm graph").performTouchInput { click(Offset(8f, height - 8f)) }

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Selected agent").fetchSemanticsNodes().isEmpty() }
    }

    private fun ComposeUiTest.assertShown(text: String) = waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }

    @Test
    fun theSelectedCardShowsTheTokenRateTheLastMessageAndTheBusiestLink() {
        swarmJson = SwarmJson.replace(QuietEdge, MessagedEdge)
        usageJson = ScoutUsage

        swarm {
            onNodeWithContentDescription("Patch scout").performClick()

            assertShown("Writing, 1,240 tokens a minute")
            assertShown("Last message 20 s ago, from Harbour owner")
            assertShown("Busiest link: Harbour owner, 9 today")
        }
    }

    private fun ComposeUiTest.messageArrives(store: Store, quiet: String = QuietEdge, messaged: String = MessagedEdge) {
        swarmJson = SwarmJson.replace(quiet, messaged)
        store.receive(StreamMessage.SwarmChanged)
        waitUntil(timeoutMillis = 5_000) { store.state.value.swarm!!.edges.any { it.latest.isNotEmpty() } }
    }

    @Test
    fun aMessageMovesNoAgentAndTheGraphComesToRestAfterItsDot() = swarm { store ->
        waitForIdle()
        val before = SwarmAgentNames.map { label(it) }
        val quiet = graphPixels()

        mainClock.autoAdvance = false
        messageArrives(store)
        waitUntil(timeoutMillis = 5_000) {
            mainClock.advanceTimeByFrame()
            !quiet.contentEquals(graphPixels())
        }
        mainClock.autoAdvance = true
        waitForIdle()
        val rested = mainClock.currentTime
        waitForIdle()

        assertEquals(before, SwarmAgentNames.map { label(it) })
        assertTrue(mainClock.currentTime - rested <= 16, "an idle graph kept drawing for ${mainClock.currentTime - rested} ms")
    }

    private fun ComposeUiTest.graphPixels() = onNodeWithContentDescription("Swarm graph").captureToImage().toPixelMap().buffer.copyOf()

    @Test
    fun withReducedMotionAMessageLightsItsEdgeAndNothingTravels() = swarm(reducedMotion = true) { store ->
        waitForIdle()
        val quiet = graphPixels()

        mainClock.autoAdvance = false
        messageArrives(store)
        mainClock.advanceTimeByFrame()
        val lit = graphPixels()
        mainClock.advanceTimeBy(400)

        assertTrue(!quiet.contentEquals(lit), "the message did not light its edge")
        assertTrue(lit.contentEquals(graphPixels()), "something moved while the edge was lit")
    }

    private fun ComposeUiTest.pixelsOfALitMessengerEdge(store: Store): Map<Pair<Int, Int>, Color> {
        waitForIdle()
        val quiet = onNodeWithContentDescription("Swarm graph").captureToImage().toPixelMap()

        messageArrives(store, QuietMessengerEdge, MessagedMessengerEdge)
        waitForIdle()
        val lit = onNodeWithContentDescription("Swarm graph").captureToImage().toPixelMap()

        return (0 until lit.width).flatMap { x -> (0 until lit.height).map { y -> x to y } }.filter { (x, y) -> quiet[x, y] != lit[x, y] }.associateWith { (x, y) -> lit[x, y] }
    }

    private fun strokes(pixels: Set<Pair<Int, Int>>): Int {
        val left = pixels.toMutableSet()
        var count = 0

        while (left.isNotEmpty()) {
            val reached = ArrayDeque(listOf(left.first().also { left.remove(it) }))
            count++

            while (reached.isNotEmpty()) {
                val (x, y) = reached.removeFirst()

                for (next in (-1..1).flatMap { dx -> (-1..1).map { dy -> x + dx to y + dy } }) {
                    if (left.remove(next)) {
                        reached.add(next)
                    }
                }
            }
        }

        return count
    }

    @Test
    fun aMessengersEdgeIsDashedInTheTextColourInLight() = swarm(dark = false, reducedMotion = true) { store ->
        val edge = pixelsOfALitMessengerEdge(store)

        assertTrue(edge.values.any { it.red < 0.35f }, "the edge does not stand out from the background")
        assertTrue(strokes(edge.keys) > 5, "the edge is not dashed: ${strokes(edge.keys)} strokes")
    }

    @Test
    fun aMessengersEdgeIsASolidWhiteLineInDark() = swarm(reducedMotion = true) { store ->
        val edge = pixelsOfALitMessengerEdge(store)

        assertTrue(edge.values.any { it.red > 0.85f }, "the edge is not white")
        assertTrue(strokes(edge.keys) <= 5, "the edge is dashed: ${strokes(edge.keys)} strokes")
    }

    private fun ComposeUiTest.graphShot(): PixelMap {
        waitForIdle()

        return onNodeWithContentDescription("Swarm graph").captureToImage().toPixelMap()
    }

    private fun ComposeUiTest.nodeColour(name: String): Color {
        val graph = onNodeWithContentDescription("Swarm graph").fetchSemanticsNode().boundsInRoot
        val node = label(name).translate(-graph.topLeft)

        return graphShot()[node.center.x.toInt(), node.top.toInt() + 6]
    }

    private fun PixelMap.count(colour: Color): Int = (0 until width).sumOf { x -> (0 until height).count { y -> this[x, y] == colour } }

    private fun ComposeUiTest.assertManagersLinksStandOut(linkedBefore: Color, unlinkedBefore: Color) {
        assertTrue(graphShot().count(LinkedEdge) > 100, "the links are not highlighted")
        assertEquals(linkedBefore, nodeColour("Kestrel owner"), "a linked agent is dimmed")
        assertTrue(nodeColour("Rollout agent").green < unlinkedBefore.green / 2, "an unlinked agent is not dimmed")
    }

    @Test
    fun hoveringAnAgentHighlightsItsLinksAndLeavingBringsEverythingBack() = swarm(reducedMotion = true) {
        val linked = nodeColour("Kestrel owner")
        val unlinked = nodeColour("Rollout agent")
        assertEquals(0, graphShot().count(LinkedEdge))

        onNodeWithContentDescription("Manager").performMouseInput { moveTo(center) }
        assertManagersLinksStandOut(linked, unlinked)
        saveShot("222-swarm-hover-1280")

        onNodeWithContentDescription("Swarm graph").performMouseInput { moveTo(Offset(8f, height - 8f)) }
        assertEquals(0, graphShot().count(LinkedEdge))
        assertEquals(unlinked, nodeColour("Rollout agent"))
    }

    @Test
    fun aPressedAgentIsNotHighlightedOnceThePointerHasLeft() = swarm(reducedMotion = true) {
        onNodeWithContentDescription("Manager").performMouseInput { click() }
        onNodeWithContentDescription("Swarm graph").performMouseInput { moveTo(Offset(8f, height - 8f)) }
        assertEquals(0, graphShot().count(LinkedEdge), "a mouse click left the highlight on")

        onNodeWithContentDescription("Kestrel owner").performTouchInput { click() }
        assertEquals(0, graphShot().count(LinkedEdge), "a touch left the highlight on")
    }

    @Test
    fun focusingAnAgentFromTheKeyboardHighlightsItsLinksUntilTheFocusLeaves() = swarm(reducedMotion = true) {
        val linked = nodeColour("Kestrel owner")
        val unlinked = nodeColour("Rollout agent")

        onAllNodes(isRoot()).onFirst().performKeyInput { pressKey(Key.Tab) }
        onNodeWithContentDescription("Manager").requestFocus()
        assertManagersLinksStandOut(linked, unlinked)
        saveShot("222-swarm-focus-1280")

        onNodeWithContentDescription("Message").requestFocus()
        assertEquals(0, graphShot().count(LinkedEdge))
        assertEquals(unlinked, nodeColour("Rollout agent"))
    }

    @Test
    fun focusingAnAgentHighlightsItsLinksAtPhoneWidth() = swarm(width = 360, reducedMotion = true) {
        val linked = nodeColour("Kestrel owner")
        val unlinked = nodeColour("Rollout agent")

        onAllNodes(isRoot()).onFirst().performKeyInput { pressKey(Key.Tab) }
        onNodeWithContentDescription("Manager").requestFocus()
        assertManagersLinksStandOut(linked, unlinked)
        saveShot("222-swarm-focus-360")
    }

    private fun ComposeUiTest.hasAMarkBeside(name: SemanticsMatcher, expected: Color): Boolean {
        val text = onNode(name, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val pixels = onAllNodes(isRoot()).onFirst().captureToImage().toPixelMap()

        return (text.left.toInt() - 24 until text.left.toInt()).any { x -> (text.top.toInt()..text.bottom.toInt() + 12).any { y -> pixels[x, y] == expected } }
    }

    private fun ComposeUiTest.assertTheMessengersMarksAre(expected: Color) {
        waitForIdle()
        onNodeWithContentDescription(MessengerName).performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Selected agent").fetchSemanticsNodes().isNotEmpty() }
        waitForIdle()

        val graph = onNodeWithContentDescription("Swarm graph")
        val node = label(MessengerName).translate(-graph.fetchSemanticsNode().boundsInRoot.topLeft)
        assertEquals(expected, graph.captureToImage().toPixelMap()[node.center.x.toInt(), node.top.toInt() + 6], "the diamond on the graph")
        assertTrue(hasAMarkBeside(hasText(MessengerName) and hasAnyAncestor(hasContentDescription("Selected agent")), expected), "the mark on the card is not $expected")
        assertTrue(hasAMarkBeside(hasText("Messenger") and hasAnyAncestor(hasContentDescription("Legend")), expected), "the diamond in the legend is not $expected")
    }

    @Test
    fun aMessengersMarksUseTheTextColourInLight() = swarm(dark = false) { assertTheMessengersMarksAre(Tokens.Light.text) }

    @Test
    fun aMessengersMarksAreWhiteInDark() = swarm { assertTheMessengersMarksAre(Color(0xFFF2F2F2)) }

    private fun messengersPostHasAMark(dark: Boolean, expected: Color) {
        postsJson = "[${post("p4", "Courier", null, null, "Passed the release note on.", "2026-12-24T20:58:00Z", assistant = "courier")}]"

        swarm(dark = dark) {
            assertShown("Passed the release note on.")
            assertTrue(hasAMarkBeside(hasText("Courier"), expected), "the dot by the post is not $expected")
        }
    }

    @Test
    fun aBoardPostShowsItsMarkdownFormattedRatherThanAsRawSymbols() {
        postsJson = "[${post("p5", "Harbour owner", "g-slop", "Slop", "Tagged **v1.2**\\n\\n- First item\\n- Second item", "2026-12-24T20:59:00Z")}]"

        swarm {
            assertShown("Tagged v1.2")
            assertShown("First item")
            assertShown("Second item")
            assertTrue(onAllNodesWithText("**", substring = true).fetchSemanticsNodes().isEmpty(), "the post shows raw Markdown")
        }
    }

    @Test
    fun aMessengersPostHasATextColouredDotInLight() =messengersPostHasAMark(dark = false, Tokens.Light.text)

    @Test
    fun aMessengersPostHasAWhiteDotInDark() = messengersPostHasAMark(dark = true, Color(0xFFF2F2F2))

    private fun messengersUsageHasAMark(dark: Boolean, expected: Color) {
        usageJson = MessengerUsage

        swarm(dark = dark) {
            onNodeWithText("Usage").performClick()
            assertShown("Courier")
            assertTrue(hasAMarkBeside(hasText("Courier"), expected), "the dot in the usage table is not $expected")
        }
    }

    @Test
    fun aMessengersUsageHasATextColouredDotInLight() = messengersUsageHasAMark(dark = false, Tokens.Light.text)

    @Test
    fun aMessengersUsageHasAWhiteDotInDark() = messengersUsageHasAMark(dark = true, Color(0xFFF2F2F2))

    private fun messengersTokenRingIs(dark: Boolean, expected: (Color) -> Boolean) {
        usageJson = MessengerUsage

        swarm(dark = dark) { store ->
            waitUntil(timeoutMillis = 5_000) { store.state.value.swarmUsage != null }
            waitForIdle()

            val graph = onNodeWithContentDescription("Swarm graph")
            val node = label(MessengerName).translate(-graph.fetchSemanticsNode().boundsInRoot.topLeft)
            val pixels = graph.captureToImage().toPixelMap()
            val above = (node.top.toInt() - 12..node.top.toInt() - 3).map { pixels[node.center.x.toInt(), it] }
            assertTrue(above.any(expected), "the ring above the diamond is $above")
        }
    }

    @Test
    fun aMessengersTokenRingIsDarkInLight() = messengersTokenRingIs(dark = false) { it.red < 0.5f }

    @Test
    fun aMessengersTokenRingIsWhiteInDark() = messengersTokenRingIs(dark = true) { it.red > 0.85f }

    @Test
    fun theOverseerIsANodeThatShowsWhenItWakesAndOpensItsPage() = swarm {
        onNodeWithContentDescription("Overseer").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Next 22:58 UTC").fetchSemanticsNodes().isNotEmpty() }

        onNodeWithContentDescription("Open Overseer").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Swarm graph").fetchSemanticsNodes().isEmpty() }
    }

    private fun ComposeUiTest.label(name: String) = onNodeWithContentDescription(name, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot

    private fun ComposeUiTest.pull(name: String, by: Offset) {
        onNodeWithContentDescription(name).performTouchInput {
            down(center)
            moveBy(by / 4f)
            moveBy(by * 0.75f)
        }
        waitForIdle()
    }

    @Test
    fun aNodeFollowsThePointerAndGoesBackToTheMiddleOnRelease() = swarm {
        val graph = onNodeWithContentDescription("Swarm graph").fetchSemanticsNode().boundsInRoot
        val before = label("Patch scout").center

        pull("Patch scout", Offset(graph.right - 90f - before.x, graph.bottom - 40f - before.y))
        assertEquals(graph.right - 90f, label("Patch scout").center.x, 2f)
        assertEquals(graph.bottom - 40f, label("Patch scout").center.y, 2f)

        onNodeWithContentDescription("Patch scout").performTouchInput { up() }
        waitForIdle()
        assertTrue(!label("Patch scout").overlapsOutside(graph.deflate(31f)), "${label("Patch scout")} in $graph")
    }

    @Test
    fun theGraphOpensFillingItsAreaWithEveryAgentClearOfTheEdges() = swarm {
        waitForIdle()
        val graph = onNodeWithContentDescription("Swarm graph").fetchSemanticsNode().boundsInRoot
        val agents = SwarmAgentNames.map { label(it) }
        val bounds = Rect(agents.minOf { it.left }, agents.minOf { it.top }, agents.maxOf { it.right }, agents.maxOf { it.bottom })

        assertTrue(bounds.width >= graph.width * 0.8f || bounds.height >= graph.height * 0.8f, "$bounds in $graph")
        assertTrue(!bounds.overlapsOutside(graph.deflate(31f)), "$bounds in $graph")
    }

    private fun ComposeUiTest.emptySpot(): Offset {
        val graph = onNodeWithContentDescription("Swarm graph").fetchSemanticsNode().boundsInRoot
        val agents = SwarmAgentNames.map { label(it) }
        val corners = listOf(graph.bottomRight + Offset(-8f, -8f), graph.bottomLeft + Offset(8f, -8f), graph.topRight + Offset(-8f, 8f), graph.topLeft + Offset(8f, 8f))

        return corners.first { corner -> agents.none { it.inflate(4f).contains(corner) } } - graph.topLeft
    }

    private fun ComposeUiTest.panOnto(name: String, target: Offset) {
        val node = onNodeWithContentDescription(name, useUnmergedTree = true).fetchSemanticsNode()
        val by = target - node.positionInRoot - Offset(node.size.width / 2f, node.size.height / 2f)

        val empty = emptySpot()

        onNodeWithContentDescription("Swarm graph").performTouchInput {
            down(empty)
            moveBy(by)
            up()
        }
        waitForIdle()

        val moved = onNodeWithContentDescription(name, useUnmergedTree = true).fetchSemanticsNode()
        val graph = onNodeWithContentDescription("Swarm graph").fetchSemanticsNode().boundsInRoot

        assertTrue((moved.positionInRoot + Offset(moved.size.width / 2f, moved.size.height / 2f) - target).getDistance() < 2f, "$name moved to ${moved.positionInRoot}, not $target")
        assertTrue(moved.boundsInRoot.isEmpty || !moved.boundsInRoot.overlapsOutside(graph), "$name shows at ${moved.boundsInRoot}, outside $graph")
    }

    private fun Rect.overlapsOutside(area: Rect) = left < area.left || top < area.top || right > area.right || bottom > area.bottom

    private fun ComposeUiTest.clickAt(at: Offset) {
        onAllNodes(isRoot()).onFirst().performTouchInput { click(at) }
        waitForIdle()
        assertTrue(onAllNodesWithContentDescription("Selected agent").fetchSemanticsNodes().isEmpty(), "the click at $at reached the graph")
    }

    private fun ComposeUiTest.middleOf(description: String) = onNodeWithContentDescription(description).fetchSemanticsNode().boundsInRoot.center

    @Test
    fun aNodePannedPastEachEdgeStaysInTheGraphAndClicksThereReachTheInterface() = swarm {
        val rail = Offset(24f, 400f)
        val post = onNodeWithText("Post").fetchSemanticsNode().boundsInRoot.center

        panOnto("Patch scout", rail)
        panOnto("Patch scout", Offset(1300f, 400f))
        panOnto("Patch scout", post)
        clickAt(post)
        onNodeWithContentDescription("Post to the swarm board").assertExists()

        val message = middleOf("Message")
        panOnto("Patch scout", message)
        clickAt(message)
        onNodeWithContentDescription("Message").assertIsFocused()

        val newAgent = middleOf("New agent")
        panOnto("Patch scout", newAgent)
        clickAt(newAgent)
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Duty").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun theDockGrowsWhileTalkingToTheOverseerAndTheGraphShrinksToFit() = swarm {
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Started Flake hunter for ledger. 12 agents running, 4 sleeping.", substring = true).fetchSemanticsNodes().isNotEmpty() }
        val graphBefore = onNodeWithContentDescription("Swarm graph").getBoundsInRoot().height
        val dockBefore = onNodeWithContentDescription("Overseer conversation").getBoundsInRoot().height

        onNodeWithContentDescription("Message").performTextInput("Stop the idle agents")
        onNodeWithContentDescription("Send").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Collapse").fetchSemanticsNodes().isNotEmpty() }

        val graphAfter = onNodeWithContentDescription("Swarm graph").getBoundsInRoot()
        val dockAfter = onNodeWithContentDescription("Overseer conversation").getBoundsInRoot()

        assertTrue(dockAfter.height > dockBefore, "the dock grew from $dockBefore to ${dockAfter.height}")
        assertTrue(graphAfter.height < graphBefore, "the graph shrank from $graphBefore to ${graphAfter.height}")
        assertTrue(graphAfter.bottom <= dockAfter.top, "the dock covers the graph: ${graphAfter.bottom} > ${dockAfter.top}")
        assertTrue(requests.any { it.first == "POST /api/v1/conversations/c-ov/prompt" && it.second.contains("Stop the idle agents") }, "the overseer was sent the message")

        onNodeWithContentDescription("Collapse").performClick()
        waitUntil(timeoutMillis = 5_000) { onNodeWithContentDescription("Swarm graph").getBoundsInRoot().height == graphBefore }
    }

    @Test
    fun theDockShowsMessagesAsFormattedTextWithoutTheMarks() = swarm(reply = MarkdownReply) {
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("UTC: Done: 12 agents running", substring = true).fetchSemanticsNodes().isNotEmpty() }
        assertTrue(onAllNodesWithText("**", substring = true).fetchSemanticsNodes().isEmpty(), "the collapsed line shows raw marks")

        onNodeWithText("UTC: Done: 12 agents running", substring = true).performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Started Flake hunter for ledger.").fetchSemanticsNodes().isNotEmpty() }

        onNodeWithText("Done: 12 agents running").assert(androidx.compose.ui.test.SemanticsMatcher.keyIsDefined(androidx.compose.ui.semantics.SemanticsProperties.Heading))
        onNodeWithText("Harbour owner is sleeping").assertExists()
        onNodeWithText("Manager is working").assertExists()

        for (mark in listOf("**", "##", "- Manager", "| ---", "`ledger`")) {
            assertTrue(onAllNodesWithText(mark, substring = true).fetchSemanticsNodes().isEmpty(), "the dock shows \"$mark\"")
        }
    }

    @Test
    fun aLongReplyShowsInFullInsideItsOwnBubble() = swarm(reply = LongReply) {
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("UTC: Done", substring = true).fetchSemanticsNodes().isNotEmpty() }
        onNodeWithText("UTC: Done", substring = true).performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Line 40 is ready").fetchSemanticsNodes().isNotEmpty() }

        val reply = onNode(hasTestTag("message-bubble") and hasAnyDescendant(hasText("Line 40 is ready")), useUnmergedTree = true)

        reply.assert(hasAnyDescendant(hasText("Done")) and hasAnyDescendant(hasText("Line 1 is ready")) and !hasAnyDescendant(hasText("How busy is the swarm?")))
        onNodeWithText("Line 40 is ready").performScrollTo().assertIsDisplayed()
        reply.assert(hasAnyDescendant(hasText("Overseer · 20:30 UTC")))
    }

    private fun Store.append(seq: Long, kind: String, payload: String) = receive(StreamMessage.EventAppended(Event("c-ov", seq, kind, MyceliumJson.parseToJsonElement(payload))))

    private fun ComposeUiTest.sendToTheOverseer(text: String) {
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(PlainReply, substring = true).fetchSemanticsNodes().isNotEmpty() }
        onNodeWithContentDescription("Message").performTextInput(text)
        onNode(hasContentDescription("Send") or hasContentDescription("Queue message")).performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun aMessageSentWhileTheOverseerWorksShowsOnceWhileSendingQueuedAndDelivered() = swarm { store ->
        waitUntil(timeoutMillis = 5_000) { store.state.value.events["c-ov"].orEmpty().size == 3 }
        store.append(4, "user_message", """{"text":"Check the queue"}""")

        sendToTheOverseer("Stop the idle agents")
        onNodeWithText("Stop the idle agents").assertExists()
        onNodeWithText("Sending").assertExists()

        store.receive(StreamMessage.QueueChanged("c-ov", listOf(QueuedPrompt("q1", "c-ov", 0, "Stop the idle agents", "2026-12-24T20:32:00Z"))))
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Send queued message 1 now").fetchSemanticsNodes().isNotEmpty() }
        onNodeWithText("Stop the idle agents").assertExists()
        assertTrue(onAllNodesWithText("Sending").fetchSemanticsNodes().isEmpty(), "a queued message still says it is sending")

        store.append(5, "turn_end", """{"stop_reason":"end_turn"}""")
        store.append(6, "user_message", """{"text":"Stop the idle agents","prompt_id":"q1"}""")
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Send queued message 1 now").fetchSemanticsNodes().isEmpty() }
        onNodeWithText("Stop the idle agents").assertExists()

        store.receive(StreamMessage.QueueChanged("c-ov", emptyList()))
        waitForIdle()
        onNodeWithText("Stop the idle agents").assertExists()
    }

    @Test
    fun aQueuedMessageCanBeRemovedFromTheDock() = swarm { store ->
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(PlainReply, substring = true).fetchSemanticsNodes().isNotEmpty() }
        onNodeWithText(PlainReply, substring = true).performClick()
        waitForIdle()
        store.receive(StreamMessage.QueueChanged("c-ov", listOf(QueuedPrompt("q1", "c-ov", 0, "Stop the idle agents", "2026-12-24T20:32:00Z"))))
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Stop the idle agents").fetchSemanticsNodes().isNotEmpty() }

        onNodeWithContentDescription("Actions for queued message 1").performClick()
        onNodeWithText("Remove").performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Stop the idle agents").fetchSemanticsNodes().isEmpty() }
    }

    @Test
    fun aRefusedMessageStaysInTheDockAndCanBeSentAgain() = swarm {
        refusePrompt = true
        sendToTheOverseer("Stop the idle agents")
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Not sent.", substring = true).fetchSemanticsNodes().isNotEmpty() }
        onNodeWithText("Stop the idle agents").assertExists()

        refusePrompt = false
        onNodeWithText("Retry").performClick()
        waitUntil(timeoutMillis = 5_000) { requests.count { it.first == "POST /api/v1/conversations/c-ov/prompt" } == 2 }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Not sent.", substring = true).fetchSemanticsNodes().isEmpty() }
    }

    @Test
    fun theOpenDockGrowsWithItsMessagesUpToItsLimitWithThePersonOnTheRight() = swarm { store ->
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(PlainReply, substring = true).fetchSemanticsNodes().isNotEmpty() }
        onNodeWithText(PlainReply, substring = true).performClick()
        waitForIdle()

        fun bubble(text: String) = onNode(hasTestTag("message-bubble") and hasAnyDescendant(hasText(text)), useUnmergedTree = true).fetchSemanticsNode().boundsInRoot

        val thread = onNodeWithContentDescription("Overseer messages").fetchSemanticsNode().boundsInRoot
        val asked = bubble("How busy is the swarm?")
        val replied = bubble(PlainReply)

        assertEquals(thread.right, asked.right, 1f)
        assertEquals(thread.left, replied.left, 1f)
        assertTrue(asked.width < thread.width / 2, "a short message fills the row: $asked in $thread")
        assertTrue(thread.height < 260f, "a short thread takes ${thread.height}")

        store.receive(StreamMessage.EventAppended(Event("c-ov", 4, "acp_update", MyceliumJson.parseToJsonElement("""{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"$LongReply"}}}"""))))
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Line 40 is ready").fetchSemanticsNodes().isNotEmpty() }
        waitForIdle()

        assertEquals(260f, onNodeWithContentDescription("Overseer messages").fetchSemanticsNode().boundsInRoot.height, 1f)
        onNodeWithText("Line 40 is ready").assertIsDisplayed()
    }

    @Test
    fun theOpenDockFollowsAGrowingReplyUntilThePersonScrollsUp() = swarm { store ->
        fun stream(seq: Long, lines: IntRange) = store.receive(StreamMessage.EventAppended(Event("c-ov", seq, "acp_update", MyceliumJson.parseToJsonElement("""{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"${lines.joinToString("") { "Line $it\\n\\n" }}"}}}"""), "2026-12-24T20:31:00Z")))

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(PlainReply, substring = true).fetchSemanticsNodes().isNotEmpty() }
        store.receive(StreamMessage.EventAppended(Event("c-ov", 4, "user_message", MyceliumJson.parseToJsonElement("""{"text":"List them all"}"""))))
        stream(5, 1..30)
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("UTC: Line 1", substring = true).fetchSemanticsNodes().isNotEmpty() }
        onNodeWithText("UTC: Line 1", substring = true).performClick()
        waitForIdle()
        onNodeWithText("Line 30").assertIsDisplayed()

        stream(6, 31..60)
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Line 60").fetchSemanticsNodes().isNotEmpty() }
        waitForIdle()
        onNodeWithText("Line 60").assertIsDisplayed()

        onNodeWithContentDescription("Overseer messages").performTouchInput { swipeDown() }
        waitForIdle()
        onNodeWithText("Line 60").assertIsNotDisplayed()
        val before = onNodeWithText("Line 50").getUnclippedBoundsInRoot().top

        stream(7, 61..90)
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Line 90").fetchSemanticsNodes().isNotEmpty() }
        waitForIdle()
        onNodeWithText("Line 90").assertIsNotDisplayed()
        assertEquals(before.value, onNodeWithText("Line 50").getUnclippedBoundsInRoot().top.value, 1f)
    }

    private fun ComposeUiTest.pasteAnImage() = onNodeWithContentDescription("Message").performKeyInput {
        keyDown(Key.CtrlLeft)
        pressKey(Key.V)
        keyUp(Key.CtrlLeft)
    }

    private fun ComposeUiTest.pastedImages() = onAllNodesWithText("Image · pasted-image.png", substring = true).fetchSemanticsNodes().size

    @Test
    fun anImagePastedIntoTheDockCanBePreviewedRemovedAndSentToTheOverseer() = swarm(clipboard = listOf(PickedFile("pasted-image.png", "image/png", testPng()))) { store ->
        waitUntil(timeoutMillis = 5_000) { "c-ov" in store.state.value.conversations }
        onNodeWithContentDescription("Message").performClick()

        pasteAnImage()
        waitUntil(timeoutMillis = 5_000) { pastedImages() == 1 }
        onNodeWithContentDescription("Message").performMouseInput { moveTo(Offset(20f, centerY)) }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Image preview").fetchSemanticsNodes().isNotEmpty() }
        onNodeWithContentDescription("Message").performMouseInput { exit() }

        onNodeWithContentDescription("Message").performKeyInput { pressKey(Key.Backspace) }
        waitUntil(timeoutMillis = 5_000) { pastedImages() == 0 }

        pasteAnImage()
        waitUntil(timeoutMillis = 5_000) { pastedImages() == 1 }
        onNodeWithContentDescription("Send").performClick()
        waitUntil(timeoutMillis = 5_000) { requests.any { it.first == "POST /api/v1/conversations/c-ov/prompt" } }

        assertTrue(requests.single { it.first == "POST /api/v1/conversations/c-ov/prompt" }.second.contains(PastedSha), "the message carries no image")
        assertEquals(1, requests.count { it.first.startsWith("POST ") && it.first.endsWith("/attachments") }, "the removed image was uploaded too")
    }

    private fun ComposeUiTest.assertReplyStandsOn(expected: Color) {
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(PlainReply, substring = true).fetchSemanticsNodes().isNotEmpty() }
        onNodeWithText(PlainReply, substring = true).performClick()
        waitForIdle()

        val pixels = onNode(hasTestTag("message-bubble") and hasAnyDescendant(hasText(PlainReply)), useUnmergedTree = true).captureToImage().toPixelMap()

        assertEquals(expected, pixels[pixels.width / 2, 3])
    }

    @Test
    fun theOverseersReplyStandsOutFromTheDockInLight() = swarm(dark = false) { assertReplyStandsOn(Tokens.Light.bgChrome) }

    @Test
    fun theOverseersReplyStandsOutFromTheDockInDark() = swarm { assertReplyStandsOn(Tokens.Dark.bgRaised) }

    private fun ComposeUiTest.waitForTheProposal(shown: Boolean) = waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Proposed an assistant").fetchSemanticsNodes().isNotEmpty() == shown }

    @Test
    fun aProposedAssistantDeclinedInTheDockLeavesTheInboxToo() = swarm(changes = proposedAssistant("c-ov")) {
        waitForTheProposal(true)
        onNodeWithText("Approve").assertIsDisplayed()
        onNodeWithText("Decline").assertIsDisplayed()

        onNodeWithContentDescription("Inbox").performClick()
        waitForTheProposal(true)
        onNodeWithContentDescription("Swarm").performClick()
        waitForTheProposal(true)

        onNodeWithText("Decline").performClick()
        waitForTheProposal(false)
        onNodeWithContentDescription("Inbox").performClick()
        waitForIdle()

        assertTrue(onAllNodesWithText("Proposed an assistant").fetchSemanticsNodes().isEmpty(), "the declined assistant still waits in the Inbox")
        assertEquals(1, requests.count { it.first == "POST /api/v1/assistant-changes/ch1/decline" })
    }

    @Test
    fun aProposedAssistantDeclinedInTheInboxLeavesTheDockToo() = swarm(changes = proposedAssistant("c-ov")) {
        waitForTheProposal(true)
        onNodeWithContentDescription("Inbox").performClick()
        waitForTheProposal(true)

        onNodeWithText("Decline").performClick()
        waitForTheProposal(false)
        onNodeWithContentDescription("Swarm").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Patch scout").fetchSemanticsNodes().isNotEmpty() }

        assertTrue(onAllNodesWithText("Proposed an assistant").fetchSemanticsNodes().isEmpty(), "the declined assistant still waits in the dock")
    }

    @Test
    fun aDutyTheOverseerProposesIsApprovedFromTheInbox() = swarm(changes = """[{"id":"ch1","conversation_id":"c-ov","kind":"duty","agent_id":"harbour","name":"Harbour owner","description":"Wakes every 2 h, on a push to main","instructions":"Prepare a tested patch for every open issue.","state":"proposed","created_at":"2026-12-24T20:31:00Z"}]""") {
        onNodeWithContentDescription("Inbox").performClick()

        for (text in listOf("Proposed a duty for Harbour owner", "Prepare a tested patch for every open issue.", "Wakes every 2 h, on a push to main")) {
            waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }
        }

        onNodeWithText("Approve").performClick()

        waitUntil(timeoutMillis = 5_000) { requests.any { it.first == "POST /api/v1/assistant-changes/ch1/approve" } }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Proposed a duty for Harbour owner").fetchSemanticsNodes().isEmpty() }
    }

    @Test
    fun aRefusedDeclineBringsTheProposalBackWithTryAgain() = swarm(changes = proposedAssistant("c-ov")) {
        waitForTheProposal(true)
        refuseDecision = true
        onNodeWithText("Decline").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Not declined.", substring = true).fetchSemanticsNodes().isNotEmpty() }
        onNodeWithText("Proposed an assistant").assertExists()

        refuseDecision = false
        onNodeWithText("Try again").performClick()
        waitForTheProposal(false)
        assertEquals(2, requests.count { it.first == "POST /api/v1/assistant-changes/ch1/decline" })
    }

    @Test
    fun aPostShowsOnTheBoardAtOnceAndARefusedPostComesBackWithTryAgain() = swarm {
        refusePost = true
        onNodeWithText("Post").performClick()
        onNodeWithContentDescription("Post to the swarm board").performTextInput("Pause the gardener over the holidays")
        onNodeWithContentDescription("Post to the swarm board").performImeAction()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Not posted.", substring = true).fetchSemanticsNodes().isNotEmpty() }
        assertTrue(onAllNodesWithText("Pause the gardener over the holidays").fetchSemanticsNodes().isEmpty(), "the refused post stays off the board")

        refusePost = false
        onNodeWithText("Try again").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Pause the gardener over the holidays").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(2, requests.count { it.first == "POST /api/v1/swarm/posts" })
    }

    private fun ComposeUiTest.textColour(text: String): Color {
        val layouts = mutableListOf<TextLayoutResult>()

        onNodeWithText(text, useUnmergedTree = true).fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action?.invoke(layouts)

        val input = layouts.single().layoutInput
        val spanned = input.text.spanStyles.lastOrNull { it.start == 0 && it.item.color.isSpecified }?.item?.color

        return spanned ?: input.style.color
    }

    @Test
    fun anAgentsPostIsMutedOnTheBoardAndAPersonsPostIsNot() = swarm {
        onNodeWithText("Post").performClick()
        onNodeWithContentDescription("Post to the swarm board").performTextInput("Pause the gardener over the holidays")
        onNodeWithContentDescription("Post to the swarm board").performImeAction()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Pause the gardener over the holidays").fetchSemanticsNodes().isNotEmpty() }

        assertEquals(Tokens.Dark.textMuted, textColour("Started Flake hunter for ledger: CI failed 6 times this week."))
        assertEquals(Tokens.Dark.text, textColour("Pause the gardener over the holidays"))
    }

    @Test
    fun aRefusedStopBringsTheAgentBackWithTryAgain() = swarm {
        refuseStop = true
        onNodeWithContentDescription("Patch scout").performClick()
        onNodeWithContentDescription("Stop Patch scout").performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Not stopped.", substring = true).fetchSemanticsNodes().isNotEmpty() }
        onNodeWithContentDescription("Stop Patch scout").assertExists()
        assertTrue(requests.any { it.first == "POST /api/v1/swarm/agents/scout/stop" })
    }

    @Test
    fun theGroupPickerFiltersTheGraphAndTheBoard() = swarm {
        onNodeWithText("Upload retry fix is live.").assertExists()
        onNodeWithText("All groups").performClick()
        onAllNodesWithText("Infrastructure").onLast().performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Patch scout").fetchSemanticsNodes().isEmpty() }
        onNodeWithContentDescription("Rollout agent").assertExists()
        onNodeWithContentDescription("Slop to Infrastructure messenger").assertExists()
        assertTrue(onAllNodesWithText("Upload retry fix is live.").fetchSemanticsNodes().isEmpty(), "Slop posts leave the board")
        onNodeWithText("harbour 0.4.2 rolled out. readyz 200.").assertExists()
    }
}

@OptIn(ExperimentalTestApi::class)
class SwarmRenderTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun render(width: Int, name: String, reply: String = PlainReply, then: ComposeUiTest.() -> Unit = {}) = runDesktopComposeUiTest(width = width, height = if (width < 600) 800 else 900) {
        val store = swarmStore(scopes, planes, java.util.concurrent.CopyOnWriteArrayList(), reply = reply)
        val platform = SwarmPlatform()

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600)) {
                MyceliumTheme(true) { Shell(store, platform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Swarm) }
            }
        }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Patch scout").fetchSemanticsNodes().isNotEmpty() }
        waitUntil(timeoutMillis = 5_000) { store.state.value.connected }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("12 agents running", substring = true).fetchSemanticsNodes().isNotEmpty() }
        then()
        saveShot("206-swarm-$name-$width")
        if (name != "board") {
            noNodeLabelIsTruncatedIn(SwarmAgentNames)
        }
        if (name == "graph") {
            noNodeLabelIsCutByTheGraphEdgeIn(SwarmAgentNames)
        }
    }

    @Test
    fun theSwarmIsWholeAtDesktopWidth() = render(1280, "graph")

    @Test
    fun theSwarmGraphIsWholeAtPhoneWidth() = render(360, "graph")

    private fun clipped(width: Int) = render(width, "clipped") {
        val graph = onNodeWithTag("swarm-graph").fetchSemanticsNode().boundsInRoot

        waitForIdle()
        val by = graph.topLeft + Offset(14f, 6f) - onNodeWithContentDescription("Patch scout").fetchSemanticsNode().boundsInRoot.center

        onNodeWithContentDescription("Patch scout").performTouchInput {
            down(center)
            moveBy(by)
        }
    }

    @Test
    fun aNodeDraggedPastTheTopLeftCornerIsCutThereAtDesktopWidth() = clipped(1280)

    @Test
    fun aNodeDraggedPastTheTopLeftCornerIsCutThereAtPhoneWidth() = clipped(360)

    @Test
    fun withReducedMotionTheGraphIsStillFromTheFirstFrame() = runDesktopComposeUiTest(width = 1280, height = 900) {
        val store = swarmStore(scopes, planes, java.util.concurrent.CopyOnWriteArrayList())
        val platform = SwarmPlatform()

        setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(mycelium.ui.LocalReducedMotion provides true) { Shell(store, platform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Swarm) }
            }
        }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Patch scout").fetchSemanticsNodes().isNotEmpty() }
        mainClock.autoAdvance = false

        val first = SwarmAgentNames.associateWith { onNodeWithContentDescription(it, useUnmergedTree = true).fetchSemanticsNode().positionInRoot }
        mainClock.advanceTimeBy(2_000)

        assertEquals(first, SwarmAgentNames.associateWith { onNodeWithContentDescription(it, useUnmergedTree = true).fetchSemanticsNode().positionInRoot })
    }

    @Test
    fun theSwarmBoardIsWholeAtPhoneWidth() = render(360, "board") {
        onNodeWithText("Board").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Upload retry fix is live.").fetchSemanticsNodes().isNotEmpty() }
    }

    private fun dock(width: Int) = render(width, "dock", MarkdownReply) {
        onNodeWithText("UTC: Done: 12 agents running", substring = true).performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Started Flake hunter for ledger.").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun theOpenDockShowsFormattedMessagesAtDesktopWidth() = dock(1280)

    @Test
    fun theOpenDockShowsFormattedMessagesAtPhoneWidth() = dock(360)

    @Test
    fun aSelectedAgentIsWholeAtDesktopWidth() = render(1280, "selected") {
        onNodeWithContentDescription("Patch scout").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Open Patch scout").fetchSemanticsNodes().isNotEmpty() }
    }
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.noNodeLabelIsCutByTheGraphEdgeIn(names: List<String>) {
    val graph = onNodeWithTag("swarm-graph").fetchSemanticsNode().boundsInRoot

    for (name in names) {
        val node = onAllNodesWithContentDescription(name, useUnmergedTree = true).fetchSemanticsNodes().first()
        val label = node.children.flatMap { listOf(it) + it.children }.first { it.config.contains(androidx.compose.ui.semantics.SemanticsProperties.Text) }.boundsInRoot
        val inside = label.left >= graph.left && label.right <= graph.right && label.top >= graph.top && label.bottom <= graph.bottom
        val outside = !label.overlaps(graph)

        assertTrue(inside || outside, "the graph node \"$name\" is cut by the edge of the graph on first open: $label in $graph")
    }
}

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.noNodeLabelIsTruncatedIn(names: List<String>) {
    for (name in names) {
        val node = onAllNodesWithContentDescription(name, useUnmergedTree = true).fetchSemanticsNodes().first()
        val label = node.children.flatMap { listOf(it) + it.children }.firstOrNull { it.config.contains(androidx.compose.ui.semantics.SemanticsProperties.Text) } ?: error("the graph node \"$name\" has no label")
        val layouts = mutableListOf<androidx.compose.ui.text.TextLayoutResult>()

        label.config[androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult].action?.invoke(layouts)

        val layout = layouts.single()

        assertTrue(!layout.didOverflowHeight && (0 until layout.lineCount).none(layout::isLineEllipsized), "the graph label \"$name\" is cut off")
    }
}

@OptIn(ExperimentalTestApi::class)
class SwarmSettingsTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()
    private val requests = java.util.concurrent.CopyOnWriteArrayList<Pair<String, String>>()
    private var refuse = false

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun settings(width: Int = 1280, then: ComposeUiTest.() -> Unit) = runDesktopComposeUiTest(width = width, height = 800) {
        val store = swarmStore(scopes, planes, requests, refuseSettings = { refuse })

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600)) {
                MyceliumTheme(true) { mycelium.ui.SettingsScreen(store, Me("u", "sam@example.com", "Sam"), "https://mycelium.example.com", startOn = mycelium.ui.SettingsSection.Swarm, onSignOut = {}) }
            }
        }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Groups").fetchSemanticsNodes().isNotEmpty() }
        then()
    }

    @Test
    fun turningAGroupOnSavesItAtOnce() = settings {
        onNodeWithContentDescription("Infrastructure").assert(androidx.compose.ui.test.SemanticsMatcher.expectValue(androidx.compose.ui.semantics.SemanticsProperties.StateDescription, "Off"))
        onNodeWithContentDescription("Infrastructure").performClick()

        onNodeWithContentDescription("Infrastructure").assert(androidx.compose.ui.test.SemanticsMatcher.expectValue(androidx.compose.ui.semantics.SemanticsProperties.StateDescription, "On"))
        waitUntil(timeoutMillis = 5_000) { requests.any { it.first.startsWith("PUT") && it.first.endsWith("/settings/swarm") && it.second.contains("g-infra") } }
        onNodeWithContentDescription("Slop").assert(androidx.compose.ui.test.SemanticsMatcher.expectValue(androidx.compose.ui.semantics.SemanticsProperties.StateDescription, "On"))
    }

    @Test
    fun changingTheFiveHourLimitSavesItAndKeepsTheWeeklyOne() = settings {
        onNodeWithContentDescription("Five-hour limit", substring = true).performScrollTo().performClick()
        onNodeWithText("90%").performClick()

        waitUntil(timeoutMillis = 5_000) { requests.any { it.first.startsWith("PUT") && it.first.endsWith("/settings/swarm") && it.second.contains("\"five_hour_limit\":90") && it.second.contains("\"weekly_limit\":70") } }
        onNodeWithContentDescription("Five-hour limit: 90%").assertExists()
    }

    @Test
    fun aRefusedSaveTurnsTheGroupBackOff() = settings {
        refuse = true
        onNodeWithContentDescription("Infrastructure").performClick()

        waitUntil(timeoutMillis = 5_000) { requests.any { it.first.startsWith("PUT") && it.first.endsWith("/settings/swarm") } }
        waitUntil(timeoutMillis = 5_000) { runCatching { onNodeWithContentDescription("Infrastructure").assert(androidx.compose.ui.test.SemanticsMatcher.expectValue(androidx.compose.ui.semantics.SemanticsProperties.StateDescription, "Off")) }.isSuccess }
    }

    @Test
    fun theSectionIsWholeAtDesktopWidth() = settings(1280) { saveShot("swarm-settings-1280") }

    @Test
    fun theSectionIsWholeAtPhoneWidth() = settings(360) { saveShot("swarm-settings-360") }
}
