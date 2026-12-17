package mycelium.desktop

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.runBlocking
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.state.sha256Hex
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.Rule
import java.util.Base64
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val ChatJson = """{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/app","title":"Fix the build","status":"done",
"acp_session_id":"s","mode":null,"model":null,"created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z","archived_at":null}"""

class ImageViewerTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private var first = testPng(tint = 0x2f9e44)
    private val second = testPng(tint = 0xc92a2a)

    private fun thread(later: Int): String {
        val sent = """{"conversation_id":"c1","seq":1,"kind":"user_message","payload":{"text":"look at these","attachments":[{"sha256":"${sha256Hex(first)}","name":"first.png","media_type":"image/png","size":${first.size}}]}}"""
        val data = Base64.getEncoder().encodeToString(second)
        val read = """{"conversation_id":"c1","seq":2,"kind":"acp_update","payload":{"update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"Read /work/second.png","kind":"read","status":"completed","content":[{"type":"content","content":{"type":"image","data":"$data","mimeType":"image/png"}}]}}}"""
        val replies = (1..later).joinToString("") { n -> """,{"conversation_id":"c1","seq":${n + 2},"kind":"user_message","payload":{"text":"Reply $n"}}""" }

        return "[$sent,$read$replies]"
    }

    private fun open(later: Int = 0) {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            when {
                path.startsWith("/api/v1/attachments/") -> respond(first, HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "image/png"))
                path.endsWith("/events") -> respond(thread(later), HttpStatusCode.OK, json)
                path.endsWith("/conversations") -> respond("[$ChatJson]", HttpStatusCode.OK, json)
                path.endsWith("/conversations/c1") -> respond(ChatJson, HttpStatusCode.OK, json)
                path.endsWith("/queue") || path.endsWith("/nodes") -> respond("[]", HttpStatusCode.OK, json)
                else -> respond("{}", HttpStatusCode.OK, json)
            }
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }
        rule.setContent { MyceliumTheme(true) { Shell(store, QuietPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Chat("c1")) } }
    }

    @Test
    fun theViewerStepsToTheNextImageWithTheArrowKeyAndClosesWithEscape() {
        open()
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("first.png").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("first.png").performClick()
        rule.onNodeWithText("1 of 2").assertIsDisplayed()

        rule.onNodeWithContentDescription("Image: first.png").performKeyInput { pressKey(Key.DirectionRight) }
        rule.onNodeWithText("2 of 2").assertIsDisplayed()

        rule.onNodeWithContentDescription("Image: Read /work/second.png").performKeyInput { pressKey(Key.Escape) }
        rule.waitForIdle()
        assertEquals(0, rule.onAllNodesWithContentDescription("Close image").fetchSemanticsNodes().size)
    }

    @Test
    fun zoomInRaisesTheReadoutAndTheCloseButtonClosesTheViewer() {
        open()
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("first.png").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("first.png").performClick()
        rule.onNodeWithText("100%").assertIsDisplayed()
        rule.onNodeWithContentDescription("Zoom in").performClick()
        rule.onNodeWithText("125%").assertIsDisplayed()

        rule.onNodeWithContentDescription("Close image").performClick()
        rule.waitForIdle()
        assertEquals(0, rule.onAllNodesWithContentDescription("Close image").fetchSemanticsNodes().size)
    }

    @Test
    fun wheelZoomKeepsThePointUnderTheCursorWhereItWas() {
        open()
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("first.png").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("first.png").performClick()
        val viewer = rule.onNodeWithContentDescription("Image: first.png")
        val size = viewer.fetchSemanticsNode().size
        val fittedWidth = minOf(size.width.toFloat(), size.height * 96f / 64f)
        val cursor = Offset(size.width / 2f - fittedWidth * 0.3f, size.height / 2f + fittedWidth * 0.1f)
        val before = rule.onAllNodes(isRoot()).onLast().captureToImage().toPixelMap()[cursor.x.toInt(), cursor.y.toInt()]

        viewer.performMouseInput {
            moveTo(cursor)
            repeat(10) { scroll(-1f) }
        }
        rule.waitForIdle()

        val after = rule.onAllNodes(isRoot()).onLast().captureToImage().toPixelMap()[cursor.x.toInt(), cursor.y.toInt()]
        assertTrue(abs(after.green - before.green) < 0.05f && abs(after.blue - before.blue) < 0.05f, "expected $before under the cursor, got $after")
    }

    @Test
    fun theKeyboardOpensAThumbnailWithEnter() {
        open()
        rule.waitUntil(5_000) { rule.onAllNodes(hasContentDescription("first.png") and hasClickAction()).fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("first.png").requestFocus().performKeyInput { pressKey(Key.Enter) }

        rule.onNodeWithContentDescription("Close image").assertIsDisplayed()
    }

    @Test
    fun escapeClosesTheViewerAndLeavesTheConversationWhereItWas() {
        open(later = 40)
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Reply 40").fetchSemanticsNodes().isNotEmpty() }
        repeat(30) {
            if (rule.onAllNodesWithContentDescription("first.png").fetchSemanticsNodes().isEmpty()) {
                rule.onRoot().performMouseInput { moveTo(center); scroll(-5f) }
                rule.waitForIdle()
            }
        }
        rule.waitUntil(5_000) { rule.onAllNodes(hasContentDescription("first.png") and hasClickAction()).fetchSemanticsNodes().isNotEmpty() }
        rule.waitForIdle()
        val before = rule.onNodeWithContentDescription("first.png").getBoundsInRoot()

        rule.onNodeWithContentDescription("first.png").performClick()
        rule.onNodeWithContentDescription("Image: first.png").performKeyInput { pressKey(Key.Escape) }
        rule.waitForIdle()

        assertEquals(0, rule.onAllNodesWithContentDescription("Close image").fetchSemanticsNodes().size)
        rule.onNodeWithText("Fix the build").assertIsDisplayed()
        assertEquals(before, rule.onNodeWithContentDescription("first.png").getBoundsInRoot())
    }

    @Test
    fun zoomingInShowsSinglePixelDetailOfTheOriginal() {
        first = stripedPng(2400, 1600)
        open()
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("first.png").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("first.png").performClick()
        val viewer = rule.onNodeWithContentDescription("Image: first.png")
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Loading first.png").fetchSemanticsNodes().isEmpty() }

        viewer.performMouseInput {
            moveTo(center)
            repeat(20) { scroll(-1f) }
        }
        rule.waitForIdle()
        rule.onNodeWithText("800%").assertIsDisplayed()

        val size = viewer.fetchSemanticsNode().size
        val pixels = rule.onAllNodes(isRoot()).onLast().captureToImage().toPixelMap()
        val sourcePixelsOnScreen = 8 * minOf(size.width.toFloat(), size.height * 1.5f) / 2400
        val row = (size.width / 2 - 80 until size.width / 2 + 80).map { x -> pixels[x, size.height / 2].red > 0.5f }
        val lines = row.zipWithNext().count { (left, right) -> left != right }
        assertTrue(lines >= 0.8f * 160 / sourcePixelsOnScreen, "expected a line every $sourcePixelsOnScreen px at 8x, got $lines lines in 160 px")
    }
}

private fun stripedPng(width: Int, height: Int): ByteArray {
    val image = java.awt.image.BufferedImage(width, height, java.awt.image.BufferedImage.TYPE_INT_RGB)

    for (x in 0 until width) {
        for (y in 0 until height) {
            image.setRGB(x, y, if (x % 2 == 0) 0x000000 else 0xffffff)
        }
    }

    return java.io.ByteArrayOutputStream().also { javax.imageio.ImageIO.write(image, "png", it) }.toByteArray()
}
