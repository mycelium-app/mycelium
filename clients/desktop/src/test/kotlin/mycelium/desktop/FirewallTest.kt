package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.runDesktopComposeUiTest
import io.ktor.http.HttpStatusCode
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.api.parseStreamMessage
import mycelium.state.FirewallMask
import mycelium.state.Store
import mycelium.ui.FirewallSection
import mycelium.ui.LocalClock
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.After
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertTrue
import kotlin.time.Clock
import kotlin.time.Instant

private const val PlacedSecret = "ghp_0123456789abcdef"

private const val FirewallGroups = """[{"id":"g-slop","name":"Slop","created_at":"2026-10-01T10:00:00Z"},{"id":"g-infra","name":"Infrastructure","created_at":"2026-10-02T10:00:00Z"}]"""
private const val FirewallSwarm = """{"agents":[],"subagents":[],"edges":[],"groups":[{"id":"g-slop","name":"Slop"},{"id":"g-infra","name":"Infrastructure"}]}"""

private fun agent(id: String, name: String, group: String) = """{"id":"$id","name":"$name","group_id":"$group","created_at":"2026-10-22T10:00:00Z"}"""

private val FirewallAgents = listOf(
    agent("as-cons", "Cons & meets owner", "g-slop"),
    agent("as-myc", "Mycelium owner", "g-slop"),
    agent("as-infra", "Homelab keeper", "g-infra"),
    agent("as-fuzz", "FuzzFinder owner", "g-slop"),
).joinToString(prefix = "[", postfix = "]")

private fun event(id: String, time: String, way: String, agent: String, destination: String, rule: String, label: String, action: String, request: String, excerpt: String) =
    """{"id":"$id","at":"2026-12-25T$time:00Z","way":"$way","conversation_id":"c-$agent","assistant_id":"$agent","destination":"$destination","kind":"network","rule_id":"r-secrets","rule_name":"$rule","label":"$label",${if (label.startsWith("Secret ") || label.startsWith(".env value ")) "\"variable\":\"${label.substringAfterLast(" ")}\"," else ""}"action":"$action","request":"$request","excerpt":"$excerpt","value":"$PlacedSecret"}"""

private val Events = listOf(
    event("e1", "12:41", "outgoing", "as-cons", "api.telegram.org", "Agent secrets", "Secret TELEGRAM_TOKEN", "block", "POST https://api.telegram.org/bot$FirewallMask/sendMessage", "{\\\"url\\\": \\\"…/bot$FirewallMask/sendMessage\\\"}"),
    event("e2", "12:38", "outgoing", "as-myc", "github.com", "Emails", "Email $FirewallMask", "redact", "POST https://github.com/api", "author: $FirewallMask"),
    event("e3", "12:30", "incoming", "as-infra", "Outline · search", "Internal pages", "Custom string", "redact", "search", "This page is $FirewallMask"),
    event("e4", "12:22", "outgoing", "as-fuzz", "registry.npmjs.org", ".env values", ".env value HUB_SECRET", "block", "PUT https://registry.npmjs.org/fuzz", "token=$FirewallMask"),
    event("e5", "12:09", "outgoing", "as-myc", "sentry.io", "Atlas sites", "Custom string", "log", "POST https://sentry.io/envelope", "host: $FirewallMask"),
    event("e6", "11:57", "outgoing", "as-infra", "api.cloudflare.com", "Mycelium API keys", "Mycelium API key", "block", "GET https://api.cloudflare.com/zones", "Bearer $FirewallMask"),
    event("e7", "11:40", "incoming", "as-myc", "GitLab · get_file", "Private keys", "Custom string", "block", "get_file", "BEGIN $FirewallMask"),
).joinToString(prefix = """{"events":[""", postfix = """],"today":7}""")

private fun rule(id: String, kind: String, name: String, action: String, way: String = "outgoing", patterns: List<String> = emptyList(), scope: String = """{"type":"all"}""", mcpAction: String = action) =
    """{"id":"$id","kind":"$kind","name":"$name","way":"$way","network_action":"$action","mcp_action":"$mcpAction","patterns":[${patterns.joinToString { "\"$it\"" }}],"scope":$scope,"enabled":true}"""

private val Rules = listOf(
    rule("r-keys", "mycelium_keys", "Mycelium API keys", "block"),
    rule("r-secrets", "agent_secrets", "Agent secrets", "block"),
    rule("r-env", "env_values", ".env values", "block"),
    rule("r-emails", "emails", "Emails", "redact", mcpAction = "log"),
    rule("r-atlas", "custom", "Atlas sites", "log", patterns = listOf("atlas.example.org")),
    rule("r-internal", "custom", "Internal pages", "redact", "incoming", listOf("internal-only"), """{"type":"only","assistants":[],"groups":["g-infra"]}"""),
    rule("r-private", "custom", "Private keys", "block", "incoming", listOf("PRIVATE KEY", "BEGIN CERTIFICATE", "internal.example.org")),
).joinToString(prefix = "[", postfix = "]")

private fun allowance(id: String, rule: String, agent: String?, name: String?, destination: String, time: String, once: Boolean = false, variable: String? = null, automatic: Boolean = false) =
    """{"id":"$id","rule_id":"$rule",${agent?.let { "\"assistant_id\":\"$it\"," }.orEmpty()}"destination":"$destination",${variable?.let { "\"variable\":\"$it\"," }.orEmpty()}"automatic":$automatic,"once":$once,"agent_name":${name?.let { "\"$it\"" }},"created_at":"2026-12-25T$time:00Z"}"""

private const val AuditConversation = """{"id":"k1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/harbour","title":"Triage support inbox","status":"review","created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z"}"""

private object Lunchtime : Clock {
    override fun now(): Instant = Instant.parse("2026-12-25T13:00:00Z")
}

@OptIn(ExperimentalTestApi::class)
class FirewallTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()
    private val requests = CopyOnWriteArrayList<Pair<String, String>>()
    private val uris = CopyOnWriteArrayList<String>()

    private val allowances = CopyOnWriteArrayList<String>()

    @Volatile
    private var refused = false

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun auditCall() =
        """{"id":"call1","server_id":"o1","server_name":"Docs","tool":"search","kind":"read","conversation_id":"k1","surface":"conversation","decision":"allowed","is_error":false,"at":"${Clock.System.now()}"}"""

    private fun firewallStore(): Store {
        val plane = FakeControlPlane(uris = uris) { method, path, body ->
            requests += "$method ${path.removePrefix("/api/v1")}" to body

            when {
                method != "GET" && path.contains("/firewall/") && refused -> HttpStatusCode.InternalServerError to """{"error":"internal","message":"The server had a problem."}"""
                path.endsWith("/allow") -> HttpStatusCode.Created to allowance("al1", "r-secrets", "as-cons", "Cons & meets owner", "api.telegram.org", "12:43", body.contains("true"), "TELEGRAM_TOKEN").also(allowances::add)
                path.endsWith("/firewall/events") -> HttpStatusCode.OK to Events
                path.endsWith("/firewall/rules") && method == "POST" -> HttpStatusCode.Created to rule("r-new", "custom", "Orion host", "redact", patterns = listOf("orion.example.org"))
                path.endsWith("/firewall/rules") -> HttpStatusCode.OK to """{"rules":$Rules,"allowances":$allowances,"today":{"r-secrets":3}}"""
                path.contains("/firewall/rules/") -> HttpStatusCode.OK to rule("r-atlas", "custom", "Atlas sites", "log", patterns = listOf("atlas.example.org"))
                path.contains("/firewall/allowances/") -> HttpStatusCode.NoContent to "".also { allowances.removeIf { it.contains("\"id\":\"${path.substringAfterLast("/")}\"") } }
                path.endsWith("/integration-calls") -> HttpStatusCode.OK to "[${auditCall()}]"
                path.endsWith("/chat-tool-servers") -> HttpStatusCode.OK to "[$DocsServer]"
                path.endsWith("/assistants") -> HttpStatusCode.OK to FirewallAgents
                path.endsWith("/experiments") -> HttpStatusCode.OK to EnabledExperiments
                path.endsWith("/swarm") -> HttpStatusCode.OK to FirewallSwarm
                path.endsWith("/groups") -> HttpStatusCode.OK to FirewallGroups
                path.endsWith("/conversations") -> HttpStatusCode.OK to "[$AuditConversation]"
                path.endsWith("/events") || path.endsWith("/queue") || path.endsWith("/nodes") -> HttpStatusCode.OK to "[]"
                path.substringAfterLast("/") in ListEndpoints -> HttpStatusCode.OK to "[]"
                else -> HttpStatusCode.OK to "{}"
            }
        }
        val store = Store(MyceliumApi(plane.baseUrl, "token"), scopes.create())

        planes += plane
        runBlocking {
            store.refresh()
            store.refreshAssistants()
            store.refreshGroups()
        }
        store.start()

        return store
    }

    private fun show(route: Route = Route.Firewall(), width: Int = 1280, then: ComposeUiTest.(Store) -> Unit) = runDesktopComposeUiTest(width = width, height = if (width < 600) 800 else 900) {
        val store = firewallStore()

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600), LocalClock provides Lunchtime) {
                MyceliumTheme(true) { Shell(store, SwarmPlatform(), Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) }
            }
        }
        waitUntil("the stream connects", 5_000) { store.state.value.connected }

        if (route is Route.Firewall && route.section != FirewallSection.IntegrationsAudit) {
            waitUntil("the group colours load", 5_000) { store.state.value.swarm != null }
        }

        then(store)
    }

    private val outgoing = Route.Firewall(FirewallSection.OutgoingRules)
    private val incoming = Route.Firewall(FirewallSection.IncomingRules)
    private val firstEvent = "Secret TELEGRAM_TOKEN, Cons & meets owner, 12:41 UTC"
    private val emailsSplit = "Redacted on network · Logged on MCP"
    private val emailsRule = "Emails, $emailsSplit, agents: All, on"
    private val secretsRule = "Agent secrets, Blocked, agents: Each its own, on"
    private val envRule = ".env values, Blocked, agents: Each its own, on"
    private val consAllowance = allowance("al1", "r-secrets", "as-cons", "Cons & meets owner", "api.telegram.org", "12:43", variable = "TELEGRAM_TOKEN")
    private val consAllowed = "api.telegram.org · since 12:43 UTC"
    private val removeCons = "Remove Cons & meets owner from Agent secrets, TELEGRAM_TOKEN, api.telegram.org"
    private val atlasRule = "Atlas sites, Logged, agents: All, on"

    private fun ComposeUiTest.has(description: String) = onAllNodesWithContentDescription(description).fetchSemanticsNodes().isNotEmpty()

    private fun ComposeUiTest.shown(text: String) = onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()

    private fun ComposeUiTest.awaitDescription(description: String) = waitUntil("\"$description\" shows", 5_000) { has(description) }

    private fun ComposeUiTest.awaitText(text: String) = waitUntil("\"$text\" shows", 5_000) { shown(text) }

    private fun ComposeUiTest.open(description: String) {
        awaitDescription(description)
        onNodeWithContentDescription(description).performClick()
        waitForIdle()
    }

    private fun ComposeUiTest.choose(option: String) {
        onNode(hasText(option) and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.RadioButton)).performClick()
        waitForIdle()
    }

    private fun ComposeUiTest.chooseFor(traffic: String, option: String) {
        onNode(hasText(option) and hasAnyAncestor(hasContentDescription(traffic))).performClick()
        waitForIdle()
    }

    private fun sent(start: String) = requests.filter { it.first.startsWith(start) }

    private fun ComposeUiTest.typed(field: String) = onNodeWithContentDescription(field).fetchSemanticsNode().config[SemanticsProperties.EditableText].text

    private fun ComposeUiTest.nothingScrollsSideways() {
        val scrolled = onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.HorizontalScrollAxisRange)).fetchSemanticsNodes().filter { it.config[SemanticsProperties.HorizontalScrollAxisRange].maxValue() > 0f }

        assertTrue(scrolled.isEmpty(), "${scrolled.size} areas scroll sideways")
    }

    private fun ComposeUiTest.noSecretShows() {
        val words = onAllNodes(!isRoot(), useUnmergedTree = true).fetchSemanticsNodes().flatMap { node ->
            node.config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text } +
                node.config.getOrNull(SemanticsProperties.ContentDescription).orEmpty() +
                listOfNotNull(node.config.getOrNull(SemanticsProperties.EditableText)?.text, node.config.getOrNull(SemanticsProperties.StateDescription))
        }

        assertTrue(words.isNotEmpty())

        for (part in PlacedSecret.windowed(4)) {
            assertFalse(words.any { part in it }, "\"$part\" of a secret is on the screen")
        }
    }

    @Test
    fun theRailButtonOpensActivityAndTheSidebarCountsEventsAndRules() = show(Route.Inbox) {
        open("Firewall")

        onNodeWithContentDescription("Firewall").assertIsSelected()
        awaitDescription(firstEvent)
        awaitDescription("Activity, 7 today")
        onNodeWithContentDescription("Activity, 7 today").assert(SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "Selected"))
        awaitDescription("Outgoing rules, 5")
        awaitDescription("Incoming rules, 2")
        onNodeWithContentDescription("Integrations audit").assertExists()
    }

    @Test
    fun selectingAnEventShowsItsDetail() = show {
        awaitText("Secret TELEGRAM_TOKEN held back")

        open("Custom string, Homelab keeper, 12:30 UTC")

        awaitText("Custom string redacted")
        onNodeWithText("12:30 UTC · incoming").assertExists()
        onNodeWithText("Internal pages").assertExists()

        val excerpt = onNodeWithText("This page is $FirewallMask").fetchSemanticsNode().config[SemanticsProperties.Text].single()

        assertEquals(listOf(FirewallMask), excerpt.spanStyles.filter { it.item.background.alpha > 0f }.map { excerpt.text.substring(it.start, it.end) })
    }

    @Test
    fun allowOnceIsSentOnceAndShowsTheResult() = show {
        awaitText("Secret TELEGRAM_TOKEN held back")
        onNodeWithText("Allow once").performClick()

        awaitText("Allowed once")
        assertFalse(shown("Allow for this agent"))
        waitUntil(timeoutMillis = 5_000) { sent("POST").any { it.first.endsWith("/allow") } }
        waitForIdle()
        assertEquals(listOf("POST /firewall/events/e1/allow" to """{"once":true}"""), sent("POST /firewall"))
    }

    @Test
    fun allowForThisAgentIsSentForEveryLaterRequest() = show {
        awaitText("Secret TELEGRAM_TOKEN held back")
        onNodeWithText("Allow for this agent").performClick()

        awaitText("Allowed for this agent")
        waitUntil(timeoutMillis = 5_000) { sent("POST /firewall").isNotEmpty() }
        assertEquals("""{"once":false}""", sent("POST /firewall/events/e1/allow").single().second)
    }

    @Test
    fun allowingAnAgentCanBeStopped() = show {
        awaitText("Secret TELEGRAM_TOKEN held back")
        onNodeWithText("Allow for this agent").performClick()
        awaitText("Stop allowing")
        onNodeWithText("Stop allowing").performClick()

        awaitText("Allow for this agent")
        assertFalse(shown("Allowed for this agent"))
        waitUntil(timeoutMillis = 5_000) { sent("DELETE /firewall/allowances/al1").size == 1 }
    }

    @Test
    fun anAllowanceShowsUnderItsRuleAndRemoveDeletesIt() = show {
        awaitText("Secret TELEGRAM_TOKEN held back")
        onNodeWithText("Allow for this agent").performClick()
        awaitText("Stop allowing")
        open("Outgoing rules, 5")

        awaitDescription(removeCons)
        onNodeWithText(consAllowed).assertExists()

        val row = onNodeWithContentDescription(removeCons).fetchSemanticsNode().boundsInWindow

        assertTrue(row.top >= onNodeWithContentDescription(secretsRule).fetchSemanticsNode().boundsInWindow.bottom)
        assertTrue(row.bottom <= onNodeWithContentDescription(envRule).fetchSemanticsNode().boundsInWindow.top)

        onNodeWithContentDescription(removeCons).performClick()
        waitUntil(timeoutMillis = 5_000) { !has(removeCons) && !shown(consAllowed) }
        waitUntil(timeoutMillis = 5_000) { sent("DELETE /firewall/allowances/al1").size == 1 }
    }

    @Test
    fun aRefusedRemoveBringsTheAllowanceBackAndTriesAgain() {
        allowances += consAllowance

        show(outgoing) {
            awaitDescription(removeCons)
            refused = true
            onNodeWithContentDescription(removeCons).performClick()

            awaitText("Could not stop allowing Cons & meets owner.")
            awaitDescription(removeCons)

            refused = false
            onNodeWithText("Try again").performClick()
            waitUntil(timeoutMillis = 5_000) { !has(removeCons) }
            waitUntil(timeoutMillis = 5_000) { sent("DELETE /firewall/allowances/al1").size == 2 }
        }
    }

    @Test
    fun anAllowOnceIsNotListedUnderItsRule() {
        allowances += allowance("al2", "r-secrets", "as-fuzz", "FuzzFinder owner", "example.org", "12:44", once = true)
        allowances += consAllowance

        show(outgoing) {
            awaitDescription(removeCons)
            assertFalse(shown("FuzzFinder owner"))
        }
    }

    @Test
    fun removingOneHostKeepsTheAgentsOtherHost() {
        allowances += consAllowance
        allowances += allowance("al5", "r-secrets", "as-cons", "Cons & meets owner", "example.org", "12:45", variable = "TELEGRAM_TOKEN")

        show(outgoing) {
            awaitDescription(removeCons)
            onNodeWithContentDescription("Remove Cons & meets owner from Agent secrets, TELEGRAM_TOKEN, example.org").performClick()

            waitUntil(timeoutMillis = 5_000) { !shown("example.org · since") }
            assertTrue(has(removeCons))
            waitUntil(timeoutMillis = 5_000) { sent("DELETE /firewall/allowances").map { it.first } == listOf("DELETE /firewall/allowances/al5") }
        }
    }

    @Test
    fun anAutomaticAllowanceShowsItsVariableAndHostAndCanBeRemoved() {
        allowances += consAllowance
        allowances += allowance("al6", "r-secrets", "as-myc", "Mycelium owner", "api.github.com", "12:10", variable = "GITHUB_TOKEN", automatic = true)

        show(outgoing) {
            awaitDescription("Remove Mycelium owner from Agent secrets, GITHUB_TOKEN, api.github.com")
            onNodeWithText("api.github.com · automatic").assertExists()

            onNodeWithText(consAllowed).assertExists()

            val variable = onNodeWithText("GITHUB_TOKEN").fetchSemanticsNode().boundsInWindow

            assertTrue(variable.right <= onNodeWithText("api.github.com · automatic").fetchSemanticsNode().boundsInWindow.left)

            onNodeWithContentDescription("Remove Mycelium owner from Agent secrets, GITHUB_TOKEN, api.github.com").performClick()
            waitUntil(timeoutMillis = 5_000) { !shown("GITHUB_TOKEN") }
            waitUntil(timeoutMillis = 5_000) { sent("DELETE /firewall/allowances/al6").size == 1 }
        }
    }

    @Test
    fun anAllowanceForEveryAgentReadsAllAgentsAndCanBeRemoved() {
        allowances += allowance("al8", "r-secrets", null, null, "git.example.org", "12:10", variable = "GITLAB_TOKEN", automatic = true)

        show(outgoing) {
            awaitDescription("Remove All agents from Agent secrets, GITLAB_TOKEN, git.example.org")
            onNodeWithText("All agents").assertExists()
            onNodeWithText("git.example.org · automatic").assertExists()

            onNodeWithContentDescription("Remove All agents from Agent secrets, GITLAB_TOKEN, git.example.org").performClick()
            waitUntil(timeoutMillis = 5_000) { !shown("All agents") }
            waitUntil(timeoutMillis = 5_000) { sent("DELETE /firewall/allowances/al8").size == 1 }
        }
    }

    @Test
    fun anEventAllowedForEveryAgentSaysSo() {
        allowances += allowance("al9", "r-secrets", null, null, "api.telegram.org", "12:10", variable = "TELEGRAM_TOKEN", automatic = true)

        show {
            awaitText("Secret TELEGRAM_TOKEN held back")
            awaitText("Allowed for all agents")
            assertFalse(shown("Allow for this agent"))
        }
    }

    @Test
    fun anAllowanceForOneSecretDoesNotCoverAnotherAtTheSameHost() {
        allowances += allowance("al7", "r-secrets", "as-cons", "Cons & meets owner", "api.telegram.org", "12:43", variable = "ORION_KEY")

        show { store ->
            awaitText("Secret TELEGRAM_TOKEN held back")
            waitUntil(timeoutMillis = 5_000) { store.firewall.state.value.allowances.isNotEmpty() }
            waitForIdle()

            onNodeWithText("Allow for this agent").assertExists()
            assertFalse(shown("Allowed for this agent"))
        }
    }

    @Test
    fun anIncomingRuleListsItsAllowances() {
        allowances += allowance("al3", "r-private", "as-myc", "Mycelium owner", "GitLab · get_file", "11:41")

        show(incoming) {
            awaitDescription("Remove Mycelium owner from Private keys, GitLab · get_file")
            onNodeWithText("GitLab · get_file · since 11:41 UTC").assertExists()
        }
    }

    @Test
    fun aNewEventCountsTowardsItsRuleToday() = show(outgoing) { store ->
        val today = { count: String -> onAllNodes(hasText(count) and hasAnyAncestor(hasContentDescription(secretsRule)), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() }

        waitUntil(timeoutMillis = 5_000) { today("3") }
        store.receive(assertNotNull(parseStreamMessage(event("e9", "12:56", "outgoing", "as-fuzz", "example.org", "Agent secrets", "Secret ORION_KEY", "block", "GET https://example.org", FirewallMask).replaceFirst("{", "{\"type\":\"firewall_event\","))))
        waitUntil(timeoutMillis = 5_000) { today("4") }
    }

    @Test
    fun aRefusedAllowGoesBackAndTriesAgain() = show {
        refused = true
        awaitText("Secret TELEGRAM_TOKEN held back")
        onNodeWithText("Allow once").performClick()

        awaitText("Could not allow Secret TELEGRAM_TOKEN.")
        onNodeWithText("Allow once").assertExists()
        assertFalse(shown("Allowed once"))

        refused = false
        onNodeWithText("Try again").performClick()
        awaitText("Allowed once")
        waitUntil(timeoutMillis = 5_000) { sent("POST /firewall/events/e1/allow").size == 2 }
    }

    @Test
    fun aLoggedEventHasNothingToAllow() = show {
        open("Custom string, Mycelium owner, 12:09 UTC")

        awaitText("Custom string logged")
        assertFalse(shown("Allow once"))
        assertFalse(shown("Allow for this agent"))
    }

    @Test
    fun theFiltersNarrowTheTable() = show {
        awaitDescription(firstEvent)
        choose("Incoming")

        assertFalse(has(firstEvent))
        assertTrue(has("Custom string, Mycelium owner, 11:40 UTC"))
        waitUntil(timeoutMillis = 5_000) { uris.any { it.contains("/firewall/events") && it.contains("way=incoming") } }

        choose("Redacted")
        assertFalse(has("Custom string, Mycelium owner, 11:40 UTC"))
        assertTrue(has("Custom string, Homelab keeper, 12:30 UTC"))
        waitUntil(timeoutMillis = 5_000) { uris.any { it.contains("way=incoming") && it.contains("action=redact") } }
    }

    @Test
    fun aNewEventArrivesAtTheTopAndKeepsTheSelection() = show { store ->
        awaitDescription(firstEvent)
        awaitDescription("Activity, 7 today")
        waitForIdle()

        val live = event("e8", "12:55", "outgoing", "as-fuzz", "example.org", "Agent secrets", "Secret ORION_KEY", "block", "GET https://example.org", FirewallMask)

        store.receive(assertNotNull(parseStreamMessage(live.replaceFirst("{", "{\"type\":\"firewall_event\","))))

        awaitDescription("Secret ORION_KEY, FuzzFinder owner, 12:55 UTC")
        awaitDescription("Activity, 8 today")
        onNodeWithContentDescription(firstEvent).assertIsSelected()

        val added = onNodeWithContentDescription("Secret ORION_KEY, FuzzFinder owner, 12:55 UTC").fetchSemanticsNode().boundsInWindow

        assertTrue(added.top < onNodeWithContentDescription(firstEvent).fetchSemanticsNode().boundsInWindow.top)
    }

    @Test
    fun aNewRuleNeedsANameAndTheTextToMatch() = show(outgoing) {
        awaitDescription(atlasRule)
        onNodeWithText("New rule").performClick()
        onNodeWithText("Save").performClick()

        onNodeWithText("Enter a name for the rule").assertExists()
        onNodeWithText("Enter the text to match").assertExists()
        assertTrue(sent("POST /firewall/rules").isEmpty())
    }

    @Test
    fun aCustomRuleIsCreated() = show(outgoing) {
        awaitDescription(atlasRule)
        onNodeWithText("New rule").performClick()
        onNodeWithContentDescription("Name").performTextInput("Orion host")
        onNodeWithContentDescription("Text to match").performTextInput("orion.example.org")
        chooseFor("On network requests", "Redact")
        chooseFor("On MCP calls", "Redact")
        onNodeWithText("Save").performClick()

        awaitDescription("Orion host, Redacted, agents: All, on")
        awaitDescription("Outgoing rules, 6")
        waitUntil(timeoutMillis = 5_000) { sent("POST /firewall/rules").isNotEmpty() }
        assertEquals("""{"name":"Orion host","way":"outgoing","network_action":"redact","mcp_action":"redact","patterns":["orion.example.org"],"scope":{"type":"all"}}""", sent("POST /firewall/rules").single().second)
    }

    @Test
    fun aCustomRuleIsEdited() = show(outgoing) {
        open(atlasRule)
        onNodeWithContentDescription("Name").performTextClearance()
        onNodeWithContentDescription("Name").performTextInput("Atlas hosts")
        chooseFor("On network requests", "Block")
        chooseFor("On MCP calls", "Block")
        choose("Only these groups and agents")
        onNode(hasText("Infrastructure") and isToggleable()).performClick()
        onNodeWithContentDescription("Rule is on").performClick()
        onNodeWithText("Save").performClick()

        awaitDescription("Atlas hosts, Blocked, agents: Infrastructure, off")
        waitUntil(timeoutMillis = 5_000) { sent("PATCH /firewall/rules/r-atlas").isNotEmpty() }
        assertEquals("""{"network_action":"block","mcp_action":"block","scope":{"type":"only","groups":["g-infra"]},"enabled":false,"name":"Atlas hosts"}""", sent("PATCH /firewall/rules/r-atlas").single().second)
    }

    @Test
    fun aRuleShowsItsOnlyStringOrHowManyItHas() = show(incoming) {
        awaitDescription("Private keys, Blocked, agents: All, on")

        onNodeWithText("internal-only", useUnmergedTree = true).assertExists()
        onNodeWithText("3 custom strings", useUnmergedTree = true).assertExists()
    }

    @Test
    fun stringsAreAddedToAndRemovedFromARule() = show(outgoing) {
        open(atlasRule)
        onNodeWithContentDescription("Text to match").performTextInput("atlas.example.com")
        onNodeWithContentDescription("Add text to match").performClick()
        awaitDescription("Remove atlas.example.com")
        onNodeWithContentDescription("Text to match").performTextInput("willow.example.org")
        onNodeWithContentDescription("Remove atlas.example.org").performClick()
        onNodeWithText("Save").performClick()

        awaitText("2 custom strings")
        waitUntil(timeoutMillis = 5_000) { sent("PATCH /firewall/rules/r-atlas").isNotEmpty() }
        assertEquals("""{"patterns":["atlas.example.com","willow.example.org"]}""", sent("PATCH /firewall/rules/r-atlas").single().second)
    }

    @Test
    fun aRuleKeepsAtLeastOneString() = show(outgoing) {
        open(atlasRule)
        onNodeWithContentDescription("Remove atlas.example.org").performClick()
        onNodeWithText("Save").performClick()

        onNodeWithText("Enter the text to match").assertExists()
        assertTrue(sent("PATCH").isEmpty())
    }

    @Test
    fun aRefusedEditGoesBack() = show(outgoing) {
        refused = true
        open(atlasRule)
        chooseFor("On network requests", "Block")
        onNodeWithText("Save").performClick()

        awaitText("Could not save Atlas sites.")
        awaitDescription(atlasRule)
    }

    @Test
    fun aCustomRuleIsDeletedAndCanBeBroughtBack() = show(outgoing) {
        open(atlasRule)
        onNodeWithText("Delete rule").performClick()

        waitUntil(timeoutMillis = 5_000) { !has(atlasRule) }
        waitUntil(timeoutMillis = 5_000) { sent("DELETE /firewall/rules/r-atlas").size == 1 }

        awaitText("Undo")
        onNodeWithText("Undo").performClick()
        waitUntil(timeoutMillis = 5_000) { sent("POST /firewall/rules").any { it.second.contains("\"patterns\":[\"atlas.example.org\"]") } }
    }

    @Test
    fun aBuiltInRuleChangesItsActionButCannotBeRenamedOrDeleted() = show(outgoing) {
        open(emailsRule)

        assertFalse(shown("Delete rule"))
        assertFalse(has("Name"))
        assertFalse(has("Text to match"))

        chooseFor("On network requests", "Log")
        onNodeWithText("Save").performClick()
        awaitDescription("Emails, Logged, agents: All, on")
        waitUntil(timeoutMillis = 5_000) { sent("PATCH /firewall/rules/r-emails").isNotEmpty() }
        assertEquals("""{"network_action":"log"}""", sent("PATCH /firewall/rules/r-emails").single().second)
    }

    @Test
    fun aBuiltInRuleKeepsValuesUnmaskedAndLeavesHostsOut() = show(outgoing) {
        open(emailsRule)
        onNodeWithContentDescription("Never masked").performTextInput("sam@example.com")
        onNodeWithContentDescription("Add a value never masked").performClick()
        onNodeWithContentDescription("Not applied to").performTextInput("*.vault.example.org")
        onNodeWithText("Save").performClick()

        waitUntil(timeoutMillis = 5_000) { sent("PATCH /firewall/rules/r-emails").isNotEmpty() }
        assertEquals("""{"never_masked":["sam@example.com"],"not_applied_to":["*.vault.example.org"]}""", sent("PATCH /firewall/rules/r-emails").single().second)
        open(emailsRule)
        assertTrue(has("Remove sam@example.com"))
        assertTrue(has("Remove *.vault.example.org"))
    }

    @Test
    fun theRuleDialogWithItsExceptionsIsWholeOnAPhoneAndADesktop() {
        for (width in listOf(360, 1280)) {
            show(outgoing, width) {
                open(emailsRule)
                onNodeWithContentDescription("Never masked").performTextInput("sam@example.com")
                onNodeWithContentDescription("Add a value never masked").performClick()
                onNodeWithContentDescription("Not applied to").performTextInput("vault.example.org")
                onNodeWithContentDescription("Add a host not applied to").performClick()

                textIsWhole(listOf("Never masked", "Not applied to", "sam@example.com", "vault.example.org"))
                saveShot("firewall-rule-exceptions-$width")
            }
        }
    }

    @Test
    fun theEmailsRowShowsBothActionsAndEachIsSetOnItsOwn() = show(outgoing) {
        awaitDescription(emailsRule)

        for (part in listOf("Redacted", "on network ·", "Logged", "on MCP")) {
            onNode(hasText(part) and hasAnyAncestor(hasContentDescription(emailsRule)), useUnmergedTree = true).assertExists()
        }

        open(emailsRule)
        onNode(hasText("Redact") and hasAnyAncestor(hasContentDescription("On network requests"))).assertIsSelected()
        onNode(hasText("Log") and hasAnyAncestor(hasContentDescription("On MCP calls"))).assertIsSelected()
        chooseFor("On MCP calls", "Block")
        onNodeWithText("Save").performClick()

        awaitDescription("Emails, Redacted on network · Blocked on MCP, agents: All, on")
        waitUntil(timeoutMillis = 5_000) { sent("PATCH /firewall/rules/r-emails").isNotEmpty() }
        assertEquals("""{"mcp_action":"block"}""", sent("PATCH /firewall/rules/r-emails").single().second)
    }

    @Test
    fun theRuleDialogStartsFromTheRuleItIsOpenedOn() = show(incoming) {
        open("Private keys, Blocked, agents: All, on")
        onNodeWithContentDescription("Name").performTextInput("Changed ")
        onNodeWithContentDescription("Text to match").performTextInput("changed ")
        chooseFor("On network requests", "Log")
        chooseFor("On MCP calls", "Log")
        onNodeWithContentDescription("Rule is on").performClick()
        onNodeWithText("Cancel").performClick()

        open("Internal pages, Redacted, agents: Infrastructure, on")
        assertEquals("Internal pages", typed("Name"))
        assertEquals("", typed("Text to match"))
        assertTrue(has("Remove internal-only"))
        assertFalse(has("Remove PRIVATE KEY"))
        onNode(hasText("Redact") and hasAnyAncestor(hasContentDescription("On network requests"))).assertIsSelected()
        onNode(hasText("Redact") and hasAnyAncestor(hasContentDescription("On MCP calls"))).assertIsSelected()
        onNode(hasText("Infrastructure") and isToggleable()).assertIsOn()
        onNode(hasText("Slop") and isToggleable()).assertIsOff()
        onNodeWithContentDescription("Rule is on").assert(SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "On"))
    }

    @Test
    fun theIntegrationsAuditOpensFromTheFirewallTab() = show {
        open("Integrations audit")

        awaitDescription("search on Docs")
        onNodeWithContentDescription("Decision: Any decision").assertExists()
        onNodeWithContentDescription("Filter by conversation").assertExists()
    }

    @Test
    fun noPageShowsAValueMarkedAsASecret() = show {
        awaitDescription(firstEvent)
        awaitText("Secret TELEGRAM_TOKEN held back")
        noSecretShows()

        for ((section, row) in listOf("Outgoing rules, 5" to atlasRule, "Incoming rules, 2" to "Private keys, Blocked, agents: All, on", "Integrations audit" to "search on Docs")) {
            open(section)
            awaitDescription(row)
            noSecretShows()
        }
    }

    private fun renderActivity(width: Int) = show(width = width) {
        awaitDescription(firstEvent)
        nothingScrollsSideways()
        textIsWhole(listOf("Blocked", "Redacted", "Logged", "Outgoing", "Incoming", "Mycelium owner"))
        filtersAreAsTallAs(if (width < 600) 44f else 24f)

        if (width < 600) {
            saveShot("210-firewall-activity-list-$width")
            open(firstEvent)
        }

        awaitText("Secret TELEGRAM_TOKEN held back")
        textIsWhole(listOf("held back", "12:41 UTC", "Agent secrets", "Allow once", "Allow for this agent", "sendMessage"))
        saveShot("210-firewall-activity-$width")
    }

    @Test
    fun activityAtDesktopWidth() = renderActivity(1280)

    @Test
    fun activityAtPhoneWidth() = renderActivity(360)

    @Test
    fun theDrawerAtPhoneWidth() = show(width = 360) {
        awaitDescription(firstEvent)
        open("Firewall sections")
        awaitDescription("Outgoing rules, 5")
        textIsWhole(listOf("Outgoing rules", "Incoming rules", "Integrations audit", "7 today"))
        saveShot("210-firewall-sidebar-360")
        open("Outgoing rules, 5")
        awaitDescription(atlasRule)
    }

    private fun renderPage(route: Route, name: String, row: String, texts: List<String>, width: Int, laidOut: ComposeUiTest.() -> Unit = {}) = show(route, width) {
        awaitDescription(row)
        nothingScrollsSideways()
        laidOut()
        textIsWhole(texts)
        saveShot("210-firewall-$name-$width")
    }

    private fun ComposeUiTest.boundsOf(description: String) = onNodeWithContentDescription(description).fetchSemanticsNode().boundsInWindow

    private fun ComposeUiTest.rulesAreLaidOut(width: Int) {
        val button = boundsOf("New rule")

        if (width < 600) {
            val menu = boundsOf("Firewall sections")

            assertFalse(shown("New rule"))
            assertEquals(menu.size, button.size)
            assertEquals(menu.center.y, button.center.y)

            return
        }

        assertTrue(button.height <= 24f, "New rule is ${button.height} px tall")

        val starts = listOf("Rule", "Matches", "Agents", "Action", "Today").map { onNodeWithText(it).fetchSemanticsNode().boundsInWindow.left }
        val (rule, matches, agents, action) = starts.zipWithNext { start, next -> next - start }

        assertTrue(rule in 170f..200f, "Rule is $rule px wide")
        assertTrue(agents in 120f..145f, "Agents is $agents px wide")
        assertTrue(matches > maxOf(rule, agents, action), "Matches is $matches px wide, Action $action")
    }

    private fun ComposeUiTest.filtersAreAsTallAs(expected: Float) {
        for (group in listOf("Way", "Action")) {
            val options = onAllNodes(SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.RadioButton) and hasAnyAncestor(hasContentDescription(group))).fetchSemanticsNodes()

            assertTrue(options.isNotEmpty())
            assertEquals(setOf(expected), options.map { it.boundsInWindow.height }.toSet())
        }
    }

    private fun renderOutgoing(width: Int, texts: List<String>) {
        allowances += consAllowance
        allowances += allowance("al4", "r-env", "as-fuzz", "FuzzFinder owner", "registry.npmjs.org", "12:25", variable = "HUB_SECRET", automatic = true)
        allowances += allowance("al8", "r-secrets", null, null, "git.example.org", "12:10", variable = "GITLAB_TOKEN", automatic = true)
        renderPage(outgoing, "outgoing-rules", atlasRule, listOf("Outgoing rules", "Mycelium API keys", "Redacted", "on network ·", "Logged", "on MCP", "Allowed", "Cons & meets owner", consAllowed, "TELEGRAM_TOKEN", "HUB_SECRET", "All agents", "GITLAB_TOKEN", "registry.npmjs.org · automatic", "Remove") + texts, width) { rulesAreLaidOut(width) }
    }

    @Test
    fun outgoingRulesAtDesktopWidth() = renderOutgoing(1280, listOf("New rule", "Every key Mycelium issued", "Values in the agent's project .env", "atlas.example.org", "Each its own", "Today"))

    @Test
    fun outgoingRulesAtPhoneWidth() = renderOutgoing(360, listOf("Blocked"))

    private fun renderIncoming(width: Int, texts: List<String>) {
        allowances += allowance("al3", "r-private", "as-myc", "Mycelium owner", "GitLab · get_file", "11:41")
        renderPage(incoming, "incoming-rules", "Private keys, Blocked, agents: All, on", listOf("Incoming rules", "Internal pages", "GitLab · get_file", "Remove") + texts, width) { rulesAreLaidOut(width) }
    }

    @Test
    fun incomingRulesAtDesktopWidth() = renderIncoming(1280, listOf("New rule", "3 custom strings", "internal-only"))

    @Test
    fun incomingRulesAtPhoneWidth() = renderIncoming(360, listOf("Redacted"))

    private fun renderRule(width: Int) = show(incoming, width) {
        open("Internal pages, Redacted, agents: Infrastructure, on")
        textIsWhole(listOf("On network requests", "On MCP calls", "Only these groups and agents", "Rule is on", "Delete rule", "Cancel", "Save"))
        saveShot("210-firewall-rule-$width")
    }

    @Test
    fun theRuleDialogAtDesktopWidth() = renderRule(1280)

    @Test
    fun theRuleDialogAtPhoneWidth() = renderRule(360)

    private fun renderAudit(width: Int) = renderPage(Route.Firewall(FirewallSection.IntegrationsAudit), "integrations-audit", "search on Docs", listOf("Integrations audit", "All integrations", "Any decision"), width)

    @Test
    fun theIntegrationsAuditAtDesktopWidth() = renderAudit(1280)

    @Test
    fun theIntegrationsAuditAtPhoneWidth() = renderAudit(360)
}
