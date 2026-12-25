package mycelium.desktop

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasText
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
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.swipe
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.runBlocking
import mycelium.Platform
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import mycelium.ui.Tokens
import org.junit.Rule
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val SelectorGroups = """[{"id":"g1","name":"Work","folders":[],"created_at":"2026-10-22T10:00:00Z"},{"id":"g2","name":"Infrastructure","folders":[],"created_at":"2026-10-22T10:00:00Z"},{"id":"g3","name":"Personal","folders":[],"created_at":"2026-10-22T10:00:00Z"}]"""

private const val SwarmBuiltIn = """{"id":"g9","name":"Swarm","folders":[],"created_at":"2026-10-22T10:00:00Z","builtin_key":"swarm"}"""

private fun row(id: String, title: String, group: String?, status: String = "review", chat: Boolean = false) = """{"id":"$id","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/$id","title":"$title","status":"$status","scratch":$chat,
"acp_session_id":null,"mode":null,"model":null,"group_id":${group?.let { "\"$it\"" }},"created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z","archived_at":null,"pinned_at":null}"""

private val SelectorRows = listOf(
    row("w1", "Office build", "g1"),
    row("w2", "Server upgrade", "g2", status = "input"),
    row("w3", "Holiday plans", "g3"),
    row("w4", "Loose ends", null),
    row("c1", "Office question", "g1", chat = true),
    row("c2", "Server question", "g2", chat = true),
    row("c3", "Holiday question", "g3", chat = true),
)

private class SavedPlatform(val saved: MutableMap<String, String>) : Platform by PlatformStub {
    override fun loadPreference(key: String): String? = saved[key]

    override fun savePreference(key: String, value: String) {
        saved[key] = value
    }
}

class GroupSelectorTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val saved = mutableMapOf<String, String>()

    private fun show(touch: Boolean = false, width: Dp = 1000.dp, groups: String = SelectorGroups) {
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val body = when {
                path.endsWith("/conversations") -> "[${SelectorRows.joinToString(",")}]"
                path.endsWith("/groups") -> groups
                path.endsWith("/nodes") || path.endsWith("/events") -> "[]"
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, headersOf(HttpHeaders.ContentType, "application/json"))
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }
        rule.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalTouch provides touch) {
                    Box(Modifier.size(width, 740.dp)) {
                        Shell(store, SavedPlatform(saved), Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Empty)
                    }
                }
            }
        }

        if (touch) {
            rule.onRoot().performTouchInput { swipe(Offset(4f, height / 2f), Offset(width.toPx() * 0.8f, height / 2f)) }
        }

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Group: ", substring = true).fetchSemanticsNodes().isNotEmpty() }
    }

    private fun option(name: String) = rule.onNode(hasText(name) and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Checkbox))

    private fun open(label: String) = rule.onNodeWithContentDescription("Group: $label").performClick()

    private fun listed() = listOf("Office build", "Server upgrade", "Holiday plans", "Loose ends", "Office question", "Server question", "Holiday question").filter { rule.onAllNodesWithText(it).fetchSemanticsNodes().isNotEmpty() }

    @Test
    fun theBuiltInSwarmGroupIsNotOffered() {
        show(groups = SelectorGroups.dropLast(1) + ",$SwarmBuiltIn]")
        open("All groups")

        option("Work").assertExists()
        option("Swarm").assertDoesNotExist()
    }

    @Test
    fun theSelectorSharesACentreLineWithTheSidebarToggleAndHasEqualSpaceAboveAndBelow() {
        show()
        val selector = rule.onNodeWithContentDescription("Group: All groups").getUnclippedBoundsInRoot()
        val toggle = rule.onNodeWithContentDescription("Hide the sidebar").getUnclippedBoundsInRoot()

        assertEquals(Tokens.Space.S1_5, selector.top)
        assertEquals(((toggle.top + toggle.bottom) / 2).value, ((selector.top + selector.bottom) / 2).value, 1f)
    }

    @Test
    fun tickingSeveralGroupsKeepsTheMenuOpenAndListsTheirConversationsTogether() {
        show()
        open("All groups")
        option("Work").performClick()
        option("Infrastructure").performClick()

        option("Work").assertIsOn()
        option("Infrastructure").assertIsOn()
        option("Personal").assertIsOff()
        option("All groups").assertIsOff()
        rule.onNodeWithContentDescription("Group: Infrastructure, Work").assertExists()
        assertEquals(listOf("Office build", "Server upgrade"), listed())

        option("No group").performClick()

        rule.onNodeWithContentDescription("Group: Infrastructure, Work, No group").assertExists()
        assertEquals(listOf("Office build", "Server upgrade", "Loose ends"), listed())
    }

    @Test
    fun chatsHaveNoSelectorAndListEveryChatWhateverIsChosen() {
        saved["conversation-group-filter"] = "g1,g2"
        show()

        rule.onNode(sidebarMode("Chats")).performClick()

        rule.waitForIdle()
        assertEquals(0, rule.onAllNodesWithContentDescription("Group: ", substring = true).fetchSemanticsNodes().size)
        assertEquals(listOf("Office question", "Server question", "Holiday question"), listed())
    }

    @Test
    fun allGroupsClearsTheOthersAndUntickingTheLastOneReturnsToAllGroups() {
        saved["conversation-group-filter"] = "g1,g2"
        show()
        open("Infrastructure, Work")
        option("All groups").performClick()

        option("All groups").assertIsOn()
        option("Work").assertIsOff()
        rule.onNodeWithContentDescription("Group: All groups").assertExists()

        option("Personal").performClick()
        option("Personal").performClick()

        option("All groups").assertIsOn()
        assertEquals(listOf("Office build", "Server upgrade", "Holiday plans", "Loose ends"), listed())
    }

    @Test
    fun aSavedSingleChoiceCarriesOverAndACombinationIsSaved() {
        saved["conversation-group-filter"] = "g2"
        show()

        assertEquals(listOf("Server upgrade"), listed())

        open("Infrastructure")
        option("Work").performClick()

        assertEquals(setOf("g1", "g2"), saved.getValue("conversation-group-filter").split(',').toSet())
    }

    @Test
    fun arrowKeysMoveSpaceAndEnterToggleAndEscapeCloses() {
        show()
        open("All groups")
        val menu = rule.onAllNodes(isRoot()).onLast()

        menu.performKeyInput { pressKey(Key.DirectionDown); pressKey(Key.DirectionDown); pressKey(Key.Spacebar) }
        option("Infrastructure").assertIsOn()
        menu.performKeyInput { pressKey(Key.DirectionDown); pressKey(Key.Enter) }
        option("Personal").assertIsOn()
        menu.performKeyInput { pressKey(Key.DirectionUp); pressKey(Key.Enter) }
        option("Infrastructure").assertIsOff()
        menu.performKeyInput { pressKey(Key.Escape) }

        rule.waitForIdle()
        assertEquals(0, rule.onAllNodes(SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Checkbox)).fetchSemanticsNodes().size)
        rule.onNodeWithContentDescription("Group: Personal").assertExists()
    }

    @Test
    fun aRowSaysHowManyNeedInputWhetherItIsTickedOrNot() {
        show()
        open("All groups")
        rule.onNodeWithText("1 needs input", useUnmergedTree = true).assertIsDisplayed()

        option("Infrastructure").performClick()

        rule.onNodeWithText("1 needs input", useUnmergedTree = true).assertIsDisplayed()
    }

    private fun assertMenuMatchesSelector(sidebar: Dp?, name: String) {
        val selector = rule.onNodeWithContentDescription("Group: Infrastructure, Personal, Work").fetchSemanticsNode().boundsInWindow

        open("Infrastructure, Personal, Work")

        val option = option("Infrastructure").fetchSemanticsNode().boundsInWindow
        val padding = with(rule.density) { 4.dp.toPx() }
        val inset = with(rule.density) { 6.dp.toPx() }
        val rail = with(rule.density) { (Tokens.Size.NavRail + Tokens.Size.Hairline).toPx() }

        assertTrue(abs(selector.left - rail - inset) <= 1f, "the selector starts at ${selector.left}")
        sidebar?.let { assertTrue(abs(selector.right - (rail + with(rule.density) { it.toPx() } - inset)) <= 1.5f, "the selector ends at ${selector.right} in a $it sidebar") }
        assertTrue(abs(option.left - padding - selector.left) <= 1f, "the menu starts at ${option.left - padding}, the selector at ${selector.left}")
        assertTrue(abs(option.right + padding - selector.right) <= 1f, "the menu ends at ${option.right + padding}, the selector at ${selector.right}")
        rule.captureScreen(name)
    }

    @Test
    fun theMenusEdgesMatchTheSelectorsInANarrowSidebar() {
        saved += mapOf("conversation-group-filter" to "g1,g2,g3", "sidebar-width" to "240")
        show()

        assertMenuMatchesSelector(240.dp, "group-selector-narrow")
    }

    @Test
    fun theMenusEdgesMatchTheSelectorsInAWideSidebar() {
        saved += mapOf("conversation-group-filter" to "g1,g2,g3", "sidebar-width" to "480")
        show()

        assertMenuMatchesSelector(480.dp, "group-selector-wide")
    }

    @Test
    fun theMenusEdgesMatchTheSelectorsInThePhonesDrawer() {
        saved["conversation-group-filter"] = "g1,g2,g3"
        show(touch = true, width = 360.dp)

        assertMenuMatchesSelector(null, "group-selector-phone")
    }
}
