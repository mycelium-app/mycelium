package mycelium.desktop

import io.ktor.http.ContentType
import io.ktor.http.HttpStatusCode
import io.ktor.server.cio.CIO
import io.ktor.server.engine.embeddedServer
import io.ktor.server.application.install
import io.ktor.server.request.httpMethod
import io.ktor.server.request.path
import io.ktor.server.request.receiveText
import io.ktor.server.request.uri
import io.ktor.server.response.respondText
import io.ktor.server.routing.route
import io.ktor.server.routing.routing
import io.ktor.server.websocket.WebSockets
import io.ktor.server.websocket.webSocket
import kotlinx.coroutines.runBlocking

internal val ListEndpoints = setOf("assistants", "groups", "projects", "model-providers", "workflows", "api-access-requests", "artifact-access-requests", "ssh-access-requests", "assistant-changes", "chat-tool-servers", "group-issues", "instruction-proposals", "message-proposals", "start-proposals", "watches", "actions", "action-proposals", "session", "sessions", "memories", "memory-banks", "forges", "schedules", "schedule-runs")

internal class FakeControlPlane(archivedConversations: String = "[]", private val uris: MutableList<String>? = null, reply: (method: String, path: String, body: String) -> Pair<HttpStatusCode, String>) : AutoCloseable {
    private val server = embeddedServer(CIO, port = 0, host = "127.0.0.1") {
        install(WebSockets)

        routing {
            webSocket("/api/v1/stream") {
                for (frame in incoming) {
                    continue
                }
            }

            route("{...}") {
                handle {
                    uris?.add(call.request.uri)

                    if (call.request.path().endsWith("/conversations") && call.request.queryParameters["archived"] == "true") {
                        call.respondText(archivedConversations, ContentType.Application.Json)

                        return@handle
                    }

                    val (status, body) = reply(call.request.httpMethod.value, call.request.path(), call.receiveText())

                    call.respondText(body, ContentType.Application.Json, status)
                }
            }
        }
    }.start()

    val baseUrl: String = "http://127.0.0.1:${runBlocking { server.engine.resolvedConnectors().first().port }}"

    override fun close() {
        server.stop(0, 0)
    }
}
