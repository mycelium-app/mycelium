package mycelium

import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.test.runTest
import mycelium.api.MyceliumApi
import kotlin.test.Test
import kotlin.test.assertEquals

class RevalidationTest {
    private val activity = """{"range":"today","totals":{"key":"all","name":"All","turns":3}}"""

    @Test
    fun anUnchangedPollIsAnsweredFromWhatTheAppAlreadyHas() = runTest {
        val sent = mutableListOf<String?>()
        val engine = MockEngine { request ->
            val asked = request.headers[HttpHeaders.IfNoneMatch]
            sent += asked

            if (asked == "\"v1\"") {
                respond("", HttpStatusCode.NotModified, headersOf(HttpHeaders.ETag to listOf("\"v1\""), HttpHeaders.CacheControl to listOf("no-cache")))
            } else {
                respond(activity, HttpStatusCode.OK, headersOf(HttpHeaders.ContentType to listOf("application/json"), HttpHeaders.ETag to listOf("\"v1\""), HttpHeaders.CacheControl to listOf("no-cache")))
            }
        }
        val api = MyceliumApi("https://mycelium.test", null, engine)

        val first = api.activity("today")
        val second = api.activity("today")

        assertEquals(listOf(null, "\"v1\""), sent)
        assertEquals(first, second)
    }
}
