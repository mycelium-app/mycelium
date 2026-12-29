package mycelium.desktop

import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import mycelium.api.MyceliumApi
import mycelium.ui.ApproveScreen
import mycelium.ui.MyceliumTheme
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

@OptIn(ExperimentalTestApi::class)
class ApproveScreenTest {
    @get:Rule
    val rule = createComposeRule()

    private var closed = 0

    private fun show(kind: String, label: String = "laptop", hostname: String = "laptop", waitFor: String = "Check this code matches the one on the machine") {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val body = if (request.url.encodedPath.endsWith("/approve")) "{}" else """{"user_code":"ABCD-1234","kind":"$kind","label":"$label","hostname":"$hostname","os":"linux","arch":"x86_64","ip":"192.0.2.1","expires_at":"2026-10-23T10:00:00Z"}"""

            respond(body, HttpStatusCode.OK, json)
        }
        val api = MyceliumApi("https://mycelium.test", "token", engine)
        rule.setContent { MyceliumTheme(true) { ApproveScreen(api, "ABCD-1234", null, onReturn = {}, onDone = {}, onClose = { closed++ }) } }
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText(waitFor).fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun approvingTheDesktopAppTriesToCloseTheTabAndSaysItCanBeClosed() {
        show("client")
        rule.onNodeWithText("Approve laptop (desktop app)").performClick()
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("You can close this tab and return to Mycelium.").fetchSemanticsNodes().isNotEmpty() }

        assertEquals(1, closed)
    }

    @Test
    fun approvingANodeLeavesTheTabAlone() {
        show("node")
        rule.onNodeWithText("Approve laptop").performClick()
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Approved. You can close this page and go back to the machine.").fetchSemanticsNodes().isNotEmpty() }

        assertEquals(0, closed)
    }

    @Test
    fun anExportRequestShowsHostAndAddressButNoCodeAndNoSystemRow() {
        show("export", label = "Artefacts", hostname = "artefacts.example.com", waitFor = "Let Artefacts read your data?")

        assertTrue(rule.onAllNodesWithText("The app at artefacts.example.com will be able to read all your artefacts, knowledge pages and instructions, and make them read-only in Mycelium. Its access ends after 24 hours.").fetchSemanticsNodes().isNotEmpty())
        assertTrue(rule.onAllNodesWithText("Host").fetchSemanticsNodes().isNotEmpty())
        assertTrue(rule.onAllNodesWithText("artefacts.example.com").fetchSemanticsNodes().isNotEmpty())
        assertTrue(rule.onAllNodesWithText("Address").fetchSemanticsNodes().isNotEmpty())
        assertTrue(rule.onAllNodesWithText("Check this code matches the one on the machine").fetchSemanticsNodes().isEmpty())
        assertTrue(rule.onAllNodesWithText("ABCD-1234").fetchSemanticsNodes().isEmpty())
        assertTrue(rule.onAllNodesWithText("System").fetchSemanticsNodes().isEmpty())
    }

    @Test
    fun approvingAnExportSaysItCanBeClosedAndLeavesTheTabOpen() {
        show("export", label = "Artefacts", hostname = "artefacts.example.com", waitFor = "Let Artefacts read your data?")
        rule.onNodeWithText("Approve Artefacts").performClick()
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Approved. You can close this page and go back to Artefacts.").fetchSemanticsNodes().isNotEmpty() }

        assertEquals(0, closed)
    }

    @Test
    fun denyingAnExportSaysTheAppCannotReadTheData() {
        show("export", label = "Artefacts", hostname = "artefacts.example.com", waitFor = "Let Artefacts read your data?")
        rule.onNodeWithText("Deny").performClick()
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Denied. Artefacts cannot read your data.").fetchSemanticsNodes().isNotEmpty() }

        assertEquals(0, closed)
    }

    @Test
    fun theExportRequestRendersAt360And1280() {
        for (width in listOf(360, 1280)) {
            runDesktopComposeUiTest(width = width, height = 900) {
                val json = headersOf(HttpHeaders.ContentType, "application/json")
                val engine = MockEngine { request ->
                    val body = if (request.url.encodedPath.endsWith("/approve")) "{}" else """{"user_code":"ABCD-1234","kind":"export","label":"Artefacts","hostname":"artefacts.example.com","os":"","arch":"","ip":"192.0.2.1","expires_at":"2026-10-23T10:00:00Z"}"""

                    respond(body, HttpStatusCode.OK, json)
                }
                val api = MyceliumApi("https://mycelium.test", "token", engine)
                setContent { MyceliumTheme(true) { ApproveScreen(api, "ABCD-1234", null, onReturn = {}, onDone = {}, onClose = {}) } }
                waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Let Artefacts read your data?").fetchSemanticsNodes().isNotEmpty() }
                saveShot("approve-export-$width")
            }
        }
    }
}
