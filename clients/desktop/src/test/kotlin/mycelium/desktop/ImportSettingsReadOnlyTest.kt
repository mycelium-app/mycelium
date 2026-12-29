package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.runDesktopComposeUiTest
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.ImportSettings
import mycelium.ui.MyTheme
import mycelium.ui.MyceliumTheme
import org.junit.Rule
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val ReadOnly = """{"read_only":true,"since":"2026-12-28T14:05:00Z","host":"artefacts.example.com"}"""
private const val Off = """{"read_only":false,"since":null,"host":null}"""
private const val DateLine = "Read-only since 14:05 UTC, 28 December 2026. Changes go in Artefacts at artefacts.example.com."

@OptIn(ExperimentalTestApi::class)
class ImportSettingsReadOnlyTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val saved = CopyOnWriteArrayList<String>()
    private var readOnlyBody = ReadOnly
    private var refuse = false
    private var hold: CompletableDeferred<Unit>? = null
    private var fetched = CompletableDeferred<Unit>()

    private fun store(): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            when {
                request.method == HttpMethod.Put -> {
                    saved += "$path ${String(request.body.toByteArray())}"

                    hold?.let { if (it.isActive) it.await() }

                    if (refuse) {
                        respond("""{"error":"scope_not_granted","message":"Only Artefacts can make this content read-only. Start the import there."}""", HttpStatusCode.Forbidden, json)
                    } else {
                        respond("", HttpStatusCode.NoContent)
                    }
                }
                path.endsWith("/export/read-only") -> {
                    if (request.method == HttpMethod.Get) {
                        fetched.complete(Unit)
                    }

                    respond(readOnlyBody, HttpStatusCode.OK, json)
                }
                else -> respond("[]", HttpStatusCode.OK, json)
            }
        }

        return Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
    }

    private fun show(store: Store) {
        rule.setContent { MyceliumTheme(true) { Column(Modifier.verticalScroll(rememberScrollState())) { ImportSettings(store) } } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Claude chats").fetchSemanticsNodes().isNotEmpty() }
        rule.waitUntil(5_000) { fetched.isCompleted }
    }

    @Test
    fun theSectionIsNotShownWhenChangesAreAllowed() {
        readOnlyBody = Off
        val store = store()

        show(store)

        assertEquals(0, rule.onAllNodesWithText("Artefacts, knowledge and instructions").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("Read-only since", substring = true).fetchSemanticsNodes().size)
    }

    @Test
    fun theSectionIsShownWithTheExactDateLineWhenReadOnly() {
        val store = store()

        show(store)
        rule.waitUntil(5_000) { rule.onAllNodesWithText(DateLine).fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithText("Artefacts, knowledge and instructions").assertExists()
        rule.onNodeWithText("If you allow changes here, Artefacts gets them only when you import again.").assertExists()
        rule.onNodeWithText("Allow changes here").assertExists()
    }

    @Test
    fun theButtonSendsReadOnlyFalseAndTheSectionHidesBeforeTheServerAnswers() {
        hold = CompletableDeferred()
        val store = store()

        show(store)
        rule.waitUntil(5_000) { rule.onAllNodesWithText(DateLine).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Allow changes here").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Read-only since", substring = true).fetchSemanticsNodes().isEmpty() }

        hold?.complete(Unit)
        rule.waitUntil(5_000) { saved.isNotEmpty() }
        assertTrue(saved.single().endsWith("/export/read-only {\"read_only\":false}"), saved.single())
    }

    @Test
    fun aRefusalBringsTheSectionBackAndTryAgainHidesItAgain() {
        refuse = true
        val store = store()

        show(store)
        rule.waitUntil(5_000) { rule.onAllNodesWithText(DateLine).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Allow changes here").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText(DateLine).fetchSemanticsNodes().isNotEmpty() }
        rule.waitUntil(5_000) { store.retryable.value != null }

        refuse = false
        runBlocking { store.retryProblem() }

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Read-only since", substring = true).fetchSemanticsNodes().isEmpty() }
        rule.waitUntil(5_000) { saved.size == 2 }
        assertTrue(saved.all { it.endsWith("/export/read-only {\"read_only\":false}") }, "$saved")
    }

    private fun render(width: Int) = runDesktopComposeUiTest(width = width, height = 900) {
        val store = store()

        setContent {
            MyceliumTheme(true) {
                Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent).padding(16.dp)) {
                    Column(Modifier.verticalScroll(rememberScrollState())) { ImportSettings(store) }
                }
            }
        }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(DateLine).fetchSemanticsNodes().isNotEmpty() }

        textIsWhole(listOf(DateLine, "Allow changes here", "If you allow changes here, Artefacts gets them only when you import again.", "Artefacts, knowledge and instructions"))
        textClearOfTheEdges(width)
        saveShot("import-read-only-$width")
    }

    @Test
    fun theReadOnlySectionRendersAtAPhoneWidth() = render(360)

    @Test
    fun theReadOnlySectionRendersAtALaptopWidth() = render(1280)
}
