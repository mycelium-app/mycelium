package mycelium.desktop

import androidx.compose.ui.graphics.asSkiaBitmap
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.AgentsSettings
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private val ResetsToday = kotlin.time.Clock.System.now().toString().substringBefore('T') + "T15:30:00Z"
private val ResumesToday = kotlin.time.Clock.System.now().toString().substringBefore('T') + "T15:31:00Z"

private fun failedJson(resumeAt: String?, agent: String = "claude", status: String = "failed") = """{"id":"c1","owner":"u","node_id":"n1","agent":"$agent","cwd":"/work/app","title":"Plan the rollout","status":"$status",
"acp_session_id":"s1","mode":null,"model":null,"created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z","archived_at":null,"resume_at":${resumeAt?.let { "\"$it\"" }}}"""

private fun limitEvent(resetsAt: String?) = """[{"conversation_id":"c1","seq":1,"kind":"error","payload":{"message":"Internal error: You've hit your session limit","usage_limit":{"window":"five_hour","resets_at":${resetsAt?.let { "\"$it\"" }}}}}]"""

class UsageLimitTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val calls = CopyOnWriteArrayList<String>()
    private val bodies = CopyOnWriteArrayList<String>()

    private fun store(resumeAt: String? = null, resetsAt: String? = ResetsToday, setting: String = "ask", agent: String = "claude", experiments: String = "{}", events: String? = null, status: String = "failed"): Store {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            if (request.method != HttpMethod.Get) {
                calls += "${request.method.value} $path"
                bodies += String(request.body.toByteArray())

                return@MockEngine respond(if (path.endsWith("/usage-limit")) """{"on_usage_limit":"resume"}""" else "", if (path.endsWith("/usage-limit")) HttpStatusCode.OK else HttpStatusCode.NoContent, json)
            }

            val body = when {
                path.endsWith("/conversations") -> "[${failedJson(resumeAt, agent, status)}]"
                path.endsWith("/conversations/c1") -> failedJson(resumeAt, agent, status)
                path.endsWith("/events") -> events ?: limitEvent(resetsAt)
                path.endsWith("/usage-limit") -> """{"on_usage_limit":"$setting"}"""
                path.endsWith("/experiments") -> experiments
                path.endsWith("/queue") || path.endsWith("/nodes") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, json)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }

        return store
    }

    private fun show(store: Store) {
        rule.setContent { MyceliumTheme(true) { Shell(store, QuietPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Chat("c1")) } }
    }

    @Test
    fun aUsageLimitIsExplainedInPlaceOfAnInternalError() {
        show(store())

        rule.onNodeWithText("Paused until Claude Code's 5-hour limit resets at 15:30.").assertExists()
        rule.onNodeWithContentDescription("Error: Internal error: You've hit your session limit").assertDoesNotExist()
    }

    @Test
    fun codexWithoutCreditsShowsTheLimitCardWithoutAnAutomaticResume() {
        val events = """[{"conversation_id":"c1","seq":1,"kind":"error","payload":{"message":"This workspace is out of credits. Refill the balance to continue.","usage_limit":{"window":"credits","resets_at":null}}}]"""
        show(store(agent = "codex", events = events))

        rule.onNodeWithText("Codex is out of credits.").assertExists()
        rule.onNodeWithContentDescription("Retry this conversation now").assertExists()
        rule.onNodeWithText("Resume at", substring = true).assertDoesNotExist()
        rule.onNodeWithText("Internal error").assertDoesNotExist()

        val png = org.jetbrains.skia.Image.makeFromBitmap(rule.onRoot().captureToImage().asSkiaBitmap()).encodeToData(org.jetbrains.skia.EncodedImageFormat.PNG)!!.bytes
        val out = java.io.File("build/screens/codex-credits.png")
        out.parentFile.mkdirs()
        out.writeBytes(png)
    }

    @Test
    fun aWorkflowStoppedByTheLimitSaysItIsPausedUntilTheResetAndResumesAutomatically() {
        val line = { seq: Int, body: String, extra: String -> """{"conversation_id":"c1","seq":$seq,"kind":"workflow","payload":{"run_id":"r1","line":$body$extra}}""" }
        val limit = ""","usage_limit":{"window":"five_hour","resets_at":"$ResetsToday"}"""
        val events = "[" + line(1, """{"type":"started","key":"k1","label":"Build","phase":"Implement"}""", "") + "," + line(2, """{"type":"failed","key":"k1","reason":"You've hit your session limit"}""", limit) + "]"
        show(store(resumeAt = ResumesToday, events = events))

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Paused until Claude Code's 5-hour limit resets at 15:30.").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Resumes automatically at 15:31.").assertExists()
        rule.onNodeWithContentDescription("Paused: Build").assertExists()
        rule.onNodeWithContentDescription("Cancel the automatic resume").assertExists()
    }

    @Test
    fun aLimitWithoutAResetTimeOffersOnlyToRetry() {
        show(store(resetsAt = null))

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Mycelium does not know when it resets", substring = true).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Retry this conversation now").assertExists()
        rule.onNodeWithText("Resume at", substring = true).assertDoesNotExist()
    }

    @Test
    fun choosingToResumeSchedulesItForAMinuteAfterTheReset() {
        show(store())

        rule.onNodeWithContentDescription("Resume this conversation at 15:31").performClick()

        rule.waitUntil(5_000) { calls.isNotEmpty() }

        assertEquals(listOf("POST /api/v1/conversations/c1/resume"), calls.toList())
    }

    @Test
    fun retryingNowRetriesWithoutWaiting() {
        show(store())

        rule.onNodeWithContentDescription("Retry this conversation now").performClick()

        rule.waitUntil(5_000) { calls.isNotEmpty() }

        assertEquals(listOf("POST /api/v1/conversations/c1/retry"), calls.toList())
    }

    @Test
    fun aPendingResumeIsShownInTheThreadAndCanBeCancelledThere() {
        show(store(resumeAt = ResumesToday))

        rule.onNodeWithText("Resumes automatically at 15:31.").assertExists()
        rule.onNodeWithContentDescription("Cancel the automatic resume").performClick()

        rule.waitUntil(5_000) { calls.isNotEmpty() }

        assertEquals(listOf("DELETE /api/v1/conversations/c1/resume"), calls.toList())
    }

    @Test
    fun aPendingResumeIsMarkedOnItsSidebarRowAndCanBeCancelledThere() {
        show(store(resumeAt = ResumesToday))

        rule.onNodeWithText("Paused until 15:30").assertExists()
        rule.onNodeWithContentDescription("Cancel the automatic resume of Plan the rollout, due at 15:31").performClick()

        rule.waitUntil(5_000) { calls.isNotEmpty() }

        assertEquals(listOf("DELETE /api/v1/conversations/c1/resume"), calls.toList())
    }

    @Test
    fun aChatWaitingOnThePersonShowsAsWaitingEvenWithAResumePlanned() {
        show(store(resumeAt = ResumesToday, status = "input"))

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Plan the rollout").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(0, rule.onAllNodesWithText("Paused until 15:30").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("Working").fetchSemanticsNodes().size)
        assertTrue(rule.onAllNodesWithText("Needs input").fetchSemanticsNodes().isNotEmpty())
    }

    @Test
    fun theSettingCanBeChangedFromAskToResumeUsingTheKeyboard() {
        val store = store()
        rule.setContent { MyceliumTheme(true) { AgentsSettings(store) } }

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Wait and resume automatically").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Ask me").performSemanticsAction(SemanticsActions.RequestFocus)
        rule.onNodeWithText("Ask me").performKeyInput { pressKey(Key.Tab) }
        rule.onNodeWithText("Wait and resume automatically").assertIsFocused()
        rule.onNodeWithText("Wait and resume automatically").performKeyInput { pressKey(Key.Enter) }

        rule.waitUntil(5_000) { calls.isNotEmpty() }

        assertEquals(listOf("PUT /api/v1/usage-limit"), calls.toList())
        assertEquals("""{"on_usage_limit":"resume"}""", bodies.single())
    }

    @Test
    fun usageLimitsOnlyOfferAskingOrWaiting() {
        rule.setContent { MyceliumTheme(true) { AgentsSettings(store()) } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Wait and resume automatically").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithText("Ask me").assertExists()
        rule.onNodeWithText("Wait and resume automatically").assertExists()
        rule.onNodeWithText("Continue on another account").assertDoesNotExist()

        val png = org.jetbrains.skia.Image.makeFromBitmap(rule.onRoot().captureToImage().asSkiaBitmap()).encodeToData(org.jetbrains.skia.EncodedImageFormat.PNG)!!.bytes
        val out = java.io.File("build/screens/usage-limit-settings.png")
        out.parentFile.mkdirs()
        out.writeBytes(png)
    }
}
