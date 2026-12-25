package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.printToString
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.http.HttpStatusCode
import kotlinx.coroutines.runBlocking
import mycelium.Connection
import mycelium.DeviceInfo
import mycelium.Platform
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.AssistantSection
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.SwarmSettingsSection
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.After
import org.junit.Rule
import java.time.LocalDate
import java.time.ZoneOffset
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private val Today = LocalDate.now(ZoneOffset.UTC)

private const val ScoutDuty = "Prepare a tested patch and a short write-up for every open GitHub issue in harbour and ledger."

private fun teamAgentJson(id: String, name: String, duty: String) =
    """{"id":"$id","name":"$name","state":"idle","session_count":1,"conversation_id":"c-$id","duty":$duty,"created_at":"2026-10-22T10:00:00Z"}"""

private fun plainAssistantJson(id: String, name: String) = """{"id":"$id","name":"$name","state":"idle","session_count":0,"created_at":"2026-10-22T10:00:00Z"}"""

private val ThreadedArchivist = """{"id":"archivist","name":"Archivist","state":"idle","session_count":1,"conversation_id":"c-archivist","created_at":"2026-10-22T10:00:00Z"}"""

private val SleepingScout = teamAgentJson("scout", "Patch scout", """{"state":"sleeping","paused":false,"sleep_until":"${Today}T14:20:00Z"}""")
private val WorkingGardener = teamAgentJson("gardener", "Gardener", """{"state":"working","paused":false,"activity":"Testing ui-kit 0.32 on harbour"}""")
private val QuotaScribe = teamAgentJson("scribe", "Scribe", """{"state":"waiting_for_quota","paused":false}""")

private const val ScoutDutyDetail = """{"text":"$ScoutDuty","role":"Patch scout","state":"sleeping","paused":false,"sleep_until":null,"reason":null,"wake_every_seconds":7200,"five_hour_limit":50,"weekly_limit":70,"daily_token_cap":3000000,"wake_on":["issue","push"],"project_ids":["p-harbour","p-ledger"],"branch_prefix":"scout/","comment_write_up":true,"post_digest":true,"tokens_today":0}"""

private const val ScoutResults = """[
{"issue_id":"i-212","number":212,"title":"Uploads stall on a flaky connection","project":"harbour","branch":"scout/212-upload-retry","state":"ready","summary":"Tests pass, 3 files, +84 −12","updated_at":"2026-10-22T13:58:00Z"},
{"issue_id":"i-199","number":199,"title":"Export ignores the date range","project":"ledger","branch":"scout/199-export-range","state":"retesting","summary":"Tests pass","updated_at":"2026-10-22T13:20:00Z"},
{"issue_id":"i-195","number":195,"title":"Crash when a webhook has no body","project":"harbour","branch":null,"state":"write_up","summary":"Write-up only: two directions, needs your call","updated_at":"2026-10-22T12:47:00Z"}
]"""

private const val Roles = """[
{"name":"Patch scout","path":"Agents/Team/Patch scout","description":"Prepares a tested patch and a write-up for open issues","duty":"$ScoutDuty","wake_on":["issue","push"],"wake_every_seconds":7200,"five_hour_limit":50,"weekly_limit":70,"daily_token_cap":3000000,"branch_prefix":"scout/","comment_write_up":true,"post_digest":true},
{"name":"Gardener","path":"Agents/Team/Gardener","description":"Tests dependency upgrades and fixes what they break","duty":"Upgrade dependencies and fix what breaks."}
]"""

private fun project(id: String, name: String) = """{"id":"$id","node_id":"n1","name":"$name","path":"/work/$name","created_at":"2026-10-22T10:00:00Z"}"""

private fun conversation(id: String, title: String) = """{"id":"$id","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/harbour","title":"$title","status":"review",
"acp_session_id":"s","mode":null,"model":null,"created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z","archived_at":null}"""

private const val Located = """{"integration_id":"o-personal","collection_id":"col-agents","integration_name":"Personal docs","collection_name":"Agents"}"""

private const val Outlines = """[{"id":"o-personal","name":"Personal docs"},{"id":"o-work","name":"Work docs"},{"id":"o-lab","name":"Lab docs"}]"""

private const val Collections = """[{"id":"col-handbook","name":"Handbook"},{"id":"col-agents","name":"Agents"},{"id":"col-empty","name":"Engineering"}]"""

private const val ScoutNode = """{"id":"scout","kind":"agent","name":"Patch scout","group_id":"g-slop","status":"sleeping","assistant_id":"scout"}"""

private const val BothGroupsOn = """"enabled_groups":["g-slop","g-infra"],"groups":[{"id":"g-slop","name":"Slop"},{"id":"g-infra","name":"Infrastructure"}]"""

private const val EveryGroupOff = """"enabled_groups":[],"groups":[]"""

private fun createdNode(request: String): String {
    val field = { name: String -> Regex("\"$name\":\"([^\"]*)\"").find(request)?.groupValues?.get(1) }

    return """{"id":"new","kind":"agent","name":"${field("name")}","group_id":"${field("group_id")}","status":"sleeping","assistant_id":"new"}"""
}

internal fun teamStore(scopes: TestScopes, planes: MutableList<FakeControlPlane>, requests: MutableList<Pair<String, String>>, assistants: MutableList<String>, roles: () -> String, location: () -> String = { Located }, enabledGroups: () -> String = { BothGroupsOn }, answer: (String) -> String? = { null }): Store {
    val plane = FakeControlPlane { method, path, body ->
        requests += "$method $path" to body
        val answered = answer(path)

        when {
            answered != null -> HttpStatusCode.OK to answered
            path.endsWith("/settings/swarm") -> HttpStatusCode.OK to """{"daily_token_cap":5000000}"""
            path.endsWith("/swarm") -> HttpStatusCode.OK to """{"agents":[${(listOf(ScoutNode) + requests.filter { it.first == "POST /api/v1/assistants" }.map { createdNode(it.second) }).joinToString()}],${enabledGroups()}}"""
            path.endsWith("/swarm/posts") -> HttpStatusCode.OK to "[]"
            path.endsWith("/usage-limit") -> HttpStatusCode.OK to """{"on_usage_limit":"resume"}"""
            path.endsWith("/indexing") -> HttpStatusCode.OK to """{"conversations":0,"entries":0,"nodes":[]}"""
            path.endsWith("/experiments") -> HttpStatusCode.OK to EnabledExperiments
            path.endsWith("/error-reporting") -> HttpStatusCode.OK to """{"address":"https://glitchtip.example.com","has_api_token":false,"users_a_day":10,"events_a_day":50,"parts":[],"routes":[]}"""
            path.endsWith("/team-roles/location") && method == "PUT" -> HttpStatusCode.OK to Located.replace("col-agents", Regex("\"collection_id\":\"([^\"]*)\"").find(body)!!.groupValues[1])
            path.endsWith("/team-roles/location") -> HttpStatusCode.OK to location()
            path.endsWith("/team-roles/outlines") -> HttpStatusCode.OK to Outlines
            path.endsWith("/collections") -> HttpStatusCode.OK to Collections
            path.endsWith("/team-roles/base") -> HttpStatusCode.OK to Roles
            path.endsWith("/team-roles") -> roles().let { if (it.startsWith("[")) HttpStatusCode.OK to it else HttpStatusCode.Conflict to it }
            path.endsWith("/assistants") && method == "POST" -> HttpStatusCode.Created to plainAssistantJson("new", Regex("\"name\":\"([^\"]*)\"").find(body)!!.groupValues[1]).also { assistants += it }
            path.endsWith("/assistants") -> HttpStatusCode.OK to assistants.joinToString(prefix = "[", postfix = "]")
            path.endsWith("/duty/results/i-212/pick-up") -> HttpStatusCode.Created to conversation("c-picked", "Pick up #212")
            path.endsWith("/duty/results") -> HttpStatusCode.OK to ScoutResults
            path.contains("/duty") -> HttpStatusCode.OK to ScoutDutyDetail
            path.endsWith("/assistants/scout") -> HttpStatusCode.OK to SleepingScout
            path.endsWith("/conversations/w-harbour") -> HttpStatusCode.OK to conversation("w-harbour", "Bump the UI kit")
            path.matches(Regex(".*/conversations/c-[a-z]+")) -> HttpStatusCode.OK to path.substringAfterLast("/c-").let { owner -> conversation("c-$owner", owner).replace("\"status\"", "\"assistant_id\":\"$owner\",\"status\"") }
            path.endsWith("/assistants/archivist") -> HttpStatusCode.OK to ThreadedArchivist
            path.endsWith("/projects") -> HttpStatusCode.OK to "[${project("p-harbour", "harbour")},${project("p-ledger", "ledger")}]"
            path.endsWith("/groups") -> HttpStatusCode.OK to """[{"id":"g-slop","name":"Slop","created_at":"2026-10-01T10:00:00Z"},{"id":"g-infra","name":"Infrastructure","created_at":"2026-10-02T10:00:00Z"}]"""
            path.endsWith("/events") || path.endsWith("/queue") || path.endsWith("/nodes") || path.endsWith("/conversations") -> HttpStatusCode.OK to "[]"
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

private object TeamPlatform : Platform {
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

class TeamAgentsTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private val requests = java.util.concurrent.CopyOnWriteArrayList<Pair<String, String>>()

    private var roles = Roles
    private var location = Located
    private var enabledGroups = BothGroupsOn

    private fun shell(assistants: MutableList<String>, route: Route, answer: (String) -> String? = { null }) {
        val store = teamStore(scopes, planes, requests, assistants, { roles }, { location }, { enabledGroups }, answer)

        rule.setContent { MyceliumTheme(true) { Shell(store, TeamPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) } }
    }

    private fun waitForDescription(description: String) = rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription(description).fetchSemanticsNodes().isNotEmpty() }

    private fun waitForText(text: String) = rule.waitUntil(5_000) { rule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }

    @Test
    fun theSidebarHasNoTeamSectionAndLeavesTeamAgentsToTheSwarm() {
        shell(mutableListOf(plainAssistantJson("archivist", "Archivist"), SleepingScout, WorkingGardener, QuotaScribe), Route.Assistants)

        waitForDescription("Archivist, Idle")
        waitForDescription("Open Archivist")

        for (gone in listOf("Show all team agents", "New team agent", "Open Patch scout")) {
            assertEquals(0, rule.onAllNodesWithContentDescription(gone).fetchSemanticsNodes().size, gone)
        }

        assertEquals(0, rule.onAllNodesWithText("Team").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("Patch scout").fetchSemanticsNodes().size)
    }

    private var declined = false

    private fun proposalAnswer(path: String) = when {
        path.endsWith("/assistant-changes/ch1/decline") -> {
            declined = true
            proposedAssistant("c-scout").replace("\"proposed\"", "\"declined\"").removeSurrounding("[", "]")
        }
        path.endsWith("/assistant-changes") -> if (declined) "[]" else proposedAssistant("c-scout")
        else -> null
    }

    @Test
    fun aTeamAgentsProposalKeepsItsActionsInViewAboveLongInstructionsAndDeclineRemovesIt() {
        shell(mutableListOf(SleepingScout), Route.Chat("c-scout"), ::proposalAnswer)

        waitForText("Proposed an assistant")
        rule.onNodeWithText("Approve").assertIsDisplayed()
        rule.onNodeWithText("Decline").assertIsDisplayed()
        rule.onNodeWithContentDescription("Message").assertIsDisplayed()

        rule.onNodeWithText("Show more").performScrollTo().performClick()
        rule.onNodeWithText("Show less").assertExists()
        rule.onNodeWithText("Decline").performScrollTo().performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Proposed an assistant").fetchSemanticsNodes().isEmpty() }
        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/assistant-changes/ch1/decline" } }
    }

    @Test
    fun aTeamAgentWhoseGroupIsOffInTheSwarmIsStillReachedFromAllAssistants() {
        shell(mutableListOf(SleepingScout, WorkingGardener), Route.Assistants)

        waitForDescription("Open Gardener")
        assertEquals(0, rule.onAllNodesWithContentDescription("Open Patch scout").fetchSemanticsNodes().size)
    }

    @Test
    fun pickingARoleFillsTheNameAndDutyAndCreateStartsTheDutyWithTheRolesDefaults() {
        shell(mutableListOf(), Route.Swarm)

        waitForDescription("New agent")
        rule.onNodeWithContentDescription("New agent").performClick()
        waitForText("Prepares a tested patch and a write-up for open issues")
        rule.onNodeWithText("Prepares a tested patch and a write-up for open issues").performClick()
        rule.onNodeWithText("Choose projects").performClick()
        rule.onNodeWithText("harbour").performClick()
        rule.onAllNodesWithText("harbour").onLast().performKeyInput { pressKey(Key.Escape) }
        rule.onNodeWithText("Create").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "PUT /api/v1/assistants/new/duty" } }
        assertTrue(requests.first { it.first == "POST /api/v1/assistants" }.second.contains(""""name":"Patch scout""""))
        val duty = requests.first { it.first == "PUT /api/v1/assistants/new/duty" }.second
        for (expected in listOf(""""text":"$ScoutDuty"""", """"role":"Patch scout"""", """"wake_on":["issue","push"]""", """"branch_prefix":"scout/"""", """"project_ids":["p-harbour"]""")) {
            assertTrue(duty.contains(expected), "$expected in $duty")
        }
    }

    private fun createScoutFromTheSwarm() {
        waitForText("Prepares a tested patch and a write-up for open issues")
        rule.onNodeWithText("Prepares a tested patch and a write-up for open issues").performClick()
        rule.onNodeWithContentDescription("Name").performTextReplacement("Issue triager")
        rule.onNodeWithText("Create").performClick()
        rule.waitUntil(5_000) { requests.any { it.first == "PUT /api/v1/assistants/new/duty" } }
    }

    @Test
    fun aNewAgentWithAllGroupsSelectedJoinsTheFirstEnabledGroupAndIsOnTheGraph() {
        shell(mutableListOf(), Route.Swarm)

        waitForDescription("New agent")
        rule.onNodeWithContentDescription("New agent").performClick()
        createScoutFromTheSwarm()

        assertTrue(requests.first { it.first == "POST /api/v1/assistants" }.second.contains(""""group_id":"g-slop""""))
        rule.onNodeWithContentDescription("Swarm").performClick()
        waitForDescription("Issue triager")
        rule.onNodeWithContentDescription("Issue triager").performClick()
        waitForDescription("Selected agent")
        assertTrue(rule.onAllNodesWithText("Slop").fetchSemanticsNodes().size >= 2, "the selected agent names its group")
    }

    @Test
    fun aNewAgentJoinsTheGroupPickedInTheDialog() {
        shell(mutableListOf(), Route.NewAgent)

        waitForText("Prepares a tested patch and a write-up for open issues")
        rule.onAllNodesWithText("Slop").onLast().performClick()
        rule.onAllNodesWithText("Infrastructure").onLast().performClick()
        createScoutFromTheSwarm()

        assertTrue(requests.first { it.first == "POST /api/v1/assistants" }.second.contains(""""group_id":"g-infra""""))
    }

    @Test
    fun withEveryGroupOffTheDialogLeadsToTheSwarmSettingsAndCreatesNothing() {
        enabledGroups = EveryGroupOff
        shell(mutableListOf(), Route.NewAgent)

        waitForText("The Swarm is off for every group. Turn a group on in Settings, Swarm.")
        assertEquals(0, rule.onAllNodesWithText("Create").fetchSemanticsNodes().size)
        rule.onNodeWithText("Open Settings, Swarm").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Where roles live").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(0, requests.count { it.first == "POST /api/v1/assistants" })
    }

    @Test
    fun beforeRolesHaveAPlaceTheDialogAsksForAnOutlineAccountAndCollectionAndWritesNothing() {
        location = "null"
        roles = """[]"""
        shell(mutableListOf(), Route.NewAgent)

        waitForText("Choose an account")
        rule.onNodeWithText("Choose an account").performClick()
        waitForText("Work docs")
        rule.onNodeWithText("Work docs").performClick()
        waitForText("Choose a collection")
        rule.onNodeWithText("Choose a collection").performClick()
        waitForText("Engineering")
        rule.onNodeWithText("Engineering").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "PUT /api/v1/team-roles/location" } }
        assertEquals("""{"integration_id":"o-work","collection_id":"col-empty"}""", requests.first { it.first == "PUT /api/v1/team-roles/location" }.second)
        waitForText("Add the four base roles here")
        assertEquals(0, requests.count { it.first == "POST /api/v1/team-roles/base" })
    }

    @Test
    fun anEmptyCollectionGetsTheBaseRolesOnlyWhenThePersonAsksForThem() {
        roles = """[]"""
        shell(mutableListOf(), Route.NewAgent)

        waitForText("Add the four base roles here")
        assertEquals(0, requests.count { it.first == "POST /api/v1/team-roles/base" })
        rule.onNodeWithText("Add the four base roles here").performClick()

        waitForText("Prepares a tested patch and a write-up for open issues")
        assertEquals(1, requests.count { it.first == "POST /api/v1/team-roles/base" })
    }

    @Test
    fun whereRolesLiveCanBeChangedFromTheDialogAndProjectsSayWhatTheyAreFor() {
        shell(mutableListOf(), Route.NewAgent)

        waitForText("Roles are documents under Team in Agents on Personal docs. Add a document there to add a role.")
        waitForText("The repositories it watches and prepares branches in.")
        rule.onNodeWithText("Change where roles live").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Choose where they live.", substring = true).fetchSemanticsNodes().isNotEmpty() }
        assertEquals(1, rule.onAllNodesWithText("Personal docs").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("Change where roles live").fetchSemanticsNodes().size)
    }

    @Test
    fun settingsSwarmChoosesWhereRolesLive() {
        location = "null"
        val store = teamStore(scopes, planes, requests, mutableListOf(), { roles }, { location })
        rule.setContent { MyceliumTheme(true) { SwarmSettingsSection(store) } }

        waitForText("Choose an account")
        rule.onNodeWithText("Choose an account").performClick()
        waitForText("Lab docs")
        rule.onNodeWithText("Lab docs").performClick()
        rule.onNodeWithText("Choose a collection").performClick()
        waitForText("Agents")
        rule.onAllNodesWithText("Agents").onLast().performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "PUT /api/v1/team-roles/location" } }
        assertEquals("""{"integration_id":"o-lab","collection_id":"col-agents"}""", requests.first { it.first == "PUT /api/v1/team-roles/location" }.second)
    }

    @Test
    fun theAgentPageLeadsWithItsDutyAndWhatIsReadyForYou() {
        shell(mutableListOf(SleepingScout), Route.Assistant("scout"))

        waitForText(ScoutDuty)
        waitForText("Message Patch scout to steer its duty")
        waitForText("#212 Uploads stall on a flaky connection")
        assertEquals(1, rule.onAllNodesWithText("Team · harbour, ledger").fetchSemanticsNodes().size)
        assertEquals(1, rule.onAllNodesWithText("Retesting").fetchSemanticsNodes().size)

        rule.onNodeWithText("Run now").performClick()
        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/assistants/scout/duty/run" } }

        assertEquals(1, rule.onAllNodesWithContentDescription("Read the write-up for #195").fetchSemanticsNodes().size)
        rule.onNodeWithContentDescription("Pick up #212").performClick()
        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/assistants/scout/duty/results/i-212/pick-up" } }
        assertEquals("""{"agent":"claude"}""", requests.first { it.first.endsWith("/pick-up") }.second)
    }

    @Test
    fun theDutyTabSavesWhatWakesItAndPausesTheDuty() {
        shell(mutableListOf(SleepingScout), Route.AssistantSettings("scout", AssistantSection.Duty))

        waitForText("From Outline, Agents/Team/Patch scout. Changes there apply at the next round.")
        rule.onNodeWithContentDescription("A push to main").performClick()
        rule.onNodeWithContentDescription("A failed CI run on main").performClick()
        rule.onNodeWithText("Save").performScrollTo().performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "PUT /api/v1/assistants/scout/duty" } }
        assertTrue(requests.last { it.first == "PUT /api/v1/assistants/scout/duty" }.second.contains(""""wake_on":["issue","ci_failure"]"""))

        rule.onNodeWithText("Pause duty").performScrollTo().performClick()
        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/assistants/scout/duty/pause" } }
    }
}

@OptIn(ExperimentalTestApi::class)
class TeamAgentsRenderTest {
    @get:Rule
    val scopes = TestScopes()

    private var roles = Roles
    private var location = Located

    private val planes = mutableListOf<FakeControlPlane>()

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private val pageText = listOf("Patch scout", "Sleeping until", ScoutDuty, "Wakes on:", "#212 Uploads stall on a flaky connection", "harbour · scout/212-upload-retry", "Retesting", "Read write-up", "Pick up")
    private val dutyText = listOf("From Outline, Agents/Team/Patch scout", "A new issue or a comment on an issue", "A failed CI run on main", "when nothing else woke it", "Only spare quota", "Pause while the weekly window is above", "tokens a day", "Comment the write-up on the Mycelium issue and link the branch", "Post a daily digest to the feed")
    private val newText = listOf("Group", "Roles are documents under Team in Agents on Personal docs", "Change where roles live", "The repositories it watches and prepares branches in.", "Prepares a tested patch and a write-up for open issues", "Tests dependency upgrades and fixes what they break", "Cancel", "Create")

    private fun render(width: Int, route: Route, name: String, waitFor: String, texts: List<String>, then: ComposeUiTest.() -> Unit = {}) = runDesktopComposeUiTest(width = width, height = 900) {
        val store = teamStore(scopes, planes, java.util.concurrent.CopyOnWriteArrayList(), mutableListOf(ThreadedArchivist, SleepingScout, WorkingGardener, QuotaScribe), { roles }, { location })

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600)) {
                MyceliumTheme(true) { Shell(store, TeamPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) }
            }
        }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(waitFor, substring = true).fetchSemanticsNodes().isNotEmpty() }
        waitUntil(timeoutMillis = 5_000) { store.state.value.connected }
        then()
        saveShot("team-$name-$width")
        assertTrue(onAllNodesWithText("Could not reach the control plane", substring = true).fetchSemanticsNodes().isEmpty(), "an error toast covers team-$name-$width")
        textIsWhole(texts)

        for (text in texts) {
            assertTrue(onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty(), "\"$text\" is missing")
        }
    }

    @Test
    fun theAgentPageIsWholeAtDesktopWidth() = render(1280, Route.Assistant("scout"), "page", "#212", pageText)

    @Test
    fun theAgentPageIsWholeAtPhoneWidth() = render(360, Route.Assistant("scout"), "page", "#212", pageText)

    @Test
    fun aPlainAssistantKeepsItsNameInThePhoneHeader() = render(360, Route.Assistant("archivist"), "plain", "Ask, plan or build", listOf("Archivist"))

    @Test
    fun theDutyTabIsWholeAtDesktopWidth() = render(1280, Route.AssistantSettings("scout", AssistantSection.Duty), "duty", "From Outline", dutyText)

    @Test
    fun theDutyTabIsWholeAtPhoneWidth() = render(360, Route.AssistantSettings("scout", AssistantSection.Duty), "duty", "From Outline", dutyText)

    @Test
    fun theNewTeamAgentDialogIsWholeAtDesktopWidth() = render(1280, Route.NewAgent, "new", "Prepares a tested patch", newText) { onNodeWithText("Prepares a tested patch and a write-up for open issues").performClick(); changeLinkLinesUpWithTheIntro() }

    @Test
    fun theNewTeamAgentDialogIsWholeAtPhoneWidth() = render(360, Route.NewAgent, "new", "Prepares a tested patch", newText) { onNodeWithText("Prepares a tested patch and a write-up for open issues").performClick(); changeLinkLinesUpWithTheIntro() }

    private val chooseText = listOf("Roles are documents under Team in an Outline collection. Choose where they live.", "Outline account", "Choose an account", "Collection", "Choose an account first", "The repositories it watches and prepares branches in.")
    private val emptyText = listOf("Roles are documents under Team in Agents on Personal docs", "Agents has no roles yet.", "Add the four base roles here", "Change where roles live")

    private fun ComposeUiTest.changeLinkLinesUpWithTheIntro() {
        val intro = onNodeWithText("Roles are documents under Team in", substring = true, useUnmergedTree = true).getBoundsInRoot().left
        val link = onNodeWithText("Change where roles live", useUnmergedTree = true).getBoundsInRoot().left

        assertTrue(abs((link - intro).value) <= 1f, "\"Change where roles live\" starts ${link - intro} from the text above it")
    }

    @Test
    fun theDialogBeforeRolesHaveAPlaceIsWholeAtDesktopWidth() { location = "null"; roles = "[]"; render(1280, Route.NewAgent, "choose", "Choose an account", chooseText) }

    @Test
    fun theDialogBeforeRolesHaveAPlaceIsWholeAtPhoneWidth() { location = "null"; roles = "[]"; render(360, Route.NewAgent, "choose", "Choose an account", chooseText) }

    @Test
    fun theDialogWithAnEmptyCollectionIsWholeAtDesktopWidth() { roles = "[]"; render(1280, Route.NewAgent, "empty", "Add the four base roles here", emptyText) { changeLinkLinesUpWithTheIntro() } }

    @Test
    fun theDialogWithAnEmptyCollectionIsWholeAtPhoneWidth() { roles = "[]"; render(360, Route.NewAgent, "empty", "Add the four base roles here", emptyText) { changeLinkLinesUpWithTheIntro() } }
}

@OptIn(ExperimentalTestApi::class)
class PhoneMoreMenuTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun moreHas(width: Int, route: Route, more: String, items: List<String>) = runDesktopComposeUiTest(width = width, height = 900) {
        val store = teamStore(scopes, planes, java.util.concurrent.CopyOnWriteArrayList(), mutableListOf(ThreadedArchivist, SleepingScout), { Roles })

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600)) {
                MyceliumTheme(true) { Shell(store, TeamPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) }
            }
        }
        runCatching { waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription(more).fetchSemanticsNodes().isNotEmpty() } }.onFailure { throw AssertionError(onRoot(useUnmergedTree = true).printToString(), it) }
        waitForIdle()
        onNodeWithContentDescription(more).performClick()
        runCatching { waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(items.first()).fetchSemanticsNodes().isNotEmpty() } }.onFailure { throw AssertionError(onRoot(useUnmergedTree = true).printToString(), it) }

        for (item in items) {
            assertTrue(onAllNodesWithText(item).fetchSemanticsNodes().isNotEmpty(), "\"$item\" is not in More at $width px")
        }
    }

    private val workspaceMenu = listOf("Pin", "Snooze", "Show terminal", "Archive")
    private val assistantMenu = listOf("Pin", "Clear", "Settings", "Archive")

    @Test
    fun aWorkspaceConversationHasTheDesktopMenuInMore() = moreHas(1280, Route.Chat("w-harbour"), "More", workspaceMenu)

    @Test
    fun aWorkspaceConversationOnAPhoneHasEveryDesktopItemAndHeaderToolInMore() = moreHas(360, Route.Chat("w-harbour"), "More", workspaceMenu + listOf("Rename", "Git", "Environment"))

    @Test
    fun aPlainAssistantHasTheDesktopMenuInMore() = moreHas(1280, Route.Assistant("archivist"), "More for archivist", assistantMenu)

    @Test
    fun aPlainAssistantOnAPhoneHasEveryDesktopItemAndSessionsInMore() = moreHas(360, Route.Assistant("archivist"), "More for archivist", assistantMenu + listOf("Sessions", "Git", "Environment"))

    @Test
    fun aTeamAgentOnAPhoneHasEveryDesktopItemAndSessionsInMore() = moreHas(360, Route.Assistant("scout"), "More for scout", assistantMenu + listOf("Sessions", "Git", "Environment"))
}
