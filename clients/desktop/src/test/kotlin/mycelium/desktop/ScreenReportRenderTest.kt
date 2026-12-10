package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.toComposeImageBitmap
import androidx.compose.ui.input.pointer.PointerButton
import androidx.compose.ui.input.pointer.PointerButtons
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import java.awt.Color as AwtColor
import java.awt.Font
import java.awt.RenderingHints
import java.awt.image.BufferedImage
import kotlin.test.Test
import kotlin.test.assertTrue
import kotlinx.coroutines.runBlocking
import mycelium.Platform
import mycelium.api.MyceliumApi
import mycelium.state.PickedFile
import mycelium.state.ReportDelivered
import mycelium.state.ReportGroupPreference
import mycelium.state.ReportProjectPreference
import mycelium.state.ScreenReport
import mycelium.state.Store
import mycelium.ui.LocalPlatform
import mycelium.ui.MyTheme
import mycelium.ui.ReportProgress
import mycelium.ui.ReportToast
import mycelium.ui.ScreenCapture
import mycelium.ui.ScreenReportOverlay
import mycelium.ui.ShortcutsSettings
import org.junit.Rule

private const val RenderGroups = """[{"id":"g2","name":"Slop","folders":[],"created_at":"2026-10-01T10:00:00Z"}]"""
private const val RenderProjects = """[{"id":"p1","node_id":"n1","name":"Ledger","path":"/work/ledger","created_at":"2026-10-01T10:00:00Z","group_id":"g2"}]"""
private const val RenderTypes = """[{"id":"t1","group_id":"g2","name":"Bug","colour":"rose","position":0}]"""
private const val RenderAssistants = """[{"id":"a1","name":"Release captain","group_id":"g2","conversation_id":"c1","state":"working","last_active_at":"2026-12-10T10:00:00Z","created_at":"2026-10-01T10:00:00Z","secrets":[]},{"id":"a2","name":"Archivist","group_id":"g2","conversation_id":"c2","state":"idle","created_at":"2026-10-01T10:00:00Z","secrets":[]}]"""
private const val RenderConversations = """[{"id":"c5","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/ledger","title":"Uploads survey","status":"done","project_id":"p1","created_at":"2026-12-10T08:00:00Z","updated_at":"2026-12-10T08:00:00Z"}]"""

private class RenderReportPlatform : Platform by PlatformStub {
    override fun loadPreference(key: String): String? = mapOf(ReportGroupPreference to "g2", ReportProjectPreference to "p1")[key]
}

private fun ledgerScreen(width: Int, height: Int): ScreenCapture {
    val image = BufferedImage(width, height, BufferedImage.TYPE_INT_ARGB)
    val pen = image.createGraphics()
    pen.setRenderingHint(RenderingHints.KEY_TEXT_ANTIALIASING, RenderingHints.VALUE_TEXT_ANTIALIAS_ON)
    pen.color = AwtColor(0x1B, 0x20, 0x27)
    pen.fillRect(0, 0, width, height)
    pen.color = AwtColor(0xF4, 0xF5, 0xF7)
    pen.fillRect(width / 20, height / 14, width * 18 / 20, height * 12 / 14)
    pen.color = AwtColor(0x22, 0x22, 0x22)
    pen.font = Font(Font.SANS_SERIF, Font.BOLD, 18)
    pen.drawString("Ledger", width / 20 + 24, height / 14 + 40)
    pen.font = Font(Font.SANS_SERIF, Font.PLAIN, 14)

    for (row in 0 until 6) {
        pen.drawString("INV-${2041 - row}    Willow Studio    £1,240.00", width / 20 + 24, height / 14 + 120 + row * 32)
    }

    pen.color = AwtColor(0x2F, 0x6F, 0xEB)
    pen.fillRect(width * 15 / 20, height / 14 + 20, 120, 32)
    pen.color = AwtColor.WHITE
    pen.drawString("Pay all outsta", width * 15 / 20 + 12, height / 14 + 41)
    pen.dispose()

    return ScreenCapture(image.toComposeImageBitmap(), ::encodePng)
}

@OptIn(ExperimentalComposeUiApi::class)
private fun ImageComposeScene.drag(from: Offset, to: Offset, release: Boolean = true) {
    var frame = 1L
    val step = { frame += 16_000_000L; render(frame) }

    sendPointerEvent(PointerEventType.Move, from)
    step()
    sendPointerEvent(PointerEventType.Press, from, buttons = PointerButtons(isPrimaryPressed = true), button = PointerButton.Primary)
    step()

    for (part in 1..4) {
        sendPointerEvent(PointerEventType.Move, Offset(from.x + (to.x - from.x) * part / 4, from.y + (to.y - from.y) * part / 4), buttons = PointerButtons(isPrimaryPressed = true))
        step()
    }

    if (release) {
        sendPointerEvent(PointerEventType.Release, to, buttons = PointerButtons(), button = PointerButton.Primary)
        step()
    }
}

@OptIn(ExperimentalComposeUiApi::class)
private fun ImageComposeScene.click(at: Offset) {
    sendPointerEvent(PointerEventType.Move, at)
    render(1L)
    sendPointerEvent(PointerEventType.Press, at, buttons = PointerButtons(isPrimaryPressed = true), button = PointerButton.Primary)
    sendPointerEvent(PointerEventType.Release, at, buttons = PointerButtons(), button = PointerButton.Primary)
    render(2L)
}

class ScreenReportRenderTest {
    @get:Rule
    val scopes = TestScopes()

    private fun store(): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val answer = when {
                path.endsWith("/groups") -> RenderGroups
                path.endsWith("/projects") -> RenderProjects
                path.endsWith("/group-issue-types") -> RenderTypes
                path.endsWith("/assistants") -> RenderAssistants
                path.endsWith("/conversations") -> RenderConversations
                path.endsWith("/nodes") || path.endsWith("/queue") -> "[]"
                else -> "{}"
            }

            respond(answer, HttpStatusCode.OK, json)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking { store.refresh() }

        return store
    }

    private fun overlay(name: String, width: Int, height: Int, steps: (ImageComposeScene) -> Unit) {
        val store = store()
        val capture = ledgerScreen(width, height)
        val platform = RenderReportPlatform()
        val file = renderAt(name, dark = true, phone = false, width = width, height = height, interact = steps) {
            val state by store.state.collectAsState()

            CompositionLocalProvider(LocalPlatform provides platform) {
                ScreenReportOverlay(store, state, capture, {}, {})
            }
        }

        assertTrue(file.length() > 10_000, name)
    }

    @Test
    fun theOverlayRendersEachStepAt360And1280PixelsWide() {
        for ((width, height) in listOf(1280 to 800, 360 to 760)) {
            val left = if (width > 600) 640f else 24f
            val area = if (width > 600) Offset(1080f, 340f) else Offset(336f, 220f)

            overlay("report-$width-1-choose", width, height) { it.drag(Offset(left, 150f), area, release = false) }
            overlay("report-$width-2-issue", width, height) { scene ->
                scene.drag(Offset(left, 150f), area)
                scene.drag(Offset(left + 120f, area.y - 20f), Offset(left + 220f, area.y - 55f))
            }
            overlay("report-$width-3-chat", width, height) { scene ->
                scene.drag(Offset(left, 150f), area)
                scene.click(Offset(left + 130f, area.y + 58f))
                scene.click(Offset(left + 150f, area.y + 120f))
            }
        }
    }

    @Test
    fun theToastRendersSentAndFailed() {
        val report = ScreenReport.ToTarget(mycelium.state.ReportTarget.ToAssistant("a1", "c1", "Release captain"), "", PickedFile("screenshot.png", "image/png", byteArrayOf()))

        for (width in listOf(360, 1280)) {
            val sent = renderAt("report-$width-4-sent", dark = true, phone = false, width = width, height = 200) {
                Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent).padding(16.dp), contentAlignment = Alignment.BottomEnd) {
                    ReportToast(ReportProgress.Delivered(report, ReportDelivered("Sent to", "Release captain", conversationId = "c1")), {}, {}, {})
                }
            }
            val failed = renderAt("report-$width-5-failed", dark = true, phone = false, width = width, height = 200) {
                Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent).padding(16.dp), contentAlignment = Alignment.BottomEnd) {
                    ReportToast(ReportProgress.Failed(report, "No chat model is set up. Add a provider in Settings, under Chat models, then send the screenshot again."), {}, {}, {})
                }
            }

            assertTrue(sent.length() > 2_000)
            assertTrue(failed.length() > 2_000)
        }
    }

    @Test
    fun theShortcutsSettingRendersAt360And1280PixelsWide() {
        for (width in listOf(360, 1280)) {
            val file = renderAt("settings-shortcuts-$width", dark = true, phone = width < 600, width = width, height = 400) {
                Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent).padding(24.dp)) {
                    ShortcutsSettings(RenderReportPlatform())
                }
            }

            assertTrue(file.length() > 3_000)
        }
    }
}
