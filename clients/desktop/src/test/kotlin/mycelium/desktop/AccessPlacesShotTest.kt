package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.runDesktopComposeUiTest
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.ChatToolsSettings
import mycelium.ui.ModelProvidersSettings
import mycelium.ui.MyTheme
import mycelium.ui.MyceliumTheme
import org.junit.Rule
import kotlin.test.Test

private const val Providers = """[
    {"id":"p1","kind":"openai_compatible","name":"Willow","base_url":"https://models.example.com/v1","key_hint":"wxyz","models":["qwen3","gemma3"],"created_at":"2026-10-22T10:00:00Z","model_class":"zdr","hosted_in_eu":true},
    {"id":"p2","kind":"anthropic","name":"Orion","key_hint":"9c1e","models":["claude-opus-5-5"],"created_at":"2026-10-22T10:00:00Z"}
]"""

@OptIn(ExperimentalTestApi::class)
class AccessPlacesShotTest {
    @get:Rule
    val scopes = TestScopes()

    private fun store(): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            when {
                path.endsWith("/groups") -> respond("[$AcmeGroup]", HttpStatusCode.OK, json)
                path.endsWith("/model-providers") -> respond(Providers, HttpStatusCode.OK, json)
                path.endsWith("/chat-tool-servers") -> respond("[${MailA.replace("\"enabled\":true", "\"enabled\":true,\"blocked\":{\"cloud\":true,\"eu\":true}")},$MailB,$CalendarServer]", HttpStatusCode.OK, json)
                path.endsWith("/forges") || path.endsWith("/integration-calls") -> respond("[]", HttpStatusCode.OK, json)
                else -> respond("{}", HttpStatusCode.OK, json)
            }
        }

        return Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
    }

    private fun ComposeUiTest.show(content: @Composable (Store) -> Unit) {
        val store = store()

        setContent {
            MyceliumTheme(true) {
                Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent).verticalScroll(rememberScrollState()).padding(16.dp)) { content(store) }
            }
        }
    }

    private fun accessAt(width: Int) = runDesktopComposeUiTest(width = width, height = 900) {
        val zdr = SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab) and hasText("ZDR models")
        show { ChatToolsSettings(it) }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Access").fetchSemanticsNodes().isNotEmpty() }
        onNodeWithText("Access").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodes(zdr).fetchSemanticsNodes().isNotEmpty() }
        onNode(zdr).performClick()
        textIsWhole(listOf("Cloud models", "ZDR models", "EU models", "Local models"))
        saveShot("208-access-$width")
    }

    private fun providersAt(width: Int) = runDesktopComposeUiTest(width = width, height = 900) {
        show { ModelProvidersSettings(it, manageProviders = true) }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Hosted in the EU, Willow").fetchSemanticsNodes().isNotEmpty() }
        when (width) {
            360 -> textIsWhole(listOf("Hosted in the EU"))
            else -> {
                onNodeWithText("EU").assertExists()
                onAllNodesWithText("Hosted in the EU").assertCountEquals(0)
            }
        }

        onNodeWithContentDescription("Hosted in the EU, Orion").assertExists()
        saveShot("208-providers-$width")
    }

    @Test
    fun theFourModelPlacesAreWholeAt360() = accessAt(360)

    @Test
    fun theFourModelPlacesAreWholeAt1280() = accessAt(1280)

    @Test
    fun eachProvidersEuCheckboxIsWholeAt360() = providersAt(360)

    @Test
    fun eachProvidersEuCheckboxIsWholeAt1280() = providersAt(1280)
}
