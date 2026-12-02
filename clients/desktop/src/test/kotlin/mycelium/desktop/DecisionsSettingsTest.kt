package mycelium.desktop

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.CompletableDeferred
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.DecisionsSettings
import mycelium.ui.MyceliumTheme
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val JevJson = """{"id":"d1","name":"OpenJev","base_url":"http://gpu-box.example:8080","model":"openjev-latest","uses":["decide"],"created_at":"2026-10-27T10:00:00Z"}"""

class DecisionsSettingsTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val posted = CopyOnWriteArrayList<Pair<String, String>>()
    private var listed = "[$JevJson]"

    private fun store(chatProviders: CompletableDeferred<String>? = null, modelsReady: CompletableDeferred<Unit>? = null): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val body = String(request.body.toByteArray())

            when {
                request.url.encodedPath.endsWith("/model-providers") -> respond(chatProviders?.await() ?: "[]", HttpStatusCode.OK, json)
                request.method == HttpMethod.Post && request.url.encodedPath.endsWith("/test") -> {
                    posted += "test" to body
                    modelsReady?.await()
                    respond("""{"models":["openjev-latest","diffusiongemma-26b"]}""", HttpStatusCode.OK, json)
                }

                request.method == HttpMethod.Post -> {
                    posted += "create" to body
                    respond(JevJson.replace("OpenJev", "Home"), HttpStatusCode.Created, json)
                }

                else -> respond(listed, HttpStatusCode.OK, json)
            }
        }

        return Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
    }

    @Test
    fun lateSourceChoicesKeepTheAddressAndSaveControlsInPlace() {
        val providers = CompletableDeferred<String>()
        val store = store(providers)
        rule.setContent { MyceliumTheme(true) { DecisionsSettings(store) } }

        rule.onNodeWithText("Add a decisions provider").performClick()
        val address = rule.onNodeWithContentDescription("Address")
        val save = rule.onNodeWithText("Save")
        val addressBounds = address.getUnclippedBoundsInRoot()
        val saveBounds = save.getUnclippedBoundsInRoot()
        providers.complete("""[{"id":"p1","kind":"openai_compatible","name":"Sam's models","base_url":"https://models.example.com","models":["alex"],"created_at":"2026-11-01T10:00:00Z"}]""")
        rule.waitUntil(5_000) { rule.onAllNodesWithText("A Jev server").fetchSemanticsNodes().isNotEmpty() }

        assertEquals(addressBounds, address.getUnclippedBoundsInRoot())
        assertEquals(saveBounds, save.getUnclippedBoundsInRoot())
        rule.onNodeWithContentDescription("Source: A Jev server").performClick()
        rule.onNodeWithText("Sam's models").assertExists()
    }

    @Test
    fun theSectionListsEachProviderWithItsModelAndWhatItIsUsedFor() {
        val store = store()
        rule.setContent { MyceliumTheme(true) { DecisionsSettings(store) } }

        rule.waitUntil(5_000) { rule.onAllNodesWithText("OpenJev").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("openjev-latest").assertExists()
        rule.onNodeWithText("decide").assertExists()
        rule.onNodeWithText("No key").assertExists()
    }

    @Test
    fun testingTheConnectionFillsTheModelMenuAndSaveSendsTheChosenUses() {
        listed = "[]"
        val modelsReady = CompletableDeferred<Unit>()
        val providers = CompletableDeferred<String>()
        val store = store(providers, modelsReady)
        rule.setContent { MyceliumTheme(true) { DecisionsSettings(store) } }

        rule.onNodeWithText("Add a decisions provider").performClick()
        rule.onNodeWithContentDescription("Name").performTextInput("Home")
        rule.onNodeWithContentDescription("Address").performTextInput("http://gpu-box.example:8080")
        val name = rule.onNodeWithContentDescription("Name")
        val address = rule.onNodeWithContentDescription("Address")
        val sourceGap = address.getUnclippedBoundsInRoot().top - name.getUnclippedBoundsInRoot().top
        providers.complete("[]")
        rule.waitUntil(5_000) { address.getUnclippedBoundsInRoot().top - name.getUnclippedBoundsInRoot().top < sourceGap }

        val save = rule.onNodeWithText("Save")
        val test = rule.onNodeWithText("Test")
        val uses = rule.onNodeWithText("Use it for")
        val beforeTest = uses.getUnclippedBoundsInRoot().top - test.getUnclippedBoundsInRoot().top
        test.performClick()
        val saveBounds = save.getUnclippedBoundsInRoot()
        assertTrue(uses.getUnclippedBoundsInRoot().top - test.getUnclippedBoundsInRoot().top > beforeTest)
        modelsReady.complete(Unit)
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Connected. The server offers 2 models.").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(saveBounds, rule.onNodeWithText("Save").getUnclippedBoundsInRoot())
        rule.onNodeWithText("Save").performClick()

        rule.waitUntil(5_000) { posted.any { it.first == "create" } }
        assertEquals("""{"name":"Home","base_url":"http://gpu-box.example:8080","model":"openjev-latest","uses":["decide"]}""", posted.first { it.first == "create" }.second)
    }

    @Test
    fun aFailedTestKeepsTheDialogOpenAndExplainsWhy() {
        listed = "[]"
        val failing = MockEngine { respond("""{"error":"decision_provider_failed","message":"The server refused that key. Check it was copied whole and has not been revoked."}""", HttpStatusCode.BadRequest, headersOf(HttpHeaders.ContentType, "application/json")) }
        val store = Store(MyceliumApi("https://mycelium.test", "token", failing), scopes.create())
        rule.setContent { MyceliumTheme(true) { DecisionsSettings(store) } }

        rule.onNodeWithText("Add a decisions provider").performClick()
        rule.onNodeWithText("Test").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("The server refused that key", substring = true).fetchSemanticsNodes().isNotEmpty() }
        rule.onAllNodesWithText("Save").assertCountEquals(1)
        assertTrue(posted.isEmpty())
    }
}

class DecisionsSettingsRenderTest {
    @Test
    fun theDecisionsSectionAndItsDialogRender() {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { respond("[$JevJson]", HttpStatusCode.OK, json) }
        val scopesRule = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.Dispatchers.Default)
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopesRule)
        val section = renderAt("decisions-settings", true, false) { DecisionsSettings(store) }

        assertTrue(section.length() > 2_000)
    }
}
