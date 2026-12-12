package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toAwtImage
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.runDesktopComposeUiTest
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.ErrorReportingSettings
import mycelium.ui.LocalTouch
import mycelium.ui.MyTheme
import mycelium.ui.MyceliumTheme
import org.junit.Rule
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import javax.imageio.ImageIO
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val Settings = """{"address":"https://glitchtip.example.com","has_api_token":true,"users_a_day":5,"events_a_day":50,
"parts":[{"part":"server","has_dsn":true,"project":"mycelium-server","last_report_at":"2026-12-11T18:42:00Z"},{"part":"web","has_dsn":true,"project":"mycelium-web","last_report_at":"2026-12-11T17:05:00Z"},{"part":"desktop","has_dsn":true,"project":"mycelium-desktop"},{"part":"android","has_dsn":true,"project":"mycelium-android","last_report_at":"2026-12-10T21:16:00Z"},{"part":"node","has_dsn":false}],
"routes":[{"id":"r1","glitchtip_project":"mycelium-server","project_id":"p1","project_name":"Mycelium","webhook_url":"https://mycelium.example.com/hooks/glitchtip/r1/0123456789abcdef"},{"id":"r2","glitchtip_project":"calendar","project_id":"p2","project_name":"Platform","webhook_url":"https://mycelium.example.com/hooks/glitchtip/r2/0123456789abcdef"}]}"""

@OptIn(ExperimentalTestApi::class)
class ErrorReportingSettingsTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val saved = CopyOnWriteArrayList<String>()

    private fun store(): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            when {
                request.method == HttpMethod.Put -> {
                    saved += "$path ${String(request.body.toByteArray())}"
                    respond("", HttpStatusCode.NoContent)
                }
                path.endsWith("/error-reporting") -> respond(Settings, HttpStatusCode.OK, json)
                path.endsWith("/glitchtip-projects") -> respond("""[{"slug":"index-web","name":"index-web"}]""", HttpStatusCode.OK, json)
                else -> respond("[]", HttpStatusCode.OK, json)
            }
        }

        return Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
    }

    private fun show() {
        val store = store()

        rule.setContent { MyceliumTheme(true) { Column(Modifier.verticalScroll(rememberScrollState())) { ErrorReportingSettings(store) } } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("mycelium-server").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun eachPartShowsItsGlitchTipProjectAndAPartWithoutADsnSendsNothing() {
        show()

        rule.onNodeWithText("Desktop app").assertExists()
        rule.onNodeWithText("mycelium-android").assertExists()
        rule.onNodeWithText("Not sent").assertExists()
        assertEquals(2, rule.onAllNodesWithText("None yet").fetchSemanticsNodes().size)
    }

    @Test
    fun aLimitIsSavedWhenEnteredAndAWrongOneSaysHowToFixIt() {
        show()

        rule.onNode(hasContentDescription("Users a day", substring = true)).performTextClearance()
        rule.onNode(hasContentDescription("Users a day", substring = true)).performTextInput("0")
        rule.onNodeWithText("Enter a whole number of 1 or more").assertExists()

        rule.onNode(hasContentDescription("Users a day", substring = true)).performTextClearance()
        rule.onNode(hasContentDescription("Users a day", substring = true)).performTextInput("8")
        rule.onNode(hasContentDescription("Users a day", substring = true)).performImeAction()

        rule.waitUntil(5_000) { saved.isNotEmpty() }
        assertTrue(saved.single().endsWith("""/error-reporting {"users_a_day":8}"""), saved.single())
    }

    @Test
    fun addingAProjectWithoutChoosingOneSaysWhatToChoose() {
        show()

        rule.onNodeWithText("Add a GlitchTip project").performClick()
        rule.onNodeWithText("Add").performClick()

        rule.onNodeWithText("Choose the GlitchTip project").assertExists()
    }

    @Test
    fun anErrorGoesToTheProjectsGroupWithNoOwnerChatToChoose() {
        show()

        rule.onNodeWithText("Errors open an issue in the project's group", substring = true).assertExists()
        rule.onNodeWithText("Add a GlitchTip project").performClick()

        assertEquals(0, rule.onAllNodesWithText("Owner chat").fetchSemanticsNodes().size)
    }

    private fun render(width: Int) = runDesktopComposeUiTest(width = width, height = 900) {
        val store = store()

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600)) {
                MyceliumTheme(true) {
                    Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent).padding(16.dp)) {
                        Column(Modifier.verticalScroll(rememberScrollState())) { ErrorReportingSettings(store) }
                    }
                }
            }
        }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("mycelium-server").fetchSemanticsNodes().isNotEmpty() }
        waitForIdle()
        ImageIO.write(onAllNodes(isRoot()).onLast().captureToImage().toAwtImage(), "png", File("build/screens/error-reporting-$width.png").also { it.parentFile.mkdirs() })
    }

    @Test
    fun theSettingsRenderAtAPhoneWidth() = render(360)

    @Test
    fun theSettingsRenderAtALaptopWidth() = render(1280)

    private fun renderDialog(name: String, open: androidx.compose.ui.test.ComposeUiTest.() -> Unit) = runDesktopComposeUiTest(width = 1280, height = 900) {
        val store = store()

        setContent { MyceliumTheme(true) { Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent).padding(16.dp)) { Column(Modifier.verticalScroll(rememberScrollState())) { ErrorReportingSettings(store) } } } }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("mycelium-server").fetchSemanticsNodes().isNotEmpty() }
        open()
        waitForIdle()
        ImageIO.write(onAllNodes(isRoot()).onLast().captureToImage().toAwtImage(), "png", File("build/screens/error-reporting-$name.png").also { it.parentFile.mkdirs() })
    }

    @Test
    fun theSetDsnDialogRenders() = renderDialog("set-dsn") {
        onNode(hasContentDescription("More for Server")).performClick()
        onNodeWithText("Set DSN").performClick()
    }

    @Test
    fun theAddDialogRenders() = renderDialog("add") {
        onNodeWithText("Add a GlitchTip project").performClick()
    }
}
