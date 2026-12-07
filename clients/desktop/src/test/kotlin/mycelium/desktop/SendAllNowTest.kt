package mycelium.desktop

import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import java.util.concurrent.atomic.AtomicInteger
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlinx.coroutines.runBlocking
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.Rule

private const val PausedConversation = """{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/app","title":"Fix the composer","status":"failed",
"acp_session_id":"s","mode":null,"model":null,"created_at":"2026-12-07T10:00:00Z","updated_at":"2026-12-07T10:00:00Z","archived_at":null}"""
private const val TwoQueued = """[{"id":"q1","conversation_id":"c1","position":0,"text":"Look at the sheet","created_at":"2026-12-07T10:01:00Z"},
{"id":"q2","conversation_id":"c1","position":1,"text":"and the phone layout","created_at":"2026-12-07T10:02:00Z"}]"""
private const val Refused = "Every signed-in account for Claude Code is at its limit. The next resets at 17:20. Your messages stay in the queue and go when an account has usage again."

class SendAllNowTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val attempts = AtomicInteger()

    private fun store(): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            when {
                path.endsWith("/send-all-now") && request.method == HttpMethod.Post -> {
                    attempts.incrementAndGet()
                    respond("""{"error":"usage_limit","message":"$Refused"}""", HttpStatusCode.Conflict, json)
                }
                path.endsWith("/conversations") -> respond("[$PausedConversation]", HttpStatusCode.OK, json)
                path.endsWith("/conversations/c1") -> respond(PausedConversation, HttpStatusCode.OK, json)
                path.endsWith("/events") -> respond("[]", HttpStatusCode.OK, json)
                path.endsWith("/queue") -> respond(TwoQueued, HttpStatusCode.OK, json)
                path.endsWith("/nodes") -> respond("[]", HttpStatusCode.OK, json)
                else -> respond("{}", HttpStatusCode.OK, json)
            }
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking { store.refresh() }

        return store
    }

    @Test
    fun aRefusedSendAllNowKeepsEveryMessageQueuedAndOffersTryAgain() {
        val store = store()
        rule.setContent { MyceliumTheme(true) { Shell(store, QuietPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Chat("c1")) } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Send all now").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithText("Send all now").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText(Refused).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Look at the sheet").assertExists()
        rule.onNodeWithText("and the phone layout").assertExists()
        rule.onNode(hasText("Retry") and hasAnyAncestor(hasContentDescription("Error: $Refused"))).performClick()

        rule.waitUntil(5_000) { attempts.get() == 2 }
        assertEquals(2, attempts.get())
    }
}
