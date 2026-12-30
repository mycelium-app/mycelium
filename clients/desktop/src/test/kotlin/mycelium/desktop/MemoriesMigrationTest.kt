package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.runDesktopComposeUiTest
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import mycelium.api.MyceliumApi
import mycelium.api.StreamMessage
import mycelium.state.Store
import mycelium.ui.MemoriesMigration
import mycelium.ui.MemoriesSettings
import mycelium.ui.MyTheme
import mycelium.ui.MyceliumNextSettings
import mycelium.ui.MyceliumTheme
import org.junit.Rule
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.test.Test
import kotlin.test.assertEquals

private val MemoriesReports = File("build/reports/memories")

private const val InUseLine = "In use since 15:20 UTC, 30 December 2026"

private const val Allow = "Allow Mycelium in the Memories window, under To check"

private const val NoMachine = "No machine has Memories yet. Install Mycelium Runtime on one of your machines, and open Memories there."

private const val MoveFailure = "laptop cannot be reached. Nothing changed in Mycelium. Try again."

private const val RefusedText = "The harbour rumour"

private const val Machine = """{"id":"n1","name":"laptop"}"""

private const val Groups = """[{"id":"r1","name":"office"},{"id":"r2","name":"house"}]"""

private fun tableRows(every: String = "none", work: String = "none", stays: String = "none", there: Int = 0) =
    """[{"key":"every_group","name":"Every group","here":38,"there":$there,"to":"every_group","state":"$every"},
{"key":"g1","name":"Work","here":118,"there":$there,"to":{"group":"r1"},"can_choose":true,"state":"$work"},
{"key":"g2+g3","name":"Home and Personal","here":16,"to":null,"can_choose":true,"state":"$stays"},
{"key":"too_long","name":"Too long","here":1,"to":null,"state":"$stays"}]"""

private fun connected(rows: String = tableRows(), extra: String = "") =
    """{"state":"connected","machines":[$Machine],"machine":$Machine,"groups":$Groups,"rows":$rows$extra}"""

private val Unconnected = """{"state":"not_connected","machines":[$Machine]}"""

private const val Machineless = """{"state":"not_connected","machines":[]}"""

private val Waiting = """{"state":"waiting","machines":[$Machine],"machine":$Machine}"""

private val ReadyToMove = connected()

private val Running = connected(tableRows("imported", "importing", "stays", 31), ""","move_state":"moving"""")

private val MoveFailed = connected(tableRows("failed", "failed", "stays"), ""","move_state":"failed","move_error":"$MoveFailure"""")

private val Used = connected(tableRows("imported", "imported", "stays", 30), ""","move_state":"done","in_use_since":"2026-12-30T15:20:00Z"""")

private val OffInUse = connected(
    tableRows("imported", "imported", "stays", 30),
    ""","move_state":"done","in_use_since":"2026-12-30T15:20:00Z","off_since":"2026-12-30T18:42:00Z","waiting":3,"refused":[{"id":"m9","text":"$RefusedText","reason":"Too vague.","learned_at":"2026-12-30T16:00:00Z"}]""",
)

private const val PlacedMemory = """[{"id":"m1","text":"Staging listens on 5433","scopes":["place:r1"],"created_by":"laptop/Fix login","created_at":"2026-12-30T10:00:00Z","updated_at":"2026-12-30T10:00:00Z"}]"""

private class MemoriesServer(var app: String) {
    val requests = CopyOnWriteArrayList<String>()
    var refusal: String? = null
    var isOld = false

    val engine = MockEngine { request ->
        val path = request.url.encodedPath
        val changes = request.method != HttpMethod.Get

        requests += "${request.method.value} $path ${request.body.toByteArray().decodeToString()}".trim()

        val refused = refusal

        when {
            changes && refused != null -> respond("""{"error":"refused","message":"$refused"}""", HttpStatusCode.Conflict, JsonHeaders)
            changes -> respond("", HttpStatusCode.NoContent)
            path.endsWith("/memories-app") && isOld -> respond("""{"error":"not_found","message":"Not found."}""", HttpStatusCode.NotFound, JsonHeaders)
            path.endsWith("/memories-app") -> respond(app, HttpStatusCode.OK, JsonHeaders)
            path.endsWith("/artefacts-app") -> respond("""{"connected":false}""", HttpStatusCode.OK, JsonHeaders)
            path.endsWith("/memories") -> respond(PlacedMemory, HttpStatusCode.OK, JsonHeaders)
            path.endsWith("/experiments") -> respond("{}", HttpStatusCode.OK, JsonHeaders)
            else -> respond("[]", HttpStatusCode.OK, JsonHeaders)
        }
    }

    fun sent(start: String) = requests.filter { it.startsWith(start) }
}

@OptIn(ExperimentalTestApi::class)
class MemoriesMigrationTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val server = MemoriesServer(Unconnected)
    private val store by lazy { Store(MyceliumApi("https://mycelium.test", "token", server.engine), scopes.create()) }

    private fun show(app: String, content: @Composable () -> Unit = { MemoriesMigration(store) }) {
        server.app = app

        rule.setContent {
            MyceliumTheme(true) {
                Column(Modifier.verticalScroll(rememberScrollState())) { content() }
            }
        }
    }

    private fun await(text: String) = rule.waitUntil(5_000) { rule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }

    private fun awaitDescribed(description: String) = rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription(description).fetchSemanticsNodes().isNotEmpty() }

    private fun awaitSent(start: String) = rule.waitUntil(5_000) { server.sent(start).isNotEmpty() }

    private fun count(text: String) = rule.onAllNodesWithText(text).fetchSemanticsNodes().size

    private fun click(text: String) = rule.onAllNodesWithText(text).onLast().performClick()

    private fun openMenu() = rule.onNodeWithContentDescription("More for Memories").performClick()

    @Test
    fun connectingSendsTheChosenMachineAndWaitsUntilItIsAllowed() {
        show(Unconnected)
        awaitDescribed("Machine with Memories: laptop")

        server.app = Waiting
        click("Connect")

        await(Allow)
        assertEquals("""POST /api/v1/memories-app/connect {"node_id":"n1"}""", server.sent("POST").single())

        server.app = Unconnected
        click("Cancel")

        await("Connect")
        awaitSent("DELETE /api/v1/memories-app")
    }

    @Test
    fun withNoMachineItSaysHowToGetOne() {
        show(Machineless)

        await(NoMachine)
        rule.onNodeWithText("Choose a machine").assertExists()
        click("Connect")
        rule.waitForIdle()
        assertEquals(emptyList(), server.sent("POST"))
    }

    @Test
    fun aRefusedConnectShowsWhyUnderTheField() {
        server.refusal = "That machine has no Memories. Open Memories there, then try again."
        show(Unconnected)
        await("Connect")

        click("Connect")

        await("That machine has no Memories. Open Memories there, then try again.")
    }

    @Test
    fun whenDisconnectedDuringAMoveTheReasonIsShownOnce() {
        show("""{"state":"not_connected","machines":[$Machine],"error":"$MoveFailure","move_state":"failed","move_error":"$MoveFailure"}""")

        await(MoveFailure)
        assertEquals(1, count(MoveFailure))
    }

    @Test
    fun choosingWhereAGroupGoesIsShownAtOnceAndSaved() {
        show(ReadyToMove)
        awaitDescribed("Goes to, Work: office")
        assertEquals(2, count("Every group"))

        rule.onNodeWithContentDescription("Goes to, Home and Personal: Stay in Mycelium").performClick()
        click("house")

        awaitDescribed("Goes to, Home and Personal: house")
        awaitSent("PUT")
        assertEquals("""PUT /api/v1/memories-app/places/g2%2Bg3 {"to":"r2"}""", server.sent("PUT").single())
    }

    @Test
    fun aRefusedChoicePutsTheOldOneBack() {
        server.refusal = "That group is not on this machine. Choose another."
        show(ReadyToMove)
        awaitDescribed("Goes to, Work: office")

        rule.onNodeWithContentDescription("Goes to, Work: office").performClick()
        click("house")

        rule.waitUntil(5_000) { store.problem.value == server.refusal }
        awaitDescribed("Goes to, Work: office")
    }

    @Test
    fun movingAsksFirstThenFollowsTheStreamUntilMemoriesIsInUse() {
        show(ReadyToMove)
        await("Move to Memories")

        click("Move to Memories")
        rule.onNodeWithText("Move to Memories?").assertExists()
        click("Move to Memories")

        await("Cancel")
        assertEquals(2, count("Waiting"))
        awaitSent("POST /api/v1/memories-app/move")

        server.app = Used
        store.receive(StreamMessage.MemoriesAppChanged)

        await(InUseLine)
        assertEquals(2, count("Imported"))
        assertEquals(0, count("Move to Memories"))
    }

    @Test
    fun aRunningMoveShowsEachRowAndCanBeCancelled() {
        show(Running)
        await("Importing")

        rule.onNodeWithContentDescription("Importing Work").assertExists()
        click("Cancel")

        await("Move to Memories")
        awaitSent("DELETE /api/v1/memories-app/move")
    }

    @Test
    fun aFailedMoveShowsWhyAndTriesAgain() {
        show(MoveFailed)
        await(MoveFailure)
        assertEquals(2, count("Not imported"))

        click("Try again")

        awaitSent("POST /api/v1/memories-app/move")
    }

    @Test
    fun goingBackAsksFirstAndOffersToConnectAgain() {
        show(Used)
        await(InUseLine)

        openMenu()
        click("Go back to Mycelium's copies")
        rule.onNodeWithText("Go back to Mycelium's copies?").assertExists()
        click("Go back")

        await("Machine with Memories")
        awaitSent("POST /api/v1/memories-app/go-back")
    }

    @Test
    fun whileTheMachineIsOffItSaysSinceWhen() {
        show(OffInUse)

        await("Off since 18:42 UTC, 30 December 2026. Agents recall from the copy in Mycelium.")
        assertEquals(0, count(InUseLine))
        rule.onNodeWithText("Learned since then").assertExists()
        rule.onNodeWithText("Move when laptop is back").assertExists()
    }

    @Test
    fun beforeTheMoveOffOnlySaysSinceWhen() {
        show(connected(extra = ""","off_since":"2026-12-30T18:42:00Z""""))

        await("Off since 18:42 UTC, 30 December 2026.")
    }

    @Test
    fun whatMemoriesRefusedIsShownAndCanBeRemoved() {
        show(OffInUse)
        await("Refused by Memories")

        click("Show")
        await(RefusedText)
        rule.onNodeWithText("Too vague.").assertExists()
        rule.onNodeWithContentDescription("Remove $RefusedText").performClick()

        rule.waitUntil(5_000) { count(RefusedText) == 0 }
        awaitSent("DELETE /api/v1/memories-app/refused/m9")
    }

    @Test
    fun anOlderServerKeepsArtefactsAndSaysMemoriesCouldNotBeLoaded() {
        server.isOld = true
        show(Unconnected) { MyceliumNextSettings(store) }

        await("Could not load the Memories connection. Check your connection, then try again.")
        rule.onNodeWithText("Connect").assertExists()
    }

    @Test
    fun whileInUseSettingsOffersNoChangesAndNamesTheGroup() {
        show(Used) { MemoriesSettings(store) }
        await("office")
        assertEquals(0, rule.onAllNodesWithContentDescription("More for Staging listens on 5433").fetchSemanticsNodes().size)
        val read = server.sent("GET /api/v1/memories").count { !it.startsWith("GET /api/v1/memories-app") }

        server.app = Unconnected
        store.receive(StreamMessage.MemoriesAppChanged)

        awaitDescribed("More for Staging listens on 5433")
        rule.waitUntil(5_000) { server.sent("GET /api/v1/memories").count { !it.startsWith("GET /api/v1/memories-app") } > read }
    }

    private fun ComposeUiTest.nothingIsWiderThanTheWindow() {
        for (node in onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.HorizontalScrollAxisRange)).fetchSemanticsNodes()) {
            assertEquals(0f, node.config[SemanticsProperties.HorizontalScrollAxisRange].maxValue(), "something scrolls sideways")
        }
    }

    private fun render(name: String, app: String, texts: List<String>, confirm: Boolean = false) {
        for (width in listOf(360, 1280)) {
            runDesktopComposeUiTest(width = width, height = 900) {
                val server = MemoriesServer(app)
                val store = Store(MyceliumApi("https://mycelium.test", "token", server.engine), scopes.create())

                setContent {
                    MyceliumTheme(true) {
                        Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent).padding(16.dp)) {
                            Column(Modifier.verticalScroll(rememberScrollState())) { MemoriesMigration(store) }
                        }
                    }
                }
                waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(texts.first()).fetchSemanticsNodes().isNotEmpty() }

                if (confirm) {
                    onAllNodesWithText("Move to Memories").onLast().performClick()
                }

                nothingIsWiderThanTheWindow()
                textIsWhole(texts)
                saveShot("$name-$width", MemoriesReports)
            }
        }
    }

    @Test
    fun notConnectedFitsAPhoneAndALaptop() = render("not-connected", Unconnected, listOf("Connect", "Machine with Memories"))

    @Test
    fun noMachineFitsAPhoneAndALaptop() = render("no-machine", Machineless, listOf("Choose a machine", NoMachine))

    @Test
    fun waitingFitsAPhoneAndALaptop() = render("waiting", Waiting, listOf(Allow, "Cancel"))

    @Test
    fun readyToMoveFitsAPhoneAndALaptop() = render("ready", ReadyToMove, listOf("Move to Memories", "Home and Personal", "Stay in Mycelium"))

    @Test
    fun theConfirmationFitsAPhoneAndALaptop() = render("confirm", ReadyToMove, listOf("Move to Memories"), confirm = true)

    @Test
    fun movingFitsAPhoneAndALaptop() = render("moving", Running, listOf("Cancel", "Importing", "Stay in Mycelium"))

    @Test
    fun aFailedMoveFitsAPhoneAndALaptop() = render("failed", MoveFailed, listOf("Try again", "Not imported"))

    @Test
    fun inUseFitsAPhoneAndALaptop() = render("in-use", Used, listOf(InUseLine, "Imported", "Stay in Mycelium"))

    @Test
    fun offFitsAPhoneAndALaptop() = render("off", OffInUse, listOf("Learned since then", "Move when laptop is back", "Show"))
}
