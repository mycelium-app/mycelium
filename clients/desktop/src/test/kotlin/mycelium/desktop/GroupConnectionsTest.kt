package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.client.engine.mock.toByteArray
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.runBlocking
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.ui.ConversationConnectionsSettings
import mycelium.ui.MyTheme
import mycelium.ui.MyceliumTheme
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val Yucca = """{"id":"g1","name":"yucca","folders":[],"created_at":"2026-10-22T10:00:00Z"}"""

private const val Immich = """{"id":"g2","name":"Immich","folders":[],"created_at":"2026-10-22T10:00:00Z"}"""

private const val Connected = """{"id":"gc1","source_group_id":"g1","target_group_id":"g2","source_name":"yucca","target_name":"Immich","created_at":"2026-10-24T10:00:00Z","both_ways":true}"""

private const val Home = """{"id":"g3","name":"Home","folders":[],"created_at":"2026-10-22T10:00:00Z"}"""

private const val Studio = """{"id":"g4","name":"Studio","folders":[],"created_at":"2026-10-22T10:00:00Z"}"""

private const val SwarmGroup = """{"id":"g9","name":"Swarm","folders":[],"created_at":"2026-10-22T10:00:00Z","builtin_key":"swarm"}"""

private const val SwarmToYucca = """{"id":"g1","source_group_id":"g9","target_group_id":"g1","source_name":"Swarm","target_name":"yucca","created_at":"2026-10-24T10:00:00Z","both_ways":false,"from_swarm":true}"""

private const val HomeToStudio = """{"id":"gc2","source_group_id":"g3","target_group_id":"g4","source_name":"Home","target_name":"Studio","created_at":"2026-10-24T10:00:00Z","both_ways":false}"""

private const val ThroughRelay = """{"id":"gc1","source_group_id":"g1","target_group_id":"g2","source_name":"yucca","target_name":"Immich","created_at":"2026-10-24T10:00:00Z","both_ways":true,"messenger_id":"relay"}"""

private const val Agents = """{"agents":[{"id":"ov","kind":"overseer","name":"Overseer"},{"id":"relay","kind":"messenger","name":"Relay","group_id":"g1"},{"id":"atlas","kind":"agent","name":"Atlas scout","group_id":"g2"},{"id":"orion","kind":"agent","name":"Orion scout","group_id":"g3"}]}"""

private const val MessengerNote = "Through a messenger. While it is stopped, messages wait for your approval."

class GroupConnectionsTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val calls = java.util.concurrent.CopyOnWriteArrayList<String>()
    private var refuseMessenger = false

    private fun show(experiments: String, groups: String = "[$Yucca,$Immich]", connections: String = "[]", conversationConnections: String = "[]", shown: String = "No conversations are connected.", width: Int = 1024) {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val body = String(request.body.toByteArray())
            val path = request.url.encodedPath
            calls += "${request.method.value} $path $body"

            when {
                path.endsWith("/experiments") -> respond(experiments, HttpStatusCode.OK, json)
                path.endsWith("/groups") -> respond(groups, HttpStatusCode.OK, json)
                path.endsWith("/conversation-connections") -> respond(conversationConnections, HttpStatusCode.OK, json)
                path.endsWith("/group-connections") && request.method == HttpMethod.Post -> respond(Connected, HttpStatusCode.Created, json)
                path.endsWith("/group-connections") -> respond(connections, HttpStatusCode.OK, json)
                path.endsWith("/swarm") -> respond(Agents, HttpStatusCode.OK, json)
                path.endsWith("/messenger") && refuseMessenger -> respond("""{"error":"swarm_off","message":"The Swarm is off for Immich."}""", HttpStatusCode.Conflict, json)
                path.endsWith("/messenger") -> respond(Regex("\"agent_id\":\"([^\"]*)\"").find(body)?.let { ThroughRelay.replace("\"relay\"", "\"${it.groupValues[1]}\"") } ?: Connected, HttpStatusCode.OK, json)
                path.contains("/group-connections/") -> respond(Connected.replace("\"created_at\"", "\"revoked_at\":\"2026-10-25T10:00:00Z\",\"created_at\""), HttpStatusCode.OK, json)
                else -> respond("[]", HttpStatusCode.OK, json)
            }
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refreshExperiments() }
        rule.setContent { MyceliumTheme(true) { Box(Modifier.width(width.dp).background(MyTheme.colors.bgContent)) { ConversationConnectionsSettings(store) } } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText(shown).fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun connectingTwoGroupsSendsThePair() {
        show(EnabledExperiments)
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Connect groups").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Connect groups").performClick()
        rule.onNodeWithText("Connect").performClick()
        rule.waitUntil(5_000) { calls.any { it.startsWith("POST /api/v1/group-connections") } }

        assertTrue(calls.any { it.startsWith("POST /api/v1/group-connections") && it.contains("\"source_group_id\":\"g2\"") && it.contains("\"target_group_id\":\"g1\"") && it.contains("\"both_ways\":true") })
        rule.waitUntil(5_000) { rule.onAllNodesWithText("No groups are connected.").fetchSemanticsNodes().isEmpty() }
    }

    @Test
    fun connectingWithTheReverseDirectionPostsTheGroupsSwappedAndOneWay() {
        show(EnabledExperiments, groups = "[$Home,$Studio]")
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Connect groups").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Connect groups").performClick()
        rule.onNodeWithContentDescription("Direction: Both ways").performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.OnClick)
        rule.onNodeWithText("Only Studio may reach Home").performClick()
        rule.onNodeWithText("Connect").performClick()
        rule.waitUntil(5_000) { calls.any { it.startsWith("POST /api/v1/group-connections") } }

        assertTrue(calls.any { it.startsWith("POST /api/v1/group-connections") && it.contains("\"source_group_id\":\"g4\"") && it.contains("\"target_group_id\":\"g3\"") && it.contains("\"both_ways\":false") })
    }

    @Test
    fun theDirectionMenuOffersEachWayBetweenTheChosenGroups() {
        show(EnabledExperiments, groups = "[$Home,$Studio]")
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Connect groups").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Connect groups").performClick()
        rule.onNodeWithContentDescription("Direction: Both ways").performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.OnClick)
        rule.waitForIdle()

        rule.onNodeWithText("Only Home may reach Studio").assertExists()
        rule.onNodeWithText("Only Studio may reach Home").assertExists()
        rule.captureScreen("settings-agent-connections-direction")
    }

    @Test
    fun eachGroupConnectionSaysWhichWayItWorks() {
        show(EnabledExperiments, groups = "[$Home,$Studio,$Yucca,$Immich]", connections = "[$HomeToStudio,$Connected]", shown = "Immich")

        rule.onNodeWithText("Only Home may reach Studio").assertExists()
        rule.onNodeWithText("Both ways").assertExists()
    }

    @Test
    fun aGroupConnectionChangesDirectionFromItsRowMenu() {
        show(EnabledExperiments, groups = "[$Home,$Studio]", connections = "[$HomeToStudio]", shown = "Studio")
        rule.onNodeWithContentDescription("More for Home and Studio").performClick()
        rule.waitForIdle()
        rule.captureScreen("settings-agent-connections-change-direction")
        rule.onNodeWithText("Only Studio may reach Home").performClick()
        rule.waitUntil(5_000) { calls.any { it.startsWith("POST /api/v1/group-connections") } }

        assertTrue(calls.any { it.startsWith("POST /api/v1/group-connections") && it.contains("\"source_group_id\":\"g4\"") && it.contains("\"target_group_id\":\"g3\"") && it.contains("\"both_ways\":false") })
    }

    @Test
    fun choosingTheSameGroupTwiceSaysToChooseTwoDifferentGroups() {
        show(EnabledExperiments)
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Connect groups").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Connect groups").performClick()
        rule.onNodeWithContentDescription("Second group: yucca").performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.OnClick)
        rule.waitForIdle()
        val immich = rule.onAllNodesWithText("Immich")
        immich[immich.fetchSemanticsNodes().size - 1].performClick()
        rule.onNodeWithText("Connect").performClick()

        rule.onNodeWithText("Choose two different groups.").assertExists()
        assertTrue(calls.none { it.startsWith("POST /api/v1/group-connections") })
    }

    @Test
    fun aGroupConnectionIsRevokedFromItsRowMenu() {
        show(EnabledExperiments, connections = "[$Connected]")
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Immich").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("More for yucca and Immich").performClick()
        rule.onNodeWithText("Revoke").performClick()
        rule.waitUntil(5_000) { calls.any { it.startsWith("DELETE /api/v1/group-connections/gc1") } }

        rule.waitUntil(5_000) { rule.onAllNodesWithText("No groups are connected.").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun aConnectionFromTheSwarmSettingsIsReadOnlyAndTheSwarmGroupCannotBeConnectedByHand() {
        show(EnabledExperiments, groups = "[$Yucca,$Immich,$SwarmGroup]", connections = "[$SwarmToYucca,$Connected]", shown = "Swarm")

        rule.onNodeWithText("Only Swarm may reach yucca · From the Swarm settings").assertExists()
        rule.onNodeWithContentDescription("More for Swarm and yucca").assertDoesNotExist()
        rule.onNodeWithContentDescription("More for yucca and Immich").assertExists()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Connect groups").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Connect groups").performClick()
        rule.onNodeWithContentDescription("Second group: yucca").performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.OnClick)
        rule.waitForIdle()
        assertEquals(1, rule.onAllNodesWithText("Swarm").fetchSemanticsNodes().size)
    }

    @Test
    fun withOneGroupItSaysToCreateASecondGroup() {
        show(EnabledExperiments, groups = "[$Yucca]")

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Create a second group", substring = true).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Connect groups").assertDoesNotExist()
    }

    @Test
    fun eachConversationConnectionSaysWhenItExpiresOrThatItIsKeptWhileBusy() {
        val expiring = """{"id":"cc1","source_id":"c1","target_id":"c2","source_title":"Plan the release","target_title":"Fix billing export","created_at":"2026-11-01T10:00:00Z","expires_at":"2026-11-15T10:00:00Z","held":false}"""
        val held = """{"id":"cc2","source_id":"c3","target_id":"c4","source_title":"Release captain","target_title":"Tag v0.4.0","created_at":"2026-11-01T10:00:00Z","expires_at":"2026-11-02T10:00:00Z","held":true}"""

        show(EnabledExperiments, conversationConnections = "[$expiring,$held]", shown = "Fix billing export")

        rule.onNodeWithText("Expires 15 Nov 2026").assertExists()
        rule.onNodeWithText("Kept while the managed conversation is busy").assertExists()
        rule.captureScreen("settings-agent-connections-expiry")
    }

    @Test
    fun aConnectionThroughAMessengerNamesItAndOffersTheAgentsOfEitherGroup() {
        show(EnabledExperiments, connections = "[$ThroughRelay]", shown = MessengerNote)
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Messenger: Relay").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Messenger: Relay").performClick()
        rule.waitForIdle()
        rule.captureScreen("214-messenger-picker")
        rule.onNodeWithText("Orion scout").assertDoesNotExist()
        rule.onNodeWithText("Overseer").assertDoesNotExist()
        rule.onNodeWithText("Atlas scout").performClick()

        rule.waitUntil(5_000) { calls.any { it == "PUT /api/v1/group-connections/gc1/messenger {\"agent_id\":\"atlas\"}" } }
        rule.onNodeWithContentDescription("Messenger: Atlas scout").assertExists()
    }

    @Test
    fun aRefusedMessengerBringsTheOldOneBackWithTryAgain() {
        refuseMessenger = true
        show(EnabledExperiments, connections = "[$ThroughRelay]", shown = MessengerNote)
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Messenger: Relay").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Messenger: Relay").performClick()
        rule.onNodeWithText("Atlas scout").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("The messenger was not changed. The Swarm is off for Immich.").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Messenger: Relay").assertExists()
        rule.onNodeWithText("Try again").assertExists()
    }

    @Test
    fun aConnectionWithoutAMessengerGetsOneFromItsMenuAndLosesItInThePicker() {
        show(EnabledExperiments, connections = "[$Connected]", shown = "Both ways")
        rule.waitUntil(5_000) { calls.any { it.startsWith("GET /api/v1/swarm") } }
        rule.waitForIdle()
        rule.onNodeWithContentDescription("More for yucca and Immich").performClick()
        rule.onNodeWithText("Atlas scout").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText(MessengerNote).fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("Messenger: Atlas scout").performClick()
        rule.onNodeWithText("No messenger").performClick()

        rule.waitUntil(5_000) { calls.any { it.startsWith("PUT /api/v1/group-connections/gc1/messenger") && "atlas" !in it } }
        rule.waitUntil(5_000) { rule.onAllNodesWithText(MessengerNote).fetchSemanticsNodes().isEmpty() }
    }

    private fun wholeAt(width: Int) {
        show(EnabledExperiments, groups = "[$Yucca,$Immich,$Home,$Studio]", connections = "[$HomeToStudio,$ThroughRelay]", shown = MessengerNote, width = width)
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Messenger: Relay").fetchSemanticsNodes().isNotEmpty() }
        rule.captureScreen("214-agent-connections-$width")

        for (description in listOf("Messenger: Relay", "More for yucca and Immich")) {
            val bounds = rule.onNodeWithContentDescription(description).fetchSemanticsNode().boundsInRoot

            assertTrue(bounds.left >= 0 && bounds.right <= width, "$description is cut off: $bounds")
        }
    }

    @Test
    fun theMessengerRowIsWholeAtDesktopWidth() = wholeAt(1000)

    @Test
    fun theMessengerRowIsWholeAtPhoneWidth() = wholeAt(328)
}
