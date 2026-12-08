package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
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
import kotlinx.serialization.json.Json
import kotlinx.serialization.serializer
import mycelium.api.Event
import mycelium.api.MessageProposal
import mycelium.api.MyceliumJson
import mycelium.api.StreamMessage
import mycelium.api.MyceliumApi
import mycelium.state.Store
import mycelium.state.buildThread
import mycelium.ui.LocalMessageProposals
import mycelium.ui.MyTheme
import mycelium.ui.MyceliumTheme
import mycelium.ui.ThreadView
import mycelium.ui.messageProposals
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals

private const val ProposalId = "88888888-8888-8888-8888-888888888888"

private fun sendToConversation(): List<Event> {
    val output = Json.encodeToString(serializer<String>(), "Waiting for the person to approve sending this to Fix billing export.")
    val input = """{"conversation":"Fix billing export","message":"The schema is ready","reason":"You asked for the schema"}"""

    return listOf(
        Event("c1", 1, "acp_update", Json.parseToJsonElement("""{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"mcp__mycelium__send_to_conversation","kind":"other","status":"pending","rawInput":{}}}""")),
        Event("c1", 2, "acp_update", Json.parseToJsonElement("""{"sessionId":"s","update":{"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed","rawInput":$input,"content":[{"type":"content","content":{"type":"text","text":$output}}]}}""")),
    )
}

private fun proposal(state: String, groups: String = "") =
    """{"id":"$ProposalId","conversation_id":"c1","target_id":"c2","target_title":"Fix billing export","target_node":"laptop","target_project":"billing","message":"The schema is ready","reason":"You asked for the schema","state":"$state","created_at":"2026-10-23T10:00:00Z"$groups}"""

private const val AcrossGroups = ""","source_group":"yucca","target_group":"Immich""""

private const val WithinOneGroup = ""","source_group":"yucca","target_group":"yucca""""

class MessageProposalCardTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val requests = java.util.concurrent.CopyOnWriteArrayList<Pair<HttpMethod, String>>()
    private var listed = "proposed"
    private var approveRefused = false
    private lateinit var store: Store

    private fun show(groups: String = "", experiments: String = "{}", assistants: String = "[]") {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            requests += request.method to path
            request.body.toByteArray()
            val body = when {
                path.endsWith("/experiments") -> experiments
                path.endsWith("/assistants") -> assistants
                path.endsWith("/connect") || path.endsWith("/connect-groups") -> proposal("sent", groups)
                path.endsWith("/conversation-connections") -> "[]"
                path.endsWith("/approve") -> proposal("sent")
                path.endsWith("/decline") -> proposal("declined")
                path.endsWith("/message-proposals") -> "[${proposal(listed, groups)}]"
                else -> "{}"
            }

            if (approveRefused && path.endsWith("/approve")) {
                listed = "declined"

                return@MockEngine respond("""{"error":"proposal_not_proposed","message":"This proposal has already been decided."}""", HttpStatusCode.Conflict, json)
            }

            respond(body, HttpStatusCode.OK, json)
        }
        store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        val items = buildThread(sendToConversation())
        runBlocking {
            store.refreshExperiments()
            store.refreshAssistants()
        }

        rule.setContent {
            MyceliumTheme(true) {
                val state by store.state.collectAsState()

                CompositionLocalProvider(LocalMessageProposals provides messageProposals(store, state)) {
                    Box(Modifier.width(640.dp).background(MyTheme.colors.bgContent).padding(16.dp)) { ThreadView(items, onAnswer = { _, _ -> }, onStopWorkflow = {}, runsOnModel = false) }
                }
            }
        }
    }

    private fun waitForRequest(method: HttpMethod, pathEnd: String) {
        rule.waitUntil(timeoutMillis = 5_000) { requests.toList().any { it.first == method && it.second.endsWith(pathEnd) } }
    }

    @Test
    fun theCardShowsTheTargetItsNodeAndProjectTheMessageAndTheReason() {
        show()

        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Fix billing export").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("laptop · billing").assertExists()
        rule.onNodeWithText("The schema is ready").assertExists()
        rule.onNodeWithText("You asked for the schema").assertExists()
        rule.onNodeWithText("Send").assertExists()
        rule.onNodeWithText("Don't send").assertExists()
    }

    @Test
    fun aProposalToAnAssistantNamesTheAssistantInTheHeadInsteadOfAConversationTitle() {
        show(assistants = """[{"id":"a1","name":"Infrastructure","preferences":{},"state":"idle","session_count":1,"conversation_id":"c2","created_at":"2026-10-22T10:00:00Z"}]""")

        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Infrastructure").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Proposed a message to").assertExists()
        rule.onNodeWithText("Fix billing export").assertDoesNotExist()
        rule.onNodeWithText("The schema is ready").assertExists()
        rule.onNodeWithText("Send").assertExists()
    }

    @Test
    fun pressingSendApprovesTheProposalAndTheCardShowsItWasSent() {
        show()
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Send").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithText("Send").performClick()

        waitForRequest(HttpMethod.Post, "/message-proposals/$ProposalId/approve")
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Sent").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Send").assertDoesNotExist()
        rule.onNodeWithText("Don't send").assertDoesNotExist()
        assertEquals(false, requests.any { it.second.endsWith("/decline") })
    }

    @Test
    fun pressingDontSendDeclinesTheProposalAndTheCardShowsItWasDeclined() {
        show()
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Don't send").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithText("Don't send").performClick()

        waitForRequest(HttpMethod.Post, "/message-proposals/$ProposalId/decline")
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Declined").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Send").assertDoesNotExist()
        assertEquals(false, requests.any { it.second.endsWith("/approve") })
    }
    @Test
    fun sendingAndConnectingApprovesFutureMessagesAsAnExplicitSeparateAction() {
        show()
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Don't send").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("More ways to send").performClick()
        rule.onNodeWithText("Send and connect").performClick()
        waitForRequest(HttpMethod.Post, "/message-proposals/$ProposalId/connect")
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Sent").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun aMessageAcrossGroupsOffersSendAndConnectGroups() {
        show(AcrossGroups, EnabledExperiments)
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Don't send").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("More ways to send").performClick()
        rule.onNodeWithText("Send and connect groups").performClick()

        waitForRequest(HttpMethod.Post, "/message-proposals/$ProposalId/connect-groups")
        assertEquals(false, requests.any { it.second.endsWith("/approve") })
    }

    @Test
    fun aMessageWithinOneGroupHasNoConnectGroupsButton() {
        show(WithinOneGroup, EnabledExperiments)
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Don't send").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("More ways to send").performClick()

        rule.onNodeWithText("Send and connect").assertExists()
        rule.onNodeWithText("Send and connect groups").assertDoesNotExist()
    }

    @Test
    fun aProposalWithdrawnWhileTheCardIsOpenStopsWaitingStraightAway() {
        show()
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Don't send").fetchSemanticsNodes().isNotEmpty() }

        store.receive(StreamMessage.MessageProposalChanged(MyceliumJson.decodeFromString(MessageProposal.serializer(), proposal("withdrawn"))))

        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Withdrawn").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Waiting for approval").assertDoesNotExist()
        rule.onNodeWithText("Send").assertDoesNotExist()
        rule.onNodeWithText("Don't send").assertDoesNotExist()
    }

    @Test
    fun aProposalAlreadyDecidedElsewhereShowsItsRealStateWhenSendFindsItDecided() {
        approveRefused = true
        show()
        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Send").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithText("Send").performClick()

        rule.waitUntil(timeoutMillis = 5_000) { rule.onAllNodesWithText("Declined").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Don't send").assertDoesNotExist()
        rule.onNodeWithText("This proposal has already been decided.").assertDoesNotExist()
    }
}
