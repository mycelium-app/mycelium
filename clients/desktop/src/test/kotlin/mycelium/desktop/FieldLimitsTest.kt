package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.graphics.toAwtImage
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.runDesktopComposeUiTest
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performTextInput
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.serialization.builtins.ListSerializer
import mycelium.api.ChatToolServer
import mycelium.api.MyceliumApi
import mycelium.api.MyceliumJson
import mycelium.state.Store
import mycelium.ui.ChatToolsSettings
import mycelium.ui.IntegrationAccess
import mycelium.ui.LocalTouch
import mycelium.ui.MyTheme
import mycelium.ui.MyceliumTheme
import mycelium.ui.Tokens
import org.junit.Rule
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import javax.imageio.ImageIO
import kotlin.test.Test
import kotlin.test.assertEquals

private const val TasksTools = """[{"name":"create_task","kind":"write","fields":["lane","title"]},{"name":"search_tasks","kind":"read","fields":["query"]}]"""

private const val TasksLimited = """{"id":"m1","name":"Micro Macro","kind":"mcp","url":"https://tasks.example.test","enabled":true,"tools":$TasksTools,"blocked":{"limits":[{"group_id":"g1","limits":[{"field":"lane","allowed":["micro"],"when_missing":"fill"}],"blocked_tools":["search_tasks"]}]},"created_at":"2026-10-22T10:00:00Z"}"""

private const val TasksOpen = """{"id":"m1","name":"Micro Macro","kind":"mcp","url":"https://tasks.example.test","enabled":true,"tools":$TasksTools,"created_at":"2026-10-22T10:00:00Z"}"""

private fun radio(label: String) = hasText(label) and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.RadioButton)

@OptIn(ExperimentalTestApi::class)
class FieldLimitsTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val saved = CopyOnWriteArrayList<String>()

    private fun store(server: String): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val body = String(request.body.toByteArray())

            when {
                path.endsWith("/limits") && request.method == HttpMethod.Put -> {
                    saved += body
                    respond(server, HttpStatusCode.OK, json)
                }
                path.endsWith("/groups") -> respond("""[{"id":"g1","name":"Personal","folders":[],"created_at":"2026-10-22T10:00:00Z"}]""", HttpStatusCode.OK, json)
                path.endsWith("/chat-tool-servers") -> respond("[$server]", HttpStatusCode.OK, json)
                else -> respond("[]", HttpStatusCode.OK, json)
            }
        }
        return Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
    }

    private fun show(server: String) {
        val store = store(server)

        rule.setContent { MyceliumTheme(true) { Column(Modifier.verticalScroll(rememberScrollState())) { ChatToolsSettings(store) } } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Micro Macro").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Access").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Personal").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Personal").performClick()
    }

    @Test
    fun aGroupShowsTheLimitedFieldItsValuesAndTheToolsThatTakeNoSuchField() {
        show(TasksLimited)

        rule.onNodeWithText("1 field limited").assertExists()
        rule.onNodeWithText("micro").assertExists()
        rule.onNode(radio("Fill in")).assertIsSelected()
        rule.onNodeWithText("Takes no lane, so it would reach every lane").assertExists()
        rule.onNode(radio("Block")).assertIsSelected()
    }

    @Test
    fun addingASecondValueSavesItAndRefusesCallsThatLeaveTheFieldOut() {
        show(TasksLimited)

        rule.onNodeWithContentDescription("Add a value to lane").performTextInput("meso")
        rule.onNodeWithContentDescription("Add a value to lane").performImeAction()

        rule.waitUntil(5_000) { saved.isNotEmpty() }
        assertEquals("""{"group_id":"g1","limits":[{"field":"lane","allowed":["micro","meso"],"when_missing":"refuse"}],"blocked_tools":["search_tasks"]}""", saved.last())
    }

    @Test
    fun allowingABlockedToolSavesTheGroupWithoutIt() {
        show(TasksLimited)

        rule.onNode(radio("Allow")).performClick()

        rule.waitUntil(5_000) { saved.isNotEmpty() }
        assertEquals("""{"group_id":"g1","limits":[{"field":"lane","allowed":["micro"],"when_missing":"fill"}]}""", saved.last())
    }

    @Test
    fun aFieldChosenFromLimitAFieldIsSavedOnceItHasAValue() {
        show(TasksOpen)

        rule.onNodeWithContentDescription("Limit a field of tasks.example.test").performClick()
        rule.onNodeWithText("lane").performClick()
        rule.onNodeWithContentDescription("Add a value to lane").performTextInput("micro")
        rule.onNodeWithContentDescription("Add a value to lane").performImeAction()

        rule.waitUntil(5_000) { saved.isNotEmpty() }
        assertEquals("""{"group_id":"g1","limits":[{"field":"lane","allowed":["micro"],"when_missing":"fill"}]}""", saved.last())
    }

    private fun render(width: Int) = runDesktopComposeUiTest(width = width, height = 900) {
        val store = store(TasksLimited)
        val servers = MyceliumJson.decodeFromString(ListSerializer(ChatToolServer.serializer()), "[$TasksLimited]")

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600)) {
                MyceliumTheme(true) {
                    Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent).padding(16.dp)) {
                        Column(Modifier.widthIn(max = Tokens.Size.Page).verticalScroll(rememberScrollState())) { IntegrationAccess(store, servers) {} }
                    }
                }
            }
        }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Personal").fetchSemanticsNodes().isNotEmpty() }
        onNodeWithText("Personal").performClick()
        waitForIdle()
        ImageIO.write(onAllNodes(isRoot()).onLast().captureToImage().toAwtImage(), "png", File("build/screens/field-limits-$width.png").also { it.parentFile.mkdirs() })
    }

    @Test
    fun theLimitsRenderAtAPhoneWidth() = render(360)

    @Test
    fun theLimitsRenderAtALaptopWidth() = render(1280)
}
