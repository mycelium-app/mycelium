package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelected
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.flow
import mycelium.api.StreamMessage
import mycelium.api.parseStreamMessage
import mycelium.Connection
import mycelium.DeviceInfo
import mycelium.Platform
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.LocalClock
import mycelium.ui.LocalTouch
import kotlin.time.Clock
import kotlin.time.Instant
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.After
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private fun session(id: String, title: String) =
    """{"id":"$id","owner":"u","node_id":"n1","agent":"chat","cwd":"","title":"$title","status":"review","assistant_id":"a1","created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z"}"""

private const val WaitingJellyfin = """{"name":"JELLYFIN_KEY","description":"From the dashboard","state":"waiting"}"""

private fun assistant(session: String?) =
    """{"id":"a1","name":"Stand-up","preferences":{},"state":"idle","session_count":2,${session?.let { "\"conversation_id\":\"$it\"," }.orEmpty()}"secrets":[$WaitingJellyfin],"created_at":"2026-10-22T10:00:00Z"}"""

private object NoonOnTheTwentieth : Clock {
    override fun now(): Instant = Instant.parse("2026-12-20T12:00:00Z")
}

private fun earlierSessions(withEarlier: Boolean): String {
    val current = """{"id":"s2","title":"Today","started_at":"2026-12-20T09:14:00Z","turns":12,"current":true}"""
    val earlier = (1..30).filter { withEarlier }.map { """{"id":"e$it","title":"Session $it","started_at":"2026-11-${(30 - it).toString().padStart(2, '0')}T08:00:00Z","turns":$it,"current":false}""" }

    return (listOf(current) + earlier).joinToString(prefix = "[", postfix = "]")
}

private fun said(conversation: String, text: String) =
    """[{"conversation_id":"$conversation","seq":1,"kind":"user_message","payload":{"text":"$text"},"created_at":"2026-10-22T10:00:00Z"},{"conversation_id":"$conversation","seq":2,"kind":"turn_end","payload":{"stop_reason":"end_turn"},"created_at":"2026-10-22T10:00:02Z"}]"""

private object ThreadPlatform : Platform {
    override val originUrl: String? = null
    override val signsInThroughTheBrowser = false
    override fun loadConnection(): Connection? = null
    override fun saveConnection(connection: Connection?) = Unit
    override fun device() = DeviceInfo("Desktop", "host", "linux", "x86_64")
    override fun approveCode(): String? = null
    override fun currentPath() = "/"
    override fun navigate(url: String) = Unit
    override fun openUrl(url: String) = Unit
    override fun copyToClipboard(text: String) = Unit
}

class AssistantThreadTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val requests = java.util.concurrent.CopyOnWriteArrayList<Pair<String, String>>()
    private val queries = java.util.concurrent.CopyOnWriteArrayList<Pair<String, String>>()

    private val pushed = MutableSharedFlow<StreamMessage>(replay = 1)

    private var withdrawn = false


    private var refuseDismiss = false

    private fun shell(current: String?, withEarlier: Boolean = true): Store {
        val store = threadStore(current, withEarlier)

        rule.setContent { CompositionLocalProvider(LocalClock provides NoonOnTheTwentieth) { MyceliumTheme(true) { Shell(store, ThreadPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Assistant("a1")) } } }

        return store
    }

    private val planes = mutableListOf<FakeControlPlane>()

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun threadStore(current: String?, withEarlier: Boolean, connected: Boolean = false): Store {
        var held = assistant(current)
        val sessions = listOfNotNull(session("s2", "Today").takeIf { current != null }, session("s1", "Yesterday").takeIf { withEarlier })
        val reply = { method: String, path: String ->
            when {
                path.endsWith("/experiments") -> EnabledExperiments
                path.endsWith("/assistants") -> "[${if (withdrawn) held.replace(WaitingJellyfin, "") else held}]"
                path.endsWith("/secrets/JELLYFIN_KEY") -> """{"name":"JELLYFIN_KEY","state":"set","set_by":"person"}"""
                path.endsWith("/assistants/a1/clear") -> assistant(null).also { held = it }
                path.endsWith("/assistants/a1/prompt") && method == HttpMethod.Post.value -> session("s2", "Today").also { held = assistant("s2") }
                path.endsWith("/conversations") -> sessions.joinToString(prefix = "[", postfix = "]")
                path.endsWith("/conversations/s2/events") -> said("s2", "Good morning")
                path.endsWith("/assistants/a1/sessions") -> earlierSessions(withEarlier)
                path.matches(Regex(".*/conversations/e\\d+/events")) -> path.split("/").let { said(it[it.size - 2], "Old question ${it[it.size - 2].drop(1)}") }
                path.endsWith("/conversations/s2") -> session("s2", "Today")
                path.matches(Regex(".*/conversations/e\\d+")) -> path.substringAfterLast("/").let { session(it, "Session ${it.drop(1)}") }
                path.endsWith("/events") || path.endsWith("/queue") || path.endsWith("/model-providers") || path.endsWith("/groups") || path.endsWith("/projects") || path.endsWith("/nodes") -> "[]"
                path.substringAfterLast("/") in ListEndpoints -> "[]"
                else -> "{}"
            }
        }
        val api = if (connected) {
            MyceliumApi(FakeControlPlane { method, path, _ -> HttpStatusCode.OK to reply(method, path) }.also { planes += it }.baseUrl, "token")
        } else {
            MyceliumApi("https://mycelium.test", "token", MockEngine { request ->
                val path = request.url.encodedPath

                requests += "${request.method.value} $path" to String(request.body.toByteArray())
                queries += path to request.url.encodedQuery

                if (refuseDismiss && request.method == HttpMethod.Delete) {
                    return@MockEngine respond("""{"error":"internal","message":"Something went wrong on the server. Try again in a moment."}""", HttpStatusCode.InternalServerError, headersOf(HttpHeaders.ContentType, "application/json"))
                }

                respond(reply(request.method.value, path), HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "application/json"))
            })
        }
        val store = if (connected) Store(api, scopes.create()) else Store(api, scopes.create(), stream = { onOpen -> flow { onOpen(); emitAll(pushed) } })
        runBlocking { store.refresh() }

        if (connected) {
            store.start()
        }

        return store
    }

    @OptIn(ExperimentalTestApi::class)
    private fun sessionsMenuIsWhole(width: Int) = runDesktopComposeUiTest(width = width, height = 900) {
        val store = threadStore("s2", withEarlier = true, connected = true)

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600), LocalClock provides NoonOnTheTwentieth) {
                MyceliumTheme(true) { Shell(store, ThreadPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Assistant("a1")) }
            }
        }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Good morning").fetchSemanticsNodes().isNotEmpty() }
        waitUntil(timeoutMillis = 5_000) { store.state.value.connected }

        if (width < 600) {
            onNodeWithContentDescription("More for Today").performClick()
            waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Sessions").fetchSemanticsNodes().isNotEmpty() }
            onNodeWithText("Sessions").performClick()
        } else {
            onNodeWithContentDescription("Sessions").performClick()
        }

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Earlier").fetchSemanticsNodes().isNotEmpty() }
        mainClock.advanceTimeBy(1_500)
        saveShot("sessions-$width")
        textIsWhole(listOf("Today", "Earlier", "12 turns", "Session 1", "Session 29"))

        textClearOfTheEdges(width)
    }

    @Test
    fun theSessionsMenuIsWholeAtDesktopWidth() = sessionsMenuIsWhole(1280)

    @Test
    fun theSessionsSheetIsWholeAtPhoneWidth() = sessionsMenuIsWhole(360)

    @OptIn(ExperimentalTestApi::class)
    private fun waitingSecretCardIsWhole(width: Int) = runDesktopComposeUiTest(width = width, height = 900) {
        val store = threadStore("s2", withEarlier = false, connected = true)

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600), LocalClock provides NoonOnTheTwentieth) {
                MyceliumTheme(true) { Shell(store, ThreadPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Assistant("a1")) }
            }
        }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("needs JELLYFIN_KEY", substring = true).fetchSemanticsNodes().isNotEmpty() }
        waitUntil(timeoutMillis = 5_000) { store.state.value.connected }
        mainClock.advanceTimeBy(1_500)
        saveShot("waiting-secret-$width")
        textIsWhole(listOf("Dismiss", "Set secret"))

        textClearOfTheEdges(width)
    }

    @Test
    fun theWaitingSecretCardIsWholeAtDesktopWidth() = waitingSecretCardIsWhole(1280)

    @Test
    fun theWaitingSecretCardIsWholeAtPhoneWidth() = waitingSecretCardIsWhole(360)

    private fun present(text: String) = rule.onAllNodesWithText(text).fetchSemanticsNodes().size

    @Test
    fun sendingToAnAssistantShowsTheMessageAtOnceAndClearEmptiesTheThread() {
        shell(current = null, withEarlier = false)

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Message").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Message").performTextInput("Good morning")
        rule.onNodeWithContentDescription("Send").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/assistants/a1/prompt" } }
        assertEquals("""{"text":"Good morning"}""", withoutClientId(requests.last { it.first == "POST /api/v1/assistants/a1/prompt" }.second))
        rule.waitUntil(5_000) { present("Good morning") > 0 }

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("More for Today").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("More for Today").performClick()
        rule.onNodeWithText("Clear").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/assistants/a1/clear" } }
        rule.waitUntil(5_000) { present("Good morning") == 0 }
    }

    @Test
    fun earlierSessionsLoadNothingUntilOneIsOpenedAndThenOnlyItsNewestPage() {
        shell(current = "s2")

        rule.waitUntil(5_000) { present("Good morning") > 0 }
        rule.waitForIdle()
        assertEquals(emptyList(), queries.filter { it.first.matches(Regex(".*/conversations/e\\d+/events")) })

        rule.onNodeWithContentDescription("Sessions").performClick()
        rule.waitUntil(5_000) { present("Session 7") > 0 }
        rule.onNodeWithText("Session 7").performClick()

        rule.waitUntil(5_000) { present("Old question 7") > 0 }
        val fetched = queries.filter { it.first.matches(Regex(".*/conversations/e\\d+/events")) }
        assertEquals(listOf("/api/v1/conversations/e7/events"), fetched.map { it.first })
        assert(fetched.single().second.contains("before=")) { fetched.single().second }
    }

    @Test
    fun theSessionsMenuSearchesGroupsAndMarksTheCurrentSession() {
        shell(current = "s2")

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Sessions").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Sessions").performClick()

        rule.waitUntil(5_000) { present("Earlier") > 0 }
        rule.onNode(hasText("Today, 09:14 UTC", substring = true) and isSelected()).assertExists()
        assertEquals(0, present("Current"))
        assertEquals(1, present("Earlier"))
        rule.onNodeWithContentDescription("Search sessions").performTextInput("Session 1")

        rule.waitUntil(5_000) { present("Session 7") == 0 }
        assertEquals(1, present("Session 12"))
    }

    @Test
    fun aWaitingSecretCardSetsTheSecretWithoutShowingItsValue() {
        shell(current = null, withEarlier = false)

        rule.waitUntil(5_000) { rule.onAllNodesWithText("needs JELLYFIN_KEY", substring = true).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Set secret JELLYFIN_KEY").performClick()
        rule.onNodeWithContentDescription("Value").performTextInput("abc123def")
        rule.onNodeWithText("Save secret").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "PUT /api/v1/assistants/a1/secrets/JELLYFIN_KEY" } }
        assertEquals("""{"value":"abc123def"}""", requests.last { it.first.startsWith("PUT") }.second)
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Save secret").fetchSemanticsNodes().isEmpty() }
        assertEquals(0, present("abc123def"))
    }

    @Test
    fun dismissingAWaitingSecretRemovesTheCardAtOnceAndDeclinesTheRequest() {
        shell(current = null, withEarlier = false)

        rule.waitUntil(5_000) { rule.onAllNodesWithText("needs JELLYFIN_KEY", substring = true).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Dismiss the request for JELLYFIN_KEY").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("needs JELLYFIN_KEY", substring = true).fetchSemanticsNodes().isEmpty() }
        rule.waitUntil(5_000) { requests.any { it.first == "DELETE /api/v1/assistants/a1/secrets/JELLYFIN_KEY" } }
    }

    @Test
    fun aRefusedDismissBringsTheCardBackWithTryAgain() {
        refuseDismiss = true
        shell(current = null, withEarlier = false)

        rule.waitUntil(5_000) { rule.onAllNodesWithText("needs JELLYFIN_KEY", substring = true).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Dismiss the request for JELLYFIN_KEY").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Not dismissed.", substring = true).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("needs JELLYFIN_KEY", substring = true).assertExists()
        refuseDismiss = false
        rule.onNodeWithText("Try again").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("needs JELLYFIN_KEY", substring = true).fetchSemanticsNodes().isEmpty() }
        assertEquals(2, requests.count { it.first == "DELETE /api/v1/assistants/a1/secrets/JELLYFIN_KEY" })
    }

    @Test
    fun aWithdrawnRequestLeavesTheAssistantPage() {
        val store = shell(current = null, withEarlier = false)

        rule.waitUntil(5_000) { rule.onAllNodesWithText("needs JELLYFIN_KEY", substring = true).fetchSemanticsNodes().isNotEmpty() }
        withdrawn = true
        store.start()
        pushed.tryEmit(parseStreamMessage(assistant(null).replace(WaitingJellyfin, "").replaceFirst("{", """{"type":"assistant","""))!!)

        rule.waitUntil(5_000) { rule.onAllNodesWithText("needs JELLYFIN_KEY", substring = true).fetchSemanticsNodes().isEmpty() }
    }
}
