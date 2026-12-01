package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.serializer
import mycelium.api.Artifact
import mycelium.api.Conversation
import mycelium.api.DeploymentProgress
import mycelium.api.DeploymentStep
import mycelium.api.Event
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.api.MyceliumJson
import mycelium.api.StreamMessage
import mycelium.api.Workflow
import mycelium.api.WorkflowPlan
import mycelium.api.WorkflowRunStep
import mycelium.api.WorkflowStep
import mycelium.state.Store
import mycelium.state.UsageLimitNote
import mycelium.state.buildThread
import mycelium.ui.ArtifactAccessDialog
import mycelium.ui.ConversationWorkflows
import mycelium.ui.GateChoice
import mycelium.ui.GateDecisionDialog
import mycelium.ui.InstructionProposals
import mycelium.ui.LimitActions
import mycelium.ui.LocalApiAccessRequests
import mycelium.ui.LocalAppDeployments
import mycelium.ui.LocalAppOpener
import mycelium.ui.LocalConversationWorkflows
import mycelium.ui.LocalPlatform
import mycelium.ui.LocalSshAccessRequests
import mycelium.ui.LocalStartProposals
import mycelium.ui.MyTheme
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import mycelium.ui.SubagentCards
import mycelium.ui.ThreadSubagents
import mycelium.ui.ThreadView
import mycelium.ui.UsageLimitCard
import mycelium.ui.apiAccessRequests
import mycelium.ui.sshAccessRequests
import mycelium.ui.startProposals
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private val Json200 = headersOf(HttpHeaders.ContentType, "application/json")

private fun toolCall(id: String, seq: Long, title: String, input: String, output: String): List<Event> {
    val text = Json.encodeToString(serializer<String>(), output)

    return listOf(
        Event("c1", seq, "acp_update", Json.parseToJsonElement("""{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"$id","title":"$title","kind":"other","status":"pending","rawInput":{}}}""")),
        Event("c1", seq + 1, "acp_update", Json.parseToJsonElement("""{"sessionId":"s","update":{"sessionUpdate":"tool_call_update","toolCallId":"$id","status":"completed","rawInput":$input,"content":[{"type":"content","content":{"type":"text","text":$text}}]}}""")),
    )
}

private const val SshId = "88888888-8888-8888-8888-888888888888"

private fun sshJson(state: String) =
    """{"id":"$SshId","conversation_id":"c1","node_id":"n1","node_name":"build box","minutes":15,"reason":"Find out why the disk is full","state":"$state","created_at":"2026-10-23T10:00:00Z"${if (state == "approved") ""","expires_at":"2026-10-23T10:15:00Z"""" else ""}}"""

private const val ApiId = "99999999-9999-9999-9999-999999999999"

private fun apiJson(state: String, scopes: String) =
    """{"id":"$ApiId","conversation_id":"c1","scopes":$scopes,"hours":4,"reason":"Read the events to find the stuck turn","state":"$state","created_at":"2026-10-23T10:00:00Z"}"""

private const val Narrow = """["conversations:read","nodes:read"]"""

private const val WithFull = """["full","conversations:read","nodes:read"]"""

private const val StartId = "77777777-7777-7777-7777-777777777777"

private const val StartJson =
    """{"id":"$StartId","conversation_id":"c1","kind":"subagent","title":"Review the schema","steps":[{"key":"subagent","title":"Review the schema","depends_on":[],"gate":false,"node":{"id":"n1","name":"laptop","online":true},"folder":"/tmp","agent":"claude","account":"a@example.com","model":"opus","first_message":"Read the schema","node_choices":[],"account_choices":[],"model_choices":[{"id":"opus","name":"Opus"},{"id":"sonnet","name":"Sonnet 5.5 with a longer name"}]}],"state":"proposed","connect":false,"workflow_id":null,"created_at":"2026-10-23T10:00:00Z"}"""

private fun instructionJson(id: String, state: String) =
    """{"id":"$id","conversation_id":"c1","conversation_title":"Tidy the release notes","layer":"global","layer_name":"Global","base_revision":"abc","base_text":"# Rules\nBe brief.","text":"# Rules\nBe brief.\nNever commit unasked.","reason":"You said: never commit unless I ask.","state":"$state","note":null,"out_of_date":false,"created_at":"2026-10-23T10:0${id.last()}:00Z"}"""

private const val InputConversation = """{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work","title":"Tidy the merged branches","status":"input",
"acp_session_id":null,"mode":null,"model":null,"created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:05:00Z","archived_at":null}"""

private val UsageNodes = """[{"id":"n1","name":"laptop","hostname":"laptop","os":"linux","arch":"x86_64","version":"v0.1.13","online":true,"draining":false,
"agents":[{"agent":"claude","version":"2.1.308","available":true}],
"logins":[{"agent":"claude","account":"work@example.com","method":"oauth_token","state":"signed_in","usage_read_at":"2099-01-01T10:00:00Z",
  "windows":[${listOf("five_hour", "seven_day", "seven_day_opus", "seven_day_sonnet", "seven_day_oauth_apps", "daily", "weekly", "monthly").joinToString(",") { """{"name":"$it","used_percent":40.0,"resets_at":"2099-01-05T10:00:00Z"}""" }}]}],
"sessions":[]}]"""

private const val TodayActivity = """{"range":"today","totals":{"key":"total","name":"Total","input_tokens":1234567,"output_tokens":7654321}}"""

private const val WalkChat = """{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/app","title":"Strings","status":"done","acp_session_id":"s","created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z"}"""

private const val WalkWithCheck = """{"id":"w1","conversation_id":"c1","created_at":"2026-10-23T10:00:00Z","steps":[
{"title":"Add the shared strings file","key":false,"explanation":"A new file holds every screen's copy.","files":[{"path":"src/strings.ts","diff":"+export const strings = {}"}]},
{"title":"Restore reads its copy from strings","key":true,"explanation":"The change itself.","files":[{"path":"src/Screen.tsx","diff":"+const title = strings.title"}]}],
"checks":[{"step":2,"question":"Where does the title come from?","choices":["A literal","The strings file"]}]}"""

private const val Parent = """{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/app","title":"Plan the release","status":"working","created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z"}"""

private fun subagentJson(status: String) =
    """{"id":"c2","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/app","title":"Check the build","status":"$status","created_at":"2026-10-22T10:01:00Z","updated_at":"2026-10-22T10:02:00Z","parent_id":"c1","side_kind":"subagent"}"""

private val Plan = WorkflowPlan(maxRounds = 1, steps = listOf(WorkflowStep("build", "Build", agent = "codex"), WorkflowStep("signoff", "Sign-off", gate = true, dependsOn = listOf("build"))))

private fun workflow(title: String) = Workflow(
    id = "w1",
    title = title,
    status = "running",
    plan = Plan,
    steps = listOf(WorkflowRunStep("build", "running", startedAt = "2025-03-04T09:00:00Z")),
    round = 1,
    conversationId = "c1",
    createdAt = "2025-03-04T09:00:00Z",
    updatedAt = "2025-03-04T09:06:00Z",
)

private fun assertSamePlace(before: DpRect, after: DpRect, what: String) {
    assertEquals(before.left.value, after.left.value, 0.5f, "$what moved sideways")
    assertEquals(before.top.value, after.top.value, 0.5f, "$what moved up or down")
    assertEquals((before.right - before.left).value, (after.right - after.left).value, 0.5f, "$what changed width")
    assertEquals((before.bottom - before.top).value, (after.bottom - after.top).value, 0.5f, "$what changed height")
}

private fun overlaps(a: DpRect, b: DpRect) = a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom

class CardStabilityTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private fun SemanticsNodeInteraction.place(): DpRect = getUnclippedBoundsInRoot()

    private fun waitForText(text: String, substring: Boolean = false) {
        rule.waitUntil(10_000) { rule.onAllNodesWithText(text, substring = substring).fetchSemanticsNodes().isNotEmpty() }
    }

    private fun waitForDescription(text: String) {
        rule.waitUntil(10_000) { rule.onAllNodesWithContentDescription(text).fetchSemanticsNodes().isNotEmpty() }
    }

    private fun store(answer: suspend (HttpMethod, String) -> String): Store {
        val engine = MockEngine { request ->
            respond(answer(request.method, request.url.encodedPath), HttpStatusCode.OK, Json200)
        }

        return Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
    }

    private fun inboxAnswer(conversations: String, extra: suspend (String) -> String? = { null }): suspend (HttpMethod, String) -> String = { _, path ->
        extra(path) ?: when {
            path.endsWith("/run") -> commandConversation(commandItemJson(runJson("running")))
            path.endsWith("/inbox/feed") -> """{"posts":[]}"""
            path.endsWith("/privacy") -> """{"voice_enabled":false}"""
            path.endsWith("/conversations") -> "[$conversations]"
            path.endsWith("/start-proposals") || path.endsWith("/message-proposals") || path.endsWith("/assistants") || path.endsWith("/nodes") || path.endsWith("/groups") || path.endsWith("/workflows") || path.endsWith("/queue") || path.endsWith("/session-updates") || path.endsWith("/events") -> "[]"
            path.endsWith("/api-access-requests") || path.endsWith("/ssh-access-requests") || path.endsWith("/artifact-access-requests") || path.endsWith("/instruction-proposals") -> "[]"
            else -> "{}"
        }
    }

    private fun showInbox(store: Store) {
        runBlocking { store.refresh() }
        rule.setContent { MyceliumTheme(true) { Shell(store, AppsPlatform(), Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Inbox) } }
    }

    private fun receive(store: Store, conversation: String) {
        store.receive(StreamMessage.ConversationChanged(MyceliumJson.decodeFromString(Conversation.serializer(), conversation)))
        rule.waitForIdle()
    }

    private fun showThread(store: Store, events: List<Event>) {
        val items = buildThread(events)

        rule.setContent {
            MyceliumTheme(true) {
                val state by store.state.collectAsState()

                CompositionLocalProvider(LocalSshAccessRequests provides sshAccessRequests(store, state), LocalApiAccessRequests provides apiAccessRequests(store, state), LocalStartProposals provides startProposals(store, state)) {
                    Box(Modifier.width(640.dp).background(MyTheme.colors.bgContent).padding(16.dp)) { ThreadView(items, onAnswer = { _, _ -> }, onStopWorkflow = {}, runsOnModel = false) }
                }
            }
        }
    }

    @Test
    fun runningACommandKeepsItsButtonsInPlaceAndTheOutputBoxAtOneHeight() {
        val store = store(inboxAnswer(commandConversation(commandItemJson())))
        showInbox(store)
        waitForText(ItemText)

        val run = rule.onNodeWithContentDescription("Run $ItemCommand on atlas").place()
        val done = rule.onNodeWithContentDescription("Mark as done: $ItemText").place()

        receive(store, commandConversation(commandItemJson(runJson("running", output = "Deleting"))))
        val box = rule.onNodeWithContentDescription("Output of $ItemCommand").place()
        assertSamePlace(run, rule.onNodeWithContentDescription("Stop $ItemCommand").place(), "Stop, where Run was")
        assertSamePlace(done, rule.onNodeWithContentDescription("Mark as done: $ItemText").place(), "Mark as done")

        receive(store, commandConversation(commandItemJson(runJson("running", output = (1..60).joinToString("\n") { "line $it" }))))
        assertSamePlace(run, rule.onNodeWithContentDescription("Stop $ItemCommand").place(), "Stop as the output grows")
        assertSamePlace(box, rule.onNodeWithContentDescription("Output of $ItemCommand").place(), "the output box as the output grows")

        receive(store, commandConversation(commandItemJson(runJson("failed", exitCode = 1, output = "fatal"))))
        assertSamePlace(run, rule.onNodeWithContentDescription("Retry $ItemCommand on atlas").place(), "Retry, where Run was")
        assertSamePlace(done, rule.onNodeWithContentDescription("Mark as done: $ItemText").place(), "Mark as done after the failure")
    }

    @Test
    fun approvingSshAccessPutsRevokeAwayFromWhereApproveWas() {
        val store = store { _, path ->
            when {
                path.endsWith("/approve") -> sshJson("approved")
                path.endsWith("/ssh-access-requests") -> "[${sshJson("requested")}]"
                else -> "{}"
            }
        }
        showThread(store, toolCall("t1", 1, "mcp__mycelium__request_ssh_access", """{"node":"build box","minutes":15,"reason":"Find out why the disk is full"}""", "Waiting for the person to approve SSH access to build box (request $SshId)."))
        waitForText("Approve")

        val approve = rule.onNodeWithText("Approve").place()
        rule.onNodeWithText("Approve").performClick()
        waitForText("Revoke")

        assertFalse(overlaps(approve, rule.onNodeWithText("Revoke").place()), "a second click on Approve lands on Revoke")
    }

    @Test
    fun resumingAtTheResetKeepsRetryNowInPlaceAndPutsCancelWhereResumeWas() {
        var resumeAt by mutableStateOf<String?>(null)

        rule.setContent {
            MyceliumTheme(true) {
                Box(Modifier.width(640.dp)) {
                    UsageLimitCard(UsageLimitNote("five_hour", "2099-01-01T15:30:00Z"), "claude", LimitActions(resumeAt, onResume = { resumeAt = "2099-01-01T15:31:00Z" }, onRetryNow = {}, onCancelResume = { resumeAt = null }))
                }
            }
        }

        val retry = rule.onNodeWithContentDescription("Retry this conversation now").place()
        val resume = rule.onNodeWithContentDescription("Resume this conversation at", substring = true).place()
        val card = rule.onNodeWithContentDescription("Paused at a usage limit").place()

        rule.onNodeWithContentDescription("Resume this conversation at", substring = true).performClick()
        rule.waitForIdle()

        assertSamePlace(retry, rule.onNodeWithContentDescription("Retry this conversation now").place(), "Retry now")
        assertSamePlace(resume, rule.onNodeWithContentDescription("Cancel the automatic resume").place(), "Cancel, where Resume was")
        assertSamePlace(card, rule.onNodeWithContentDescription("Paused at a usage limit").place(), "the limit card")
    }

    @Test
    fun aRefusedApprovalShowsItsErrorBelowTheButtonsSoApproveStaysPut() {
        val store = store { _, path -> if (path.endsWith("/api-access-requests")) "[${apiJson("requested", Narrow)}]" else "{}" }
        showThread(store, toolCall("t1", 1, "mcp__mycelium__request_api_access", """{"scopes":$Narrow,"hours":4,"reason":"Read the events to find the stuck turn"}""", "Waiting for the person to approve API access (request $ApiId)."))
        waitForText("Approve")

        rule.onNodeWithContentDescription("Allow read conversations").performClick()
        rule.onNodeWithContentDescription("Allow read nodes").performClick()
        val approve = rule.onNodeWithText("Approve").place()
        rule.onNodeWithText("Approve").performClick()
        waitForText("Choose at least one kind of access", substring = true)

        assertSamePlace(approve, rule.onNodeWithText("Approve").place(), "Approve")
    }

    @Test
    fun tickingFullApiAccessKeepsTheScopeRowsAndTheHintInPlace() {
        val store = store { _, path -> if (path.endsWith("/api-access-requests")) "[${apiJson("requested", WithFull)}]" else "{}" }
        showThread(store, toolCall("t1", 1, "mcp__mycelium__request_api_access", """{"scopes":$WithFull,"hours":4,"reason":"Read the events to find the stuck turn"}""", "Waiting for the person to approve API access (request $ApiId)."))
        waitForText("Approve")

        val scope = rule.onNodeWithText("Read nodes").place()
        val hint = rule.onNodeWithText("Or only").place()
        val approve = rule.onNodeWithText("Approve").place()

        rule.onNodeWithContentDescription("Allow full access").performClick()
        rule.waitForIdle()

        assertSamePlace(scope, rule.onNodeWithText("Read nodes").place(), "a scope row")
        assertSamePlace(hint, rule.onNodeWithText("Or only").place(), "the hint")
        assertSamePlace(approve, rule.onNodeWithText("Approve").place(), "Approve")
    }

    @Test
    fun choosingAnotherModelKeepsThePickerTheSameWidth() {
        val store = store { _, path -> if (path.endsWith("/start-proposals")) "[$StartJson]" else "{}" }
        showThread(store, toolCall("t1", 1, "mcp__mycelium__start_subagent", """{"step":{"title":"Review the schema","prompt":"Read the schema","node":"laptop","agent":"claude","cwd":"/tmp"}}""", "Waiting for the person to approve starting Review the schema (proposal $StartId). Nothing has started."))
        waitForDescription("Model: Opus")

        val picker = rule.onNodeWithContentDescription("Model: Opus").place()
        rule.onNodeWithContentDescription("Model: Opus").performClick()
        rule.onNodeWithContentDescription("Claude Code: Sonnet 5.5 with a longer name").performClick()
        waitForDescription("Model: Sonnet 5.5 with a longer name")

        assertSamePlace(picker, rule.onNodeWithContentDescription("Model: Sonnet 5.5 with a longer name").place(), "the model picker")
    }

    @Test
    fun showingAllMemoriesKeepsTheToggleInPlace() {
        val memories = (1..5).joinToString("\n") { "1111111$it-1111-1111-1111-111111111111: Memory number $it." }
        showThread(store { _, _ -> "{}" }, toolCall("t1", 1, "mcp__mycelium__recall", """{"query":"build"}""", memories))
        waitForText("Show all 5")

        val toggle = rule.onNodeWithText("Show all 5").place()
        rule.onNodeWithText("Show all 5").performClick()
        waitForText("Memory number 5.")

        assertSamePlace(toggle, rule.onNodeWithText("Show fewer").place(), "the Show all toggle")
    }

    @Test
    fun aResolvedInboxItemKeepsItsHeightWhileItLingers() {
        val chore = """{"id":"i0","text":"Water the plants","created_at":"2026-10-22T10:03:00Z"}"""
        val store = store(inboxAnswer(commandConversation("$chore,${commandItemJson()}")))
        showInbox(store)
        waitForText("Water the plants")

        val run = rule.onNodeWithContentDescription("Run $ItemCommand on atlas").place()
        receive(store, commandConversation(commandItemJson()))
        waitForText("Marked as done. It leaves Needs you.")

        assertSamePlace(run, rule.onNodeWithContentDescription("Run $ItemCommand on atlas").place(), "the next card's Run")
    }

    @Test
    fun theStatsStripKeepsNeedsYouInPlaceWhenTheStatsLoad() {
        val loaded = CompletableDeferred<Unit>()
        var nodes = "[]"
        val store = store(inboxAnswer(commandConversation(commandItemJson())) { path ->
            when {
                path.endsWith("/nodes") -> nodes
                path.endsWith("/activity") -> {
                    loaded.await()
                    TodayActivity
                }
                else -> null
            }
        })
        showInbox(store)
        waitForText("All stats")

        val heading = rule.onNodeWithText("Needs you").place()
        nodes = UsageNodes
        loaded.complete(Unit)
        runBlocking { store.refresh() }
        waitForText("tokens today", substring = true)
        rule.waitForIdle()

        assertSamePlace(heading, rule.onNodeWithText("Needs you").place(), "the Needs you heading")
    }

    @Test
    fun contextArrivingForAnInboxItemKeepsItsCardInPlace() {
        val store = store(inboxAnswer(InputConversation) { path -> if (path.endsWith("/api-access-requests")) "[${apiJson("requested", Narrow)}]" else null })
        showInbox(store)
        waitForText("Approve")

        val approve = rule.onNodeWithText("Approve").place()
        store.receive(StreamMessage.EventAppended(Event("c1", 1, "acp_update", MyceliumJson.parseToJsonElement("""{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"I need to read the events."}}}"""))))
        waitForText("I need to read the events.")

        assertSamePlace(approve, rule.onNodeWithText("Approve").place(), "Approve")
    }

    @Test
    fun aWalkthroughCheckWithoutAnAnswerShowsItsErrorBelowCheck() {
        val store = store { method, path ->
            when {
                path.endsWith("/experiments") -> EnabledExperiments
                path.contains("/answers/") && method == HttpMethod.Put -> """{"step":2,"choice":0,"correct":false,"explanation":"No."}"""
                path.endsWith("/answers") || path.endsWith("/uncovered") || path.endsWith("/notes") -> "[]"
                path.endsWith("/walkthrough") -> WalkWithCheck
                path.endsWith("/goal") -> "null"
                path.endsWith("/nodes") -> "[]"
                path.endsWith("/conversations") -> "[$WalkChat]"
                path.endsWith("/conversations/c1") -> WalkChat
                path.endsWith("/events") || path.endsWith("/queue") -> "[]"
                else -> "{}"
            }
        }
        runBlocking { store.refresh() }
        rule.setContent { MyceliumTheme(true) { Shell(store, HandsOffPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Chat("c1")) } }
        waitForText("Walkthrough")
        rule.onNodeWithText("Walkthrough").performClick()
        rule.onNodeWithContentDescription("Step 3: Check your understanding", substring = true).performClick()
        waitForDescription("Check your answer to step 2")

        val check = rule.onNodeWithContentDescription("Check your answer to step 2").place()
        rule.onNodeWithContentDescription("Check your answer to step 2").performClick()
        waitForText("Choose an answer to check it.")

        assertSamePlace(check, rule.onNodeWithContentDescription("Check your answer to step 2").place(), "Check")
    }

    @Test
    fun decliningAnInstructionEditKeepsDeclineInItsSlotAndPutsTheNoteBelow() {
        val store = store { _, path ->
            when {
                path.endsWith("/experiments") -> EnabledExperiments
                path.endsWith("/instruction-proposals") -> "[${instructionJson("p1", "proposed")}]"
                else -> "{}"
            }
        }
        runBlocking { store.refreshExperiments() }
        rule.setContent { MyceliumTheme(true) { InstructionProposals(store) } }
        val decline = "Decline the proposed edit to the Global instructions"
        waitForDescription(decline)

        val before = rule.onNodeWithContentDescription(decline).place()
        rule.onNodeWithContentDescription(decline).performClick()
        waitForDescription("Note to the agent (optional)")

        val after = rule.onNodeWithContentDescription(decline).place()
        assertEquals(before.left.value, after.left.value, 0.5f, "the confirming Decline moved sideways")
        assertEquals(before.top.value, after.top.value, 0.5f, "the confirming Decline moved up or down")
        assertTrue(rule.onNodeWithContentDescription("Note to the agent (optional)").place().top >= after.bottom, "the note sits below the buttons")
    }

    @Test
    fun showingDecidedProposalsKeepsTheToggleTheSameWidth() {
        val store = store { _, path ->
            when {
                path.endsWith("/experiments") -> EnabledExperiments
                path.endsWith("/instruction-proposals") -> "[${instructionJson("p1", "proposed")},${instructionJson("p2", "approved")}]"
                else -> "{}"
            }
        }
        runBlocking { store.refreshExperiments() }
        rule.setContent { MyceliumTheme(true) { InstructionProposals(store) } }
        waitForText("Show decided (1)")

        val toggle = rule.onNodeWithText("Show decided (1)").place()
        rule.onNodeWithText("Show decided (1)").performClick()
        waitForText("Hide decided")

        assertSamePlace(toggle, rule.onNodeWithText("Hide decided").place(), "the decided toggle")
    }

    @Test
    fun theDeployCardKeepsOpenAppInPlaceWhenTheBuildLogArrivesAndStepsGrow() {
        var polls = 0
        val steps = listOf(DeploymentStep("Created in Mycelium apps on atlas-box", "done", 2), DeploymentStep("Cloned main at 4f2c1a9", "done", 3), DeploymentStep("Building the image", "running", null))
        val events = listOf(
            Event("c1", 1, "acp_update", Json.parseToJsonElement("""{"update":{"sessionUpdate":"tool_call","toolCallId":"call_1","title":"mcp__coolify__deploy","kind":"other","status":"pending","rawInput":{"app":"harbour-status"}}}""")),
            Event("c1", 2, "acp_update", Json.parseToJsonElement("""{"update":{"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"completed","content":[{"type":"content","content":{"type":"text","text":"{\"app_name\":\"harbour-status\",\"deployment_uuid\":\"d1\",\"address\":\"https://harbour-status.apps.example.com\"}"}}]}}""")),
        )

        rule.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(
                    LocalAppDeployments provides { _ -> polls += 1; if (polls < 2) DeploymentProgress("d1", null, "harbour-status", "deploying", steps.take(1)) else DeploymentProgress("d1", "a1", "harbour-status", "deploying", steps) },
                    LocalAppOpener provides { _, _ -> },
                    LocalPlatform provides AppsPlatform(),
                ) {
                    Box(Modifier.width(640.dp).padding(16.dp)) { ThreadView(buildThread(events), onAnswer = { _, _ -> }, onStopWorkflow = {}, agent = "claude", runsOnModel = false) }
                }
            }
        }
        waitForText("Open app")

        val open = rule.onNodeWithText("Open app").place()
        waitForText("Build log")
        waitForText("Building the image")

        assertSamePlace(open, rule.onNodeWithText("Open app").place(), "Open app")
    }

    @Test
    fun theArtefactAccessControlsStayPutWhenTheLinksLoadAndTheChooserSpansTheDialog() {
        val loaded = CompletableDeferred<Unit>()
        val store = store { _, path ->
            when {
                path.endsWith("/links") -> {
                    loaded.await()
                    """[{"id":"l1","artifact_id":"a1","project_id":"p1","permission":"view"}]"""
                }
                else -> "[]"
            }
        }
        val artifact = Artifact("a1", "u", kind = "document", title = "Release plan", createdAt = "2026-10-22T10:00:00Z", updatedAt = "2026-10-22T10:00:00Z")

        rule.setContent {
            MyceliumTheme(true) {
                val state by store.state.collectAsState()

                ArtifactAccessDialog(artifact, store, state, onDismiss = {})
            }
        }
        waitForText("Choose project")

        val title = rule.onNodeWithText("Release plan: access").place()
        val chooser = rule.onNodeWithText("Choose project").place()
        val search = rule.onNode(hasSetTextAction()).place()
        assertEquals((search.right - search.left).value, (chooser.right - chooser.left).value, 0.5f, "the chooser is as wide as the search field")

        loaded.complete(Unit)
        waitForText("Remove")

        val after = rule.onNodeWithText("Choose project").place()
        val titleAfter = rule.onNodeWithText("Release plan: access").place()
        assertEquals((chooser.top - title.top).value, (after.top - titleAfter.top).value, 0.5f, "the chooser moved within the dialog")
    }

    @Test
    fun aWaitingSubagentKeepsItsReplyFieldInPlaceWhenTheQuestionLoads() {
        val loaded = CompletableDeferred<Unit>()
        val store = store { _, path ->
            when {
                path.endsWith("/conversations") -> "[$Parent,${subagentJson("input")}]"
                path.endsWith("/conversations/c2/events") -> {
                    loaded.await()
                    """[{"conversation_id":"c2","seq":1,"kind":"acp_update","payload":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Which branch should I build?"}}}}]"""
                }
                path.endsWith("/events") || path.endsWith("/queue") || path.endsWith("/nodes") || path.endsWith("/workflows") -> "[]"
                path.endsWith("/conversations/c2") -> subagentJson("input")
                else -> "{}"
            }
        }
        runBlocking { store.refresh() }

        rule.setContent {
            MyceliumTheme(true) {
                val state by store.state.collectAsState()

                Box(Modifier.width(640.dp).height(800.dp)) { SubagentCards(ThreadSubagents(store, state, "c1", {})) }
            }
        }
        waitForDescription("Send to Check the build")

        val send = rule.onNodeWithContentDescription("Send to Check the build").place()
        loaded.complete(Unit)
        waitForText("Which branch should I build?")

        assertSamePlace(send, rule.onNodeWithContentDescription("Send to Check the build").place(), "the reply field's Send")
    }

    @Test
    fun aSubagentStartingToWaitDoesNotOpenTheSubagentList() {
        val store = store { _, path ->
            when {
                path.endsWith("/conversations") -> "[$Parent,${subagentJson("working")}]"
                path.endsWith("/events") || path.endsWith("/queue") || path.endsWith("/nodes") || path.endsWith("/workflows") -> "[]"
                else -> "{}"
            }
        }
        runBlocking { store.refresh() }

        rule.setContent {
            MyceliumTheme(true) {
                val state by store.state.collectAsState()

                Box(Modifier.width(640.dp).height(800.dp)) { SubagentCards(ThreadSubagents(store, state, "c1", {})) }
            }
        }
        waitForText("1 subagent")
        assertEquals(0, rule.onAllNodesWithText("Check the build").fetchSemanticsNodes().size)

        receive(store, subagentJson("input"))
        waitForDescription("Check the build, waiting for your answer")

        assertEquals(1, rule.onAllNodesWithText("Check the build").fetchSemanticsNodes().size, "the list opened when the subagent started waiting")
    }

    @Test
    fun aLongWorkflowTitleLeavesStopInPlace() {
        var shown by mutableStateOf(workflow("Release check"))

        rule.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalConversationWorkflows provides ConversationWorkflows(listOf(shown), {}, { _, _ -> })) {
                    Box(Modifier.width(480.dp).height(600.dp)) { ThreadView(emptyList(), onAnswer = { _, _ -> }, onStopWorkflow = {}, runsOnModel = false) }
                }
            }
        }
        waitForText("Stop")

        val stop = rule.onNodeWithText("Stop").place()
        shown = workflow("Release check for every package in the monorepo, including the ones nobody owns")
        rule.waitForIdle()

        assertSamePlace(stop, rule.onNodeWithText("Stop").place(), "Stop")
    }

    @Test
    fun theGateDialogsConfirmButtonIsOneWidthForApproveAndSendBack() {
        var choice by mutableStateOf(GateChoice("signoff", sendBack = false))

        rule.setContent { MyceliumTheme(true) { GateDecisionDialog(workflow("Release check"), choice, onDismiss = {}, onDecide = {}) } }
        waitForDescription("Approve and continue")

        val approve = rule.onNodeWithContentDescription("Approve and continue").place()
        choice = GateChoice("signoff", sendBack = true)
        waitForDescription("Send back and end the workflow")

        val sendBack = rule.onNodeWithContentDescription("Send back and end the workflow").place()
        assertEquals((approve.right - approve.left).value, (sendBack.right - sendBack.left).value, 0.5f, "the confirm button changed width")
        assertEquals(approve.right.value, sendBack.right.value, 0.5f, "the confirm button moved")
    }
}
