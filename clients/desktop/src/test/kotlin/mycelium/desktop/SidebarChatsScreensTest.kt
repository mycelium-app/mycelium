package mycelium.desktop

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.asSkiaBitmap
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.runBlocking
import mycelium.api.Me
import mycelium.state.Store
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.jetbrains.skia.EncodedImageFormat
import org.jetbrains.skia.Image
import org.junit.Rule
import java.io.File
import kotlin.test.Test
import kotlin.test.assertTrue

private const val Helper = """{"id":"as1","name":"Garden helper","preferences":{},"state":"idle","session_count":0,"created_at":"2026-10-01T10:00:00Z","secrets":[]}"""

class SidebarChatsScreensTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val me = Me("u", "sam@example.com", "Sam")

    private fun store(): Store {
        val store = Store(fakeApi(extra = mapOf("/assistants" to "[$Helper]", "-requests" to "[]", "-proposals" to "[]", "/virtual-chats" to "[]", "/chat-tool-servers" to "[]")), scopes.create())

        runBlocking { store.refresh() }

        return store
    }

    @Test
    fun chatsAndWorkspacesSidebarsRenderAt1280() {
        assertTrue(renderAt("sidebar-chats-1280", true, false, width = 1280) { Shell(store(), PlatformStub, me, onSignOut = {}, initialRoute = Route.NewChat) }.length() > 10_000)
        assertTrue(renderAt("sidebar-workspaces-1280", true, false, width = 1280) { Shell(store(), PlatformStub, me, onSignOut = {}, initialRoute = Route.New) }.length() > 10_000)
    }

    @Test
    fun chatsSidebarRendersAt360() {
        val store = store()
        rule.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalTouch provides true) {
                    Box(Modifier.size(360.dp, 760.dp).testTag("screen")) { Shell(store, PlatformStub, me, onSignOut = {}, initialRoute = Route.NewChat) }
                }
            }
        }

        rule.onNodeWithTag("screen").performTouchInput { swipe(Offset(4f, height / 2f), Offset(width * 0.8f, height / 2f)) }
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("New chat").fetchSemanticsNodes().isNotEmpty() }
        rule.waitForIdle()

        val bitmap = rule.onNodeWithTag("screen").captureToImage().asSkiaBitmap()
        val out = File("build/screens/sidebar-chats-360-dark.png")
        out.parentFile.mkdirs()
        out.writeBytes(Image.makeFromBitmap(bitmap).encodeToData(EncodedImageFormat.PNG)!!.bytes)

        assertTrue(rule.onAllNodesWithText("Garden helper").fetchSemanticsNodes().isEmpty())
    }
}
