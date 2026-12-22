package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.http.HttpStatusCode
import kotlinx.coroutines.runBlocking
import mycelium.Connection
import mycelium.DeviceInfo
import mycelium.Platform
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.After
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertTrue

private const val Archivist = """{"id":"archivist","name":"Archivist","state":"idle","session_count":1,"conversation_id":"c-archivist","created_at":"2026-10-22T10:00:00Z"}"""

private object SubtitlePlatform : Platform {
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

@OptIn(ExperimentalTestApi::class)
class SubtitleScreensRenderTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun store(assistants: String): Store {
        val plane = FakeControlPlane { _, path, _ ->
            when {
                path.endsWith("/experiments") -> HttpStatusCode.OK to EnabledExperiments
                path.endsWith("/assistants") -> HttpStatusCode.OK to assistants
                path.endsWith("/assistants/archivist") -> HttpStatusCode.OK to Archivist
                path.endsWith("/events") || path.endsWith("/queue") || path.endsWith("/nodes") || path.endsWith("/conversations") || path.endsWith("/artifacts") || path.endsWith("/issue-views") || path.endsWith("/group-issue-types") || path.endsWith("/schedules") -> HttpStatusCode.OK to "[]"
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

    private fun render(width: Int, route: Route, name: String, waitFor: String, assistants: String = "[]") = runDesktopComposeUiTest(width = width, height = 900) {
        val store = store(assistants)

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600)) {
                MyceliumTheme(true) { Shell(store, SubtitlePlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) }
            }
        }
        waitUntil(timeoutMillis = 5_000) { store.state.value.connected }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(waitFor, substring = true).fetchSemanticsNodes().isNotEmpty() }
        saveShot("subtitles-$name-$width")
        textIsWhole(listOf(waitFor))
        noReconnectingBanner()
    }

    private fun ComposeUiTest.noReconnectingBanner() {
        assertTrue(onAllNodesWithText("Reconnecting to the server").fetchSemanticsNodes().isEmpty(), "the render is not connected")
    }

    private fun everyWidth(route: Route, name: String, waitFor: String, assistants: String = "[]") {
        for (width in listOf(360, 1280)) {
            render(width, route, name, waitFor, assistants)
        }
    }

    @Test
    fun anEmptyArtefactListIsOneLine() = everyWidth(Route.Artifacts, "empty-artefacts", "No artefacts.")

    @Test
    fun anEmptyAssistantListIsOneLine() = everyWidth(Route.Assistants, "empty-assistants", "No assistants.")

    @Test
    fun anEmptyIssueListIsOneLine() = everyWidth(Route.Issues, "empty-issues", "No issues yet.")

    @Test
    fun theNewAssistantDialogHasNoIntroLines() = everyWidth(Route.NewAssistant, "assistant-new", "Create")

    @Test
    fun assistantSettingsSectionsHaveNoIntroLines() = everyWidth(Route.AssistantSettings("archivist"), "assistant-settings", "Instructions", Archivist.let { "[$it]" })

    @Test
    fun theNewIssueFormHasNoAssistantsLine() = everyWidth(Route.NewIssue, "new-issue", "New issue")
}
