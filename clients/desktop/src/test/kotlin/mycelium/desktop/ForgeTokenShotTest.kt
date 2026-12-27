package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.runDesktopComposeUiTest
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.ForgesSettings
import mycelium.ui.MyTheme
import mycelium.ui.MyceliumTheme
import org.junit.Rule
import kotlin.test.Test

private const val Row = "More for GitLab account sam on git.example.com"

@OptIn(ExperimentalTestApi::class)
class ForgeTokenShotTest {
    @get:Rule
    val scopes = TestScopes()

    private fun ComposeUiTest.showForges() {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            when (request.method) {
                HttpMethod.Put -> respond("""{"error":"forge_account_differs","message":"This token is for alex. Paste a token for sam."}""", HttpStatusCode.BadRequest, json)
                else -> respond("""[{"id":"f2","kind":"gitlab","base_url":"https://git.example.com","account":"sam","token_hint":"1234","organisations":["sam","atlas","orion"],"created_at":"2026-10-22T10:00:00Z"}]""", HttpStatusCode.OK, json)
            }
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        setContent {
            MyceliumTheme(true) {
                Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent).padding(16.dp)) { ForgesSettings(store) }
            }
        }
    }

    private fun replaceTokenAt(width: Int) = runDesktopComposeUiTest(width = width, height = 700) {
        showForges()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription(Row).fetchSemanticsNodes().isNotEmpty() }
        onNodeWithContentDescription(Row).performClick()
        textIsWhole(listOf("Replace token", "Disconnect"))
        saveShot("240-menu-$width")

        onNodeWithText("Replace token").performClick()
        textIsWhole(listOf("Replace token for git.example.com", "Use a token with the api scope.", "Cancel"))
        saveShot("240-dialog-$width")

        onNodeWithContentDescription("Personal access token").performTextInput("fixture-token-alex")
        onNodeWithText("Replace token").performClick()
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("This token is for alex.", substring = true).fetchSemanticsNodes().isNotEmpty() }
        textIsWhole(listOf("This token is for alex. Paste a token for sam."))
        saveShot("240-refused-$width")
    }

    @Test
    fun theReplaceTokenDialogIsWholeAt360() = replaceTokenAt(360)

    @Test
    fun theReplaceTokenDialogIsWholeAt1280() = replaceTokenAt(1280)
}
