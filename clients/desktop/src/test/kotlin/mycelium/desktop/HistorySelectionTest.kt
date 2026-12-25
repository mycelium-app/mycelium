package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.graphics.toAwtImage
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.runDesktopComposeUiTest
import java.io.File
import javax.imageio.ImageIO
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.semantics.SemanticsProperties
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CopyOnWriteArraySet
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import mycelium.Connection
import mycelium.DeviceInfo
import mycelium.Platform
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.ArchiveScreen
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.Rule

private const val Node = "aaaaaaaa-0000-0000-0000-000000000001"

private const val NodesJson = """[{"id":"$Node","name":"laptop","hostname":"laptop","os":"linux","arch":"x86_64","version":"0.1.0","online":true,"draining":false,
"agents":[{"agent":"claude","version":"2.1.308","available":true}],"logins":[]}]"""

private fun conversation(id: String, title: String, archived: Boolean, day: Int) =
    """{"id":"$id","owner":"u","node_id":"$Node","agent":"claude","cwd":"/home/sam/projects/okapi","title":"$title","status":"done",
"acp_session_id":null,"mode":null,"model":null,"created_at":"2026-10-${day}T10:00:00Z","updated_at":"2026-10-${day}T10:00:00Z","archived_at":${if (archived) "\"2026-10-${day}T10:00:00Z\"" else "null"}}"""

private val Titles = mapOf("c1" to "Plan the rollout", "c2" to "Scratch notes", "c3" to "Tidy the docs", "c4" to "Ship the release")

private val ArchivedJson = "[" + listOf(conversation("c1", "Plan the rollout", true, 24), conversation("c2", "Scratch notes", true, 23), conversation("c3", "Tidy the docs", true, 22)).joinToString(",") + "]"

private val CurrentJson = "[" + conversation("c4", "Ship the release", false, 25) + "]"

private val UsageJson = "[" + Titles.keys.joinToString(",") { """{"key":"$it","name":"","turns":2,"reported_turns":2,"input_tokens":100,"output_tokens":50,"cost_usd":0.1,"cost_estimated":false}""" } + "]"

private object Desktop : Platform {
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
class HistorySelectionTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val patched = CopyOnWriteArrayList<String>()
    private val deleted = CopyOnWriteArrayList<String>()
    private val refused = CopyOnWriteArraySet<String>()
    private var answers = CompletableDeferred(Unit)

    private fun store(): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val id = path.substringAfterLast('/')

            if (path.startsWith("/api/v1/conversations/") && (request.method == HttpMethod.Patch || request.method == HttpMethod.Delete)) {
                val calls = if (request.method == HttpMethod.Patch) patched else deleted
                calls += id
                answers.await()

                if (id in refused) {
                    return@MockEngine respond("""{"error":"busy","message":"This conversation is busy."}""", HttpStatusCode.Conflict, json)
                }

                return@MockEngine when (request.method) {
                    HttpMethod.Delete -> respond("", HttpStatusCode.NoContent)
                    else -> respond(conversation(id, Titles.getValue(id), archived = id == "c4", day = 20), HttpStatusCode.OK, json)
                }
            }

            val body = when {
                path.endsWith("/activity/conversations") -> UsageJson
                path.endsWith("/nodes") -> NodesJson
                path.endsWith("/conversations") && request.url.parameters["archived"] == "true" -> ArchivedJson
                path.endsWith("/conversations") -> CurrentJson
                path.endsWith("/imports/jobs") || path.endsWith("/imports") -> "[]"
                listOf("/groups", "/projects", "/group-issues", "/assistants", "/chat-tool-servers", "-proposals", "-access-requests").any { path.endsWith(it) } -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, json)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking { store.refresh() }

        return store
    }

    private fun showHistory() {
        val store = store()
        rule.setContent { MyceliumTheme(true) { Shell(store, Desktop, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Archive) } }
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Open Scratch notes").fetchSemanticsNodes().isNotEmpty() }
    }

    private fun shows(text: String) = rule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()

    private fun opens(title: String) = rule.onAllNodesWithContentDescription("Open $title").fetchSemanticsNodes().isNotEmpty()

    private fun segment(label: String) = rule.onNode(hasText(label) and SemanticsMatcher.keyIsDefined(SemanticsProperties.StateDescription))

    private fun showArchivedOnly() {
        segment("Archived").performClick()
        rule.waitUntil(5_000) { !opens("Ship the release") }
    }

    @Test
    fun aRowCheckboxSelectsWithoutOpeningAndTheRowStillOpensTheConversation() {
        val store = store()
        val opened = mutableListOf<String>()
        rule.setContent {
            MyceliumTheme(true) {
                val state by store.state.collectAsState()
                ArchiveScreen(store, state) { opened += it }
            }
        }
        rule.waitUntil(5_000) { opens("Scratch notes") }

        rule.onNodeWithContentDescription("Select Scratch notes").performClick()

        rule.onNodeWithText("1 selected").assertExists()
        assertEquals(emptyList(), opened)

        rule.onNodeWithContentDescription("Open Scratch notes").performClick()

        assertEquals(listOf("c2"), opened)
    }

    @Test
    fun selectAllUnderTheArchivedFilterSelectsOnlyTheArchivedRowsAndSurvivesChangingTheFilter() {
        showHistory()
        showArchivedOnly()

        rule.onNodeWithContentDescription("Select all shown").performClick()

        rule.onNodeWithText("3 selected").assertExists()
        rule.onNodeWithText("Restore").assertExists()
        rule.onAllNodesWithText("Archive").fetchSemanticsNodes().let { assertEquals(0, it.size) }

        segment("All").performClick()
        rule.waitUntil(5_000) { opens("Ship the release") }

        rule.onNodeWithText("3 selected").assertExists()
    }

    @Test
    fun escapeAndTheClearButtonClearTheSelection() {
        showHistory()
        rule.onNodeWithContentDescription("Select Scratch notes").performClick()

        rule.onNodeWithContentDescription("Clear selection").performClick()

        rule.waitUntil(5_000) { !shows("1 selected") }
    }

    @Test
    fun aBulkRestoreRemovesTheRowsAtOnceAndARefusedRowComesBackWithRetryForThatRowOnly() {
        refused += "c2"
        showHistory()
        showArchivedOnly()
        rule.onNodeWithContentDescription("Select all shown").performClick()

        rule.onNodeWithText("Restore").performClick()

        rule.waitUntil(5_000) { shows("Could not restore Scratch notes. This conversation is busy.") }
        assertEquals(setOf("c1", "c2", "c3"), patched.toSet())
        assertEquals(false, opens("Plan the rollout"))
        assertEquals(false, opens("Tidy the docs"))
        assertEquals(true, opens("Scratch notes"))
        assertEquals(false, shows("3 selected"))

        refused.clear()
        patched.clear()
        rule.onNodeWithText("Try again").performClick()

        rule.waitUntil(5_000) { !opens("Scratch notes") }
        assertEquals(listOf("c2"), patched.toList())
        assertEquals(false, shows("Could not restore Scratch notes. This conversation is busy."))
    }

    @Test
    fun whileTheCallsAreOpenTheRowsAreGoneAndTheBarSaysWhatIsRunning() {
        answers = CompletableDeferred()
        showHistory()
        showArchivedOnly()
        rule.onNodeWithContentDescription("Select all shown").performClick()

        rule.onNodeWithText("Restore").performClick()

        rule.waitUntil(5_000) { shows("Restoring 3") }
        assertEquals(false, opens("Plan the rollout"))
        assertEquals(false, opens("Scratch notes"))

        answers.complete(Unit)

        rule.waitUntil(5_000) { !shows("Restoring 3") }
        assertEquals(setOf("c1", "c2", "c3"), patched.toSet())
    }

    @Test
    fun aBulkDeleteAsksOnceNamingHowManyAndARefusedRowComesBack() {
        refused += "c2"
        showHistory()
        rule.onNodeWithContentDescription("Select Plan the rollout").performClick()
        rule.onNodeWithContentDescription("Select Scratch notes").performClick()

        rule.onNodeWithText("Delete").performClick()
        rule.onNodeWithText("Delete 2 conversations?").assertExists()
        assertEquals(emptyList(), deleted)
        rule.onNodeWithText("Delete 2 conversations").performClick()

        rule.waitUntil(5_000) { shows("Could not delete Scratch notes. This conversation is busy.") }
        assertEquals(setOf("c1", "c2"), deleted.toSet())
        assertEquals(false, opens("Plan the rollout"))
        assertEquals(true, opens("Scratch notes"))
        rule.onNodeWithText("Try again").assertExists()
    }

    private fun render(width: Int) = runDesktopComposeUiTest(width = width, height = 800) {
        val store = store()
        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600)) {
                MyceliumTheme(true) { Shell(store, Desktop, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Archive) }
            }
        }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Open Scratch notes").fetchSemanticsNodes().isNotEmpty() }
        save("idle-$width")

        onNodeWithContentDescription("Select Plan the rollout").performClick()
        onNodeWithContentDescription("Select Tidy the docs").performClick()
        save("selecting-$width")

        answers = CompletableDeferred()
        onNodeWithText("Restore").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Restoring 2").fetchSemanticsNodes().isNotEmpty() }
        save("restoring-$width")
        answers.complete(Unit)
    }

    private fun ComposeUiTest.save(name: String) {
        waitForIdle()
        val out = File("build/screens/history-selection/$name.png")
        out.parentFile.mkdirs()
        ImageIO.write(onAllNodes(isRoot()).onLast().captureToImage().toAwtImage(), "png", out)
    }

    @Test
    fun rendersTheSelectionAtDesktopWidth() = render(1280)

    @Test
    fun rendersTheSelectionAtPhoneWidth() = render(360)
}
