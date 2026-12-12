package mycelium.api

import io.ktor.client.HttpClientConfig
import io.ktor.client.plugins.compression.ContentEncoding
import io.ktor.client.plugins.websocket.WebSockets
import io.ktor.websocket.WebSocketDeflateExtension

internal actual fun HttpClientConfig<*>.acceptCompression() {
    install(ContentEncoding) { gzip() }
    install(WebSockets) { extensions { install(WebSocketDeflateExtension) } }
}
