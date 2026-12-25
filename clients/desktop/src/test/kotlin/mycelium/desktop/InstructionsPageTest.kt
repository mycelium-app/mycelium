package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.graphics.asSkiaBitmap
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.http.HttpStatusCode
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.AssistantSection
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.jetbrains.skia.EncodedImageFormat
import org.junit.After
import org.junit.Rule
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val Before = "Desktop apps update themselves."
private const val After = "Desktop apps never update themselves: Nix installs them."
private const val Body = "## Releasing\n\n- Release a project's work as one combined release.\n- Hedge every release: tag once the changed specs pass, then run the full suites while CI publishes.\n- $Before\n\n## Design\n\n- A new feature with visible UI gets two or three variants side by side.\n- A container with rounded corners never carries a border."
private const val Change = "Removed: $Before Added: $After"
private const val PageGroups = """[{"id":"g-slop","name":"Slop","created_at":"2026-10-01T10:00:00Z"},{"id":"g-infra","name":"Infrastructure","created_at":"2026-10-02T10:00:00Z"}]"""

private fun quoted(text: String) = JsonPrimitive(text).toString()

@OptIn(ExperimentalTestApi::class)
class InstructionsPageTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()
    private val requests = java.util.concurrent.CopyOnWriteArrayList<Pair<String, String>>()

    @Volatile
    private var body = Body

    @Volatile
    private var waiting = true

    @Volatile
    private var refuseSave = false

    @Volatile
    private var chosenLayer: String? = null

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun archivist() = """{"id":"archivist","name":"Archivist","state":"idle","session_count":1,"instructions":"Keep the notes tidy.",${chosenLayer?.let { "\"instructions_layer\":\"$it\"," }.orEmpty()}"created_at":"2026-10-22T10:00:00Z"}"""

    private fun page(): String {
        val proposal = """{"id":"p1","author_name":"Harbour owner","created_at":"2026-10-24T23:12:00Z","reason":"The updater does not fit Nix.","quote":"cant have self-updater bc nix","old_text":${quoted(Body)},"new_text":${quoted(Body.replace(Before, After))}}"""

        return """{"id":"instructions:g-slop","collection_id":"instructions","title":"Slop","body":${quoted(body)},"edited_by":"You","edited_at":"2026-10-24T21:40:00Z","proposals":[${if (waiting) proposal else ""}]}"""
    }

    private fun store(): Store {
        val plane = FakeControlPlane { method, path, sent ->
            requests += "$method $path" to sent

            when {
                path.endsWith("/experiments") -> HttpStatusCode.OK to EnabledExperiments
                path.endsWith("/proposals/p1/accept") -> {
                    body = body.replace(Before, After)
                    waiting = false
                    HttpStatusCode.OK to page()
                }
                path.endsWith("/proposals/p1/decline") -> {
                    waiting = false
                    HttpStatusCode.OK to page()
                }
                path.endsWith("/knowledge/pages/instructions:g-slop") && method == "PATCH" -> if (refuseSave) {
                    HttpStatusCode.Conflict to """{"error":"instructions_overlap","message":"A newer change edits the same lines."}"""
                } else {
                    body = Json.parseToJsonElement(sent).jsonObject.getValue("body").jsonPrimitive.content
                    HttpStatusCode.OK to page()
                }
                path.endsWith("/knowledge/pages/instructions:g-slop") -> HttpStatusCode.OK to page()
                path.endsWith("/knowledge/collections") -> HttpStatusCode.OK to """[{"id":"k1","name":"Handbook","kind":"pages","pages":[]},{"id":"instructions","name":"Instructions","kind":"instructions","pages":[{"id":"global","title":"Global","edited_at":"2026-10-20T08:00:00Z"},{"id":"g-slop","title":"Slop","edited_at":"2026-10-24T21:40:00Z"},{"id":"assistant:archivist","title":"Archivist","edited_at":"2026-10-14T09:14:00Z"}]}]"""
                path.endsWith("/instructions") -> HttpStatusCode.OK to """{"source":null,"revision":"abc","layers":[]}"""
                path.endsWith("/extensions") -> HttpStatusCode.OK to """{"generated_ui":true,"rich_markdown":true,"mycelium_tools":true}"""
                path.endsWith("/assistants/archivist") && method == "PATCH" -> {
                    chosenLayer = Json.parseToJsonElement(sent).jsonObject["instructions_layer"]?.jsonPrimitive?.content
                    HttpStatusCode.OK to archivist()
                }
                path.endsWith("/assistants/archivist") -> HttpStatusCode.OK to archivist()
                path.endsWith("/assistants") -> HttpStatusCode.OK to "[${archivist()}]"
                path.endsWith("/groups") -> HttpStatusCode.OK to PageGroups
                path.endsWith("/nodes") || path.endsWith("/conversations") || path.substringAfterLast("/") in ListEndpoints -> HttpStatusCode.OK to "[]"
                else -> HttpStatusCode.OK to "{}"
            }
        }
        val store = Store(MyceliumApi(plane.baseUrl, "token"), scopes.create())

        planes += plane
        runBlocking { store.refresh() }
        store.start()

        return store
    }

    private fun shell(route: Route, width: Int = 1280, then: ComposeUiTest.() -> Unit) = runDesktopComposeUiTest(width = width, height = 900) {
        val store = store()
        val platform = SwarmPlatform()

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600)) {
                MyceliumTheme(true) { Shell(store, platform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) }
            }
        }
        then()
    }

    private fun ComposeUiTest.waitForText(text: String) = waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }

    private fun ComposeUiTest.waitForDescription(text: String) = waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription(text).fetchSemanticsNodes().isNotEmpty() }

    private fun ComposeUiTest.snap(name: String) {
        waitForIdle()

        val bytes = org.jetbrains.skia.Image.makeFromBitmap(onAllNodes(isRoot()).onLast().captureToImage().asSkiaBitmap()).encodeToData(EncodedImageFormat.PNG)!!.bytes
        val out = File("build/screens/206-$name.png")

        out.parentFile.mkdirs()
        out.writeBytes(bytes)
    }

    @Test
    fun aProposalShowsInItsPlaceWithItsAuthorTimeAndThePersonsWords() = shell(Route.InstructionsPage("g-slop")) {
        waitForDescription(Change)

        onNodeWithText("Harbour owner proposes").assertExists()
        onNodeWithText("24 Oct 23:12 UTC").assertExists()
        onNodeWithText("You said: “cant have self-updater bc nix”").assertExists()
        onNodeWithText("Used by every Slop conversation · edited 24 Oct 21:40 UTC by you").assertExists()
    }

    @Test
    fun acceptingAProposalUpdatesThePageAndLeavesNoProposal() = shell(Route.InstructionsPage("g-slop")) {
        waitForDescription("Accept the edit Harbour owner proposes")
        onNodeWithContentDescription("Accept the edit Harbour owner proposes").performScrollTo().performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Harbour owner proposes").fetchSemanticsNodes().isEmpty() }
        onNodeWithText(After, substring = true).assertExists()
        assertEquals(0, onAllNodesWithText(Before, substring = true).fetchSemanticsNodes().size)
    }

    @Test
    fun decliningAProposalRemovesItAndKeepsTheText() = shell(Route.InstructionsPage("g-slop")) {
        waitForDescription("Decline the edit Harbour owner proposes")
        onNodeWithContentDescription("Decline the edit Harbour owner proposes").performScrollTo().performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Harbour owner proposes").fetchSemanticsNodes().isEmpty() }
        onNodeWithText(Before, substring = true).assertExists()
        assertEquals(0, onAllNodesWithText(After, substring = true).fetchSemanticsNodes().size)
    }

    @Test
    fun typingBesideAProposalSavesTheWholePageOnItsOwn() = shell(Route.InstructionsPage("g-slop")) {
        waitForDescription(Change)
        onAllNodesWithContentDescription("Slop instructions").onFirst().performTextReplacement("## Releasing\n\n- Release often.")

        waitUntil(timeoutMillis = 10_000) { requests.any { it.first.startsWith("PATCH") } }
        waitForText("Saved")

        val sent = Json.parseToJsonElement(requests.first { it.first.startsWith("PATCH") }.second).jsonObject
        assertEquals("## Releasing\n\n- Release often.\n- $Before" + Body.substringAfter(Before), sent.getValue("body").jsonPrimitive.content)
        assertEquals(Body, sent.getValue("base").jsonPrimitive.content)
        onNodeWithContentDescription(Change).assertExists()
    }

    @Test
    fun aRefusedSaveKeepsTheTextAndSaysWhy() = shell(Route.InstructionsPage("g-slop")) {
        refuseSave = true
        waitForDescription(Change)
        onAllNodesWithContentDescription("Slop instructions").onFirst().performTextReplacement("## Releasing often")

        waitUntil(timeoutMillis = 10_000) { onAllNodesWithText("A newer change edits the same lines.").fetchSemanticsNodes().isNotEmpty() }
        onNodeWithText("Not saved").assertExists()
        onNodeWithText("## Releasing often").assertExists()
    }

    @Test
    fun settingsInstructionsOpensThePage() = shell(Route.Settings) {
        waitForText("Instructions")
        onAllNodesWithText("Instructions").onFirst().performClick()
        waitForDescription("Open the Slop instructions")
        onNodeWithContentDescription("Open the Slop instructions").performClick()

        waitForText("Used by every Slop conversation · edited 24 Oct 21:40 UTC by you")
    }

    @Test
    fun thePickerChangesTheAssistantsPageAndOpenGoesToIt() = shell(Route.AssistantSettings("archivist", AssistantSection.Instructions)) {
        waitForText("Instructions collection · edited 14 Oct 09:14 UTC")
        onNodeWithContentDescription("Change the instructions page").performClick()
        waitForText("Slop")
        onNodeWithText("Slop").performClick()

        waitForText("Instructions collection · edited 24 Oct 21:40 UTC")
        assertEquals("""{"instructions_layer":"g-slop"}""", requests.first { it.first == "PATCH /api/v1/assistants/archivist" }.second)

        onNodeWithContentDescription("Open the Slop instructions").performClick()
        waitForText("Used by every Slop conversation and by Archivist · edited 24 Oct 21:40 UTC by you")
    }

    @Test
    fun thePageAndThePickerRenderAtPhoneAndDesktopWidth() {
        for (width in listOf(360, 1280)) {
            shell(Route.InstructionsPage("g-slop"), width) {
                waitForDescription(Change)
                snap("instructions-page-$width")
            }

            shell(Route.AssistantSettings("archivist", AssistantSection.Instructions), width) {
                waitForText("Instructions collection · edited 14 Oct 09:14 UTC")
                snap("assistant-instructions-$width")
            }

            shell(Route.Settings, width) {
                waitForText("Instructions")
                onAllNodesWithText("Instructions").onFirst().performScrollTo().performClick()
                waitForDescription("Open the Slop instructions")
                snap("settings-instructions-$width")
            }
        }

        assertTrue(File("build/screens/206-instructions-page-360.png").length() > 5_000)
    }
}
