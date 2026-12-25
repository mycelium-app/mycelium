package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.printToString
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.http.HttpStatusCode
import kotlinx.coroutines.runBlocking
import mycelium.Connection
import mycelium.DeviceInfo
import mycelium.Platform
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.Accent
import mycelium.ui.Appearance
import mycelium.ui.LocalAppearance
import mycelium.ui.LocalPlatform
import mycelium.ui.LocalTouch
import mycelium.ui.MyTheme
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.SettingsScreen
import mycelium.ui.SettingsSection
import mycelium.ui.Shell
import org.junit.After
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private val LoadedText = mapOf(SettingsSection.Team to "Outline account", SettingsSection.ErrorReporting to "This Mycelium", SettingsSection.Agents to "Default mode", SettingsSection.Indexing to "No nodes.")

private const val OnlyTheSwarmGroup = """[{"id":"g-swarm","name":"Swarm","folders":[],"created_at":"2026-10-22T10:00:00Z","builtin_key":"swarm"}]"""

private const val Archivist = """{"id":"archivist","name":"Archivist","state":"idle","session_count":1,"conversation_id":"c-archivist","created_at":"2026-10-22T10:00:00Z"}"""

private object SubtitlePlatform : Platform {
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

@OptIn(ExperimentalTestApi::class)
class SubtitleScreensRenderTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun store(assistants: String): Store {
        val plane = FakeControlPlane { _, path, _ ->
            when {
                path.endsWith("/experiments") -> HttpStatusCode.OK to EnabledExperiments
                path.endsWith("/assistants") -> HttpStatusCode.OK to assistants
                path.endsWith("/assistants/archivist") -> HttpStatusCode.OK to Archivist
                path.endsWith("/events") || path.endsWith("/queue") || path.endsWith("/nodes") || path.endsWith("/conversations") || path.endsWith("/artifacts") || path.endsWith("/issue-views") || path.endsWith("/group-issue-types") || path.endsWith("/schedules") -> HttpStatusCode.OK to "[]"
                path.substringAfterLast("/") in ListEndpoints -> HttpStatusCode.OK to "[]"
                path.endsWith("/goal") || path.endsWith("/walkthrough") -> HttpStatusCode.OK to "null"
                else -> HttpStatusCode.OK to "{}"
            }
        }
        val store = Store(MyceliumApi(plane.baseUrl, "token"), scopes.create())

        planes += plane
        runBlocking { store.refresh() }
        store.start()

        return store
    }

    private fun render(width: Int, route: Route, name: String, waitFor: String, assistants: String = "[]") = runDesktopComposeUiTest(width = width, height = 900) {
        val store = store(assistants)

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600)) {
                MyceliumTheme(true) { Shell(store, SubtitlePlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) }
            }
        }
        waitUntil(timeoutMillis = 5_000) { store.state.value.connected }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(waitFor, substring = true).fetchSemanticsNodes().isNotEmpty() }
        saveShot("subtitles-$name-$width")
        textIsWhole(listOf(waitFor))
        noReconnectingBanner()
    }

    private fun ComposeUiTest.cutOffText(width: Int): List<String> {
        val problems = mutableListOf<String>()

        for (node in onAllNodes(hasSetTextAction() or hasText("", substring = true), useUnmergedTree = true).fetchSemanticsNodes()) {
            val bounds = node.boundsInWindow

            val name = node.config.getOrNull(SemanticsProperties.Text)?.joinToString() ?: node.config.getOrNull(SemanticsProperties.EditableText)?.text ?: "a field"

            if (bounds.width > 0f && bounds.right > width - 12f) {
                problems += "$name ends at ${bounds.right} px, within 12 px of the right edge"
            }

            if (bounds.width > 0f && node.size.width > bounds.width + 1f) {
                problems += "$name is ${node.size.width} px wide but only ${bounds.width} px of it shows"
            }

            val layouts = mutableListOf<TextLayoutResult>()
            node.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(layouts)
            val layout = layouts.singleOrNull() ?: continue
            val text = layout.layoutInput.text.text

            for (line in 0 until layout.lineCount - 1) {
                val end = layout.getLineEnd(line)

                if (end in 1 until text.length && text[end - 1].isLetter() && text[end].isLetter()) {
                    problems += "\"$text\" breaks inside a word"
                }
            }
        }

        return problems
    }

    private fun ComposeUiTest.noReconnectingBanner() {
        assertTrue(onAllNodesWithText("Reconnecting to the server").fetchSemanticsNodes().isEmpty(), "the render is not connected")
    }

    private fun everyWidth(route: Route, name: String, waitFor: String, assistants: String = "[]") {
        for (width in listOf(360, 1280)) {
            render(width, route, name, waitFor, assistants)
        }
    }

    @Test
    fun anEmptyArtefactListIsOneLine() = everyWidth(Route.Artifacts, "empty-artefacts", "No artefacts.")

    @Test
    fun anEmptyAssistantListIsOneLine() = everyWidth(Route.Assistants, "empty-assistants", "No assistants.")

    @Test
    fun anEmptyIssueListIsOneLine() = everyWidth(Route.Issues, "empty-issues", "No issues yet.")

    @Test
    fun theNewAssistantDialogHasNoIntroLines() = everyWidth(Route.NewAssistant, "assistant-new", "Create")

    @Test
    fun assistantSettingsSectionsHaveNoIntroLines() = everyWidth(Route.AssistantSettings("archivist"), "assistant-settings", "Instructions", Archivist.let { "[$it]" })

    @Test
    fun theNewIssueFormHasNoAssistantsLine() = everyWidth(Route.NewIssue, "new-issue", "New issue")

    @Test
    fun anEmptyAssistantListHasOneNewAssistantButton() = runDesktopComposeUiTest(width = 1280, height = 900) {
        val store = store("[]")

        setContent { MyceliumTheme(true) { Shell(store, SubtitlePlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Assistants) } }
        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("No assistants.").fetchSemanticsNodes().isNotEmpty() }

        assertEquals(1, onAllNodesWithText("New assistant").fetchSemanticsNodes().size)
    }

    @Test
    fun everySettingsSectionRendersConnectedAndWhole() {
        val failures = mutableListOf<String>()

        for (width in listOf(360, 1280)) {
            for (section in SettingsSection.entries) {
                runDesktopComposeUiTest(width = width, height = 900) {
                    val store = teamStore(scopes, planes, java.util.concurrent.CopyOnWriteArrayList(), mutableListOf(Archivist), { "[]" }, answer = { if (it.endsWith("/api/v1/groups")) OnlyTheSwarmGroup else null })
                    val appearance = Appearance(true, Accent.Neutral, Accent.entries.filter { it != Accent.System }, {})

                    setContent {
                        CompositionLocalProvider(LocalTouch provides (width < 600), LocalPlatform provides SubtitlePlatform, LocalAppearance provides appearance) {
                            MyceliumTheme(true) { Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent)) { SettingsScreen(store, Me("u", "sam@example.com", "Sam"), "https://mycelium.example.com", startOn = section, onSignOut = {}) } }
                        }
                    }
                    waitUntil(timeoutMillis = 5_000) { store.state.value.connected }
                    waitForIdle()
                    LoadedText[section]?.let { text ->
                        if (runCatching { waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() } }.isFailure) {
                            failures += "${section.name} at $width px never showed \"$text\""
                        }
                    }

                    if (width < 600 && onAllNodesWithText(section.label).fetchSemanticsNodes().size > 1) {
                        failures += "${section.name} at $width px shows its title \"${section.label}\" more than once"
                    }

                    if (section == SettingsSection.Groups && width >= 600) {
                        val heading = onAllNodesWithText("Groups").fetchSemanticsNodes().maxBy { it.boundsInWindow.left }.boundsInWindow.left
                        val empty = onAllNodesWithText("No groups.").fetchSemanticsNodes().singleOrNull()?.boundsInWindow?.left

                        if (empty == null || kotlin.math.abs(empty - heading) > 1f) {
                            failures += "\"No groups.\" starts at $empty px, the Groups heading at $heading px"
                        }
                    }

                    if (section == SettingsSection.Indexing) {
                        val lefts = listOf("No nodes.", "0 searchable messages across 0 conversations").map { onAllNodesWithText(it).fetchSemanticsNodes().singleOrNull()?.boundsInWindow?.left }

                        if (lefts.any { it == null } || kotlin.math.abs(lefts[0]!! - lefts[1]!!) > 1f) {
                            failures += "Indexing at $width px: \"No nodes.\" starts at ${lefts[0]} px, its summary at ${lefts[1]} px"
                        }
                    }

                    store.loadFailures.value.forEach { failures += "${section.name} at $width px failed to load $it" }
                    saveShot("subtitles-settings-${section.name.lowercase()}-$width")
                    failures += cutOffText(width).map { "${section.name} at $width px: $it" }

                    for (problem in listOf("Could not reach the control plane", "Could not load")) {
                        if (onAllNodesWithText(problem, substring = true).fetchSemanticsNodes().isNotEmpty()) {
                            failures += "${section.name} at $width px shows \"$problem\""
                        }
                    }

                    scopes.cancelAll()
                    closePlanes()
                    planes.clear()
                }
            }
        }

        assertTrue(failures.isEmpty(), failures.joinToString("\n"))
    }

    private fun unreadable(section: SettingsSection, path: String, error: String) = runDesktopComposeUiTest(width = 1280, height = 900) {
        val store = teamStore(scopes, planes, java.util.concurrent.CopyOnWriteArrayList(), mutableListOf(Archivist), { "[]" }, answer = { if (it.endsWith(path)) "{}" else null })

        setContent {
            CompositionLocalProvider(LocalPlatform provides SubtitlePlatform) {
                MyceliumTheme(true) { SettingsScreen(store, Me("u", "sam@example.com", "Sam"), "https://mycelium.example.com", startOn = section, onSignOut = {}) }
            }
        }

        if (runCatching { waitUntil(timeoutMillis = 5_000) { onAllNodesWithText(error, substring = true).fetchSemanticsNodes().isNotEmpty() } }.isFailure) {
            throw AssertionError("\"$error\" never showed:\n${onAllNodes(isRoot()).onFirst().printToString()}")
        }

        assertEquals(1, onAllNodesWithText("Retry").fetchSemanticsNodes().size)
    }

    @Test
    fun agentsShowsItsLoadErrorWhenItsSettingsCannotBeRead() = unreadable(SettingsSection.Agents, "/usage-limit", "Could not load agent settings")

    @Test
    fun indexingShowsItsLoadErrorWhenItCannotBeRead() = unreadable(SettingsSection.Indexing, "/indexing", "Could not load indexing")
}
