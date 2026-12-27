package mycelium.desktop

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.client.request.HttpRequestData
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.ForgesSettings
import mycelium.ui.MyceliumTheme
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val GitHubJson = """{"id":"f1","kind":"github","base_url":"https://github.com","account":"samexample","token_hint":"wxyz",
"organisations":["samexample","acme-org"],"created_at":"2026-10-22T10:00:00Z"}"""

private const val GitLabJson = """{"id":"f2","kind":"gitlab","base_url":"https://gitlab.example.com","account":"sam","token_hint":"1234",
"organisations":["sam","slop"],"created_at":"2026-10-22T10:00:00Z"}"""

class ForgesSettingsTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val requests = java.util.concurrent.CopyOnWriteArrayList<HttpRequestData>()
    private val bodies = java.util.concurrent.CopyOnWriteArrayList<String>()
    private var connectAnswer: Pair<HttpStatusCode, String> = HttpStatusCode.Created to GitLabJson
    private var replaceAnswer: Pair<HttpStatusCode, String> = HttpStatusCode.OK to GitLabJson

    private fun store(initial: String = "[$GitHubJson]"): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            requests += request
            bodies += String(request.body.toByteArray())

            when {
                request.method == HttpMethod.Post -> respond(connectAnswer.second, connectAnswer.first, json)
                request.method == HttpMethod.Put -> respond(replaceAnswer.second, replaceAnswer.first, json)
                request.method == HttpMethod.Delete -> respond("", HttpStatusCode.NoContent)
                else -> respond(initial, HttpStatusCode.OK, json)
            }
        }

        return Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
    }

    private fun showSettings(store: Store) {
        rule.setContent { MyceliumTheme(true) { ForgesSettings(store) } }

        rule.waitUntil(5_000) { rule.onAllNodesWithText("samexample").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun theListShowsEachForgesAccountHostAndOrganisations() {
        val store = store()
        showSettings(store)

        rule.onNodeWithText("GitHub").assertExists()
        rule.onNodeWithText("github.com").assertExists()
        rule.onNodeWithText("samexample").assertExists()
        rule.onNodeWithText("samexample, acme-org").assertExists()
    }

    @Test
    fun connectingSendsTheKindBaseUrlAndTokenAndAddsTheRow() {
        val store = store()
        showSettings(store)

        rule.onNodeWithText("Connect a forge").performClick()
        rule.onNodeWithText("GitLab").performClick()
        rule.onNodeWithContentDescription("Base URL for a self-hosted forge").performTextInput("https://gitlab.example.com")
        rule.onNodeWithContentDescription("Personal access token").performTextInput("glpat-secret")
        rule.onNodeWithText("Connect").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("sam, slop").fetchSemanticsNodes().isNotEmpty() }
        assertEquals("""{"kind":"gitlab","base_url":"https://gitlab.example.com","token":"glpat-secret","add_mcp":true}""", bodies.last { it.isNotEmpty() })
        rule.onNodeWithText("Connect a forge").assertExists()
    }

    @Test
    fun theTokenFieldIsMaskedAndEmptyWhenTheFormOpensAgain() {
        val store = store()
        showSettings(store)

        rule.onNodeWithText("Connect a forge").performClick()
        rule.onNodeWithContentDescription("Personal access token").performTextInput("glpat-secret")

        rule.onNodeWithContentDescription("Personal access token").assert(SemanticsMatcher.keyIsDefined(SemanticsProperties.Password))

        rule.onNodeWithText("Connect").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("sam, slop").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Connect a forge").performClick()

        rule.onNodeWithContentDescription("Personal access token").assertTextEquals("")
    }

    @Test
    fun aServerErrorShowsItsMessageAndKeepsTheForm() {
        connectAnswer = HttpStatusCode.BadRequest to """{"error":"forge_token_rejected","message":"GitHub did not accept that token. Check it and try again."}"""
        val store = store()
        showSettings(store)

        rule.onNodeWithText("Connect a forge").performClick()
        rule.onNodeWithContentDescription("Personal access token").performTextInput("bad")
        rule.onNodeWithText("Connect").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("GitHub did not accept that token. Check it and try again.").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Personal access token").assertExists()
        rule.onNodeWithText("Cancel").assertExists()
    }

    @Test
    fun cancellingClosesTheFormWithoutSendingAnything() {
        val store = store()
        showSettings(store)

        rule.onNodeWithText("Connect a forge").performClick()
        rule.onNodeWithText("Cancel").performClick()

        rule.onNodeWithText("Connect a forge").assertExists()
        assertEquals(0, requests.count { it.method == HttpMethod.Post })
    }

    @Test
    fun disconnectingRemovesTheRow() {
        val store = store()
        showSettings(store)

        rule.onNodeWithText("Disconnect").assertDoesNotExist()
        rule.onNodeWithContentDescription("More for GitHub account samexample on github.com").performClick()
        rule.onNodeWithText("Disconnect").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("samexample").fetchSemanticsNodes().isEmpty() }
        assertEquals("/api/v1/forges/f1", requests.last { it.method == HttpMethod.Delete }.url.encodedPath)
    }

    private fun openReplaceToken(row: String) {
        rule.onNodeWithContentDescription("More for $row").performClick()
        rule.onNodeWithText("Replace token").performClick()
    }

    @Test
    fun replacingATokenSendsItToThatForgeAndKeepsItsRow() {
        showSettings(store("[$GitHubJson,$GitLabJson]"))

        openReplaceToken("GitLab account sam on gitlab.example.com")
        rule.onNodeWithText("Replace token for gitlab.example.com").assertExists()
        rule.onNodeWithText("Use a token with the api scope. read_api is enough to browse only.").assertExists()
        rule.onNodeWithContentDescription("Personal access token").assert(SemanticsMatcher.keyIsDefined(SemanticsProperties.Password))
        rule.onNodeWithContentDescription("Personal access token").performTextInput(" glpat-new ")
        rule.onNodeWithText("Replace token").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Replace token for gitlab.example.com").fetchSemanticsNodes().isEmpty() }
        assertEquals("/api/v1/forges/f2/token", requests.last { it.method == HttpMethod.Put }.url.encodedPath)
        assertEquals("""{"token":"glpat-new"}""", bodies.last { it.isNotEmpty() })
        rule.onNodeWithText("sam, slop").assertExists()
        rule.onNodeWithText("samexample, acme-org").assertExists()
    }

    @Test
    fun anEmptyTokenIsAskedForUnderTheFieldAndNothingIsSent() {
        showSettings(store())

        openReplaceToken("GitHub account samexample on github.com")
        rule.onNodeWithText("Replace token").performClick()

        rule.onNodeWithText("Enter a personal access token").assertExists()
        assertTrue(requests.none { it.method == HttpMethod.Put })
    }

    @Test
    fun aTokenForAnotherAccountIsRefusedUnderTheFieldAndTheNextForgeStartsEmpty() {
        replaceAnswer = HttpStatusCode.BadRequest to """{"error":"forge_account_differs","message":"This token is for alex. Paste a token for sam."}"""
        showSettings(store("[$GitHubJson,$GitLabJson]"))

        openReplaceToken("GitLab account sam on gitlab.example.com")
        rule.onNodeWithContentDescription("Personal access token").performTextInput("glpat-alex")
        rule.onNodeWithText("Replace token").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("This token is for alex. Paste a token for sam.").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Cancel").performClick()

        openReplaceToken("GitHub account samexample on github.com")

        rule.onNodeWithText("Replace token for github.com").assertExists()
        rule.onNodeWithContentDescription("Personal access token").assertTextEquals("Paste a token", "")
        rule.onNodeWithText("This token is for alex. Paste a token for sam.").assertDoesNotExist()
    }

    @Test
    fun aNewTokenTheMcpServerRefusesShowsTheBanner() {
        replaceAnswer = HttpStatusCode.OK to GitLabJson.replace("\"created_at\"", "\"mcp_server_id\":\"s1\",\"mcp_error\":\"GitLab's MCP server refused this token.\",\"created_at\"")
        showSettings(store("[$GitHubJson,$GitLabJson]"))

        openReplaceToken("GitLab account sam on gitlab.example.com")
        rule.onNodeWithContentDescription("Personal access token").performTextInput("glpat-new")
        rule.onNodeWithText("Replace token").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Sign in to GitLab's MCP server").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Replace token for gitlab.example.com").assertDoesNotExist()
    }

    @Test
    fun turningTheMcpOptionOffSendsAddMcpFalse() {
        val store = store()
        showSettings(store)

        rule.onNodeWithText("Connect a forge").performClick()
        rule.onNodeWithText("GitLab").performClick()
        rule.onNodeWithContentDescription("Also add GitLab's MCP server").performClick()
        rule.onNodeWithContentDescription("Personal access token").performTextInput("glpat-secret")
        rule.onNodeWithText("Connect").performClick()

        rule.waitUntil(5_000) { bodies.any { it.contains("glpat-secret") } }
        assertEquals("""{"kind":"gitlab","token":"glpat-secret","add_mcp":false}""", bodies.last { it.isNotEmpty() })
    }

    @Test
    fun aRefusedMcpTokenShowsTheReasonWithASignInButton() {
        connectAnswer = HttpStatusCode.Created to GitLabJson.replace("\"created_at\"", "\"mcp_error\":\"GitLab's MCP server refused this token. It needs a fine-grained token with the MCP permission, or sign in instead.\",\"created_at\"")
        val store = store()
        showSettings(store)

        rule.onNodeWithText("Connect a forge").performClick()
        rule.onNodeWithText("GitLab").performClick()
        rule.onNodeWithContentDescription("Personal access token").performTextInput("glpat-secret")
        rule.onNodeWithText("Connect").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Sign in to GitLab's MCP server").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("GitLab's MCP server refused this token. It needs a fine-grained token with the MCP permission, or sign in instead.").assertExists()

        val alert = rule.onNodeWithContentDescription("Error: GitLab's MCP server refused this token. It needs a fine-grained token with the MCP permission, or sign in instead.").getBoundsInRoot()
        val signIn = rule.onNodeWithText("Sign in to GitLab's MCP server").getBoundsInRoot()

        assertTrue(signIn.left >= alert.left && signIn.right <= alert.right && signIn.top >= alert.top && signIn.bottom <= alert.bottom)
    }

    @Test
    fun disconnectingAForgeWithAnMcpServerWarnsThatItIsRemovedToo() {
        val store = store("[${GitLabJson.replace("\"created_at\"", "\"mcp_server_id\":\"s1\",\"created_at\"")}]")
        rule.setContent { MyceliumTheme(true) { ForgesSettings(store) } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("sam").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("More for GitLab account sam on gitlab.example.com").performClick()
        rule.onNodeWithText("Disconnect").performClick()

        rule.onNodeWithText("This also removes the GitLab MCP integration.").assertExists()
        assertTrue(requests.none { it.method == HttpMethod.Delete })
        rule.onNodeWithText("Disconnect").performClick()

        rule.waitUntil(5_000) { requests.any { it.method == HttpMethod.Delete } }
    }
}
