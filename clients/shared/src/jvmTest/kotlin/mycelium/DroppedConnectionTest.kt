package mycelium

import kotlinx.coroutines.runBlocking
import mycelium.api.ApiException
import mycelium.api.MyceliumApi
import java.net.ServerSocket
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith

class DroppedConnectionTest {
    private val closedUnanswered = ""
    private val headersCutShort = "HTTP/1.1 200 OK\r\nContent-Ty"
    private val bodyCutShort = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 40\r\n\r\n{\"version\":"
    private val answered = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 19\r\n\r\n{\"version\":\"9.9.9\"}"

    private val server = ServerSocket(0)
    private val connections = AtomicInteger()

    private fun serve(vararg replies: String) {
        thread(isDaemon = true) {
            while (!server.isClosed) {
                val socket = runCatching { server.accept() }.getOrNull() ?: break
                val reply = replies.getOrElse(connections.getAndIncrement()) { replies.last() }

                socket.use {
                    val reader = it.getInputStream().bufferedReader()
                    var contentLength = 0

                    while (true) {
                        val line = reader.readLine() ?: break

                        if (line.isEmpty()) {
                            break
                        }

                        if (line.startsWith("Content-Length:", ignoreCase = true)) {
                            contentLength = line.substringAfter(':').trim().toInt()
                        }
                    }

                    repeat(contentLength) { reader.read() }
                    it.getOutputStream().apply { write(reply.encodeToByteArray()); flush() }
                }
            }
        }
    }

    private val api = MyceliumApi("http://127.0.0.1:${server.localPort}", "token")

    @AfterTest
    fun stop() {
        server.close()
    }

    @Test
    fun aReadWhoseConnectionClosesBeforeAnyAnswerIsSentAgain() = runBlocking {
        serve(closedUnanswered, answered)

        assertEquals("9.9.9", api.version())
        assertEquals(2, connections.get())
    }

    @Test
    fun aReadWhoseConnectionClosesBeforeTheHeadersEndIsSentAgain() = runBlocking {
        serve(headersCutShort, answered)

        assertEquals("9.9.9", api.version())
        assertEquals(2, connections.get())
    }

    @Test
    fun aReadWhoseConnectionClosesMidBodyIsSentAgain() = runBlocking {
        serve(bodyCutShort, answered)

        assertEquals("9.9.9", api.version())
    }

    @Test
    fun aConnectionThatKeepsClosingMidResponseIsAConnectionError() = runBlocking {
        serve(bodyCutShort)

        val failure = assertFailsWith<ApiException> { api.version() }

        assertEquals("connection_lost", failure.code)
    }

    @Test
    fun aWriteWhoseConnectionClosesMidResponseIsAConnectionErrorAndIsNotSentTwice() = runBlocking {
        serve(headersCutShort, answered)

        val failure = assertFailsWith<ApiException> { api.drainNode("willow", true) }

        assertEquals("connection_lost", failure.code)
        assertEquals(1, connections.get())
    }
}
