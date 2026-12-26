package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.http.HttpStatusCode
import mycelium.api.Me
import mycelium.state.Store
import mycelium.ui.LocalClock
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.After
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

internal const val PatchDuty = "Prepare a tested patch for every open GitHub issue in harbour and ledger."

internal const val FailedDuty = """{"text":"$PatchDuty","state":"sleeping","paused":false,"sleep_until":"2026-12-24T21:00:00Z","wake_every_seconds":7200,"five_hour_limit":50.0,"weekly_limit":70.0,"daily_token_cap":3000000,"wake_on":["push"],"project_ids":[],"last_failed_at":"2026-12-24T19:00:00Z","last_failure":"invalid request","docker":true}"""

private const val WeeklyDigest = """[{"id":"s1","node_id":"n1","agent":"claude","cwd":"/work/slop/app","prompt":"Weekly digest","cron":"0 9 * * 1","each_run":"same","paused":false,"time_zone":"UTC","proposed":false,"agent_conversation_id":"harbour","next_run_at":"2026-12-28T09:00:00Z","created_at":"2026-12-01T09:00:00Z"}]"""

private const val DutySwarm = """{
  "agents":[
    {"id":"ov","kind":"overseer","name":"Overseer","conversation_id":"c-ov","status":"sleeping","assistant_id":"ov","on_duty":true},
    {"id":"harbour","kind":"agent","name":"Harbour owner","group_id":"g-slop","conversation_id":"harbour","status":"idle","on_duty":true,"last_run_failed":true},
    {"id":"ledger","kind":"agent","name":"Ledger owner","group_id":"g-slop","conversation_id":"ledger","status":"idle"}
  ],
  "edges":[{"a":"ov","b":"harbour","messages":4},{"a":"harbour","b":"ledger","messages":3}],
  "groups":[{"id":"g-slop","name":"Slop"},{"id":"g-infra","name":"Infrastructure"}],
  "messages_today":12,
  "overseer_id":"ov"
}"""

@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.selectEach(names: Collection<String>) {
    for (name in names) {
        onNodeWithContentDescription(name).performClick()
        waitUntil("the sheet to show $name", 5_000) { onAllNodes(hasText(name) and hasAnyAncestor(hasContentDescription("Selected agent"))).fetchSemanticsNodes().isNotEmpty() }
    }
}

@OptIn(ExperimentalTestApi::class)
class AgentSheetTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()
    private val requests = java.util.concurrent.CopyOnWriteArrayList<Pair<String, String>>()
    private var duty = FailedDuty
    private var refuseChange = false

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun answer(method: String, path: String, body: String): Pair<HttpStatusCode, String>? = when {
        "/assistants/harbour/duty" in path && method != "GET" && refuseChange -> HttpStatusCode.InternalServerError to """{"error":"internal","message":"The control plane had a problem."}"""
        path.endsWith("/duty/results") -> HttpStatusCode.OK to "[]"
        path.endsWith("/harbour/duty/pause") -> HttpStatusCode.OK to duty.replace("\"paused\":false", "\"paused\":true").also { duty = it }
        path.endsWith("/harbour/duty/run") -> HttpStatusCode.OK to duty.replace("\"sleeping\"", "\"working\"").also { duty = it }
        path.endsWith("/harbour/duty/docker") -> HttpStatusCode.OK to duty.replace("\"docker\":true", "\"docker\":false").also { duty = it }
        path.endsWith("/harbour/duty") && method == "DELETE" -> HttpStatusCode.NoContent to "".also { duty = "null" }
        path.endsWith("/harbour/duty") && method == "PUT" -> HttpStatusCode.OK to duty.replace(PatchDuty, "Watch the willow certificates").also { duty = it }
        path.endsWith("/harbour/duty") -> HttpStatusCode.OK to duty
        path.endsWith("/ledger/duty") && method == "PUT" -> HttpStatusCode.OK to FailedDuty.replace(PatchDuty, "Check the ledger")
        path.endsWith("/ledger/duty") -> HttpStatusCode.OK to "null"
        path.endsWith("/schedules") -> HttpStatusCode.OK to WeeklyDigest
        else -> null
    }

    private fun graph(width: Int = 1280, swarm: String = DutySwarm, then: ComposeUiTest.(Store) -> Unit) = runDesktopComposeUiTest(width = width, height = if (width < 600) 800 else 900) {
        val store = swarmStore(scopes, planes, requests, swarm = { swarm }, answer = ::answer)
        val platform = SwarmPlatform()

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600), LocalClock provides SwarmClock) {
                MyceliumTheme(true) { Shell(store, platform, Me("u", "••••••••••••", "Sam"), onSignOut = {}, initialRoute = Route.Swarm) }
            }
        }

        if (width < 600) {
            onNodeWithText("Graph").performClick()
        }

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Harbour owner").fetchSemanticsNodes().isNotEmpty() }
        then(store)
    }

    private fun ComposeUiTest.select(agent: String) {
        onNodeWithContentDescription(agent).performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Selected agent").fetchSemanticsNodes().isNotEmpty() }
    }

    private fun ComposeUiTest.shows(text: String) = waitUntil("\"$text\" to be shown", 5_000) { onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }

    private fun ComposeUiTest.sent(request: String): String {
        waitUntil("$request to be sent", 5_000) { requests.any { it.first == request } }

        return requests.last { it.first == request }.second
    }

    @Test
    fun aHolderIsMarkedOnTheGraphAndTheMarkSaysWhenItsLastRunFailed() = graph {
        assertTrue(onAllNodesWithContentDescription("Duty, last run failed", useUnmergedTree = true).fetchSemanticsNodes().size == 1)
        assertTrue(onAllNodesWithContentDescription("Duty", useUnmergedTree = true).fetchSemanticsNodes().size == 1)
        onNodeWithContentDescription("Harbour owner").assert(hasContentDescription("Duty, last run failed"))
    }

    @Test
    fun theSheetShowsTheDutyWhatWakesItItsRunsAndItsSchedules() = graph {
        select("Harbour owner")

        for (text in listOf("Slop · Idle", PatchDuty, "Every 2 h", "A push to main", "Next 21:00 UTC", "Last run failed at 19:00 UTC: invalid request", "Weekly digest, Mon 09:00 UTC", "Next 28 Dec 09:00 UTC")) {
            shows(text)
        }

        onNodeWithContentDescription("Close").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Selected agent").fetchSemanticsNodes().isEmpty() }
    }

    @Test
    fun theDutyIsChangedInTheSheet() = graph {
        select("Harbour owner")
        shows(PatchDuty)

        onNodeWithContentDescription("Edit duty").performClick()
        onNode(hasSetTextAction() and hasContentDescription("Duty")).performTextReplacement("Watch the willow certificates")
        onNodeWithContentDescription("A failed CI run on main").performScrollTo().performClick()
        onNodeWithText("Save").performScrollTo().performClick()

        shows("Watch the willow certificates")
        val body = sent("PUT /api/v1/assistants/harbour/duty")
        assertTrue(""""text":"Watch the willow certificates"""" in body && """"wake_on":["push","ci_failure"]""" in body && """"wake_every_seconds":7200""" in body, body)
    }

    @Test
    fun anEmptyDutyIsNotSaved() = graph {
        select("Harbour owner")
        shows(PatchDuty)

        onNodeWithContentDescription("Edit duty").performClick()
        onNode(hasSetTextAction() and hasContentDescription("Duty")).performTextReplacement(" ")
        onNodeWithText("Save").performScrollTo().performClick()

        shows("Enter the duty this agent works on.")
        assertTrue(requests.none { it.first.startsWith("PUT /api/v1/assistants/harbour") })
    }

    @Test
    fun theEditorStartsFromTheDutyOfTheAgentItIsOpenedFor() = graph {
        select("Harbour owner")
        shows(PatchDuty)
        onNodeWithContentDescription("Edit duty").performClick()
        onNode(hasSetTextAction() and hasContentDescription("Duty")).performTextReplacement("Half a thought")
        onNodeWithContentDescription("A failed CI run on main").performScrollTo().performClick()

        select("Overseer")
        shows("Keep the swarm running")
        onNodeWithContentDescription("Edit duty").performClick()

        onNode(hasSetTextAction() and hasContentDescription("Duty")).assert(hasText("Keep the swarm running"))
        onNodeWithText("2 h").assertExists()
        for (trigger in listOf("A push to main", "A failed CI run on main")) {
            onNodeWithContentDescription(trigger).assert(hasStateDescription("Off"))
        }
    }

    @Test
    fun anAgentWithoutADutyIsGivenOneInTheSheet() = graph {
        select("Ledger owner")
        shows("Add a duty")
        onNodeWithText("Add a duty").performClick()

        onNode(hasSetTextAction() and hasContentDescription("Duty")).performTextReplacement("Check the ledger")
        onNodeWithText("Save").performScrollTo().performClick()

        assertTrue(""""text":"Check the ledger"""" in sent("PUT /api/v1/assistants/ledger/duty"))
        shows("Check the ledger")
    }

    @Test
    fun theDutyRunsNowPausesAndIsRemovedFromTheSheet() = graph {
        select("Harbour owner")
        shows("Pause")

        onNodeWithText("Pause").performScrollTo().performClick()
        sent("POST /api/v1/assistants/harbour/duty/pause")
        shows("Resume")
        onNodeWithText("Run now").performScrollTo().performClick()
        sent("POST /api/v1/assistants/harbour/duty/run")
        shows("Working on a round")

        onNodeWithText("Remove duty").performScrollTo().performClick()
        shows("Remove this duty?")
        onAllNodesWithText("Remove duty").onLast().performClick()
        sent("DELETE /api/v1/assistants/harbour/duty")
        shows("Add a duty")
    }

    @Test
    fun dockerIsShownWhileItIsAllowedAndIsWithdrawnWithoutRemovingTheDuty() = graph {
        select("Harbour owner")
        shows("Allowed for this duty")

        onNode(hasContentDescription("Withdraw Docker") and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Button)).performScrollTo().performClick()

        sent("DELETE /api/v1/assistants/harbour/duty/docker")
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Docker").fetchSemanticsNodes().isEmpty() }
        shows(PatchDuty)
        onNodeWithContentDescription("Withdraw Docker").assertDoesNotExist()
    }

    @Test
    fun aRefusedWithdrawalShowsDockerAsStillAllowed() = graph {
        select("Harbour owner")
        shows("Allowed for this duty")
        refuseChange = true

        onNodeWithContentDescription("Withdraw Docker").performScrollTo().performClick()

        shows("Not withdrawn. The control plane had a problem.")
        shows("Allowed for this duty")
    }

    @Test
    fun aRefusedChangeBringsTheDutyBackWithTryAgain() = graph {
        select("Harbour owner")
        shows("Pause")
        refuseChange = true

        onNodeWithText("Pause").performScrollTo().performClick()

        shows("Not paused. The control plane had a problem.")
        shows("Pause")
        refuseChange = false
        onNodeWithText("Try again").performScrollTo().performClick()
        shows("Resume")
    }

    @Test
    fun aScheduleIsPausedFromItsMenuInTheSheet() = graph {
        select("Harbour owner")
        shows(PatchDuty)
        shows("Weekly digest, Mon 09:00 UTC")

        onNodeWithContentDescription("More for Weekly digest").performScrollTo().performClick()

        for (choice in listOf("Run now", "Edit", "Pause", "Delete")) {
            assertTrue(onAllNodesWithText(choice).fetchSemanticsNodes().isNotEmpty(), choice)
        }

        onAllNodesWithText("Pause").onLast().performClick()
        waitUntil(timeoutMillis = 5_000) { requests.any { it.first == "PATCH /api/v1/schedules/s1" && "\"paused\":true" in it.second } }
    }

    private fun wholeAt(width: Int) = graph(width) {
        select("Harbour owner")
        shows(PatchDuty)
        shows("Weekly digest, Mon 09:00 UTC")
        saveShot("214-agent-sheet-$width")

        val area = onNodeWithTag("swarm-graph").fetchSemanticsNode().boundsInRoot
        val sheet = onNodeWithContentDescription("Selected agent").fetchSemanticsNode().boundsInRoot

        if (width < 600) {
            assertEquals(listOf(area.left, area.right, area.bottom), listOf(sheet.left, sheet.right, sheet.top))
            assertEquals(area.height, sheet.height, 1f)
        } else {
            assertEquals(listOf(area.right, area.top, area.bottom), listOf(sheet.left, sheet.top, sheet.bottom))
            assertEquals(340f, sheet.width)
        }

        for (action in listOf("Run now", "Pause", "Remove duty")) {
            val button = onNode(hasText(action) and hasAnyAncestor(hasContentDescription("Selected agent"))).performScrollTo().assertIsDisplayed().fetchSemanticsNode().boundsInRoot

            assertTrue(button.left >= sheet.left && button.right <= sheet.right, action)
        }

        onNodeWithContentDescription("Edit duty").performScrollTo().performClick()
        saveShot("214-agent-sheet-edit-$width")
    }

    private fun everyAgentIsClickableAt(width: Int) = graph(width, SwarmJson) {
        select("Overseer")

        selectEach(SwarmAgentNames)

        saveShot("214-every-agent-$width")
    }

    @Test
    fun everyAgentIsClickableBesideTheOpenSheetAtDesktopWidth() = everyAgentIsClickableAt(1280)

    @Test
    fun everyAgentIsClickableAboveTheOpenSheetAtPhoneWidth() = everyAgentIsClickableAt(360)

    @Test
    fun theSheetIsWholeAtDesktopWidth() = wholeAt(1280)

    @Test
    fun theSheetIsWholeAtPhoneWidth() = wholeAt(360)
}
