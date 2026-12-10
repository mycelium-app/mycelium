package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.respond
import io.ktor.client.request.HttpRequestData
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.runBlocking
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.ModelProvidersSettings
import mycelium.ui.MyTheme
import mycelium.ui.MyceliumTheme
import mycelium.ui.Tokens
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val SpentAndSignedOutJson = """[
{"id":"n1","name":"willow","hostname":"willow","os":"linux","arch":"x86_64","version":"0.1.0","address":"192.0.2.10","online":true,"draining":false,
 "agents":[{"agent":"claude","version":"2.1.308","available":true},{"agent":"codex","version":"0.1.0","available":true}],
 "logins":[{"agent":"claude","account":"sam@example.com","method":"oauth_token","state":"signed_in","out_of_credits":true}]},
{"id":"n2","name":"atlas","hostname":"atlas","os":"linux","arch":"x86_64","version":"0.1.0","address":"192.0.2.11","online":false,"last_seen_at":"2026-12-09T10:00:00Z","draining":false,
 "agents":[{"agent":"claude","version":"2.1.308","available":true}],
 "logins":[]}]"""

private const val ReadyJson = """[
{"id":"n1","name":"willow","hostname":"willow","os":"linux","arch":"x86_64","version":"0.1.0","address":"192.0.2.10","online":true,"draining":false,
 "agents":[{"agent":"claude","version":"2.1.308","available":true}],
 "logins":[{"agent":"claude","account":"sam@example.com","method":"oauth_token","state":"signed_in","usage_left":60}]}]"""

private const val SavantJson = """{"id":"p1","kind":"openai_compatible","name":"SubQ Savant","base_url":"https://api.example.com/v1","key_hint":"wxyz","models":["savant"],"created_at":"2026-12-09T10:00:00Z"}"""

class ChatModelsOverviewTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val requests = java.util.concurrent.CopyOnWriteArrayList<HttpRequestData>()

    private fun store(nodesJson: String, providersJson: String = "[]"): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = SynchronousMockEngine { request ->
            requests += request
            val path = request.url.encodedPath

            when {
                path.endsWith("/logins") -> respond("""{"login_id":"l1"}""", HttpStatusCode.OK, json)
                path.endsWith("/nodes") -> respond(nodesJson, HttpStatusCode.OK, json)
                path.endsWith("/model-providers") -> respond(providersJson, HttpStatusCode.OK, json)
                else -> respond("[]", HttpStatusCode.OK, json)
            }
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking { store.refresh() }

        return store
    }

    private fun show(store: Store) {
        rule.setContent { MyceliumTheme(true) { ModelProvidersSettings(store) } }
        rule.waitUntil(5_000) { requests.any { it.url.encodedPath.endsWith("/model-providers") } }
        rule.waitForIdle()
    }

    @Test
    fun withNoModelReadyTheSetupActionsComeFirst() {
        show(store(SpentAndSignedOutJson))

        rule.onNodeWithText("Needs attention").assertIsDisplayed()
        rule.onNodeWithText("No model is ready").assertIsDisplayed()
        rule.onNodeWithContentDescription("Sign in Codex on willow").assertIsDisplayed()
        rule.onNodeWithText("Claude Code · sam@example.com").assertIsDisplayed()
        rule.onNodeWithText("atlas").assertIsDisplayed()
        rule.onNodeWithText("Offline").assertIsDisplayed()
    }

    @Test
    fun signingInFromTheOverviewStartsTheProvidersSignInOnThatNode() {
        show(store(SpentAndSignedOutJson))

        rule.onNodeWithContentDescription("Sign in Codex on willow").performClick()
        rule.waitUntil(5_000) { requests.any { it.method == HttpMethod.Post && it.url.encodedPath.endsWith("/logins") } }

        assertEquals("/api/v1/nodes/n1/logins", requests.last { it.method == HttpMethod.Post }.url.encodedPath)
    }

    @Test
    fun addAProviderOpensTheProviderForm() {
        show(store(SpentAndSignedOutJson))

        rule.onNodeWithContentDescription("Base URL").assertDoesNotExist()
        rule.onAllNodesWithText("Add a provider").onFirst().performClick()

        rule.onNodeWithContentDescription("Base URL").assertIsDisplayed()
    }

    @Test
    fun aSignedInAgentIsListedAsConnectedAndNothingNeedsAttention() {
        show(store(ReadyJson, "[$SavantJson]"))

        rule.onNodeWithText("Needs attention").assertDoesNotExist()
        rule.onNodeWithText("Connected").assertIsDisplayed()
        rule.onNodeWithText("Signed in on willow").assertIsDisplayed()
        rule.onNodeWithText("SubQ Savant").assertIsDisplayed()
        rule.onNodeWithContentDescription("Accounts and nodes").assertIsDisplayed()
    }

    @Test
    fun theOverviewRendersAt360And1280PixelsWide() {
        for ((name, nodes) in listOf("attention" to SpentAndSignedOutJson, "connected" to ReadyJson)) {
            val store = store(nodes, "[$SavantJson]")

            for (width in listOf(360, 1280)) {
                val shot = renderAt("chat-models-$name-$width", dark = true, phone = width < 600, width = width, height = 1100) {
                    Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent).padding(16.dp)) {
                        Column(Modifier.widthIn(max = Tokens.Size.Page)) { ModelProvidersSettings(store) }
                    }
                }

                assertTrue(shot.length() > 5_000)
            }
        }
    }
}
