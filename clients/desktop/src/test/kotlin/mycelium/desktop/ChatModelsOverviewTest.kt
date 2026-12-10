package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.client.request.HttpRequestData
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.runBlocking
import mycelium.api.ModelProvider
import mycelium.api.MyceliumApi
import mycelium.api.MyceliumJson
import mycelium.api.NodeSummary
import mycelium.state.modelOptions
import mycelium.ui.ModelPicker
import mycelium.ui.ModelPickerControls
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
    private val saves = java.util.concurrent.CopyOnWriteArrayList<String>()
    private var settingsJson = """{"default_model":{"any_model":true}}"""
    private var saveFails = false

    private fun store(nodesJson: String, providersJson: String = "[]"): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = SynchronousMockEngine { request ->
            requests += request
            val path = request.url.encodedPath

            when {
                path.endsWith("/logins") -> respond("""{"login_id":"l1"}""", HttpStatusCode.OK, json)
                path.endsWith("/nodes") -> respond(nodesJson, HttpStatusCode.OK, json)
                path.endsWith("/model-providers") -> respond(providersJson, HttpStatusCode.OK, json)
                path.endsWith("/agent-settings") && request.method == HttpMethod.Put -> {
                    val body = String(request.body.toByteArray())

                    saves += body

                    if (saveFails) {
                        respond("""{"error":"unavailable","message":"Try again."}""", HttpStatusCode.ServiceUnavailable, json)
                    } else {
                        settingsJson = body
                        respond(body, HttpStatusCode.OK, json)
                    }
                }
                path.endsWith("/agent-settings") -> respond(settingsJson, HttpStatusCode.OK, json)
                else -> respond("[]", HttpStatusCode.OK, json)
            }
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking { store.refresh() }

        return store
    }

    private fun show(store: Store, manageProviders: Boolean = false) {
        rule.setContent { MyceliumTheme(true) { ModelProvidersSettings(store, manageProviders = manageProviders) } }
        rule.waitUntil(5_000) { requests.any { it.url.encodedPath.endsWith("/model-providers") } }
        rule.waitForIdle()
    }

    @Test
    fun theDefaultModelComesFirstAndStartsOnAutomatic() {
        show(store(ReadyJson, "[$SavantJson]"))

        val default = rule.onNodeWithText("Default model").getUnclippedBoundsInRoot().top
        val connected = rule.onNodeWithText("Connected providers").getUnclippedBoundsInRoot().top

        assertTrue(default < connected)
        rule.onNodeWithContentDescription("Model: Automatic").assertIsDisplayed()
    }

    @Test
    fun choosingTheDefaultModelSavesItToAgentSettingsAndAutomaticSavesTheAnyModelChoice() {
        show(store(ReadyJson, "[$SavantJson]"))

        rule.onNodeWithContentDescription("Model: Automatic").performClick()
        rule.onNodeWithContentDescription("Chat: savant").performClick()

        rule.onNodeWithContentDescription("Model: savant").assertIsDisplayed()
        rule.waitUntil(5_000) { saves.isNotEmpty() }
        assertTrue(saves.last().contains(""""default_model":{"provider_id":"p1","model":"savant"}"""), saves.last())

        rule.waitForIdle()
        rule.onNodeWithContentDescription("Model: savant").performClick()
        rule.onNodeWithText("Automatic").performClick()
        rule.waitUntil(5_000) { saves.size == 2 }

        assertTrue(saves.last().contains(""""default_model":{"any_model":true}"""), saves.last())
    }

    @Test
    fun aSavedDefaultModelIsShownWhenThePageOpens() {
        settingsJson = """{"default_model":{"provider_id":"p1","model":"savant"}}"""
        show(store(ReadyJson, "[$SavantJson]"))

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Model: savant").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun aDefaultModelThatFailsToSaveGoesBackAndOffersTryAgain() {
        saveFails = true
        show(store(ReadyJson, "[$SavantJson]"))

        rule.onNodeWithContentDescription("Model: Automatic").performClick()
        rule.onNodeWithContentDescription("Chat: savant").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Try again").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Model: Automatic").assertIsDisplayed()
        rule.onNodeWithText("The default model was not saved. Check your connection, then try again.").assertIsDisplayed()

        saveFails = false
        rule.onNodeWithText("Try again").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Model: savant").fetchSemanticsNodes().isNotEmpty() && rule.onAllNodesWithText("Try again").fetchSemanticsNodes().isEmpty() }

        assertEquals(2, saves.size)
    }

    @Test
    fun withNoModelReadyTheSetupActionsComeFirst() {
        show(store(SpentAndSignedOutJson))

        val attention = rule.onNodeWithText("Needs attention").getUnclippedBoundsInRoot().top
        val connected = rule.onNodeWithText("Connected providers").getUnclippedBoundsInRoot().top

        assertTrue(attention < connected)
        rule.onNodeWithText("No model is ready").assertIsDisplayed()
        rule.onNodeWithContentDescription("Sign in Codex on willow").assertIsDisplayed()
        rule.onNodeWithText("Claude Code · sam@example.com").assertIsDisplayed()
        rule.onNodeWithText("atlas").assertIsDisplayed()
        rule.onNodeWithText("Offline").assertIsDisplayed()
    }

    @Test
    fun anAgentUnderNeedsAttentionIsNotListedAgainUnderConnectedProviders() {
        show(store(SpentAndSignedOutJson, "[$SavantJson]"))

        rule.onNodeWithText("Claude Code").assertDoesNotExist()
        rule.onAllNodesWithText("SubQ Savant").assertCountEquals(1)
    }

    @Test
    fun signingInFromTheOverviewStartsTheProvidersSignInOnThatNode() {
        show(store(SpentAndSignedOutJson))

        rule.onNodeWithContentDescription("Sign in Codex on willow").performClick()
        rule.waitUntil(5_000) { requests.any { it.method == HttpMethod.Post && it.url.encodedPath.endsWith("/logins") } }

        assertEquals("/api/v1/nodes/n1/logins", requests.last { it.method == HttpMethod.Post }.url.encodedPath)
    }

    @Test
    fun addProviderBelowTheOverviewOpensTheProviderForm() {
        show(store(ReadyJson))

        rule.onNodeWithContentDescription("Base URL").assertDoesNotExist()
        rule.onNodeWithText("Add provider").performClick()

        rule.onNodeWithContentDescription("Base URL").assertIsDisplayed()
    }

    @Test
    fun connectedProvidersListsSignedInAgentsAndApiProvidersOnceWithASingularCount() {
        show(store(ReadyJson, "[$SavantJson]"))

        rule.onNodeWithText("Needs attention").assertDoesNotExist()
        rule.onNodeWithText("Signed in on willow").assertIsDisplayed()
        rule.onAllNodesWithText("SubQ Savant").assertCountEquals(1)
        rule.onNodeWithText("1 model").assertIsDisplayed()
        rule.onNodeWithContentDescription("Advanced: accounts and nodes").assertIsDisplayed()
    }

    @Test
    fun manageOpensTheProviderManagementViewAndBackReturns() {
        show(store(ReadyJson, "[$SavantJson]"))

        rule.onNodeWithContentDescription("Manage connected providers").performClick()

        rule.onNodeWithText("API providers").assertIsDisplayed()
        rule.onNodeWithContentDescription("More for SubQ Savant").assertIsDisplayed()
        rule.onNodeWithText("1 model").assertIsDisplayed()
        rule.onNodeWithContentDescription("Claude Code accounts and usage").assertIsDisplayed()

        rule.onNodeWithContentDescription("Back to Chat models").performClick()
        rule.onNodeWithText("Default model").assertIsDisplayed()
    }

    @Test
    fun theOverviewPickerAndConnectedProvidersRenderAt360And1280PixelsWide() {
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

        val store = store(ReadyJson, "[$SavantJson]")

        for (width in listOf(360, 1280)) {
            val managed = renderAt("chat-models-providers-$width", dark = true, phone = width < 600, width = width, height = 900) {
                Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent).padding(16.dp)) {
                    Column(Modifier.widthIn(max = Tokens.Size.Page)) { ModelProvidersSettings(store, manageProviders = true) }
                }
            }

            assertTrue(managed.length() > 5_000)
        }
    }

    @Test
    fun theOpenAutomaticPickerRendersAt360And1280PixelsWide() {
        val nodes = MyceliumJson.decodeFromString<List<NodeSummary>>(SpentAndSignedOutJson)
        val providers = MyceliumJson.decodeFromString<List<ModelProvider>>("[$SavantJson]")
        val options = modelOptions(nodes, null, providers)

        for (width in listOf(360, 1280)) {
            val shot = renderAt("automatic-picker-$width", dark = true, phone = width < 600, width = width, height = 700, interact = { scene -> scene.sendPointerEvent(androidx.compose.ui.input.pointer.PointerEventType.Press, androidx.compose.ui.geometry.Offset(40f, 36f)); scene.sendPointerEvent(androidx.compose.ui.input.pointer.PointerEventType.Release, androidx.compose.ui.geometry.Offset(40f, 36f)) }) {
                Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent).padding(16.dp)) {
                    ModelPicker(ModelPickerControls(label = "Automatic", options = options, favourites = emptyList(), providers = providers, onPickModel = {}, onPickAny = {}, onFavourite = { _, _ -> }, anyChosen = true, onSignIn = {}, onSetUp = {}))
                }
            }

            assertTrue(shot.length() > 5_000)
        }
    }
}

