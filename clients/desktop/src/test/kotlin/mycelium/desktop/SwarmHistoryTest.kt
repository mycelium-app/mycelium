package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.http.HttpStatusCode
import mycelium.api.Me
import mycelium.state.Store
import mycelium.ui.LocalClock
import mycelium.ui.LocalReducedMotion
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.After
import org.junit.Rule
import java.time.Instant
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private val Agents = listOf("ov" to null, "scout" to "g-slop", "harbour" to "g-slop", "ledger" to "g-slop", "manager" to "g-slop", "rollout" to "g-infra", "dns" to "g-infra", "wellness" to "g-home")
private val Names = mapOf("ov" to "Overseer", "scout" to "Patch scout", "harbour" to "Harbour owner", "ledger" to "Ledger owner", "manager" to "Manager", "rollout" to "Rollout agent", "dns" to "DNS agent", "wellness" to "Wellness")

internal fun stamp(hour: Int, minute: Int = 0): String = Instant.parse("2026-12-24T00:00:00Z").plusSeconds(hour * 3600L + minute * 60).toString()

private fun turn(agent: String, start: Int, end: Int) = """{"agent_id":"$agent","started_at":"${stamp(0, start)}","ended_at":"${stamp(0, end)}","output_tokens":${(end - start) * 900}}"""

private fun post(id: String, at: String, text: String) = """{"id":"$id","author_kind":"agent","author_name":"Harbour owner","group_id":"g-slop","group_name":"Slop","text":"$text","created_at":"$at"}"""

internal val SwarmHistoryJson = """{
  "from":"${stamp(8)}","until":"${stamp(42)}",
  "agents":[${Agents.joinToString(",") { (id, group) -> """{"id":"$id","kind":"${if (id == "ov") "overseer" else "agent"}","name":"${Names[id]}",${group?.let { "\"group_id\":\"$it\"," }.orEmpty()}"conversation_id":"c-$id",${if (id == "ledger") "" else "\"assistant_id\":\"$id\","}"created_at":"2026-12-01T00:00:00Z"}""" }}],
  "groups":[{"id":"g-slop","name":"Slop"},{"id":"g-infra","name":"Infrastructure"},{"id":"g-home","name":"Personal"}],
  "events":[{"agent_id":"ledger","kind":"start","manager_id":"manager","at":"${stamp(20)}"},{"agent_id":"ledger","kind":"archive","at":"${stamp(36)}"}],
  "posts":[${post("h3", stamp(41), "Harbour 0.5 is live.")},${post("h2", stamp(30), "Harbour 0.4 is live.")},${post("h1", stamp(9), "Harbour 0.3 is live.")}],
  "messages":[{"id":"m1","from":"scout","to":"harbour","at":"${stamp(21)}"},{"id":"m2","from":"rollout","to":"dns","at":"${stamp(33)}"},{"id":"m3","from":"ov","to":"scout","at":"${stamp(39)}"}],
  "turns":[${(listOf(turn("scout", 480, 660)) + (0..9).flatMap { listOf(turn("scout", 1080 + it * 144, 1180 + it * 144), turn("manager", 1100 + it * 140, 1160 + it * 140), turn("rollout", 1110 + it * 141, 1220 + it * 141)) } + (0..4).map { turn("wellness", 1200 + it * 250, 1260 + it * 250) }).joinToString(",")}]
}"""

@OptIn(ExperimentalTestApi::class)
class SwarmHistoryTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()
    private val requests = java.util.concurrent.CopyOnWriteArrayList<Pair<String, String>>()
    private var historyJson: String? = SwarmHistoryJson

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun ComposeUiTest.waitForText(text: String) = waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }

    private fun history(width: Int = 1280, reducedMotion: Boolean = false, then: ComposeUiTest.(Store) -> Unit) = runDesktopComposeUiTest(width = width, height = if (width < 600) 800 else 900) {
        val store = swarmStore(scopes, planes, requests, history = { historyJson }, answer = { method, path, _ -> (HttpStatusCode.OK to FailedDuty).takeIf { method == "GET" && path.endsWith("/scout/duty") } })

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600), LocalClock provides SwarmClock, LocalReducedMotion provides reducedMotion) {
                MyceliumTheme(true) { Shell(store, SwarmPlatform(), Me("u", "••••••••••••", "Sam"), onSignOut = {}, initialRoute = Route.Swarm) }
            }
        }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Patch scout").fetchSemanticsNodes().isNotEmpty() }
        onNodeWithText("History").performClick()

        if (historyJson == SwarmHistoryJson) {
            waitForText("25 Dec, 18:00 UTC")
        }

        then(store)
    }

    private fun ComposeUiTest.time() = onNodeWithContentDescription("Time")

    private fun ComposeUiTest.assertTime(expected: String) = waitUntil("the time to be $expected, not ${time().fetchSemanticsNode().config[SemanticsProperties.StateDescription]}", 5_000) { onAllNodes(hasContentDescription("Time") and hasStateDescription(expected)).fetchSemanticsNodes().isNotEmpty() }

    private fun ComposeUiTest.assertAgent(name: String, shown: Boolean) = waitUntil("$name to be ${if (shown) "shown" else "gone"}", 5_000) { onAllNodesWithContentDescription(name).fetchSemanticsNodes().isNotEmpty() == shown }

    private fun ComposeUiTest.press(key: Key) = time().performKeyInput { pressKey(key) }

    @Test
    fun theHistoryTakesTheDocksPlaceAndBackToLiveBringsTheLiveGraphBack() = history {
        assertEquals(0, onAllNodesWithContentDescription("Overseer conversation").fetchSemanticsNodes().size)
        assertAgent("Flake hunter", false)

        onNodeWithText("Back to live").performClick()

        assertAgent("Flake hunter", true)
        assertAgent("Overseer conversation", true)
    }

    @Test
    fun theArrowKeysStepBetweenMomentsAndTheGraphAndTheBoardShowEachOne() = history {
        time().performTouchInput { click(centerRight - Offset(1f, 0f)) }
        time().assertIsFocused()
        assertAgent("Ledger owner", false)
        waitForText("Harbour 0.5 is live.")

        press(Key.DirectionLeft)
        assertTime("25 Dec 17:00 UTC")
        press(Key.DirectionLeft)
        assertTime("25 Dec 15:00 UTC")
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Harbour 0.5 is live.").fetchSemanticsNodes().isEmpty() }
        waitForText("Harbour 0.4 is live.")

        press(Key.DirectionLeft)
        press(Key.DirectionLeft)
        assertTime("25 Dec 09:00 UTC")
        assertAgent("Ledger owner", true)

        press(Key.MoveHome)
        assertTime("24 Dec 08:00 UTC")
        assertAgent("Ledger owner", false)
        press(Key.DirectionRight)
        assertTime("24 Dec 09:00 UTC")
        press(Key.MoveEnd)
        assertTime("25 Dec 18:00 UTC")
    }

    @Test
    fun clickingAndDraggingTheTrackMovesTheTime() = history {
        time().performTouchInput { click(centerLeft + Offset(1f, 0f)) }
        assertTime("24 Dec 08:02 UTC")

        time().performTouchInput {
            down(centerLeft + Offset(1f, 0f))
            moveTo(centerRight + Offset(40f, 0f))
            up()
        }
        assertTime("25 Dec 18:00 UTC")
    }

    @Test
    fun aScreenReaderCanSetTheTime() = history {
        time().performSemanticsAction(SemanticsActions.SetProgress) { it(0f) }

        assertTime("24 Dec 08:00 UTC")
    }

    @Test
    fun playingFromTheEndStartsOverAtTheChosenSpeedAndPauseHoldsTheTime() = history {
        onNodeWithText("600×").performClick()
        mainClock.autoAdvance = false
        onNodeWithContentDescription("Play").performClick()
        mainClock.advanceTimeBy(6_200)

        assertTrue(onNodeWithText("24 Dec, 09:", substring = true).fetchSemanticsNode().config[SemanticsProperties.Text].single().text.endsWith("UTC"))

        onNodeWithContentDescription("Pause").performClick()
        mainClock.autoAdvance = true
        waitForIdle()
        val held = time().fetchSemanticsNode().config[SemanticsProperties.StateDescription]
        mainClock.advanceTimeBy(5_000)
        assertEquals(held, time().fetchSemanticsNode().config[SemanticsProperties.StateDescription])
    }

    @Test
    fun playbackSkipsTheQuietStretchAndStopsAtTheEnd() = history {
        time().performSemanticsAction(SemanticsActions.SetProgress) { it(0.1f) }
        assertTime("24 Dec 11:24 UTC")
        onNodeWithText("600×").performClick()
        mainClock.autoAdvance = false
        onNodeWithContentDescription("Play").performClick()
        mainClock.advanceTimeBy(100)
        mainClock.advanceTimeBy(100)
        assertTime("24 Dec 18:01 UTC")

        mainClock.advanceTimeBy(150_000)
        mainClock.autoAdvance = true

        assertTime("25 Dec 18:00 UTC")
        onNodeWithContentDescription("Play").assertExists()
    }

    @Test
    fun withReducedMotionPlaybackJumpsFromMomentToMoment() = history(reducedMotion = true) {
        onNodeWithText("600×").performClick()
        mainClock.autoAdvance = false
        onNodeWithContentDescription("Play").performClick()
        mainClock.advanceTimeBy(5_000)
        assertTime("24 Dec 08:00 UTC")

        mainClock.advanceTimeBy(1_200)
        mainClock.advanceTimeBy(100)
        assertTime("24 Dec 09:00 UTC")
        mainClock.autoAdvance = true
    }

    @Test
    fun theLabelsToggleHidesTheNamesAndTheAgentsKeepTheirsForAScreenReader() = history {
        onNodeWithText("Labels").assert(hasStateDescription("On"))
        assertEquals(1, onAllNodesWithText("Rollout agent", useUnmergedTree = true).fetchSemanticsNodes().size)

        onNodeWithText("Labels").performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Rollout agent", useUnmergedTree = true).fetchSemanticsNodes().isEmpty() }
        onNodeWithText("Labels").assert(hasStateDescription("Off"))
        assertAgent("Rollout agent", true)
    }

    @Test
    fun aPastAgentCannotBeStopped() = history {
        time().performSemanticsAction(SemanticsActions.SetProgress) { it(0.05f) }
        onNodeWithContentDescription("Patch scout").performClick()

        onNodeWithContentDescription("Selected agent").assertExists()
        onNodeWithText("Writing, 900 tokens a minute").assertExists()
        onNodeWithContentDescription("Stop Patch scout").assertDoesNotExist()
    }

    @Test
    fun aPastAgentsSheetLeavesOutTheDutyItHoldsNow() = history { store ->
        time().performSemanticsAction(SemanticsActions.SetProgress) { it(0.05f) }
        onNodeWithContentDescription("Patch scout").performClick()
        waitUntil(timeoutMillis = 5_000) { store.state.value.duties["scout"] != null }

        onNodeWithText(PatchDuty).assertDoesNotExist()
        onNodeWithContentDescription("Edit duty").assertDoesNotExist()
        onNodeWithText("Pause").assertDoesNotExist()

        onNodeWithText("Back to live").performClick()
        waitForText(PatchDuty)
    }

    @Test
    fun postingFromThePastReturnsToTheLiveBoardWithThePost() = history {
        onNodeWithText("Post").performClick()
        onNodeWithContentDescription("Post to the swarm board").performTextInput("Hold releases")
        onNodeWithContentDescription("Post to the swarm board").performKeyInput { pressKey(Key.Enter) }

        waitForText("Hold releases")
        assertAgent("Overseer conversation", true)
    }

    @Test
    fun aHistoryThatCannotLoadOffersARetry() {
        historyJson = null
        history {
            waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Retry loading the history").fetchSemanticsNodes().isNotEmpty() }
            historyJson = SwarmHistoryJson

            onNodeWithContentDescription("Retry loading the history").performClick()

            waitForText("25 Dec, 18:00 UTC")
        }
    }

    private fun everyPastAgentIsClickableAt(width: Int) = history(width) {
        time().performSemanticsAction(SemanticsActions.SetProgress) { it(0.75f) }
        assertAgent("Ledger owner", true)

        selectEach(Names.values)
    }

    @Test
    fun everyPastAgentIsClickableBesideTheOpenSheetAtDesktopWidth() = everyPastAgentIsClickableAt(1280)

    @Test
    fun everyPastAgentIsClickableAboveTheOpenSheetAtPhoneWidth() = everyPastAgentIsClickableAt(360)

    private fun shot(width: Int) = history(width) {
        time().performSemanticsAction(SemanticsActions.SetProgress) { it(0.75f) }
        assertAgent("Ledger owner", true)
        saveShot("217-history-$width")

        for (control in listOf("1×", "600×", "Labels", "Back to live", "7 h quiet", "24 Dec", "18:00 UTC", "History")) {
            val node = onAllNodesWithText(control, useUnmergedTree = true).onFirst()
            node.assertIsDisplayed()
            val bounds = node.fetchSemanticsNode().boundsInRoot

            assertTrue(bounds.left >= 0 && bounds.right <= width && bounds.width > 0, "$control is at $bounds in $width px")
        }

        textIsWhole(listOf("600×", "Labels", "Back to live", "h quiet", "18:00 UTC", "History", "25 Dec, "))
        onNodeWithText("Labels").performClick()
        saveShot("217-history-unlabelled-$width")

        onNodeWithContentDescription("Patch scout").performClick()
        onNodeWithContentDescription("Selected agent").assertIsDisplayed()
        saveShot("217-history-selected-$width")
    }

    @Test
    fun theHistoryIsWholeAtDesktopWidth() = shot(1280)

    @Test
    fun theHistoryIsWholeAtPhoneWidth() = shot(360)
}
