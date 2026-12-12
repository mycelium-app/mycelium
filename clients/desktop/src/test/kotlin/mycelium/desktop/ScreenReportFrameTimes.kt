package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.toComposeImageBitmap
import androidx.compose.ui.input.pointer.PointerButton
import androidx.compose.ui.input.pointer.PointerButtons
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.unit.Density
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import java.awt.image.BufferedImage
import kotlin.random.Random
import kotlin.test.Test
import kotlinx.coroutines.runBlocking
import mycelium.Platform
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.LocalPlatform
import mycelium.ui.MyceliumTheme
import mycelium.ui.ScreenCapture
import mycelium.ui.ScreenReportOverlay
import org.junit.Assume
import org.junit.Rule

private object FramePlatform : Platform by PlatformStub

private fun busyScreen(width: Int, height: Int): ScreenCapture {
    val image = BufferedImage(width, height, BufferedImage.TYPE_INT_ARGB)
    val random = Random(7)

    for (y in 0 until height) {
        for (x in 0 until width) {
            image.setRGB(x, y, (0xFF shl 24) or random.nextInt(0xFFFFFF))
        }
    }

    return ScreenCapture(image.toComposeImageBitmap(), ::encodePng)
}

private fun everyNode(node: SemanticsNode): List<SemanticsNode> = listOf(node) + node.children.flatMap(::everyNode)

class ScreenReportFrameTimes {
    @get:Rule
    val scopes = TestScopes()

    @OptIn(ExperimentalComposeUiApi::class)
    @Test
    fun overlayFrameTimes() {
        Assume.assumeTrue(System.getenv("MYCELIUM_MEASURE") != null)

        val engine = MockEngine { respond(if (it.url.encodedPath.endsWith("s")) "[]" else "{}", HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "application/json")) }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }
        var state by mutableStateOf(store.state.value)
        val capture = busyScreen(3840, 2160)
        val scene = ImageComposeScene(2560, 1440, Density(2f)) {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalPlatform provides FramePlatform) {
                    ScreenReportOverlay(store, state, capture, {}, {})
                }
            }
        }
        var clock = 0L
        val frames = mutableMapOf<String, MutableList<Double>>()

        fun frame(phase: String) {
            clock += 16_000_000L
            val started = System.nanoTime()
            scene.render(clock).close()
            frames.getOrPut(phase) { mutableListOf() } += (System.nanoTime() - started) / 1e6
        }

        fun drag(phase: String, from: Offset, to: Offset, steps: Int) {
            scene.sendPointerEvent(PointerEventType.Move, from)
            frame("warm")
            scene.sendPointerEvent(PointerEventType.Press, from, buttons = PointerButtons(isPrimaryPressed = true), button = PointerButton.Primary)
            frame("warm")

            for (step in 1..steps) {
                scene.sendPointerEvent(PointerEventType.Move, Offset(from.x + (to.x - from.x) * step / steps, from.y + (to.y - from.y) * step / steps), buttons = PointerButtons(isPrimaryPressed = true))
                frame(phase)
            }

            scene.sendPointerEvent(PointerEventType.Release, to, buttons = PointerButtons(), button = PointerButton.Primary)
            frame("warm")
        }

        fun click(at: Offset) {
            scene.sendPointerEvent(PointerEventType.Move, at)
            scene.sendPointerEvent(PointerEventType.Press, at, buttons = PointerButtons(isPrimaryPressed = true), button = PointerButton.Primary)
            scene.sendPointerEvent(PointerEventType.Release, at, buttons = PointerButtons(), button = PointerButton.Primary)
            frame("warm")
        }

        repeat(5) { frame("warm") }
        drag("1 choosing the area", Offset(200f, 200f), Offset(2200f, 1200f), 60)

        repeat(60) {
            state = state.copy(streamOpenings = state.streamOpenings + 1)
            frame("2 idle while the app's state changes")
        }

        repeat(3) { index -> drag("3 drawing arrows", Offset(400f + index * 200, 400f), Offset(900f + index * 200, 700f), 30) }

        val hide = scene.semanticsOwners.flatMap { everyNode(it.rootSemanticsNode) }.first { it.config.getOrNull(SemanticsProperties.ContentDescription) == listOf("Hide") }
        click(hide.boundsInRoot.center)
        drag("4 hiding an area", Offset(500f, 800f), Offset(1500f, 1100f), 30)
        repeat(3) { index -> drag("5 drawing after an area is hidden", Offset(400f + index * 200, 400f), Offset(900f + index * 200, 700f), 30) }

        scene.close()

        for ((phase, times) in frames.filterKeys { it != "warm" }.toSortedMap()) {
            val sorted = times.sorted()

            println("FRAME | $phase | ${sorted.size} frames | median ${"%.1f".format(sorted[sorted.size / 2])} ms | p95 ${"%.1f".format(sorted[(sorted.size * 95 / 100).coerceAtMost(sorted.lastIndex)])} ms")
        }
    }
}
