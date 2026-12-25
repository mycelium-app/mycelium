package mycelium.desktop

import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.withKeyDown
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.InternalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import mycelium.Connection
import mycelium.DeviceInfo
import mycelium.Platform
import mycelium.api.Conversation
import mycelium.api.MyceliumApi
import mycelium.api.MyceliumJson
import mycelium.state.AppState
import mycelium.state.Store
import mycelium.state.TerminalFeed
import mycelium.ui.LocalPlatform
import mycelium.ui.MyceliumTheme
import mycelium.ui.TerminalPanel
import java.util.Base64
import java.util.concurrent.CopyOnWriteArrayList
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val ConversationJson = """{"id":"c1","owner":"u","node_id":"n","agent":"claude","cwd":"/work/midden","title":"Bump","status":"working",
"acp_session_id":null,"mode":null,"model":null,"created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z","archived_at":null}"""

private class ClipboardPlatform(private val clipboard: String) : Platform {
    override val originUrl: String? = null
    override val signsInThroughTheBrowser = false
    override fun loadConnection(): Connection? = null
    override fun saveConnection(connection: Connection?) = Unit
    override fun device() = DeviceInfo("Desktop", "atlas", "linux", "x86_64")
    override fun approveCode(): String? = null
    override fun currentPath() = "/"
    override fun navigate(url: String) = Unit
    override fun openUrl(url: String) = Unit
    override fun copyToClipboard(text: String) = Unit
    override suspend fun readClipboard() = clipboard
}

@OptIn(InternalComposeUiApi::class, ExperimentalTestApi::class)
class TerminalPanelTest {
    @get:Rule
    val scopes = TestScopes()
    @get:Rule
    val compose = createComposeRule()
    private val requests = CopyOnWriteArrayList<String>()
    private val bodies = CopyOnWriteArrayList<String>()

    private fun store(): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            requests += "${request.method.value} ${request.url.encodedPath}"
            bodies += String(request.body.toByteArray())

            when {
                request.url.encodedPath.endsWith("/terminal") -> respond("""{"terminal_id":"t1"}""", HttpStatusCode.OK, json)
                request.url.encodedPath.endsWith("/terminals") -> respond("[]", HttpStatusCode.OK, json)
                request.url.encodedPath.endsWith("/terminal-layout") && request.method == HttpMethod.Get -> respond("{}", HttpStatusCode.OK, json)
                else -> respond("", HttpStatusCode.NoContent)
            }
        }

        return Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
    }

    private fun waitFor(scene: ImageComposeScene?, what: String, done: () -> Boolean) {
        var frame = 0

        while (!done() && frame < 500) {
            onUiThread { scene?.render(frame * 16_000_000L) }
            frame++
            Thread.sleep(10)
        }

        assertTrue(done(), "timed out waiting for $what")
    }

    @Test
    fun openingThePanelStartsATerminalSizedToItsAreaAndClosingItStopsIt() {
        val conversation = MyceliumJson.decodeFromString(Conversation.serializer(), ConversationJson)
        val store = store()
        val scene = onUiThread {
            ImageComposeScene(600, 700, Density(1f)) {
                MyceliumTheme(true) { TerminalPanel(store, AppState(), conversation, Modifier.width(440.dp).fillMaxHeight()) }
            }
        }

        waitFor(scene, "the terminal to start") { requests.any { it == "POST /api/v1/conversations/c1/terminal" } }

        val size = Json.parseToJsonElement(bodies[requests.indexOf("POST /api/v1/conversations/c1/terminal")]).jsonObject
        assertTrue(size.getValue("cols").jsonPrimitive.int in 50..70, "cols were $size")
        assertTrue(size.getValue("rows").jsonPrimitive.int in 28..40, "rows were $size")

        repeat(10) { onUiThread { scene.render(it * 16_000_000L + 10_000_000_000L) } }
        onUiThread { scene.close() }
        Thread.sleep(300)

        assertTrue(!requests.contains("DELETE /api/v1/terminals/t1"), "leaving the panel must not stop the terminal")
    }

    @Test
    fun closingATerminalExplicitlyStopsIt() {
        val conversation = MyceliumJson.decodeFromString(Conversation.serializer(), ConversationJson)
        val store = store()
        compose.setContent { MyceliumTheme(true) { TerminalPanel(store, AppState(), conversation, Modifier.width(440.dp).fillMaxHeight()) } }

        compose.waitUntil(5_000) { requests.any { it == "POST /api/v1/conversations/c1/terminal" } }
        compose.onNodeWithContentDescription("Close terminal").performClick()

        compose.waitUntil(5_000) { requests.contains("DELETE /api/v1/terminals/t1") }
    }

    @Test
    fun whenTheShellExitsThePanelAsksToClose() {
        val conversation = MyceliumJson.decodeFromString(Conversation.serializer(), ConversationJson)
        val store = store()
        var state by mutableStateOf(AppState())
        var closed = false
        val scene = onUiThread {
            ImageComposeScene(600, 700, Density(1f)) {
                MyceliumTheme(true) { TerminalPanel(store, state, conversation, Modifier.width(440.dp).fillMaxHeight(), onExited = { closed = true }) }
            }
        }

        waitFor(scene, "the terminal to start") { requests.any { it == "POST /api/v1/conversations/c1/terminal" } }
        repeat(5) { onUiThread { scene.render(it * 16_000_000L + 1_000_000_000L) } }
        state = AppState(exitedTerminals = setOf("t1"))
        waitFor(scene, "the panel to ask to close") { closed }
        onUiThread { scene.close() }
    }

    @Test
    fun aWindowsConsoleAskingWhereTheCursorIsGetsAnAnswerSoItStartsTheShell() {
        val conversation = MyceliumJson.decodeFromString(Conversation.serializer(), ConversationJson)
        val store = store()
        var state by mutableStateOf(AppState())
        val scene = onUiThread {
            ImageComposeScene(600, 700, Density(1f)) {
                MyceliumTheme(true) { TerminalPanel(store, state, conversation, Modifier.width(440.dp).fillMaxHeight()) }
            }
        }

        waitFor(scene, "the terminal to start") { requests.any { it == "POST /api/v1/conversations/c1/terminal" } }
        repeat(5) { onUiThread { scene.render(it * 16_000_000L + 1_000_000_000L) } }
        state = AppState(terminalOutput = mapOf("t1" to TerminalFeed().with(Base64.getEncoder().encodeToString("\u001b[6n".toByteArray()))))
        waitFor(scene, "the cursor position to be sent") { typedInput() == "\u001b[1;1R" }
        onUiThread { scene.close() }
    }

    private fun typedInput(): String =
        requests.withIndex().filter { it.value.endsWith("/input") }.joinToString("") { String(Base64.getDecoder().decode(Json.parseToJsonElement(bodies[it.index]).jsonObject.getValue("data").jsonPrimitive.content)) }

    private fun pasteWith(shortcut: Key, key: Key) {
        val conversation = MyceliumJson.decodeFromString(Conversation.serializer(), ConversationJson)
        val store = store()
        compose.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalPlatform provides ClipboardPlatform("git status\n")) {
                    TerminalPanel(store, AppState(), conversation, Modifier.width(440.dp).fillMaxHeight())
                }
            }
        }

        compose.waitUntil(5_000) { requests.any { it == "POST /api/v1/conversations/c1/terminal" } }
        val terminal = compose.onNodeWithContentDescription("Terminal for midden. Press Shift and Tab to leave it.")
        terminal.performClick()
        terminal.performKeyInput { withKeyDown(shortcut) { pressKey(key) } }

        compose.waitUntil(5_000) { typedInput().isNotEmpty() }
        assertEquals("git status\n", typedInput())
    }

    @Test
    fun commandVPastesTheClipboardIntoTheTerminal() = pasteWith(Key.MetaLeft, Key.V)

    @Test
    fun controlVPastesTheClipboardIntoTheTerminal() = pasteWith(Key.CtrlLeft, Key.V)

    @Test
    fun shiftInsertPastesTheClipboardIntoTheTerminal() = pasteWith(Key.ShiftLeft, Key.Insert)
}
