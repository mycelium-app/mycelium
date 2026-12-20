package mycelium.desktop

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextReplacement
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.MyceliumTheme
import mycelium.ui.ProjectPage
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val AtlasNode = "aaaaaaaa-0000-0000-0000-000000000001"

private const val Nodes = """[{"id":"$AtlasNode","name":"atlas","hostname":"atlas","os":"linux","arch":"x86_64","version":"0.1.0","online":true,"draining":false,"agents":[],"logins":[]}]"""

private const val Backups = """{"id":"p1","node_id":"$AtlasNode","name":"backups","path":"/home/sam/projects/acme-org/backups","sync_limit_bytes":67108864,"sync_left_out":["fixtures/*.sqlite","vendor/"],
"checkouts":[{"id":"k1","node_id":"$AtlasNode","path":"/home/sam/projects/acme-org/backups","created_at":"2026-10-22T10:00:00Z"}],"created_at":"2026-10-22T10:00:00Z"}"""

class ProjectSyncSettingsTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val patches = java.util.concurrent.CopyOnWriteArrayList<JsonObject>()

    private fun showPage() {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            when {
                request.method == HttpMethod.Patch -> {
                    patches += Json.parseToJsonElement(String(request.body.toByteArray())).jsonObject
                    respond(Backups, HttpStatusCode.OK, json)
                }
                path.endsWith("/projects") -> respond("[$Backups]", HttpStatusCode.OK, json)
                path.endsWith("/nodes") -> respond(Nodes, HttpStatusCode.OK, json)
                path.endsWith("/groups") || path.endsWith("/conversations") || path.endsWith("/forges") -> respond("[]", HttpStatusCode.OK, json)
                else -> respond("{}", HttpStatusCode.OK, json)
            }
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking { store.refresh() }
        rule.setContent { MyceliumTheme(true) { val state by store.state.collectAsState(); ProjectPage(store, state, "p1", onBack = {}, onNewConversation = {}) } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("64 MB per conversation").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun theSettingsShowTheSyncSizeLimitAndWhatIsLeftOutOfTheCopy() {
        showPage()

        rule.onNodeWithText("Sync size limit").assertExists()
        rule.onNodeWithText("64 MB per conversation").assertExists()
        rule.onNodeWithText("Left out of the copy").assertExists()
        rule.onNodeWithText("fixtures/*.sqlite, vendor/").assertExists()
    }

    @Test
    fun changingTheSyncSizeLimitSavesItInBytes() {
        showPage()

        rule.onNodeWithContentDescription("Change sync size limit of backups").performClick()
        rule.onNode(hasSetTextAction()).performTextReplacement("32")
        rule.onNodeWithText("Save").performClick()
        rule.waitUntil(5_000) { patches.isNotEmpty() }

        assertEquals(32L * 1024 * 1024, patches.single()["sync_limit_bytes"]!!.jsonPrimitive.long)
    }

    @Test
    fun aSyncSizeLimitOver64MbIsRefusedBeforeSaving() {
        showPage()

        rule.onNodeWithContentDescription("Change sync size limit of backups").performClick()
        rule.onNode(hasSetTextAction()).performTextReplacement("100")
        rule.onNodeWithText("Save").performClick()

        rule.onNodeWithText("Enter a sync size limit from 1 to 64 MB").assertExists()
        assertTrue(patches.isEmpty())
    }

    @Test
    fun editingWhatIsLeftOutSavesEachPathOnItsOwn() {
        showPage()

        rule.onNodeWithContentDescription("Edit what is left out of the copy of backups").performClick()
        rule.onNode(hasSetTextAction()).performTextReplacement("fixtures/*.sqlite,  build-cache/ ,")
        rule.onNodeWithText("Save").performClick()
        rule.waitUntil(5_000) { patches.isNotEmpty() }

        assertEquals(listOf("fixtures/*.sqlite", "build-cache/"), patches.single()["sync_left_out"]!!.jsonArray.map { it.jsonPrimitive.content })
    }
}
