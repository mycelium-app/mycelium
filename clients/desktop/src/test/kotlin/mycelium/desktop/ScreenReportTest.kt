package mycelium.desktop

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.toComposeImageBitmap
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import java.awt.Color as AwtColor
import java.awt.image.BufferedImage
import java.io.ByteArrayInputStream
import java.util.concurrent.CopyOnWriteArrayList
import javax.imageio.ImageIO
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import mycelium.Platform
import mycelium.api.MyceliumApi
import mycelium.state.PickedFile
import mycelium.state.ReportGroupPreference
import mycelium.state.ReportProjectPreference
import mycelium.state.ReportTarget
import mycelium.state.ScreenReport
import mycelium.state.Store
import mycelium.state.deliverScreenReport
import mycelium.ui.LocalPlatform
import mycelium.ui.MyceliumTheme
import mycelium.ui.ScreenCapture
import mycelium.ui.ScreenReportOverlay
import org.junit.Rule

private const val ReportGroups = """[{"id":"g2","name":"Slop","folders":[],"created_at":"2026-10-01T10:00:00Z"},{"id":"g3","name":"Workshop","folders":[],"created_at":"2026-10-01T10:00:00Z"},{"id":"g4","name":"Yard","folders":[],"created_at":"2026-10-01T10:00:00Z"}]"""
private const val ReportProjects = """[{"id":"p1","node_id":"n1","name":"Ledger","path":"/work/ledger","created_at":"2026-10-01T10:00:00Z","group_id":"g2"},{"id":"p2","node_id":"n1","name":"Harbour","path":"/work/harbour","created_at":"2026-10-01T10:00:00Z","group_id":"g2"},{"id":"p3","node_id":"n1","name":"Kiln","path":"/work/kiln","created_at":"2026-10-01T10:00:00Z","group_id":"g3"},{"id":"p4","node_id":"n1","name":"Shed","path":"/work/shed","created_at":"2026-10-01T10:00:00Z","group_id":"g4"}]"""
private const val ReportTypes = """[{"id":"t1","group_id":"g2","name":"Bug","colour":"rose","position":0},{"id":"t2","group_id":"g2","name":"Feature","colour":"violet","position":1},{"id":"t3","group_id":"g3","name":"Bug","colour":"rose","position":0},{"id":"t4","group_id":"g3","name":"Feature","colour":"violet","position":1},{"id":"t5","group_id":"g4","name":"Repair","colour":"rose","position":0}]"""
private const val ReportAssistants = """[{"id":"a1","name":"Release captain","group_id":"g2","conversation_id":"c1","state":"working","created_at":"2026-10-01T10:00:00Z","secrets":[]},{"id":"a2","name":"Archivist","group_id":"g2","conversation_id":"c2","state":"idle","created_at":"2026-10-01T10:00:00Z","secrets":[]}]"""
private const val ReportConversations = """[{"id":"c5","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/ledger","title":"Uploads survey","status":"done","project_id":"p1","created_at":"2026-12-10T08:00:00Z","updated_at":"2026-12-10T08:00:00Z"},{"id":"c6","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/harbour","title":"Bump the ui-kit","status":"done","project_id":"p2","created_at":"2026-12-10T09:00:00Z","updated_at":"2026-12-10T09:00:00Z"}]"""
private const val ReportProviders = """[{"id":"pv1","kind":"openrouter","name":"OpenRouter","models":["model-a"],"default_model":"model-a","created_at":"2026-10-01T10:00:00Z"}]"""
private const val CreatedIssue = """{"id":"i7","group_id":"g2","number":7,"title":"Pay all label cut off","body":"","created_at":"2026-12-10T10:00:00Z","updated_at":"2026-12-10T10:00:00Z"}"""
private const val NewChat = """{"id":"c9","owner":"u","node_id":"n1","agent":"chat","cwd":"","title":"","status":"done","created_at":"2026-12-10T10:00:00Z","updated_at":"2026-12-10T10:00:00Z"}"""

private val ScreenshotSha = "d".repeat(64)

private class ReportPlatform : Platform by PlatformStub {
    val preferences = mutableMapOf(ReportGroupPreference to "g2", ReportProjectPreference to "p1")

    override fun loadPreference(key: String): String? = preferences[key]

    override fun savePreference(key: String, value: String) {
        preferences[key] = value
    }
}

private class Recorded(val method: HttpMethod, val path: String, val body: String)

private fun screenshot(): ScreenCapture {
    val image = BufferedImage(1600, 1000, BufferedImage.TYPE_INT_ARGB)
    val pen = image.createGraphics()
    pen.color = AwtColor(0x20, 0x60, 0x20)
    pen.fillRect(0, 0, 1600, 1000)
    pen.dispose()

    return ScreenCapture(image.toComposeImageBitmap(), ::encodePng)
}

private val Overlay = SemanticsMatcher.expectValue(SemanticsProperties.PaneTitle, "Report from anywhere")

@OptIn(ExperimentalTestApi::class)
class ScreenReportTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val requests = CopyOnWriteArrayList<Recorded>()

    private val prompted = CompletableDeferred<String>()

    private fun store(): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val body = String(request.body.toByteArray())
            requests += Recorded(request.method, path, body)

            if (path.endsWith("/prompt")) {
                prompted.complete(path)
            }

            val answer = when {
                path.endsWith("/groups") -> ReportGroups
                path.endsWith("/projects") -> ReportProjects
                path.endsWith("/group-issue-types") -> ReportTypes
                path.endsWith("/assistants") -> ReportAssistants
                path.endsWith("/conversations") -> ReportConversations
                path.endsWith("/model-providers") -> ReportProviders
                path.endsWith("/group-issues/images") || path.endsWith("/attachments") -> """{"sha256":"$ScreenshotSha","name":"screenshot.png","media_type":"image/png","size":10}"""
                path.endsWith("/group-issues") -> CreatedIssue
                path.endsWith("/chats") || path.endsWith("/conversations/c9") -> NewChat
                path.endsWith("/prompt") -> "{}"
                path.endsWith("/nodes") || path.endsWith("/queue") -> "[]"
                else -> "{}"
            }

            respond(answer, HttpStatusCode.OK, json)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking { store.refresh() }

        return store
    }

    private fun overlay(store: Store, platform: ReportPlatform = ReportPlatform(), onCancel: () -> Unit = {}, onSend: (ScreenReport) -> Unit = {}) {
        val capture = screenshot()

        rule.setContent {
            val state by store.state.collectAsState()

            MyceliumTheme(true) {
                CompositionLocalProvider(LocalPlatform provides platform) {
                    Box(Modifier.size(800.dp, 500.dp)) {
                        ScreenReportOverlay(store, state, capture, onCancel, onSend)
                    }
                }
            }
        }
    }

    private fun drag(from: Offset, to: Offset) {
        rule.onNode(Overlay).performMouseInput {
            moveTo(from)
            press()
            moveTo(Offset((from.x + to.x) / 2, (from.y + to.y) / 2))
            moveTo(to)
            release()
        }
        rule.waitForIdle()
    }

    @Test
    fun draggingAnAreaShowsTheToolsAndTheFormAndEscapeCancels() {
        var cancelled = false
        overlay(store(), onCancel = { cancelled = true })

        rule.onNodeWithText("Drag").assertExists()
        drag(Offset(100f, 100f), Offset(400f, 250f))

        rule.onNodeWithContentDescription("Arrow").assertExists()
        rule.onNodeWithContentDescription("Hide").assertExists()
        rule.onNodeWithText("Create issue").assertExists()
        rule.onNode(Overlay).performKeyInput { pressKey(Key.Escape) }

        assertTrue(cancelled)
    }

    @Test
    fun creatingAnIssueFilesTheMarkedUpAreaInTheLastUsedGroupAndProject() {
        val sent = mutableListOf<ScreenReport>()
        overlay(store(), onSend = { sent += it })
        val scale = 1600f / with(rule.density) { 800.dp.toPx() }

        drag(Offset(100f, 100f), Offset(300f, 200f))
        rule.onNodeWithContentDescription("Box").performClick()
        drag(Offset(150f, 120f), Offset(250f, 180f))
        rule.onNode(hasSetTextAction() and hasContentDescription("Title")).performTextInput("Pay all label cut off")
        rule.onNodeWithText("Create issue").performClick()

        val report = sent.single() as ScreenReport.AsIssue
        val shot = ImageIO.read(ByteArrayInputStream(report.screenshot.bytes))
        val edge = AwtColor(shot.getRGB(((150 - 100) * scale).toInt(), ((150 - 100) * scale).toInt()), true)
        val inside = AwtColor(shot.getRGB(((200 - 100) * scale).toInt(), ((150 - 100) * scale).toInt()), true)

        assertEquals(listOf("g2", "p1", "t1", "Pay all label cut off"), listOf(report.groupId, report.projectId, report.typeId, report.title))
        assertEquals((200 * scale).toInt(), shot.width)
        assertEquals((100 * scale).toInt(), shot.height)
        assertEquals(listOf(0xFF, 0x5C, 0x5C), listOf(edge.red, edge.green, edge.blue))
        assertEquals(listOf(0x20, 0x60, 0x20), listOf(inside.red, inside.green, inside.blue))
    }

    private fun choose(field: String, current: String, next: String) {
        rule.onNodeWithContentDescription("$field: $current").performClick()
        rule.onNodeWithText(next).performClick()
    }

    @Test
    fun changingTheProjectKeepsTheTypeTitleDescriptionLabelsAndScreenshot() {
        val sent = mutableListOf<ScreenReport>()
        overlay(store(), onSend = { sent += it })

        drag(Offset(100f, 100f), Offset(300f, 200f))
        rule.onNode(hasSetTextAction() and hasContentDescription("Title")).performTextInput("Pay all label cut off")
        rule.onNodeWithText("Description and labels").performClick()
        rule.onNode(hasSetTextAction() and hasContentDescription("Description")).performTextInput("Seen on the invoices page.")
        rule.onNodeWithText("Add labels").performClick()
        rule.onNode(hasSetTextAction() and hasContentDescription("Add a label")).performTextInput("UX")
        rule.onNodeWithText("Apply").performClick()
        choose("Type", "Bug", "Feature")
        choose("Project", "Ledger", "Kiln")
        rule.onNodeWithContentDescription("Type: Feature").assertExists()
        rule.onNodeWithText("Create issue").performClick()

        val report = sent.single() as ScreenReport.AsIssue
        assertEquals(listOf("g3", "p3", "t4", "Pay all label cut off", "Seen on the invoices page."), listOf(report.groupId, report.projectId, report.typeId, report.title, report.description))
        assertEquals(listOf("UX"), report.labels)
        assertEquals((200 * 1600f / with(rule.density) { 800.dp.toPx() }).toInt(), ImageIO.read(ByteArrayInputStream(report.screenshot.bytes)).width)
    }

    @Test
    fun aProjectWithoutTheChosenTypeFallsBackToItsFirstType() {
        overlay(store())

        drag(Offset(100f, 100f), Offset(300f, 200f))
        choose("Type", "Bug", "Feature")
        choose("Project", "Ledger", "Shed")

        rule.onNodeWithContentDescription("Type: Repair").assertExists()
    }

    @Test
    fun enterUsesTheWholeScreenAndATitleIsRequired() {
        val sent = mutableListOf<ScreenReport>()
        overlay(store(), onSend = { sent += it })

        rule.onNode(Overlay).performKeyInput { pressKey(Key.Enter) }
        rule.onNodeWithText("Create issue").performClick()

        rule.onNodeWithText("Enter a title for the issue.").assertExists()
        assertTrue(sent.isEmpty())
    }

    @Test
    fun theChatPickerListsAssistantsRecentChatsAndANewChatAndSearchNarrowsIt() {
        val sent = mutableListOf<ScreenReport>()
        overlay(store(), onSend = { sent += it })

        drag(Offset(100f, 100f), Offset(300f, 200f))
        rule.onNodeWithText("Chat or assistant").performClick()
        rule.onNodeWithText("Send").performClick()
        rule.onNodeWithText("Choose a chat or assistant to send the screenshot to.").assertExists()

        rule.onNodeWithContentDescription("Chat: none chosen. Change").performClick()
        rule.onNodeWithText("Release captain").assertExists()
        rule.onNodeWithText("Archivist").assertExists()
        rule.onNodeWithText("Ledger Uploads survey").assertExists()
        rule.onNodeWithText("New chat in Ledger").assertExists()

        rule.onNode(hasSetTextAction() and hasContentDescription("Search chats and assistants")).performTextInput("bump")
        rule.onNodeWithText("Release captain").assertDoesNotExist()
        rule.onNodeWithText("Harbour Bump the ui-kit").performClick()

        rule.onNode(hasSetTextAction() and hasContentDescription("Message")).performTextInput("Can you check this?")
        rule.onNodeWithText("Send").performClick()

        val report = sent.single() as ScreenReport.ToTarget
        assertEquals(ReportTarget.ToChat("c6", "Bump the ui-kit", "Harbour", "2026-12-10T09:00:00Z"), report.target)
        assertEquals("Can you check this?", report.message)
    }

    @Test
    fun anIssueReportUploadsTheScreenshotIntoTheDescription() = runBlocking {
        val store = store()
        val delivered = store.deliverScreenReport(ScreenReport.AsIssue("g2", "Pay all label cut off", "Seen on the invoices page.", listOf("UX"), "p1", "t1", PickedFile("screenshot.png", "image/png", byteArrayOf(1, 2, 3))))
        val created = requests.single { it.method == HttpMethod.Post && it.path.endsWith("/group-issues") }

        assertTrue("Seen on the invoices page.\\n\\n![screenshot.png](/api/v1/attachments/$ScreenshotSha)" in created.body, created.body)
        assertTrue("\"project_id\":\"p1\"" in created.body)
        assertEquals("i7", delivered.issueId)
        assertEquals("#7 Pay all label cut off", delivered.name)
    }

    @Test
    fun aNewChatInAProjectIsStartedFiledUnderTheProjectAndSentTheScreenshot() = runBlocking {
        val store = store()
        val delivered = store.deliverScreenReport(ScreenReport.ToTarget(ReportTarget.ToNewChat("p1", "Ledger"), "Look at this", PickedFile("screenshot.png", "image/png", byteArrayOf(1, 2, 3))))

        assertEquals("/api/v1/conversations/c9/prompt", withTimeout(5_000) { prompted.await() })

        val filed = requests.single { it.method == HttpMethod.Patch && it.path.endsWith("/conversations/c9") }
        val prompt = requests.single { it.path.endsWith("/conversations/c9/prompt") }

        assertTrue("\"project_id\":\"p1\"" in filed.body)
        assertTrue(requests.any { it.path.endsWith("/conversations/c9/attachments") })
        assertTrue("\"text\":\"Look at this\"" in prompt.body && ScreenshotSha in prompt.body, prompt.body)
        assertEquals("c9", delivered.conversationId)
    }

    @Test
    fun anAssistantGetsTheMessageAndScreenshotInItsConversation() = runBlocking {
        val store = store()
        val delivered = store.deliverScreenReport(ScreenReport.ToTarget(ReportTarget.ToAssistant("a1", "c1", "Release captain"), "Check before the release", PickedFile("screenshot.png", "image/png", byteArrayOf(1, 2, 3))))

        assertEquals("/api/v1/conversations/c1/prompt", withTimeout(5_000) { prompted.await() })
        assertEquals(listOf("Sent to", "Release captain"), listOf(delivered.lead, delivered.name))
        assertNull(delivered.issueId)
    }
}
