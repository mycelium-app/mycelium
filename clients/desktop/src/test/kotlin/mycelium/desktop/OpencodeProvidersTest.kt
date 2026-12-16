package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.performClick
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import java.util.concurrent.CopyOnWriteArrayList
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.OpencodeProvidersDialog
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val ThreeProviders = """[
{"id":"p1","kind":"openai_compatible","name":"SubQ","base_url":"https://models.example.com/v1","key_hint":"9876","models":["subq-savant-1.4"],"created_at":"2026-12-01T10:00:00Z","used_by_opencode":true},
{"id":"p2","kind":"openai_compatible","name":"OpenRouter","base_url":"https://router.example.com/v1","key_hint":"4412","models":["large"],"created_at":"2026-12-01T10:00:00Z"},
{"id":"p3","kind":"openai_compatible","name":"Ollama","base_url":"http://127.0.0.1:11434/v1","models":["small"],"created_at":"2026-12-01T10:00:00Z"}]"""

class OpencodeProvidersTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val saved = CopyOnWriteArrayList<String>()
    private var refusal: String? = null
    private var closed = false

    private fun show(touch: Boolean = false) {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = SynchronousMockEngine { request ->
            val path = request.url.encodedPath
            val refused = refusal

            when {
                request.method == HttpMethod.Put && path.endsWith("/opencode/providers") -> {
                    saved += String(request.body.toByteArray())

                    if (refused == null) respond(ThreeProviders, HttpStatusCode.OK, json) else respond("""{"error":"provider_name_taken","message":"$refused"}""", HttpStatusCode.BadRequest, json)
                }

                path.endsWith("/model-providers") -> respond(ThreeProviders, HttpStatusCode.OK, json)
                else -> respond("[]", HttpStatusCode.OK, json)
            }
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        rule.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalTouch provides touch) { OpencodeProvidersDialog(store) { closed = true } }
            }
        }

        rule.waitForIdle()
    }

    @Test
    fun theProvidersInUseAreTickedAndEachSaysWhichKeyItHas() {
        show()

        rule.onNodeWithContentDescription("SubQ").assert(hasStateDescription("On"))
        rule.onNodeWithContentDescription("OpenRouter").assert(hasStateDescription("Off"))
        rule.onNodeWithText("Key ending 9876").assertExists()
        rule.onNodeWithText("No key needed").assertExists()
    }

    @Test
    fun onATouchScreenTheSheetShowsEveryProvider() {
        show(touch = true)

        for (name in listOf("SubQ", "OpenRouter", "Ollama")) {
            rule.onNodeWithText(name).assertIsDisplayed()
        }
    }

    @Test
    fun savingSendsEveryChosenProviderAndCloses() {
        show()

        rule.onNodeWithContentDescription("OpenRouter").performClick()
        rule.onNodeWithText("Save").performClick()
        rule.waitUntil(5_000) { closed }

        assertEquals(listOf("""{"provider_ids":["p1","p2"]}"""), saved.toList())
    }

    @Test
    fun aRefusedChoiceStaysOpenAndSaysWhy() {
        refusal = "Two of these providers are called SubQ."
        show()

        rule.onNodeWithText("Save").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Two of these providers are called SubQ.").fetchSemanticsNodes().isNotEmpty() }

        assertTrue(!closed)
        rule.onNodeWithContentDescription("SubQ").assert(hasStateDescription("On"))
    }
}
