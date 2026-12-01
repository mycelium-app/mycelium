package mycelium.desktop

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.rightClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.runBlocking
import mycelium.Platform
import mycelium.state.PickedFile
import mycelium.api.Me
import mycelium.api.MyceliumJson
import mycelium.api.StreamMessage
import mycelium.api.VirtualChat
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.Accent
import mycelium.ui.Appearance
import mycelium.ui.LocalAppearance
import mycelium.ui.LocalPlatform
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.Rule
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val Host = "77777777-7777-7777-7777-777777777777"
private const val Captain = """{"id":"as1","name":"Release captain","colour":"violet","preferences":{},"conversation_id":"$Host","state":"idle","session_count":1,"created_at":"2026-10-01T10:00:00Z","secrets":[]}"""
private const val Calendar = """{"id":"vc3","assistant_id":"as1","title":"Calendar pinned row","closed":false,"unread":false,"working":true,"todos":[],"created_at":"2026-11-28T08:00:00Z","updated_at":"2026-11-28T08:00:00Z"}"""

private const val LongChat = """{"id":"vc4","assistant_id":"as1","title":"Long thread","closed":false,"unread":false,"todos":[],"created_at":"2026-11-28T07:00:00Z","updated_at":"2026-11-28T07:00:00Z"}"""

private val LongMessages = (1..40).joinToString(",", "[", "]") { n -> """{"id":"lm$n","chat_id":"vc4","from_person":${n % 2 == 1},"text":"Long thread message $n","sending":false,"created_at":"2026-11-28T07:${(n % 60).toString().padStart(2, '0')}:00Z"}""" }

private fun renamedRouting(body: String): String {
    val title = Regex("\"title\":\"([^\"]*)\"").find(body)?.groupValues?.get(1) ?: return Routing

    return Routing.replace("Discord routing rules", title)
}

private const val Routing = """{"id":"vc1","assistant_id":"as1","title":"Discord routing rules","closed":false,"unread":false,"todos":[{"content":"Pick a variant","status":"completed"},{"content":"Owner builds the rules page","status":"in_progress"},{"content":"Release","status":"pending"}],"created_at":"2026-11-28T10:00:00Z","updated_at":"2026-11-28T10:00:00Z"}"""
private const val MacMini = """{"id":"vc2","assistant_id":"as1","title":"Mac mini install","closed":true,"unread":false,"todos":[],"created_at":"2026-11-28T09:00:00Z","updated_at":"2026-11-28T09:00:00Z"}"""
private const val Question = """{"id":"m1","chat_id":"vc1","from_person":false,"text":"Three ways to lay out the rules. Which one?","sending":false,"created_at":"2026-11-28T10:01:00Z"}"""
private const val Board = "artifact:6f1c2d4e-0000-4000-8000-000000000001#a101"
private const val Rich = """{"id":"rm1","chat_id":"vc3","from_person":false,"text":"Two variants:\n\n![Variant A, the list keeps its width]($Board)\n\n```mycelium-ui\n{\"type\":\"button\",\"label\":\"Pick variant A\",\"action\":{\"type\":\"send_message\",\"text\":\"A\"}}\n```","sending":false,"created_at":"2026-11-28T08:01:00Z"}"""
private const val Quoted = """{"id":"rm3","chat_id":"vc3","from_person":false,"text":"> Two variants:\n>\n> ![Variant A, the list keeps its width]($Board) ![Variant B, the list folds]($Board)\n>\n> | Variant | Width |\n> |---|---|\n> | A | fixed |\n>\n> ```mycelium-ui\n> {\"type\":\"button\",\"label\":\"Pick variant B\",\"action\":{\"type\":\"send_message\",\"text\":\"B\"}}\n> ```\n\n> [!NOTE]\n> | Check | Result |\n> |---|---|\n> | build | passed |","sending":false,"created_at":"2026-11-28T08:03:00Z"}"""
private const val Screenshot = """{"id":"pm1","chat_id":"vc5","from_person":true,"text":"the sidebar is cut off here","attachments":[{"sha256":"5a1d","name":"screenshot.png","media_type":"image/png","size":64}],"sending":false,"created_at":"2026-11-28T06:01:00Z"}"""
private const val Steps = """{"id":"pm2","chat_id":"vc5","from_person":false,"text":"1. Open `Settings`\n2. Read [the guide](https://docs.example.com/outline)","sending":false,"created_at":"2026-11-28T06:02:00Z"}"""
private const val OutlineDocs = """{"id":"vc5","assistant_id":"as1","title":"Outline docs","closed":false,"unread":false,"todos":[],"created_at":"2026-11-28T06:00:00Z","updated_at":"2026-11-28T06:00:00Z"}"""
private const val Waiting = """{"id":"m2","chat_id":"vc1","from_person":true,"text":"can the fallback be any server?","sending":true,"created_at":"2026-11-28T10:02:00Z"}"""

private class PastePlatform(private val clipboard: List<PickedFile>) : Platform by PlatformStub {
    var listener: ((List<PickedFile>) -> Unit)? = null

    override fun clipboardFiles(): List<PickedFile> = clipboard

    override fun listenForFiles(listener: ((List<PickedFile>) -> Unit)?) {
        this.listener = listener
    }
}

class VirtualChatsTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val sent = CopyOnWriteArrayList<Pair<String, String>>()

    private fun show(route: Route, platform: Platform = PlatformStub, preload: suspend Store.() -> Unit = {}): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            if (request.method.value != "GET") {
                sent += "${request.method.value} $path" to String(request.body.toByteArray())
            }

            if (path.endsWith("/attachments/5a1d")) {
                return@MockEngine respond(testPng(950, 200), HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "image/png"))
            }

            if (path.endsWith("/conversations/$Host/remote-images") && request.url.parameters["url"] == Board) {
                return@MockEngine respond(testPng(320, 320), HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "image/png"))
            }

            val body = when {
                request.method.value == "POST" && path.endsWith("/virtual-chats/vc3/messages") -> """{"id":"rm2","chat_id":"vc3","from_person":true,"text":"A","sending":false,"created_at":"2026-11-28T08:02:00Z"}"""
                path.endsWith("/virtual-chats/vc3/messages") -> "[$Rich,$Quoted]"
                path.endsWith("/virtual-chats/vc5/messages") -> "[$Screenshot,$Steps]"
                request.method.value == "PATCH" && path.endsWith("/virtual-chats/vc5") -> OutlineDocs
                request.method.value == "PATCH" && path.endsWith("/virtual-chats/vc3") -> Calendar
                request.method.value == "POST" && path.endsWith("/virtual-chats/vc1/messages") -> """{"id":"m3","chat_id":"vc1","from_person":true,"text":"C","sending":false,"created_at":"2026-11-28T10:03:00Z"}"""
                request.method.value == "PATCH" && path.endsWith("/virtual-chats/vc1") -> renamedRouting(String(request.body.toByteArray()))
                request.method.value == "DELETE" -> ""
                path.endsWith("/assistants/as1/virtual-chats") -> "[$Routing,$MacMini,$Calendar,$LongChat,$OutlineDocs]"
                path.endsWith("/virtual-chats/vc4/messages") -> LongMessages
                request.method.value == "PATCH" && path.endsWith("/virtual-chats/vc4") -> LongChat
                path.endsWith("/virtual-chats/vc1/messages") -> "[$Question,$Waiting]"
                path.endsWith("/assistants") -> "[$Captain]"
                path.endsWith("/conversations") || path.endsWith("/events") || path.endsWith("/queue") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, json)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking {
            runCatching { store.refreshAssistants() }
            runCatching { store.refreshVirtualChats("as1") }
            store.preload()
        }

        rule.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalAppearance provides Appearance(true, Accent.Neutral, Accent.entries.filter { it != Accent.System }, {}), LocalPlatform provides platform) {
                    Box(Modifier.size(1440.dp, 900.dp)) {
                        Shell(store, platform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route)
                    }
                }
            }
        }

        return store
    }

    private fun waitFor(text: String) {
        rule.waitUntil(5_000) { rule.onAllNodes(hasText(text)).fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun anAssistantsOpenVirtualChatsAreListedUnderItAndAClosedOneIsNot() {
        show(Route.Assistants)

        waitFor("Discord routing rules")
        rule.onNodeWithContentDescription("Discord routing rules").assertIsDisplayed()
        rule.onNodeWithContentDescription("New virtual chat for Release captain").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Mac mini install").fetchSemanticsNodes().size)
    }

    @Test
    fun aNewMessageInAClosedVirtualChatBringsItsRowBack() {
        val store = show(Route.Assistants)
        waitFor("Discord routing rules")

        store.receive(StreamMessage.VirtualChatChanged(MyceliumJson.decodeFromString(VirtualChat.serializer(), MacMini.replace("\"closed\":true", "\"closed\":false").replace("\"unread\":false", "\"unread\":true"))))

        waitFor("Mac mini install")
        rule.onNodeWithContentDescription("Mac mini install, unread").assertIsDisplayed()
    }

    @Test
    fun aVirtualChatShowsTheAssistantsMessagesItsToDoListAndAMessageStillBeingSent() {
        show(Route.VirtualChat("as1", "vc1"))

        waitFor("Three ways to lay out the rules. Which one?")
        rule.onNodeWithText("Owner builds the rules page").assertIsDisplayed()
        rule.onNodeWithText("2 of 3").assertIsDisplayed()
        rule.onNodeWithText("Sending").assertIsDisplayed()
        rule.onNodeWithContentDescription("Attach files").assertIsDisplayed()
    }

    @Test
    fun aVirtualMessageShowsItsArtboardImageAndAWorkingButtonAsInAConversation() {
        show(Route.VirtualChat("as1", "vc3"))

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Variant A, the list keeps its width. Open larger").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(0, rule.onAllNodesWithText(Board, substring = true).fetchSemanticsNodes().size)

        rule.onNode(hasText("Pick variant A") and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Button)).performClick()

        rule.waitUntil(5_000) { sent.any { it.first == "POST /api/v1/virtual-chats/vc3/messages" } }
        assertTrue(sent.first { it.first == "POST /api/v1/virtual-chats/vc3/messages" }.second.contains("\"text\":\"A\""))
    }

    @Test
    fun aQuoteOrCalloutHoldingImagesATableAndAnInterfaceShowsThemAll() {
        show(Route.VirtualChat("as1", "vc3"))

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Variant B, the list folds. Open larger").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("fixed", useUnmergedTree = true).assertIsDisplayed()
        rule.onNodeWithText("passed", useUnmergedTree = true).assertIsDisplayed()
        rule.onNode(hasText("Pick variant B") and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Button)).assertIsDisplayed()
    }

    @Test
    fun aScreenshotTheOperatorSentShowsInTheirMessageBesideTheAssistantsSteps() {
        show(Route.VirtualChat("as1", "vc5"))

        waitFor("the sidebar is cut off here")
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("screenshot.png", substring = true).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Settings", substring = true, useUnmergedTree = true).assertIsDisplayed()
    }

    @Test
    fun cancellingAMessageNotYetReadPutsItBackInTheComposer() {
        show(Route.VirtualChat("as1", "vc1"))

        waitFor("Sending")
        rule.onNodeWithContentDescription("Cancel sending this message").performClick()

        rule.waitUntil(5_000) { sent.any { it.first == "DELETE /api/v1/virtual-chats/vc1/messages/m2" } }
        waitFor("can the fallback be any server?")
        rule.waitUntil(5_000) { rule.onAllNodes(hasText("Sending")).fetchSemanticsNodes().isEmpty() }
    }

    @Test
    fun aMessageWrittenInTheChatIsSentToIt() {
        show(Route.VirtualChat("as1", "vc1"))

        waitFor("Three ways to lay out the rules. Which one?")
        rule.onNodeWithContentDescription("Message").performTextInput("C")
        rule.onNodeWithContentDescription("Send").performClick()

        rule.waitUntil(5_000) { sent.any { it.first == "POST /api/v1/virtual-chats/vc1/messages" } }
        assertTrue(sent.first { it.first == "POST /api/v1/virtual-chats/vc1/messages" }.second.contains("\"text\":\"C\""))
    }

    @Test
    fun aScreenshotPastedOrDroppedIntoTheChatShowsAsAnInlineBadgeAsInTheConversationComposer() {
        val screenshot = PickedFile("screenshot.png", "image/png", ByteArray(64) { 2 })
        val platform = PastePlatform(listOf(screenshot))
        show(Route.VirtualChat("as1", "vc1"), platform)

        waitFor("Three ways to lay out the rules. Which one?")
        rule.onNodeWithContentDescription("Message").performClick()
        rule.onNodeWithContentDescription("Message").performKeyInput {
            keyDown(Key.CtrlLeft)
            pressKey(Key.V)
            keyUp(Key.CtrlLeft)
        }

        rule.onNodeWithText("Image · screenshot.png", substring = true).assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithContentDescription("Attached: screenshot.png, 64 B").fetchSemanticsNodes().size)

        rule.runOnUiThread { platform.listener!!(listOf(PickedFile("dropped.png", "image/png", ByteArray(64) { 3 }))) }

        rule.onNodeWithText("Image · dropped.png", substring = true).assertIsDisplayed()
    }

    @Test
    fun aWorkingChatsRowComesAfterTheIdleOnesAndItsNameSaysWorking() {
        show(Route.Assistants)

        waitFor("Calendar pinned row")
        val idle = rule.onNodeWithContentDescription("Discord routing rules").fetchSemanticsNode().boundsInRoot.top
        val working = rule.onNodeWithContentDescription("Calendar pinned row, working").fetchSemanticsNode().boundsInRoot.top

        assertTrue(working > idle, "the working chat at $working should come after the idle one at $idle")
    }

    @Test
    fun renamingAVirtualChatFromItsRowMenuShowsTheNewNameInTheRow() {
        show(Route.Assistants)

        waitFor("Discord routing rules")
        rule.onNodeWithText("Discord routing rules").performMouseInput { rightClick() }
        rule.onNodeWithText("Rename").performClick()
        rule.onNodeWithContentDescription("Virtual chat name").performTextReplacement("Mention routing")
        rule.onNodeWithContentDescription("Virtual chat name").performKeyInput { pressKey(Key.Enter) }

        waitFor("Mention routing")
        rule.onNodeWithContentDescription("Mention routing").assertIsDisplayed()
        assertTrue(sent.any { it.first == "PATCH /api/v1/virtual-chats/vc1" && it.second.contains("\"title\":\"Mention routing\"") })
    }

    @Test
    fun escapeCancelsARenameAndKeepsTheName() {
        show(Route.Assistants)

        waitFor("Discord routing rules")
        rule.onNodeWithText("Discord routing rules").performMouseInput { rightClick() }
        rule.onNodeWithText("Rename").performClick()
        rule.onNodeWithContentDescription("Virtual chat name").performTextReplacement("Something else")
        rule.onNodeWithContentDescription("Virtual chat name").performKeyInput { pressKey(Key.Escape) }

        rule.onNodeWithContentDescription("Discord routing rules").assertIsDisplayed()
        assertTrue(sent.none { it.first == "PATCH /api/v1/virtual-chats/vc1" })
    }

    @Test
    fun aLongChatOpensAtItsLastMessageWithoutScrolling() {
        rule.mainClock.autoAdvance = false
        show(Route.VirtualChat("as1", "vc4")) { readVirtualChat("vc4") }
        rule.mainClock.advanceTimeByFrame()

        rule.onNodeWithText("Long thread message 40").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Long thread message 1", substring = false).fetchSemanticsNodes().size)
    }

    @Test
    fun closingAVirtualChatIsInItsMoreMenu() {
        show(Route.VirtualChat("as1", "vc1"))

        waitFor("Three ways to lay out the rules. Which one?")
        rule.onNodeWithContentDescription("More for Discord routing rules").performClick()
        rule.onNodeWithText("Close virtual chat").performClick()

        rule.waitUntil(5_000) { sent.any { it.first == "PATCH /api/v1/virtual-chats/vc1" && it.second.contains("\"closed\":true") } }
    }
}
