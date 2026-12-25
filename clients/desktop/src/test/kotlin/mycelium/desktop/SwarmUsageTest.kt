package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.runDesktopComposeUiTest
import mycelium.api.Me
import mycelium.api.parseStreamMessage
import mycelium.state.Store
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.After
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private fun row(id: String, name: String, group: String?, runner: String, state: String, fiveMinutes: Long, hour: Long, day: Long, turnSeconds: Long? = null, commits: Int? = 0, kind: String = "agent", flag: Pair<String, String>? = null) =
    """{"agent_id":"$id","conversation_id":"c-$id","name":"$name","kind":"$kind","group_id":${group?.let { "\"$it\"" }},"runner":{"agent":"claude","account":"a1","model":"m","label":"$runner"},"state":"$state","tokens_5m":$fiveMinutes,"tokens_1h":$hour,"tokens_24h":$day,"cost_24h":1.5,"turn_seconds":$turnSeconds,"commits_1h":$commits,"queued":0,"flags":[${flag?.let { "{\"kind\":\"${it.first}\",\"text\":\"${it.second}\"}" }.orEmpty()}]}"""

private fun usageJson(ledgerHour: Long = 640_000) = """{
  "budget":{"daily_tokens":40000000,"used_today":23400000,"groups":[]},
  "windows":[
    {"label":"Claude 1","agent":"claude","account":"a1","five_hour_percent":62,"weekly_percent":40},
    {"label":"Claude 2","agent":"claude","account":"a2","five_hour_percent":81,"weekly_percent":null},
    {"label":"Codex","agent":"codex","account":"a3","five_hour_percent":34,"weekly_percent":12}
  ],
  "rows":[
    ${row("wellness", "Wellness", "g-home", "Claude 1 · Sonnet 5.6", "waiting", 0, 8_000, 90_000)},
    ${row("flake", "Flake hunter", "g-slop", "Codex", "running", 58_000, 610_000, 2_400_000, 1_260, flag = "repeated_error" to "Same tool error 5 times")},
    ${row("scout", "Patch scout", "g-slop", "Claude 2 · Opus 5.6", "running", 96_000, 1_100_000, 9_800_000, 2_280, flag = "long_turn" to "No commit in 38 min")},
    ${row("ledger", "Ledger owner", "g-slop", "Claude 1 · Opus 5.6", "running", 72_000, ledgerHour, 1_900_000, 540, 4)},
    ${row("infra", "Infrastructure", "g-infra", "Claude 1 · Opus 5.6", "running", 12_000, 220_000, 1_600_000, 240, 1)},
    ${row("harbour", "Harbour owner", "g-slop", "Claude 1 · Opus 5.6", "waiting", 0, 180_000, 4_200_000, commits = 2, flag = "queued" to "2 messages waiting")},
    ${row("rollout", "Rollout agent", "g-infra", "Claude 2 · Sonnet 5.6", "sleeping", 0, 40_000, 310_000)},
    ${row("courier", "Slop to Infrastructure messenger", null, "Claude 2 · Haiku 5.5", "running", 3_000, 26_000, 210_000, 60, null, "messenger")},
    ${row("kestrel", "Kestrel owner", "g-slop", "Claude 2 · Opus 5.6", "sleeping", 0, 0, 2_900_000)}
  ]
}"""

private val ByHour = listOf("Patch scout", "Ledger owner", "Flake hunter", "Infrastructure", "Harbour owner", "Rollout agent", "Slop to Infrastructure messenger", "Wellness", "Kestrel owner")

private fun usageRow(name: String) = SemanticsMatcher("is the usage row of $name") { node ->
    node.config.getOrNull(SemanticsProperties.ContentDescription)?.any { it.startsWith("$name, ") } == true
} and hasClickAction()

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.shownOrder(): List<String> =
    ByHour.mapNotNull { name -> onAllNodes(usageRow(name)).fetchSemanticsNodes().firstOrNull()?.let { name to it.positionInRoot.y } }.sortedBy { it.second }.map { it.first }

@OptIn(ExperimentalTestApi::class)
private fun ComposeUiTest.showsUsage(store: Store, platform: SwarmPlatform, width: Int) {
    setContent {
        CompositionLocalProvider(LocalTouch provides (width < 600)) {
            MyceliumTheme(true) { Shell(store, platform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Swarm) }
        }
    }
    waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Patch scout").fetchSemanticsNodes().isNotEmpty() }
    onNodeWithText("Usage").performClick()
    waitUntil(timeoutMillis = 5_000) { onAllNodes(usageRow("Patch scout")).fetchSemanticsNodes().isNotEmpty() }
}

@OptIn(ExperimentalTestApi::class)
class SwarmUsageTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()

    @Volatile
    private var usage = usageJson()

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun usage(width: Int = 1280, platform: SwarmPlatform = SwarmPlatform(), then: ComposeUiTest.(Store) -> Unit) = runDesktopComposeUiTest(width = width, height = if (width < 600) 800 else 900) {
        val store = swarmStore(scopes, planes, java.util.concurrent.CopyOnWriteArrayList(), usage = { usage })

        showsUsage(store, platform, width)
        then(store)
    }

    @Test
    fun rowsStartWithTheMostTokensInTheLastHour() = usage {
        assertEquals(ByHour, shownOrder())
        onNode(hasContentDescription("Sort by 1 h") and hasStateDescription("Sorted descending")).assertExists()
    }

    @Test
    fun theSortOrderFollowsTheHeaderThatIsPressed() = usage {
        onNodeWithContentDescription("Sort by Agent").performClick()

        assertEquals(ByHour.sorted(), shownOrder())
        onNode(hasContentDescription("Sort by Agent") and hasStateDescription("Sorted ascending")).assertExists()

        onNodeWithContentDescription("Sort by Agent").performClick()

        assertEquals(ByHour.sorted().reversed(), shownOrder())
        onNode(hasContentDescription("Sort by Agent") and hasStateDescription("Sorted descending")).assertExists()
        assertEquals(0, onAllNodes(hasContentDescription("Sort by 1 h") and hasStateDescription("Sorted descending")).fetchSemanticsNodes().size)
    }

    @Test
    fun everyHeaderSortsAndAgentsWithNoTurnComeLastWhenTheLongestTurnIsFirst() = usage {
        for (title in listOf("Agent", "Runner", "State", "5 min", "1 h", "24 h", "Commits 1 h", "Attention", "Turn")) {
            onNodeWithContentDescription("Sort by $title").performClick()
            onNode(hasContentDescription("Sort by $title") and hasStateDescription("Sorted ascending")).assertExists()
        }

        onNodeWithContentDescription("Sort by Turn").performClick()

        assertEquals(listOf("Patch scout", "Flake hunter", "Ledger owner", "Infrastructure", "Slop to Infrastructure messenger"), shownOrder().take(5))
    }

    @Test
    fun theChosenSortIsKeptOnThisDevice() {
        val platform = SwarmPlatform()

        usage(platform = platform) { onNodeWithContentDescription("Sort by Agent").performClick() }
        usage(platform = platform) { assertEquals(ByHour.sorted(), shownOrder()) }
    }

    @Test
    fun aFlaggedRowShowsItsFlagText() = usage {
        onNode(usageRow("Patch scout") and hasText("No commit in 38 min")).assertExists()
        onNode(usageRow("Flake hunter") and hasText("Same tool error 5 times")).assertExists()
        onNode(usageRow("Harbour owner") and hasText("2 messages waiting")).assertExists()
    }

    @Test
    fun theMetersShowTheBudgetAndEveryAccountWindow() = usage {
        onNodeWithText("23.4M of 40M").assertExists()
        onNodeWithContentDescription("Swarm today, 23.4M of 40M").assertExists()
        onNodeWithContentDescription("Claude 1 · 5-hour, 62%").assertExists()
        onNodeWithContentDescription("Claude 2 · 5-hour, 81%").assertExists()
        onNodeWithContentDescription("Codex · 5-hour, 34%").assertExists()
    }

    @Test
    fun theGroupPickerFiltersTheRows() = usage {
        onNodeWithText("All groups").performClick()
        onAllNodesWithText("Infrastructure").onLast().performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodes(usageRow("Patch scout")).fetchSemanticsNodes().isEmpty() }
        assertEquals(listOf("Infrastructure", "Rollout agent", "Slop to Infrastructure messenger"), shownOrder())
    }

    @Test
    fun theSelectedAgentIsTheSameInUsageAndGraph() = usage {
        onNode(usageRow("Patch scout")).performClick()
        onNode(usageRow("Patch scout")).assertIsSelected()

        onNodeWithText("Graph").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Selected agent").fetchSemanticsNodes().isNotEmpty() }
        onNodeWithContentDescription("Stop Patch scout").assertExists()

        onNodeWithContentDescription("Ledger owner").performClick()
        onNodeWithText("Usage").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodes(usageRow("Ledger owner")).fetchSemanticsNodes().isNotEmpty() }
        onNode(usageRow("Ledger owner")).assertIsSelected()
    }

    @Test
    fun rowsKeepTheirPlaceWhileThePointerIsOverTheTable() = usage { store ->
        onNode(usageRow("Flake hunter")).performMouseInput { moveTo(center) }
        waitForIdle()

        usage = usageJson(ledgerHour = 3_000_000)
        runOnIdle { store.receive(parseStreamMessage("""{"type":"swarm_usage_changed"}""")!!) }
        waitUntil(timeoutMillis = 5_000) { onAllNodes(usageRow("Ledger owner") and hasText("3M")).fetchSemanticsNodes().isNotEmpty() }

        assertEquals(ByHour, shownOrder())

        onNodeWithText("Swarm today").performMouseInput { moveTo(center) }
        waitForIdle()

        assertEquals("Ledger owner", shownOrder().first())
    }

    @Test
    fun nothingIsWiderThanAPhone() = usage(width = 360) {
        val nodes = onAllNodes(hasAnyAncestor(hasTestTag("swarm-usage")), useUnmergedTree = true).fetchSemanticsNodes()

        assertTrue(nodes.isNotEmpty())

        for (node in nodes) {
            assertTrue(node.positionInRoot.x >= 0f && node.positionInRoot.x + node.size.width <= 360f, "${node.config} runs from ${node.positionInRoot.x} for ${node.size.width}")
            assertTrue(SemanticsProperties.HorizontalScrollAxisRange !in node.config, "${node.config} scrolls sideways")
        }

        onNode(usageRow("Patch scout") and hasText("1.1M in 1 h") and hasText("Running") and hasText("No commit in 38 min")).assertExists()
    }
}

@OptIn(ExperimentalTestApi::class)
class SwarmUsageRenderTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun render(width: Int, shortened: Set<String> = emptySet()) = runDesktopComposeUiTest(width = width, height = if (width < 600) 800 else 900) {
        val store = swarmStore(scopes, planes, java.util.concurrent.CopyOnWriteArrayList(), usage = { usageJson() })

        showsUsage(store, SwarmPlatform(), width)
        onNode(usageRow("Flake hunter")).performClick()
        waitUntil(timeoutMillis = 5_000) { store.state.value.connected }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("12 agents running", substring = true).fetchSemanticsNodes().isNotEmpty() }
        saveShot("swarm-usage-$width")
        textIsWhole(ByHour - shortened + listOf("Swarm today", "5-hour", "No commit in 38 min", "Same tool error 5 times", "Running", "Usage"))
    }

    @Test
    fun theUsageViewIsWholeAtTheBoardsWidth() = render(1440)

    @Test
    fun theUsageViewShortensOnlyTheLongestNameAtDesktopWidth() = render(1280, shortened = setOf("Slop to Infrastructure messenger", "Infrastructure"))

    @Test
    fun theUsageViewIsWholeAtPhoneWidth() = render(360, shortened = setOf("Flake hunter"))
}
