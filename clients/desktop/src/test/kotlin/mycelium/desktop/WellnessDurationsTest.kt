package mycelium.desktop

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import kotlinx.coroutines.runBlocking
import mycelium.state.Store
import mycelium.ui.MyceliumTheme
import mycelium.ui.WellnessScreen
import mycelium.ui.durationText
import org.junit.Rule

private val LongWeekJson = """{"days":[
{"day":"2026-10-20","viewing_minutes":546,"agent_minutes":881,"breaks":2},
{"day":"2026-10-21","viewing_minutes":58,"agent_minutes":120,"breaks":1},
{"day":"2026-10-22","viewing_minutes":0,"agent_minutes":0,"breaks":0},
{"day":"2026-10-23","viewing_minutes":1,"agent_minutes":61,"breaks":0},
{"day":"2026-10-24","viewing_minutes":30,"agent_minutes":45,"breaks":0},
{"day":"2026-10-25","viewing_minutes":10,"agent_minutes":20,"breaks":0},
{"day":"2026-10-26","viewing_minutes":135,"agent_minutes":190,"breaks":2}],
"last_break_at":null,"current_break":null,"recent_breaks":[],"quiet_now":false,"held":0,"held_week":{"notifications":0,"schedules":0,"pings":0},"opened_out_of_hours":[]}"""

class WellnessDurationsTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private fun store(): Store {
        val store = Store(WellnessRequests(LongWeekJson).api(), scopes.create())

        runBlocking { store.wellness.load() }

        return store
    }

    @Test
    fun durationsReadAsHoursAndMinutes() {
        assertEquals("None", durationText(0))
        assertEquals("1m", durationText(1))
        assertEquals("59m", durationText(59))
        assertEquals("1h", durationText(60))
        assertEquals("1h1m", durationText(61))
        assertEquals("14h41m", durationText(881))
    }

    @Test
    fun theWeekChartLabelsBarsInHoursAndMinutes() {
        val store = store()

        rule.setContent { MyceliumTheme(true) { WellnessScreen(store, OpeningPlatform()) } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("14h41m").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithText("14h41m").assertIsDisplayed()
        rule.onNodeWithText("9h6m").assertIsDisplayed()
        rule.onNodeWithText("2h").assertIsDisplayed()
        rule.onNodeWithContentDescription("Tuesday: 14h41m with agents, 9h6m looking at sessions", substring = true).assertExists()
    }

    @Test
    fun theWeekChartRendersAt1280() {
        val store = store()
        val shot = renderAt("wellness-week", dark = true, phone = false, width = 1280) { WellnessScreen(store, OpeningPlatform()) }
        val out = shot.copyTo(File("build/screens/wellness-week-1280.png"), overwrite = true)

        assertTrue(out.length() > 3_000)
    }
}
