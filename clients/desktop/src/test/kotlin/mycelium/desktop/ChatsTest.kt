package mycelium.desktop

import java.io.File
import org.jetbrains.skia.Image
import org.jetbrains.skia.EncodedImageFormat
import mycelium.ui.LocalTouch
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.test.swipe
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.Modifier
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Box
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.graphics.asSkiaBitmap
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.withKeyDown
import androidx.compose.ui.input.key.Key
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.client.request.HttpRequestData
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import mycelium.Connection
import mycelium.DeviceInfo
import mycelium.Platform
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.PickedFile
import mycelium.state.Store
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.Rule
import kotlin.test.Test
import kotlin.math.abs
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import kotlin.time.Clock
import kotlin.time.Duration.Companion.days

private object ChatPlatform : Platform {
    var picked = emptyList<PickedFile>()
    override fun pickFiles(onPicked: (List<PickedFile>) -> Unit) = onPicked(picked)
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

private fun conversation(id: String, title: String, agent: String, updatedAt: String, provider: String? = if (agent == "chat") "p1" else null, scratch: Boolean = false) =
    """{"id":"$id","scratch":$scratch,"owner":"u","node_id":"n1","agent":"$agent","cwd":"/work/app","title":"$title","status":"review","model":${if (provider == null) "null" else "\"llama3.2\""},${if (provider == null) "" else """"provider_id":"$provider","""}"created_at":"$updatedAt","updated_at":"$updatedAt"}"""

private val SingleLineRowHeight = 30.dp

private const val Anthropic = """{"id":"p2","kind":"anthropic","name":"Anthropic","models":["claude-sonnet-5-5"],"default_model":"claude-sonnet-5-5","created_at":"2026-10-22T10:00:00Z"}"""

private const val Provider = """{"id":"p1","kind":"openai_compatible","name":"Ollama","base_url":"http://box:11434/v1","models":["llama3.2","qwen3"],"default_model":"llama3.2","created_at":"2026-10-22T10:00:00Z"}"""

private const val OpenRouter = """{"id":"p3","kind":"openai_compatible","name":"OpenRouter","base_url":"https://openrouter.ai/api/v1","models":["anthropic/claude-sonnet-5-5","anthropic/claude-haiku-5-5","openai/gpt-5"],"default_model":"openai/gpt-5","created_at":"2026-10-22T10:00:00Z"}"""

class ChatsTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val requests = CopyOnWriteArrayList<HttpRequestData>()
    private val bodies = CopyOnWriteArrayList<String>()
    private var providers = "[$Provider,$Anthropic]"
    private var chatEvents = "[]"
    private var removedProvider = false
    private val now = Clock.System.now()
    private val conversations get() = listOf(
        conversation("w1", "Fix the build", "claude", now.toString()),
        conversation("c1", "Trip to Lisbon", "chat", now.toString(), if (removedProvider) null else "p1"),
        conversation("c2", "Compare restore strategies", "chat", (now - 3.days).toString()),
        conversation("c3", "Old recipe question", "chat", (now - 30.days).toString()),
        conversation("s1", "Sketch a bookshelf", "claude", now.toString(), scratch = true),
    ).joinToString(",", "[", "]")

    private fun shell(route: Route = Route.Empty, screen: DpSize? = null) {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            requests += request
            bodies += String(request.body.toByteArray())
            val path = request.url.encodedPath

            val body = when {
                request.method == HttpMethod.Post && path.endsWith("/chats") -> conversation("c9", "Plan a trip", "chat", now.toString())
                request.method == HttpMethod.Post && path.endsWith("/attachments") -> """{"sha256":"abc","name":"notes.txt","media_type":"text/plain","size":5}"""
                request.method == HttpMethod.Patch -> conversation("c1", "Trip to Lisbon", "chat", now.toString(), "p2")
                path.endsWith("/prompt") -> ""
                path.endsWith("/conversations/c1/events") -> chatEvents
                path.endsWith("/model-providers") -> providers
                path.endsWith("/conversations") && request.url.parameters["archived"] != "true" -> conversations
                path.endsWith("/conversations/c1") -> conversation("c1", "Trip to Lisbon", "chat", now.toString(), if (removedProvider) null else "p1")
                path.endsWith("/events") || path.endsWith("/queue") || path.endsWith("/nodes") || path.endsWith("/conversations") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, json)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }
        rule.setContent {
            MyceliumTheme(true) {
                if (screen == null) {
                    Shell(store, ChatPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route)
                } else {
                    CompositionLocalProvider(LocalTouch provides (screen.width < 600.dp)) {
                        Box(Modifier.size(screen).testTag("screen")) { Shell(store, ChatPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) }
                    }
                }
            }
        }
    }

    private fun captureChats(name: String) {
        val bitmap = rule.onNodeWithTag("screen").captureToImage().asSkiaBitmap()
        val out = File("build/screens/$name-dark.png")
        out.parentFile.mkdirs()
        out.writeBytes(Image.makeFromBitmap(bitmap).encodeToData(EncodedImageFormat.PNG)!!.bytes)
    }

    @Test
    fun theSidebarStartsOnWorkspacesAndSwitchesToChats() {
        shell()

        rule.onAllNodesWithContentDescription("New conversation").onFirst().assertIsDisplayed()
        rule.onNodeWithContentDescription("Fix the build,", substring = true).assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithContentDescription("New chat").fetchSemanticsNodes().size)

        rule.onNode(sidebarMode("Chats")).performClick()

        rule.onAllNodesWithContentDescription("New chat").onFirst().assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithContentDescription("New conversation").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithContentDescription("Fix the build,", substring = true).fetchSemanticsNodes().size)

        rule.onNode(sidebarMode("Workspaces")).performClick()

        rule.onAllNodesWithContentDescription("New conversation").onFirst().assertIsDisplayed()
    }

    @Test
    fun anAgentChatAndAModelChatStartAtTheSameX() {
        shell()
        rule.onNode(sidebarMode("Chats")).performClick()

        val agentX = rule.onNodeWithText("Sketch a bookshelf", useUnmergedTree = true).getUnclippedBoundsInRoot().left
        val modelX = rule.onNodeWithText("Trip to Lisbon", useUnmergedTree = true).getUnclippedBoundsInRoot().left

        assertEquals(modelX, agentX)
    }

    @Test
    fun aChatWithoutASecondLineIsOneLineWithItsTitleAndTrailingItemsOnOneCentreLine() {
        shell()
        rule.onNode(sidebarMode("Chats")).performClick()

        for (title in listOf("Sketch a bookshelf", "Trip to Lisbon")) {
            val row = rule.onNodeWithContentDescription(title, substring = true).getUnclippedBoundsInRoot()
            val text = rule.onNodeWithText(title, useUnmergedTree = true).getUnclippedBoundsInRoot()
            val icon = rule.onAllNodes(hasTestTag("agent-icon") and hasAnyAncestor(hasContentDescription(title, substring = true)), useUnmergedTree = true).onFirst().getUnclippedBoundsInRoot()

            assertTrue(row.height <= SingleLineRowHeight, "$title row is ${row.height} tall")
            assertTrue(abs(((text.top + text.bottom) / 2 - (icon.top + icon.bottom) / 2).value) <= 1f, "$title title centre ${(text.top + text.bottom) / 2}, icon centre ${(icon.top + icon.bottom) / 2}")
        }
    }

    @Test
    fun chatRowsRenderAt1280() {
        shell(Route.NewChat, DpSize(1280.dp, 800.dp))
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Sketch a bookshelf", useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() }
        rule.waitForIdle()

        captureChats("chat-rows-1280")
    }

    @Test
    fun chatRowsRenderAt360() {
        shell(Route.NewChat, DpSize(360.dp, 760.dp))
        rule.onNodeWithTag("screen").performTouchInput { swipe(Offset(4f, height / 2f), Offset(width * 0.8f, height / 2f)) }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Sketch a bookshelf", useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() }
        rule.waitForIdle()

        captureChats("chat-rows-360")
    }

    @Test
    fun anAgentChatInChatsShowsItsStatusDotAndAgentIcon() {
        shell()
        rule.onNode(sidebarMode("Chats")).performClick()

        assertEquals(4, rule.onAllNodesWithTag("agent-icon", useUnmergedTree = true).fetchSemanticsNodes().size)
        assertEquals(4, rule.onAllNodesWithTag("status-dot", useUnmergedTree = true).fetchSemanticsNodes().size)
    }

    @Test
    fun theChatsListRendersForComparisonWithTheArtboard() {
        shell()
        rule.onNode(sidebarMode("Chats")).performClick()
        val png = org.jetbrains.skia.Image.makeFromBitmap(rule.onAllNodes(isRoot()).onFirst().captureToImage().asSkiaBitmap()).encodeToData(org.jetbrains.skia.EncodedImageFormat.PNG)!!.bytes
        val out = java.io.File("/tmp/mycelium-build-chats-row/shots/chats-list.png")
        out.parentFile.mkdirs()
        out.writeBytes(png)

        assertEquals(true, out.length() > 5_000)
    }

    @Test
    fun chatsAreGroupedUnderTodayThisWeekAndOlder() {
        shell()
        rule.onNode(sidebarMode("Chats")).performClick()

        rule.onNodeWithText("Today").assertIsDisplayed()
        rule.onNodeWithText("This week").assertIsDisplayed()
        rule.onNodeWithText("Older").assertIsDisplayed()
        rule.onNodeWithContentDescription("Trip to Lisbon,", substring = true).assertIsDisplayed()
        rule.onNodeWithContentDescription("Compare restore strategies,", substring = true).assertIsDisplayed()
        rule.onNodeWithContentDescription("Old recipe question,", substring = true).assertIsDisplayed()
    }

    @Test
    fun openingAChatSwitchesTheSidebarToChats() {
        shell(Route.Chat("c1"))

        rule.onNodeWithContentDescription("New chat").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithContentDescription("New conversation").fetchSemanticsNodes().size)
    }

    @Test
    fun aChatHasNoTerminalGitOrNodeControls() {
        shell(Route.Chat("c1"))

        assertEquals(0, rule.onAllNodesWithContentDescription("Show terminal").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithContentDescription("Open git").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithContentDescription("Running on", substring = true).fetchSemanticsNodes().size)
    }

    @Test
    fun aWorkspaceConversationKeepsItsTerminalAndGitControls() {
        shell(Route.Chat("w1"))

        rule.onNodeWithContentDescription("Open git").assertIsDisplayed()

        rule.onNodeWithContentDescription("More").performClick()

        rule.onNodeWithText("Show terminal").assertIsDisplayed()
    }

    private fun newChatScreen() {
        shell(Route.NewChat)

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Message").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun enterStartsTheChatWithTheProviderModelAndMessage() {
        newChatScreen()

        rule.onNodeWithContentDescription("Message").performTextInput("Plan a trip to Lisbon")
        rule.onNodeWithContentDescription("Message").performKeyInput { pressKey(Key.Enter) }

        rule.waitUntil(5_000) { requests.any { it.method == HttpMethod.Post && it.url.encodedPath.endsWith("/chats") } }
        assertEquals("""{"provider_id":"p1","model":"llama3.2","prompt":"Plan a trip to Lisbon"}""", withoutClientId(bodies.last { it.contains("provider_id") }))
    }

    @Test
    fun shiftEnterAddsALineInsteadOfSending() {
        newChatScreen()

        rule.onNodeWithContentDescription("Message").performTextInput("First line")
        rule.onNodeWithContentDescription("Message").performKeyInput { withKeyDown(Key.ShiftLeft) { pressKey(Key.Enter) } }

        assertEquals(0, requests.count { it.method == HttpMethod.Post })
    }

    @Test
    fun theSendButtonWithoutAMessageSaysWhatToEnter() {
        newChatScreen()

        rule.onNodeWithContentDescription("Send").performClick()

        rule.onNodeWithText("Enter a message to start the chat.").assertIsDisplayed()
        assertEquals(0, requests.count { it.method == HttpMethod.Post })
    }

    @Test
    fun theModelMenuListsChatModelsAndTheChoiceIsWhatTheChatStartsWith() {
        newChatScreen()

        rule.onNodeWithContentDescription("Model: llama3.2").performClick()

        rule.onAllNodesWithText("Ollama").onFirst().assertIsDisplayed()
        rule.onNodeWithText("Anthropic").assertIsDisplayed()

        rule.onNodeWithText("claude-sonnet-5-5").performClick()
        rule.onNodeWithContentDescription("Model: claude-sonnet-5-5").assertIsDisplayed()
        rule.onNodeWithContentDescription("Message").performTextInput("Hello")
        rule.onNodeWithContentDescription("Send").performClick()

        rule.waitUntil(5_000) { requests.any { it.method == HttpMethod.Post && it.url.encodedPath.endsWith("/chats") } }
        assertEquals("""{"provider_id":"p2","model":"claude-sonnet-5-5","prompt":"Hello"}""", withoutClientId(bodies.last { it.contains("provider_id") }))
    }

    @Test
    fun searchingTheModelMenuNarrowsItToMatchingModelsAndEnterPicksTheFirst() {
        newChatScreen()

        rule.onNodeWithContentDescription("Model: llama3.2").performClick()
        rule.onNodeWithContentDescription("Search models").performTextInput("qwen")

        assertEquals(0, rule.onAllNodesWithText("claude-sonnet-5-5").fetchSemanticsNodes().size)
        rule.onNodeWithContentDescription("Search models").performImeAction()

        rule.onNodeWithContentDescription("Model: qwen3").assertIsDisplayed()
    }

    @Test
    fun searchTermsMatchTheProviderAndTheModelTogether() {
        providers = "[$Provider,$OpenRouter]"
        newChatScreen()

        rule.onNodeWithContentDescription("Model: llama3.2").performClick()
        rule.onNodeWithContentDescription("Search models").performTextInput("router sonnet")

        rule.onNodeWithText("anthropic/claude-sonnet-5-5").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("anthropic/claude-haiku-5-5").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("qwen3").fetchSemanticsNodes().size)
    }

    @Test
    fun modelsWithAVendorPrefixAreGroupedUnderIt() {
        providers = "[$Provider,$OpenRouter]"
        newChatScreen()

        rule.onNodeWithContentDescription("Model: llama3.2").performClick()

        rule.onNodeWithText("OpenRouter · anthropic").assertIsDisplayed()
        rule.onNodeWithText("anthropic/claude-sonnet-5-5").assertIsDisplayed()
    }

    @Test
    fun starringAModelPutsItUnderFavouritesAndSavesItInAgentSettings() {
        newChatScreen()

        rule.onNodeWithContentDescription("Model: llama3.2").performClick()
        rule.onNodeWithContentDescription("Add to favourites: qwen3").performClick()

        rule.onNodeWithText("Favourites").assertIsDisplayed()
        rule.onAllNodesWithContentDescription("Remove from favourites: qwen3").onFirst().assertIsDisplayed()
        rule.waitUntil(5_000) { requests.any { it.method == HttpMethod.Put && it.url.encodedPath.endsWith("/agent-settings") } }
        assertEquals("""{"any_model":[{"provider_id":"p1","model":"qwen3"}]}""", bodies.last { it.contains("any_model") })
    }

    @Test
    fun anAttachedFileIsUploadedToTheNewChatAndSentWithTheMessage() {
        ChatPlatform.picked = listOf(PickedFile("notes.txt", "text/plain", "hello".encodeToByteArray()))
        newChatScreen()

        rule.onNodeWithContentDescription("Attach files").performClick()
        rule.onNodeWithContentDescription("Attached: notes.txt, 5 B").assertIsDisplayed()
        rule.onNodeWithContentDescription("Message").performTextInput("Summarise this")
        rule.onNodeWithContentDescription("Send").performClick()

        rule.waitUntil(5_000) { requests.any { it.url.encodedPath.endsWith("/prompt") } }
        ChatPlatform.picked = emptyList()
        assertEquals("""{"provider_id":"p1","model":"llama3.2"}""", withoutClientId(bodies.last { it.contains("provider_id") }))
        assertEquals("""{"text":"Summarise this","attachments":[{"sha256":"abc","name":"notes.txt","media_type":"text/plain","size":5}]}""", withoutClientId(bodies.last { it.contains("Summarise") }))
    }

    @Test
    fun anOpenChatShowsItsProviderAndModelAndSwitchingPatchesTheConversation() {
        shell(Route.Chat("c1"))

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Model: llama3.2").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Model: llama3.2").performClick()
        rule.onNodeWithText("claude-sonnet-5-5").performClick()

        rule.waitUntil(5_000) { requests.any { it.method == HttpMethod.Patch } }
        assertEquals("""{"provider_id":"p2","model":"claude-sonnet-5-5"}""", bodies.last { it.contains("provider_id") })
    }

    @Test
    fun aChatWhoseProviderWasRemovedAsksForAModelInTheModelControl() {
        removedProvider = true
        shell(Route.Chat("c1"))

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Model: Choose a model").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Model: Choose a model").performClick()
        rule.onNodeWithText("qwen3").performClick()

        rule.waitUntil(5_000) { requests.any { it.method == HttpMethod.Patch } }
        assertEquals("""{"provider_id":"p1","model":"qwen3"}""", bodies.last { it.contains("provider_id") })
    }

    @Test
    fun theThreadMarksWhereTheChatSwitchedModel() {
        chatEvents = """[{"conversation_id":"c1","seq":1,"kind":"model_changed","payload":{"provider_id":"p2","provider_name":"Anthropic","model":"claude-sonnet-5-5"},"created_at":"2026-10-22T10:00:00Z"}]"""
        shell(Route.Chat("c1"))

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Switched to Anthropic · claude-sonnet-5-5").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun withoutAProviderTheNewChatScreenPointsToSettings() {
        providers = "[]"
        shell(Route.NewChat)

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Open Settings").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithText("Open Settings").performClick()

        rule.onNodeWithText("Appearance").assertIsDisplayed()
    }
}
