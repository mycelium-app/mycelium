package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.graphics.toAwtImage
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.runDesktopComposeUiTest
import androidx.compose.ui.test.SemanticsNodeInteractionsProvider
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import javax.imageio.ImageIO
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import kotlinx.coroutines.runBlocking
import mycelium.Platform
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.PickedFile
import mycelium.state.Store
import mycelium.state.sha256Hex
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.Rule

private const val InlineConversation = """{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/app","title":"Fix the composer","status":"working",
"acp_session_id":"s","mode":null,"model":null,"created_at":"2026-12-07T10:00:00Z","updated_at":"2026-12-07T10:00:00Z","archived_at":null}"""

private val Sheet = testPng(tint = 0x2f9e44)
private val Phone = testPng(width = 64, height = 96, tint = 0x9e2f44)
private val SheetSha = sha256Hex(Sheet)
private val PhoneSha = sha256Hex(Phone)
private val Interleaved = "The sheet has no edge:\\n![sheet.png](/api/v1/attachments/$SheetSha)\\nand on the phone the chips clip:\\n![phone.png](/api/v1/attachments/$PhoneSha)"
private val InlineAttachments = """[{"sha256":"$PhoneSha","name":"phone.png","media_type":"image/png","size":${Phone.size}},{"sha256":"$SheetSha","name":"sheet.png","media_type":"image/png","size":${Sheet.size}}]"""
private val SentEvents = """[{"conversation_id":"c1","seq":1,"kind":"user_message","payload":{"text":"$Interleaved","attachments":$InlineAttachments}}]"""
private val QueuedJson = """[{"id":"q1","conversation_id":"c1","position":0,"text":"$Interleaved","created_at":"2026-12-07T10:01:00Z","attachments":$InlineAttachments}]"""

private class PastingPlatform : Platform by QuietPlatform {
    var clipboard: List<PickedFile> = emptyList()

    override fun clipboardFiles(): List<PickedFile> = clipboard
}

@OptIn(ExperimentalTestApi::class)
class InlineImagesTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val posts = CopyOnWriteArrayList<Pair<String, String>>()

    private fun store(events: String = "[]", queue: String = "[]"): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val body = request.body.toByteArray()

            if (request.method == HttpMethod.Post) {
                posts += path to String(body)
            }

            when {
                path.endsWith("/attachments") && request.method == HttpMethod.Post ->
                    respond("""{"sha256":"${sha256Hex(body)}","name":"${request.url.parameters["name"]}","media_type":"image/png","size":${body.size}}""", HttpStatusCode.Created, json)
                path.endsWith("/attachments/$SheetSha") -> respond(Sheet, HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "image/png"))
                path.endsWith("/attachments/$PhoneSha") -> respond(Phone, HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "image/png"))
                path.endsWith("/prompt") -> respond("", HttpStatusCode.NoContent)
                path.endsWith("/conversations") -> respond("[$InlineConversation]", HttpStatusCode.OK, json)
                path.endsWith("/conversations/c1") -> respond(InlineConversation, HttpStatusCode.OK, json)
                path.endsWith("/events") -> respond(events, HttpStatusCode.OK, json)
                path.endsWith("/queue") -> respond(queue, HttpStatusCode.OK, json)
                path.endsWith("/nodes") -> respond("[]", HttpStatusCode.OK, json)
                else -> respond("{}", HttpStatusCode.OK, json)
            }
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking { store.refresh() }

        return store
    }

    private fun SemanticsNodeInteractionsProvider.topOf(description: String): Float =
        onAllNodesWithContentDescription(description, substring = true).fetchSemanticsNodes().first().boundsInRoot.top

    private fun SemanticsNodeInteractionsProvider.topOfText(text: String): Float =
        onAllNodesWithText(text, substring = true).fetchSemanticsNodes().first().boundsInRoot.top

    @Test
    fun imagesPastedBetweenSentencesAreSentInThatOrder() {
        val platform = PastingPlatform()
        val store = store()
        rule.setContent { MyceliumTheme(true) { Shell(store, platform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Chat("c1")) } }
        val field = rule.onNodeWithContentDescription("Message")

        field.performTextInput("The sheet has no edge:")
        platform.clipboard = listOf(PickedFile("sheet.png", "image/png", Sheet))
        field.performKeyInput { keyDown(Key.CtrlLeft); pressKey(Key.V); keyUp(Key.CtrlLeft) }
        field.performTextInput("and on the phone the chips clip:")
        platform.clipboard = listOf(PickedFile("phone.png", "image/png", Phone))
        field.performKeyInput { keyDown(Key.CtrlLeft); pressKey(Key.V); keyUp(Key.CtrlLeft) }
        rule.onNodeWithContentDescription("Send").performClick()
        rule.waitUntil(5_000) { posts.any { it.first.endsWith("/prompt") } }

        val prompt = posts.first { it.first.endsWith("/prompt") }.second
        val order = listOf("The sheet has no edge:", SheetSha, "and on the phone the chips clip:", PhoneSha).map { prompt.indexOf(it) }
        assertTrue(order.all { it >= 0 } && order == order.sorted(), prompt)
    }

    @Test
    fun aSentMessageShowsEachImageAfterTheTextBeforeIt() {
        val store = store(events = SentEvents)
        rule.setContent { MyceliumTheme(true) { Shell(store, QuietPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Chat("c1")) } }
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("phone.png", substring = true).fetchSemanticsNodes().isNotEmpty() }

        val tops = listOf(rule.topOfText("The sheet has no edge:"), rule.topOf("sheet.png"), rule.topOfText("and on the phone"), rule.topOf("phone.png"))

        assertEquals(tops.sorted(), tops)
    }

    @Test
    fun aQueuedMessageShowsEachImageAfterTheTextBeforeIt() {
        val store = store(queue = QueuedJson)
        rule.setContent { MyceliumTheme(true) { Shell(store, QuietPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Chat("c1")) } }
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("phone.png", substring = true).fetchSemanticsNodes().isNotEmpty() }

        val tops = listOf(rule.topOfText("The sheet has no edge:"), rule.topOf("sheet.png"), rule.topOfText("and on the phone"), rule.topOf("phone.png"))

        assertEquals(tops.sorted(), tops)
    }

    private fun render(width: Int) = runDesktopComposeUiTest(width = width, height = 900) {
        val store = store(events = SentEvents, queue = QueuedJson)
        setContent { CompositionLocalProvider(LocalTouch provides (width < 600)) { MyceliumTheme(true) { Shell(store, QuietPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Chat("c1")) } } }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("phone.png", substring = true).fetchSemanticsNodes().size >= 2 }
        save("sent-and-queued-$width")
    }

    private fun ComposeUiTest.save(name: String) {
        waitForIdle()
        ImageIO.write(onAllNodes(isRoot()).onLast().captureToImage().toAwtImage(), "png", File("build/screens/inline-images/$name.png").also { it.parentFile.mkdirs() })
    }

    @Test
    fun rendersSentAndQueuedImagesInOrderAtDesktopWidth() = render(1280)

    @Test
    fun rendersSentAndQueuedImagesInOrderAtPhoneWidth() = render(360)
}
