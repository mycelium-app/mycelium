package mycelium

import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.test.runTest
import mycelium.api.ApiException
import mycelium.api.CreateConversationRequest
import mycelium.api.MyceliumApi
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith

private val JsonHeaders = headersOf(HttpHeaders.ContentType, "application/json")

private const val InFlight = """{"error":"request_in_flight","message":"That request is still being handled. Try again in a moment."}"""

private const val Created = """{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/app","title":"Fix the build","status":"working",
"acp_session_id":null,"mode":null,"model":null,"created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z","archived_at":null}"""

class InFlightResendTest {
    @Test
    fun aCreateTheServerIsStillHandlingIsResentUntilItIsCreated() = runTest {
        var posts = 0
        val engine = MockEngine {
            posts++

            if (posts < 3) {
                respond(InFlight, HttpStatusCode.Conflict, JsonHeaders)
            } else {
                respond(Created, HttpStatusCode.Created, JsonHeaders)
            }
        }

        val created = MyceliumApi("https://mycelium.test", "token", engine).createConversation(CreateConversationRequest(nodeId = "n1", agent = "claude", cwd = "/work/app", clientId = "k1"))

        assertEquals("c1", created.id)
        assertEquals(3, posts)
    }

    @Test
    fun aMessageTheServerIsStillHandlingIsResentUntilItIsAccepted() = runTest {
        var posts = 0
        val engine = MockEngine {
            posts++

            if (posts == 1) {
                respond(InFlight, HttpStatusCode.Conflict, JsonHeaders)
            } else {
                respond("", HttpStatusCode.NoContent)
            }
        }

        MyceliumApi("https://mycelium.test", "token", engine).sendPrompt("c1", "hello", clientId = "k1")

        assertEquals(2, posts)
    }

    @Test
    fun anotherRefusalIsNotResent() = runTest {
        var posts = 0
        val engine = MockEngine {
            posts++
            respond("""{"error":"read_only","message":"A subagent chat is read-only."}""", HttpStatusCode.BadRequest, JsonHeaders)
        }

        val refused = assertFailsWith<ApiException> { MyceliumApi("https://mycelium.test", "token", engine).sendPrompt("c1", "hello", clientId = "k1") }

        assertEquals("read_only", refused.code)
        assertEquals(1, posts)
    }
}
