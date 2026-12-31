package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.runDesktopComposeUiTest
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.runBlocking
import mycelium.PageReading
import mycelium.Platform
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.api.StreamMessage
import mycelium.state.Store
import mycelium.ui.ImportSettings
import mycelium.ui.InstructionsSettings
import mycelium.ui.LocalPlatform
import mycelium.ui.MyTheme
import mycelium.ui.MyceliumNextSettings
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.Rule
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private val ReportFolder = File("build/reports/artefacts")

private const val Origin = "https://artefacts.example.com"

private const val OpenUrl = "$Origin/content/artefacts/p1"

private const val SinceLine = "In use since 14:05 UTC, 30 December 2026"

private const val NotConnected = """{"origin":null,"host":null,"connected":false,"rows":[],"problems":[]}"""

private fun rows(pages: String, others: String, there: List<Int>, failed: Int = 0) =
    """[{"kind":"artefacts","here":214,"there":${there[0]},"state":"$others"},{"kind":"pages","here":86,"there":${there[1]},"failed":$failed,"state":"$pages"},
{"kind":"instructions","here":9,"there":${there[2]},"state":"$others"},{"kind":"public_links","here":12,"there":${there[3]},"state":"$others"}]"""

private fun connected(rows: String, extra: String = "", problems: String = "[]") =
    """{"origin":"$Origin","host":"artefacts.example.com","connected":true,"rows":$rows,"problems":$problems$extra}"""

private val Ready = connected(rows("none", "none", listOf(0, 0, 0, 0)))

private val ReadyReadOnly = connected(rows("none", "none", listOf(0, 0, 0, 0)), ""","read_only_since":"2026-12-28T14:05:00Z"""")

private val Moving = connected(
    """[{"kind":"artefacts","here":214,"there":214,"state":"imported"},{"kind":"pages","here":86,"there":31,"state":"importing"},
{"kind":"instructions","here":9,"there":0,"state":"waiting"},{"kind":"public_links","here":12,"there":0,"state":"waiting"}]""",
    ""","move_state":"moving"""",
)

private val InUse = connected(
    rows("imported", "imported", listOf(214, 86, 9, 12), failed = 1),
    ""","move_state":"done","in_use_since":"2026-12-30T14:05:00Z","read_only_since":"2026-12-30T14:05:00Z"""",
    """[{"row":"pages","title":"Release notes","reason":"too large"}]""",
)

private val Failed = connected(rows("none", "none", listOf(0, 0, 0, 0)), ""","move_state":"failed","move_error":"Artefacts restarted during the import. Nothing changed in Mycelium. Try again."""")

private val SignInNeeded = connected(rows("none", "none", listOf(0, 0, 0, 0)), ""","sign_in_needed":true""")

private val ImportAgainFailed = connected(
    rows("none", "none", listOf(0, 0, 0, 0)),
    ""","move_state":"failed","move_error":"Artefacts restarted during the import. Nothing changed in Mycelium. Try again.","in_use_since":"2026-12-30T14:05:00Z"""",
)

private const val Followed = """{"revision":"afad7763","follows_artefacts":true,"received_at":"2026-12-30T14:20:00Z","layers":[
{"layer":"global","name":"Global","text":"## Diffs","version":{"id":"afad7763","created_at":"2026-12-30T14:20:00Z"},"artefacts_url":"$Origin/pages/g"}]}"""

private const val FollowingNodes = """[{"id":"n1","name":"atlas","hostname":"atlas","os":"linux","arch":"x86_64","version":"0.1.0","online":true,"draining":false,"agents":[],"logins":[],"instructions_revision":"afad7763"}]"""

private const val Card = """[{"id":"p1","owner":"u1","kind":"page","title":"Planning board","open_url":"$OpenUrl","created_at":"2026-10-22T09:00:00Z","updated_at":"2026-10-22T10:00:00Z"}]"""

private class NextPlatform(override val embedsOtherSites: Boolean = true) : Platform by QuietPlatform {
    val opened = CopyOnWriteArrayList<String>()
    val loaded = CopyOnWriteArrayList<String>()

    override fun openUrl(url: String) {
        opened += url
    }

    override fun openSignIn(url: String, onCancelled: () -> Unit) {
        opened += url
    }

    @Composable
    override fun WebContent(url: String, token: String?, modifier: Modifier, reading: PageReading?) {
        LaunchedEffect(url) { loaded += url }
    }
}

private class NextServer(var app: String = NotConnected, var instructions: String = Followed) {
    val requests = CopyOnWriteArrayList<String>()
    var refusal: String? = null
    var failing = false
    var extensionsAnswer = CompletableDeferred(HttpStatusCode.OK)

    val engine = MockEngine { request ->
        val path = request.url.encodedPath
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val changes = request.method != HttpMethod.Get

        requests += "${request.method.value} $path ${request.body.toByteArray().decodeToString()}".trim()

        val refused = refusal

        when {
            changes && refused != null -> respond("""{"error":"refused","message":"$refused"}""", HttpStatusCode.Conflict, json)
            path.endsWith("/artefacts-app/connect") -> respond("""{"authorize_url":"$Origin/oauth/authorize","sign_in":"s1"}""", HttpStatusCode.OK, json)
            path.endsWith("/integrations/oauth/s1") -> respond("""{"state":"connected"}""", HttpStatusCode.OK, json)
            changes -> respond("", HttpStatusCode.NoContent)
            path.endsWith("/artefacts-app") && failing -> respond("""{"error":"internal","message":"Try again."}""", HttpStatusCode.InternalServerError, json)
            path.endsWith("/artefacts-app") -> respond(app, HttpStatusCode.OK, json)
            path.endsWith("/instructions") -> respond(instructions, HttpStatusCode.OK, json)
            path.endsWith("/nodes") -> respond(FollowingNodes, HttpStatusCode.OK, json)
            path.endsWith("/artifacts") -> respond(Card, HttpStatusCode.OK, json)
            path.endsWith("/experiments") -> respond(EnabledExperiments, HttpStatusCode.OK, json)
            path.endsWith("/extensions") -> respond("""{"generated_ui":true,"rich_markdown":true,"mycelium_tools":true}""", extensionsAnswer.await(), json)
            else -> respond("[]", HttpStatusCode.OK, json)
        }
    }

    fun sent(start: String) = requests.filter { it.startsWith(start) }
}

@OptIn(ExperimentalTestApi::class)
class MyceliumNextTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val server = NextServer()
    private val platform = NextPlatform()
    private val store by lazy { Store(MyceliumApi("https://mycelium.test", "token", server.engine), scopes.create()) }

    private fun show(app: String, content: @Composable () -> Unit = { MyceliumNextSettings(store) }) {
        server.app = app

        rule.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalPlatform provides platform) {
                    Column(Modifier.verticalScroll(rememberScrollState())) { content() }
                }
            }
        }
    }

    private fun await(text: String) = rule.waitUntil(5_000) { rule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }

    private fun count(text: String) = rule.onAllNodesWithText(text).fetchSemanticsNodes().size

    private fun openMenu() = rule.onNodeWithContentDescription("More for Artefacts").performClick()

    private fun confirm(text: String) = rule.onAllNodesWithText(text).onLast().performClick()

    @Test
    fun aRefusedAddressShowsTheServersErrorAtTheFieldAndConnectWorksAgain() {
        server.refusal = "Enter the address of Artefacts, for example https://artefacts.example.com."
        show(NotConnected)
        await("Connect")

        rule.onNodeWithText("Connect").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Address. Error: ${server.refusal}").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Connect").performClick()
        rule.waitUntil(5_000) { server.sent("POST /api/v1/artefacts-app/connect").size == 2 }
    }

    @Test
    fun connectOpensTheSignInAndShowsTheCountsOnceItFinishes() {
        show(NotConnected)
        await("Connect")

        rule.onNode(hasSetTextAction()).performTextInput(Origin)
        server.app = Ready
        rule.onNodeWithText("Connect").performClick()

        await("Move to Artefacts")
        assertEquals(listOf("$Origin/oauth/authorize"), platform.opened.toList())
        assertEquals("""POST /api/v1/artefacts-app/connect {"origin":"$Origin"}""", server.sent("POST").single())
        assertEquals(4, count("Ready to move"))
    }

    @Test
    fun cancellingTheMoveDialogChangesNothing() {
        show(Ready)
        await("Move to Artefacts")

        rule.onNodeWithText("Move to Artefacts").performClick()
        confirm("Cancel")

        rule.waitForIdle()
        assertEquals(0, count("Move to Artefacts?"))
        assertTrue(server.requests.none { !it.startsWith("GET") }, "${server.requests}")
    }

    @Test
    fun confirmingTheMoveShowsItRunningAtOnce() {
        show(Ready)
        await("Move to Artefacts")

        rule.onNodeWithText("Move to Artefacts").performClick()
        confirm("Move to Artefacts")

        await("Cancel")
        assertEquals(4, count("Waiting"))
        rule.waitUntil(5_000) { server.sent("POST /api/v1/artefacts-app/move").size == 1 }
    }

    @Test
    fun aRunningMoveShowsEachRowAndCanBeCancelled() {
        show(Moving)
        await("Importing")

        assertEquals(1, count("Imported"))
        assertEquals(2, count("Waiting"))
        rule.onNodeWithContentDescription("Importing Knowledge pages").assertExists()
        rule.onNodeWithText("Cancel").performClick()

        await("Move to Artefacts")
        rule.waitUntil(5_000) { server.sent("DELETE /api/v1/artefacts-app/move").size == 1 }
    }

    @Test
    fun theMenuBeforeAMoveOnlyDisconnects() {
        show(Ready)
        await("Move to Artefacts")

        openMenu()

        rule.onNodeWithText("Disconnect").assertExists()
        assertEquals(0, count("Go back to Mycelium's copies"))
        assertEquals(0, count("Import again"))
    }

    @Test
    fun theMenuOffersGoingBackWhileMyceliumIsReadOnly() {
        show(ReadyReadOnly)
        await("Move to Artefacts")

        openMenu()

        rule.onNodeWithText("Go back to Mycelium's copies").assertExists()
        rule.onNodeWithText("Disconnect").assertExists()
    }

    @Test
    fun whileInUseItOpensArtefactsAndListsWhatWasNotImported() {
        show(InUse)
        await(SinceLine)

        rule.onNodeWithText("Open Artefacts").performClick()
        assertEquals(listOf("$Origin/"), platform.opened.toList())
        rule.onNodeWithText("Open in Artefacts").assertExists()
        rule.onNodeWithText("1 not imported: too large").performClick()
        rule.onNodeWithText("Release notes: too large").assertExists()
        openMenu()
        rule.onNodeWithText("Import again").assertExists()
        rule.onNodeWithText("Go back to Mycelium's copies").assertExists()
        assertEquals(0, count("Disconnect"))
    }

    @Test
    fun goingBackAsksFirst() {
        show(InUse)
        await(SinceLine)

        openMenu()
        rule.onNodeWithText("Go back to Mycelium's copies").performClick()
        rule.onNodeWithText("Go back to Mycelium's copies?").assertExists()
        confirm("Cancel")
        rule.waitForIdle()
        assertTrue(server.sent("POST").isEmpty())

        openMenu()
        rule.onNodeWithText("Go back to Mycelium's copies").performClick()
        confirm("Go back")

        await("Move to Artefacts")
        rule.waitUntil(5_000) { server.sent("POST /api/v1/artefacts-app/go-back").size == 1 }
    }

    @Test
    fun aRefusedActionPutsThePageBackAndCanBeTriedAgain() {
        server.refusal = "The move to Artefacts is running. Wait until it finishes, or cancel it."
        show(InUse)
        await(SinceLine)

        openMenu()
        rule.onNodeWithText("Go back to Mycelium's copies").performClick()
        confirm("Go back")

        rule.waitUntil(5_000) { store.retryable.value != null }
        await(SinceLine)
        assertEquals(server.refusal, store.problem.value)

        server.refusal = null
        runBlocking { store.retryProblem() }

        await("Move to Artefacts")
    }

    @Test
    fun aFailedMoveShowsWhyAndTriesAgain() {
        show(Failed)
        await("Artefacts restarted during the import. Nothing changed in Mycelium. Try again.")

        rule.onNodeWithText("Try again").performClick()

        rule.waitUntil(5_000) { server.sent("POST /api/v1/artefacts-app/move").size == 1 }
    }

    @Test
    fun aRefusedSignInOffersToConnectAgain() {
        show(SignInNeeded)
        await("Artefacts no longer accepts Mycelium.")

        rule.onNodeWithText("Connect again").performClick()

        rule.waitUntil(5_000) { server.sent("POST /api/v1/artefacts-app/connect").isNotEmpty() }
    }

    @Test
    fun importNoLongerOffersToAllowChangesHere() {
        show(Ready) { ImportSettings(store) }
        await("Claude chats")

        assertEquals(0, count("Allow changes here"))
    }

    @Test
    fun instructionsAreReadOnlyAndOpenInArtefacts() {
        runBlocking { store.refresh() }
        show(InUse) { InstructionsSettings(store) }
        await("Open in Artefacts")

        assertEquals(0, rule.onAllNodes(hasSetTextAction()).fetchSemanticsNodes().size)
        rule.onNodeWithText("edited 30 Dec, 14:20 UTC").assertExists()
        rule.onNodeWithText("14:20 UTC").assertExists()
        rule.onNodeWithText("Open in Artefacts").performClick()
        assertEquals(listOf("$Origin/pages/g"), platform.opened.toList())
    }

    @Test
    fun theInstructionsPageAppearsInOnePieceSoNothingMovesWhileItLoads() {
        runBlocking { store.refresh() }
        server.extensionsAnswer = CompletableDeferred()
        show(InUse) { InstructionsSettings(store) }
        rule.waitUntil(5_000) { server.sent("GET /api/v1/extensions").isNotEmpty() }
        rule.waitForIdle()

        assertEquals(0, count("Node synchronisation"))

        server.extensionsAnswer.complete(HttpStatusCode.OK)
        await("Node synchronisation")

        rule.onNodeWithText("Open in Artefacts").assertExists()
        rule.onNodeWithText("Mycelium extensions").assertExists()
    }

    @Test
    fun theInstructionsStillShowWhenTheExtensionsCannotBeRead() {
        runBlocking { store.refresh() }
        server.extensionsAnswer = CompletableDeferred(HttpStatusCode.InternalServerError)
        show(InUse) { InstructionsSettings(store) }

        await("Open in Artefacts")
        await("Node synchronisation")
    }

    private fun shell(route: Route, shown: NextPlatform) {
        server.app = InUse
        runBlocking {
            store.refresh()
            store.refreshArtefactsApp()
            store.refreshArtifacts()
        }

        rule.setContent {
            MyceliumTheme(true) {
                Shell(store, shown, Me("u1", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route)
            }
        }
    }

    @Test
    fun anArtefactOpensItsArtefactsAddressWithoutReadingTheOldContent() {
        shell(Route.Artefact("p1"), platform)

        rule.waitUntil(5_000) { OpenUrl in platform.loaded }
        assertTrue(server.requests.none { "/content" in it || "/comments" in it }, "${server.requests}")
    }

    @Test
    fun theArtefactsTabOpensArtefactsWhileItIsInUse() {
        shell(Route.Artifacts(), platform)

        rule.waitUntil(5_000) { "$Origin/" in platform.loaded }
    }

    @Test
    fun theSidebarWhileInUseOnlyLinksToAllArtefacts() {
        shell(Route.Artifacts(), platform)
        await("All artefacts")

        assertEquals(0, count("Collections"))
        assertEquals(0, count("New collection"))
        assertEquals(0, count("Search"))
        assertTrue(server.requests.none { "/knowledge" in it }, "${server.requests}")
    }

    @Test
    fun aKnowledgePageOpensArtefactsWhileItIsInUse() {
        shell(Route.KnowledgePage("k1"), platform)

        rule.waitUntil(5_000) { "$Origin/" in platform.loaded }
        assertTrue(server.requests.none { "/knowledge" in it }, "${server.requests}")
    }

    @Test
    fun anInstructionsPageShowsTheReadOnlyInstructionsWhileArtefactsIsInUse() {
        shell(Route.InstructionsPage("global"), platform)
        await("Open in Artefacts")

        rule.onNodeWithContentDescription("Global instructions").assert(!hasSetTextAction())
    }

    @Test
    fun aFailedReloadKeepsTheArtefactsTabOnArtefacts() {
        val reopened = Channel<Unit>(Channel.UNLIMITED)
        val streaming = Store(MyceliumApi("https://mycelium.test", "token", server.engine), scopes.create(), stream = { onOpen ->
            flow {
                onOpen()

                for (again in reopened) {
                    onOpen()
                }
            }
        })
        server.app = InUse

        rule.setContent {
            MyceliumTheme(true) {
                Shell(streaming, platform, Me("u1", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Artifacts())
            }
        }
        streaming.start()
        rule.waitUntil(5_000) { "$Origin/" in platform.loaded }

        server.failing = true
        val read = server.sent("GET /api/v1/artefacts-app").size
        reopened.trySend(Unit)
        rule.waitUntil(5_000) { server.sent("GET /api/v1/artefacts-app").size > read }
        rule.waitForIdle()

        assertEquals(true, streaming.state.value.artefactsApp?.inUse)
        assertEquals(0, count("New artefact"))
    }

    @Test
    fun aFailedImportAgainStillShowsWhatArtefactsHolds() {
        show(InUse)
        await(SinceLine)

        openMenu()
        rule.onNodeWithText("Import again").performClick()
        await("Waiting")
        server.app = ImportAgainFailed
        store.receive(StreamMessage.ArtefactsAppChanged)

        await("Try again")
        rule.onNodeWithText("Artefacts restarted during the import. Nothing changed in Mycelium. Try again.").assertExists()
        assertEquals(3, count("Imported"))
        rule.onNodeWithText("Open in Artefacts").assertExists()
        assertEquals(0, count("Ready to move"))
    }

    private fun ComposeUiTest.nothingScrollsSideways() {
        for (node in onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.HorizontalScrollAxisRange)).fetchSemanticsNodes()) {
            assertEquals(0f, node.config[SemanticsProperties.HorizontalScrollAxisRange].maxValue(), "something scrolls sideways")
        }
    }

    private fun render(name: String, app: String, texts: List<String>, instructions: Boolean = false) {
        for (width in listOf(360, 1280)) {
            runDesktopComposeUiTest(width = width, height = 900) {
                val server = NextServer(app)
                val store = Store(MyceliumApi("https://mycelium.test", "token", server.engine), scopes.create())

                if (instructions) {
                    runBlocking { store.refresh() }
                }

                setContent {
                    MyceliumTheme(true) {
                        Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent).padding(16.dp)) {
                            Column(Modifier.verticalScroll(rememberScrollState())) {
                                if (instructions) {
                                    InstructionsSettings(store)
                                } else {
                                    MyceliumNextSettings(store)
                                }
                            }
                        }
                    }
                }
                waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(texts.first()).fetchSemanticsNodes().isNotEmpty() }

                nothingScrollsSideways()
                textIsWhole(texts)
                saveShot("$name-$width", ReportFolder)
            }
        }
    }

    @Test
    fun notConnectedFitsAPhoneAndALaptop() = render("not-connected", NotConnected, listOf("Connect", "Address"))

    @Test
    fun readyToMoveFitsAPhoneAndALaptop() = render("ready", Ready, listOf("Move to Artefacts", "Knowledge pages", "Ready to move"))

    @Test
    fun movingFitsAPhoneAndALaptop() = render("moving", Moving, listOf("Cancel", "Knowledge pages", "Importing", "Waiting"))

    @Test
    fun inUseFitsAPhoneAndALaptop() = render("in-use", InUse, listOf(SinceLine, "Open Artefacts", "Knowledge pages", "1 not imported: too large", "Open in Artefacts"))

    @Test
    fun aFailedMoveFitsAPhoneAndALaptop() = render("failed", Failed, listOf("Try again", "Move to Artefacts"))

    @Test
    fun aRefusedSignInFitsAPhoneAndALaptop() = render("sign-in-needed", SignInNeeded, listOf("Connect again", "Artefacts no longer accepts Mycelium."))

    @Test
    fun followedInstructionsFitAPhoneAndALaptop() = render("instructions", InUse, listOf("Open in Artefacts", "Global instructions", "Node synchronisation"), instructions = true)
}
