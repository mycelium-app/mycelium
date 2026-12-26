package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertRangeInfoEquals
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.runDesktopComposeUiTest
import kotlinx.coroutines.runBlocking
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
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private const val HistoryLoading = "Loading the history"
private const val SwarmLoading = "Loading the swarm"
private const val StaleHistory = "Could not bring the history up to date. Check your connection, then try again."
private const val HalfPulse = 800L

@OptIn(ExperimentalTestApi::class)
class SwarmLoadingTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()
    private val requests = java.util.concurrent.CopyOnWriteArrayList<Pair<String, String>>()
    private var swarmHeld = CountDownLatch(0)
    private var historyHeld = CountDownLatch(0)
    private var overseerHeld = CountDownLatch(0)
    private var historyJson: String? = SwarmHistoryJson

    @After
    fun closePlanes() {
        swarmHeld.countDown()
        historyHeld.countDown()
        overseerHeld.countDown()
        planes.forEach(FakeControlPlane::close)
    }

    private fun swarm(width: Int = 1280, reducedMotion: Boolean = false, before: suspend (Store) -> Unit = {}, then: ComposeUiTest.() -> Unit) = runDesktopComposeUiTest(width = width, height = if (width < 600) 800 else 900) {
        val store = swarmStore(
            scopes,
            planes,
            requests,
            swarm = {
                swarmHeld.await(20, TimeUnit.SECONDS)
                SwarmJson
            },
            history = {
                historyHeld.await(20, TimeUnit.SECONDS)
                historyJson
            },
            answer = { _, path, _ ->
                if (path.contains("/conversations/c-ov")) {
                    overseerHeld.await(20, TimeUnit.SECONDS)
                }

                null
            },
        )

        runBlocking { before(store) }
        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600), LocalClock provides SwarmClock, LocalReducedMotion provides reducedMotion) {
                MyceliumTheme(true) { Shell(store, SwarmPlatform(), Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Swarm) }
            }
        }
        then()
    }

    private fun ComposeUiTest.waitFor(description: String, shown: Boolean = true) = waitUntil("$description to be ${if (shown) "shown" else "gone"}", 5_000) { onAllNodesWithContentDescription(description).fetchSemanticsNodes().isNotEmpty() == shown }

    private fun ComposeUiTest.waitForText(text: String) = waitUntil("the text $text", 5_000) { onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }

    private fun ComposeUiTest.openHistory() {
        waitFor("Patch scout")
        onNodeWithText("History").performClick()
    }

    private fun ComposeUiTest.pixels(description: String) = onNodeWithContentDescription(description).captureToImage().toPixelMap().buffer.copyOf()

    private fun ComposeUiTest.pixelsHalfAPulseApart(description: String): Pair<IntArray, IntArray> {
        mainClock.advanceTimeBy(100)
        val first = pixels(description)
        mainClock.advanceTimeBy(HalfPulse)

        return first to pixels(description)
    }

    @Test
    fun whileTheHistoryLoadsItsBarsAreHeldBelowTheLiveGraphAndThePanelKeepsItsHeight() = swarm {
        historyHeld = CountDownLatch(1)
        openHistory()

        waitFor(HistoryLoading)
        onNodeWithContentDescription(HistoryLoading).assertRangeInfoEquals(ProgressBarRangeInfo.Indeterminate)
        onNodeWithText("Now").assertIsDisplayed()
        onNodeWithContentDescription("Flake hunter").assertExists()
        onNodeWithContentDescription("Time").assertDoesNotExist()
        assertTrue(onAllNodesWithText("quiet", substring = true).fetchSemanticsNodes().isEmpty())
        val held = onNodeWithContentDescription("Swarm history").fetchSemanticsNode().boundsInRoot

        historyHeld.countDown()

        waitFor("Time")
        onNodeWithContentDescription(HistoryLoading).assertDoesNotExist()
        onNodeWithText("Now").assertDoesNotExist()
        assertEquals(held, onNodeWithContentDescription("Swarm history").fetchSemanticsNode().boundsInRoot)
    }

    @Test
    fun aHistoryOpenedAgainIsShownAtOnceAndBroughtUpToDate() = swarm {
        openHistory()
        waitForText("25 Dec, 18:00 UTC")
        onNodeWithText("Back to live").performClick()
        waitFor("Overseer conversation")
        historyHeld = CountDownLatch(1)
        historyJson = SwarmHistoryJson.replace("\"until\":\"${stamp(42)}\"", "\"until\":\"${stamp(43)}\"")

        onNodeWithText("History").performClick()

        onNodeWithContentDescription(HistoryLoading).assertDoesNotExist()
        onNodeWithText("25 Dec, 18:00 UTC").assertIsDisplayed()
        historyHeld.countDown()
        waitForText("25 Dec, 19:00 UTC")
    }

    @Test
    fun aMomentChosenWhileTheHistoryIsBroughtUpToDateIsKept() = swarm {
        openHistory()
        waitForText("25 Dec, 18:00 UTC")
        onNodeWithText("Back to live").performClick()
        waitFor("Overseer conversation")
        historyHeld = CountDownLatch(1)
        historyJson = SwarmHistoryJson.replace("\"until\":\"${stamp(42)}\"", "\"until\":\"${stamp(43)}\"")
        onNodeWithText("History").performClick()
        onNodeWithContentDescription("Time").performSemanticsAction(SemanticsActions.SetProgress) { it(0.5f) }
        waitForText("25 Dec, 01:00 UTC")

        historyHeld.countDown()

        waitForText("19:00 UTC")
        onNodeWithText("25 Dec, 01:00 UTC").assertIsDisplayed()
    }

    @Test
    fun aHistoryThatCannotBeBroughtUpToDateStaysWithTheErrorUntilTryAgainWorks() = swarm {
        openHistory()
        waitForText("25 Dec, 18:00 UTC")
        onNodeWithText("Back to live").performClick()
        waitFor("Overseer conversation")
        historyJson = null
        onNodeWithText("History").performClick()

        waitForText(StaleHistory)
        onNodeWithText("25 Dec, 18:00 UTC").assertIsDisplayed()
        onNodeWithContentDescription("Time").performSemanticsAction(SemanticsActions.SetProgress) { it(0.5f) }
        waitForText("25 Dec, 01:00 UTC")
        historyJson = SwarmHistoryJson.replace("\"until\":\"${stamp(42)}\"", "\"until\":\"${stamp(43)}\"")
        onNodeWithText("Try again").performClick()

        waitForText("19:00 UTC")
        onNodeWithText("25 Dec, 01:00 UTC").assertIsDisplayed()
        onNodeWithText(StaleHistory).assertDoesNotExist()
        onNodeWithText("Try again").assertDoesNotExist()
    }

    @Test
    fun playPressedWhileTheHistoryLoadsStartsOnceItArrives() = swarm {
        historyHeld = CountDownLatch(1)
        openHistory()
        waitFor(HistoryLoading)
        onNodeWithText("600×").performClick()

        onNodeWithContentDescription("Play").performClick()

        onNodeWithContentDescription("Pause").assertExists()
        mainClock.autoAdvance = false
        historyHeld.countDown()
        waitUntil("playback to pass 08:10", 5_000) {
            mainClock.advanceTimeByFrame()
            onAllNodesWithText("24 Dec, 08:10 UTC").fetchSemanticsNodes().isNotEmpty()
        }
    }

    @Test
    fun whileTheSwarmLoadsTheGraphsPlaceIsHeldWithoutNamesOrCounts() = swarm(before = { swarmHeld = CountDownLatch(1) }) {
        waitFor(SwarmLoading)

        onNodeWithContentDescription(SwarmLoading).assertRangeInfoEquals(ProgressBarRangeInfo.Indeterminate)
        assertTrue(onAllNodesWithText("agents", substring = true).fetchSemanticsNodes().isEmpty())
        onNodeWithContentDescription("Swarm graph").assertDoesNotExist()

        swarmHeld.countDown()

        waitFor("Patch scout")
        onNodeWithContentDescription(SwarmLoading).assertDoesNotExist()
        assertFalse(onAllNodesWithText("agents", substring = true).fetchSemanticsNodes().isEmpty())
    }

    private fun graphKeepsItsPlace(width: Int) = swarm(width, before = {
        swarmHeld = CountDownLatch(1)
        overseerHeld = CountDownLatch(1)
    }) {
        if (width < 600) {
            onNodeWithText("Graph").performClick()
        }

        waitFor(SwarmLoading)
        val held = onNodeWithContentDescription(SwarmLoading).fetchSemanticsNode().boundsInRoot

        swarmHeld.countDown()
        waitFor("Patch scout")
        assertEquals(held, onNodeWithTag("swarm-graph").fetchSemanticsNode().boundsInRoot, "while the dock loads")

        overseerHeld.countDown()
        waitUntil("the overseer's last reply", 5_000) { onAllNodesWithText("Started Flake hunter for ledger.", substring = true).fetchSemanticsNodes().isNotEmpty() }
        waitFor("Message")
        assertEquals(held, onNodeWithTag("swarm-graph").fetchSemanticsNode().boundsInRoot, "with the dock loaded")
    }

    @Test
    fun theGraphKeepsItsPlaceFromLoadingToLoadedAtDesktopWidth() = graphKeepsItsPlace(1280)

    @Test
    fun theGraphKeepsItsPlaceFromLoadingToLoadedAtPhoneWidth() = graphKeepsItsPlace(360)

    @Test
    fun aSwarmAlreadyInMemoryIsShownAtOnce() = swarm(before = { store ->
        store.refreshSwarm()
        swarmHeld = CountDownLatch(1)
    }) {
        onNodeWithContentDescription(SwarmLoading).assertDoesNotExist()
        onNodeWithContentDescription("Swarm graph").assertExists()
    }

    private fun historyPulse(reducedMotion: Boolean, check: (Pair<IntArray, IntArray>) -> Unit) = swarm(reducedMotion = reducedMotion) {
        historyHeld = CountDownLatch(1)
        waitFor("Patch scout")
        mainClock.autoAdvance = false
        onNodeWithText("History").performClick()

        check(pixelsHalfAPulseApart(HistoryLoading))
    }

    private fun swarmPulse(reducedMotion: Boolean, check: (Pair<IntArray, IntArray>) -> Unit) {
        swarmHeld = CountDownLatch(1)
        swarm(reducedMotion = reducedMotion) {
            waitFor(SwarmLoading)
            mainClock.autoAdvance = false
            onNodeWithText("Usage").performClick()
            mainClock.advanceTimeBy(100)
            onNodeWithText("Graph").performClick()

            check(pixelsHalfAPulseApart(SwarmLoading))
        }
    }

    @Test
    fun theHeldHistoryPulses() = historyPulse(reducedMotion = false) { (first, second) -> assertFalse(first.contentEquals(second)) }

    @Test
    fun theHeldHistoryIsStillUnderReducedMotion() = historyPulse(reducedMotion = true) { (first, second) -> assertContentEquals(first, second) }

    @Test
    fun theHeldGraphPulses() = swarmPulse(reducedMotion = false) { (first, second) -> assertFalse(first.contentEquals(second)) }

    @Test
    fun theHeldGraphIsStillUnderReducedMotion() = swarmPulse(reducedMotion = true) { (first, second) -> assertContentEquals(first, second) }

    private fun historyShot(width: Int) = swarm(width) {
        historyHeld = CountDownLatch(1)

        if (width < 600) {
            onNodeWithText("Graph").performClick()
        }

        openHistory()
        waitFor(HistoryLoading)
        saveShot("748-history-loading-$width")

        for (control in listOf("Now", "600×", "Labels", "Back to live")) {
            onNodeWithText(control).assertIsDisplayed()
        }

        textIsWhole(listOf("Now", "600×", "Labels", "Back to live"))
    }

    private fun swarmShot(width: Int) {
        swarmHeld = CountDownLatch(1)
        swarm(width) {
            if (width < 600) {
                onNodeWithText("Graph").performClick()
            }

            waitFor(SwarmLoading)
            saveShot("749-swarm-loading-$width")

            val held = onNodeWithContentDescription(SwarmLoading).fetchSemanticsNode().boundsInRoot
            assertTrue(held.left >= 0 && held.right <= width, "the graph's place is at $held in $width px")
        }
    }

    @Test
    fun theHeldHistoryIsWholeAtDesktopWidth() = historyShot(1280)

    @Test
    fun theHeldHistoryIsWholeAtPhoneWidth() = historyShot(360)

    @Test
    fun theHeldGraphIsWholeAtDesktopWidth() = swarmShot(1280)

    @Test
    fun theHeldGraphIsWholeAtPhoneWidth() = swarmShot(360)
}
