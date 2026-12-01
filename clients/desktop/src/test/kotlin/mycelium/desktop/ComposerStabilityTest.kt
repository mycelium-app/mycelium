package mycelium.desktop

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.runBlocking
import mycelium.Dictation
import mycelium.DictationProblem
import mycelium.api.Conversation
import mycelium.api.ConversationStatus
import mycelium.api.Goal
import mycelium.api.GoalState
import mycelium.api.GoalWait
import mycelium.api.MyceliumApi
import mycelium.api.NodeSummary
import mycelium.api.Project
import mycelium.api.QueuedPrompt
import mycelium.state.Choice
import mycelium.state.ModelOption
import mycelium.state.PlanEntry
import mycelium.state.PlanStatus
import mycelium.state.SessionOptions
import mycelium.state.Store
import mycelium.state.VoicePhase
import mycelium.state.VoiceState
import mycelium.state.VoiceTurn
import mycelium.ui.AssistantScreen
import mycelium.ui.AttachmentControls
import mycelium.ui.BarSubject
import mycelium.ui.Composer
import mycelium.ui.ComposerCard
import mycelium.ui.ConversationUsageBar
import mycelium.ui.GoalBar
import mycelium.ui.GoalControls
import mycelium.ui.Label
import mycelium.ui.LocalTouch
import mycelium.ui.ModelPicker
import mycelium.ui.ModelPickerControls
import mycelium.ui.MyceliumTheme
import mycelium.ui.OptionMenu
import mycelium.ui.Place
import mycelium.ui.PlacePicker
import mycelium.ui.ProjectMenu
import mycelium.ui.QueueEdit
import mycelium.ui.TodoList
import mycelium.ui.VoiceCard
import mycelium.ui.VoiceCardActions
import mycelium.ui.VoiceModeControls
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val Now = "2026-10-22T10:00:00Z"

private const val Willow = """{"id":"n1","name":"willow","hostname":"willow","os":"linux","arch":"x86_64","version":"v0.11.0","address":"10.0.0.5","online":true,"draining":false,"sessions":[],"agents":[{"agent":"claude","available":true}],"logins":[]}"""

private val Json = headersOf(HttpHeaders.ContentType, "application/json")

private object QuietDictation : Dictation {
    override fun start(onHeard: (String) -> Unit, onStopped: (DictationProblem?) -> Unit, onHearing: (String) -> Unit) = Unit

    override fun stop() = Unit
}

private fun described(prefix: String) = SemanticsMatcher("has a description starting with $prefix") { node ->
    node.config.getOrNull(SemanticsProperties.ContentDescription)?.any { it.startsWith(prefix) } == true
}

private fun SemanticsNodeInteraction.box(): DpRect = getUnclippedBoundsInRoot().let { DpRect(it.left, it.top, it.right, it.bottom) }

private class BarState {
    var working by mutableStateOf(false)
    var stopping by mutableStateOf(false)
    var mode by mutableStateOf("default")
    var voice by mutableStateOf<VoicePhase?>(null)
    var editing by mutableStateOf<QueueEdit?>(null)
    var queue by mutableStateOf(emptyList<QueuedPrompt>())
    var model by mutableStateOf("Opus")
}

class ComposerStabilityTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val conversation = Conversation("c1", "u", "n1", "claude", "/work", "t", ConversationStatus.Done, createdAt = Now, updatedAt = Now)

    private fun showComposer(touch: Boolean = false): BarState {
        val bar = BarState()
        val modes = listOf(Choice("default", "Manual"), Choice("bypassPermissions", "Bypass permissions"))

        rule.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalTouch provides touch) {
                    Box(Modifier.size(1000.dp, 700.dp), contentAlignment = Alignment.BottomCenter) {
                        Composer(
                            conversation = conversation, working = bar.working, stopping = bar.stopping, queue = bar.queue, onSend = {}, onStop = {},
                            onSendQueuedNow = {}, onEditQueued = {}, onRemoveQueued = {},
                            options = SessionOptions(modes, bar.mode, emptyList(), null, emptyList()),
                            commands = emptyList(), onSetMode = {}, onSetModel = {}, onSetSetting = { _, _ -> }, onSearchFiles = { emptyList() },
                            accountPicker = ModelPickerControls(bar.model, emptyList(), emptyList(), emptyList(), onPickModel = {}, onFavourite = { _, _ -> }),
                            goal = GoalControls(null, { _, _ -> }, {}, {}, {}, {}),
                            dictation = QuietDictation,
                            voiceMode = VoiceModeControls(bar.voice, "", null, {}, {}),
                            queueEdit = bar.editing,
                        )
                    }
                }
            }
        }

        return bar
    }

    @Test
    fun theBarControlsStayPutWhenATurnStartsAndStopAppears() {
        val bar = showComposer()
        val model = rule.onNode(described("Model: ")).box()
        val send = rule.onNodeWithContentDescription("Send").box()

        bar.working = true
        rule.waitForIdle()

        assertEquals(model, rule.onNode(described("Model: ")).box())
        assertEquals(send, rule.onNodeWithContentDescription("Queue message").box())
    }

    @Test
    fun stoppingShowsInTheStopSlotWithoutMovingThePickers() {
        val bar = showComposer()
        bar.working = true
        rule.waitForIdle()
        val model = rule.onNode(described("Model: ")).box()
        val stop = rule.onNodeWithContentDescription("Stop the agent").box()

        bar.stopping = true
        rule.waitForIdle()

        assertEquals(model, rule.onNode(described("Model: ")).box())
        assertEquals(stop, rule.onNodeWithContentDescription("Stopping").box())
    }

    @Test
    fun choosingAModeWithALongerNameKeepsTheModelPickerInPlace() {
        val bar = showComposer()
        val model = rule.onNode(described("Model: ")).box()
        val mode = rule.onNode(described("Mode: ")).box()

        bar.mode = "bypassPermissions"
        rule.waitForIdle()

        assertEquals(model, rule.onNode(described("Model: ")).box())
        assertEquals(mode, rule.onNode(described("Mode: ")).box())
    }

    @Test
    fun voiceModePhasesNeverMoveTheGoalButtonOrDropDictate() {
        val bar = showComposer()
        val dictate = rule.onNodeWithContentDescription("Dictate").box()
        val goal = rule.onNode(described("Set a goal")).box()

        for (phase in listOf(VoicePhase.Idle, VoicePhase.Listening, VoicePhase.Thinking, VoicePhase.Speaking)) {
            bar.voice = phase
            rule.waitForIdle()

            assertEquals(goal, rule.onNode(described("Set a goal")).box(), "$phase")
            assertEquals(dictate, rule.onNodeWithContentDescription("Dictate").box(), "$phase")
        }

        val disabled = rule.onNodeWithContentDescription("Dictate").fetchSemanticsNode().config.getOrNull(SemanticsProperties.Disabled)
        assertTrue(disabled != null, "Dictate is unavailable in voice mode")
    }

    @Test
    fun editingAQueuedMessageKeepsStopAndThePickersInPlace() {
        val bar = showComposer()
        bar.working = true
        rule.waitForIdle()
        val model = rule.onNode(described("Model: ")).box()
        val stop = rule.onNodeWithContentDescription("Stop the agent").box()

        bar.editing = QueueEdit(1, {}, {})
        rule.waitForIdle()

        assertEquals(model, rule.onNode(described("Model: ")).box())
        assertEquals(stop, rule.onNodeWithContentDescription("Stop the agent").box())
    }

    @Test
    fun theTouchOptionsButtonKeepsItsWidthWhateverTheModelIsCalled() {
        val bar = showComposer(touch = true)
        val options = rule.onNode(described("Conversation options")).box()

        bar.model = "Claude Opus 5.5 on a very long account name"
        rule.waitForIdle()

        assertEquals(options, rule.onNode(described("Conversation options")).box())
    }

    @Test
    fun theUsageControlKeepsItsPlaceWhileItLoadsAndAsItsLabelGrows() {
        val replies = Channel<String>(Channel.UNLIMITED)
        val engine = MockEngine { respond(replies.receive(), HttpStatusCode.OK, Json) }
        val api = MyceliumApi("https://mycelium.test", "token", engine)
        var refresh by mutableStateOf(0)

        rule.setContent {
            MyceliumTheme(true) {
                Row {
                    ConversationUsageBar(api, "c1", refresh)
                    Box(Modifier.size(1.dp).testTag("after"))
                }
            }
        }
        val loading = rule.onNodeWithTag("after").box()

        replies.trySend("""{"context_used":9,"context_size":100,"input_tokens":0,"output_tokens":0,"cache_read_tokens":0,"cache_write_tokens":0}""")
        rule.waitUntil(5_000) { rule.onAllNodes(described("Conversation usage: 9%")).fetchSemanticsNodes().isNotEmpty() }
        assertEquals(loading, rule.onNodeWithTag("after").box())

        replies.trySend("""{"context_used":100,"context_size":100,"input_tokens":0,"output_tokens":0,"cache_read_tokens":0,"cache_write_tokens":0}""")
        refresh = 1
        rule.waitUntil(5_000) { rule.onAllNodes(described("Conversation usage: 100%")).fetchSemanticsNodes().isNotEmpty() }
        assertEquals(loading, rule.onNodeWithTag("after").box())
    }

    @Test
    fun theModelPickerKeepsItsWidthWhenAModelIsChosen() {
        var label by mutableStateOf("Choose a model")

        rule.setContent {
            MyceliumTheme(true) {
                Row {
                    ModelPicker(ModelPickerControls(label, emptyList(), emptyList(), emptyList(), onPickModel = {}, onFavourite = { _, _ -> }))
                    Box(Modifier.size(1.dp).testTag("after"))
                }
            }
        }
        val after = rule.onNodeWithTag("after").box()

        label = "Opus"
        rule.waitForIdle()

        assertEquals(after, rule.onNodeWithTag("after").box())
    }

    @Test
    fun searchingAnOptionMenuThatOpensAboveKeepsTheSearchFieldUnderTheCursor() {
        val choices = (1..20).map { Choice("c$it", "Choice $it") }

        rule.setContent {
            MyceliumTheme(true) {
                Box(Modifier.size(600.dp, 900.dp), contentAlignment = Alignment.BottomStart) {
                    OptionMenu("Effort", choices, "c1", {})
                }
            }
        }
        rule.onNode(described("Effort: ")).performClick()
        val search = rule.onNodeWithContentDescription("Search effort").box()

        rule.onNodeWithContentDescription("Search effort").performTextReplacement("Choice 2")
        rule.waitForIdle()

        assertEquals(search, rule.onNodeWithContentDescription("Search effort").box())
    }

    @Test
    fun searchingTheModelMenuKeepsTheSearchFieldUnderTheCursor() {
        val options = (1..30).map { ModelOption("claude", null, "m$it", "Model $it") }

        rule.setContent {
            MyceliumTheme(true) {
                Box(Modifier.size(600.dp, 900.dp), contentAlignment = Alignment.BottomStart) {
                    ModelPicker(ModelPickerControls("Model 1", options, emptyList(), emptyList(), onPickModel = {}, onFavourite = { _, _ -> }))
                }
            }
        }
        rule.onNode(described("Model: ")).performClick()
        val search = rule.onNodeWithContentDescription("Search models").box()

        rule.onNodeWithContentDescription("Search models").performTextReplacement("Model 7")
        rule.waitForIdle()

        assertEquals(search, rule.onNodeWithContentDescription("Search models").box())
    }

    @Test
    fun searchingTheProjectMenuKeepsTheSearchFieldUnderTheCursor() {
        val projects = (0 until 40).map { Project("p$it", "n1", "Project $it", "/work/repository-$it", createdAt = Now) }

        rule.setContent {
            MyceliumTheme(true) {
                Box(Modifier.size(600.dp, 900.dp), contentAlignment = Alignment.BottomStart) {
                    Box {
                        Box(Modifier.size(40.dp))
                        ProjectMenu(projects, emptyMap<String, NodeSummary>(), null, "Start in", onDismiss = {}) {}
                    }
                }
            }
        }
        val search = rule.onNodeWithContentDescription("Search projects").box()

        rule.onNodeWithContentDescription("Search projects").performTextReplacement("Project 37")
        rule.waitForIdle()

        assertEquals(search, rule.onNodeWithContentDescription("Search projects").box())
    }

    @Test
    fun everyQueuedRowHasTheSameActionsWhereverItSitsAndWhileItIsEdited() {
        val bar = showComposer()
        bar.working = true
        bar.queue = listOf(QueuedPrompt("q1", "c1", 1, "Open a merge request", Now), QueuedPrompt("q2", "c1", 2, "Check the Android strings", Now))
        rule.waitForIdle()
        val first = rule.onNodeWithContentDescription("Send queued message 1 now").box()
        val second = rule.onNodeWithContentDescription("Send queued message 2 now").box()
        val text = rule.onNodeWithText("Check the Android strings").box()

        assertEquals(first.left, second.left)
        assertEquals(first.right, second.right)

        bar.queue = listOf(bar.queue[0], bar.queue[1].copy(editing = true))
        rule.waitForIdle()

        assertEquals(text, rule.onNodeWithText("Check the Android strings").box())
    }

    @Test
    fun openingTheToDoListKeepsTheCountWhereItWas() {
        val entries = listOf(PlanEntry("Read the brief", PlanStatus.Done), PlanEntry("Write the test", PlanStatus.Running), PlanEntry("Fix it", PlanStatus.Pending))

        rule.setContent { MyceliumTheme(true) { Box(Modifier.width(600.dp)) { TodoList(entries, "c1", onSave = { _, _ -> }) } } }
        val count = rule.onNodeWithText("2 of 3", useUnmergedTree = true).box()

        rule.onNode(described("To-do list")).performClick()
        rule.waitForIdle()

        assertEquals(count, rule.onNodeWithText("2 of 3", useUnmergedTree = true).box())
    }

    @Test
    fun theGoalActionKeepsItsPlaceAcrossStatesAndWhenNudgeNowComesAndGoes() {
        val waiting = Goal("c1", "Every test passes on main", state = GoalState.Active, waitReason = GoalWait.RepeatedOutcome)
        var goal by mutableStateOf(waiting)

        rule.setContent { MyceliumTheme(true) { Box(Modifier.width(800.dp)) { GoalBar(goal, GoalControls(goal, { _, _ -> }, {}, {}, {}, {})) } } }
        val pause = rule.onNodeWithText("Pause").box()

        goal = waiting.copy(waitReason = null)
        rule.waitForIdle()
        assertEquals(pause, rule.onNodeWithText("Pause").box())

        goal = waiting.copy(state = GoalState.Paused, waitReason = null)
        rule.waitForIdle()
        assertEquals(pause, rule.onNodeWithText("Resume").box())
    }

    @Test
    fun theVoiceCardKeepsItsMainActionInOnePlaceAsSpeechArrivesAndPhasesChange() {
        var state by mutableStateOf(VoiceState(open = true, phase = VoicePhase.Idle))
        val actions = VoiceCardActions({}, {}, {}, {}, {}, {}, {}, {}, {}, null, {})

        rule.setContent { MyceliumTheme(true) { Box(Modifier.size(420.dp, 900.dp)) { VoiceCard(state, actions) } } }
        val main = rule.onNodeWithText("Start listening").box()

        state = state.copy(phase = VoicePhase.Listening)
        rule.waitForIdle()
        assertEquals(main, rule.onNodeWithText("Send").box())

        state = state.copy(heard = "Book the train to Leeds for Thursday morning and tell me what it costs, then add it to the calendar")
        rule.waitForIdle()
        assertEquals(main, rule.onNodeWithText("Send").box())

        state = state.copy(phase = VoicePhase.Thinking, turn = VoiceTurn(said = state.heard))
        rule.waitForIdle()
        assertEquals(main, rule.onNodeWithText("Stop").box())

        state = state.copy(phase = VoicePhase.Speaking, turn = VoiceTurn(said = "Book the train", reply = "Booked. It costs forty pounds.", conversationId = "c-voice"))
        rule.waitForIdle()
        assertEquals(main, rule.onNodeWithText("Stop speaking").box())

        state = state.copy(phase = VoicePhase.Ended)
        rule.waitForIdle()
        assertEquals(main, rule.onNodeWithText("Talk again").box())
    }

    @Test
    fun aComposerCardKeepsItsSendButtonWhereItIsAsNoticesSetupErrorsAndTextArrive() {
        var notice by mutableStateOf(false)
        var setup by mutableStateOf(false)
        var error by mutableStateOf<String?>(null)
        var value by mutableStateOf(TextFieldValue(""))

        rule.setContent {
            MyceliumTheme(true) {
                Box(Modifier.size(700.dp, 1600.dp), contentAlignment = Alignment.TopCenter) {
                    ComposerCard(
                        value = value,
                        onValueChange = { value = it },
                        placeholder = "Ask anything",
                        onSubmit = {},
                        attachments = AttachmentControls(emptyList(), null, {}, {}),
                        subject = BarSubject.NewChat,
                        error = error,
                        notice = if (notice) ({ Label("No node is online.") }) else null,
                        setup = if (setup) ({ Label("Cloning harbour onto willow") }) else null,
                    )
                }
            }
        }
        val send = rule.onNodeWithContentDescription("Send").box()

        notice = true
        setup = true
        error = "Enter a message"
        rule.waitForIdle()
        assertEquals(send, rule.onNodeWithContentDescription("Send").box())

        value = TextFieldValue((1..40).joinToString("\n") { "Line $it" })
        rule.waitForIdle()
        val capped = rule.onNodeWithContentDescription("Send").box()

        value = TextFieldValue((1..80).joinToString("\n") { "Line $it" })
        rule.waitForIdle()
        assertEquals(capped, rule.onNodeWithContentDescription("Send").box())
    }

    private fun placeStore(projects: CompletableDeferred<String>): Store {
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            when {
                path.endsWith("/projects") -> respond(projects.await(), HttpStatusCode.OK, Json)
                path.endsWith("/nodes") -> respond("[$Willow]", HttpStatusCode.OK, Json)
                path.endsWith("/conversations") -> respond("[]", HttpStatusCode.OK, Json)
                else -> respond("{}", HttpStatusCode.OK, Json)
            }
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking { store.refresh() }

        return store
    }

    @Test
    fun thePlacePickerKeepsItsNodeChoiceInPlaceWhileProjectsLoad() {
        val projects = CompletableDeferred<String>()
        val store = placeStore(projects)
        val place = Place()

        rule.setContent {
            MyceliumTheme(true) {
                val state by store.state.collectAsState()

                Column { PlacePicker(store, state, place, withBranch = false) }
            }
        }
        rule.onNodeWithContentDescription("Project: Loading projects").assertExists()
        val node = rule.onNodeWithContentDescription("Node: willow").box()

        projects.complete("""[{"id":"p1","node_id":"n1","name":"harbour","path":"/work/app","created_at":"$Now"}]""")
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescriptionPrefix("Project: No project").isNotEmpty() }

        assertEquals(node, rule.onNodeWithContentDescription("Node: willow").box())
    }

    @Test
    fun aProjectWithNoOnlineCheckoutAsksForANodeWithoutPushingTheAgentChoiceDown() {
        val projects = CompletableDeferred("""[{"id":"p1","node_id":"n1","name":"harbour","path":"/work/app","created_at":"$Now"},{"id":"p9","node_id":"n9","name":"ledger","path":"/work/ledger","created_at":"$Now"}]""")
        val store = placeStore(projects)
        val place = Place()

        runBlocking { store.refreshProjects() }
        place.projectId = "p1"
        rule.setContent {
            MyceliumTheme(true) {
                val state by store.state.collectAsState()

                Column {
                    PlacePicker(store, state, place, withBranch = false)
                    Box(Modifier.size(1.dp).testTag("after"))
                }
            }
        }
        val after = rule.onNodeWithTag("after").box()

        place.projectId = "p9"
        rule.waitForIdle()
        rule.onNodeWithText("Choose a node to run on.").assertExists()

        assertEquals(after, rule.onNodeWithTag("after").box())
    }

    @Test
    fun theAssistantHeaderKeepsItsNodeMenuInPlaceWhenTheGroupLoadsAndANodeIsChosen() {
        val groups = CompletableDeferred<String>()
        val assistant = """{"id":"as2","name":"Release captain","description":"Tags releases.","group_id":"g2","preferences":{"models":[],"nodes":[]},"state":"idle","last_active_at":"$Now","session_count":0,"created_at":"$Now","secrets":[]}"""
        val engine = MockEngine { request ->
            val path = request.url.encodedPath

            when {
                path.endsWith("/groups") -> respond(groups.await(), HttpStatusCode.OK, Json)
                path.endsWith("/assistants") -> respond("[$assistant]", HttpStatusCode.OK, Json)
                path.endsWith("/nodes") -> respond("[$Willow]", HttpStatusCode.OK, Json)
                path.endsWith("/conversations") || path.endsWith("/actions") || path.endsWith("/model-providers") -> respond("[]", HttpStatusCode.OK, Json)
                else -> respond("{}", HttpStatusCode.OK, Json)
            }
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())

        runBlocking { store.refresh(); store.refreshAssistants() }
        rule.setContent {
            MyceliumTheme(true) {
                val state by store.state.collectAsState()

                Box(Modifier.size(900.dp, 700.dp)) { AssistantScreen(store, state, "as2", onOpenSettings = {}) }
            }
        }
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescriptionPrefix("Node: Any node").isNotEmpty() }
        val node = rule.onNodeWithContentDescription("Node: Any node").box()

        groups.complete("""[{"id":"g2","name":"Releases and the long tail of chores","folders":[],"created_at":"$Now"}]""")
        runBlocking { store.refreshGroups() }
        rule.waitUntil(5_000) { rule.onAllNodes(hasText("Releases and the long tail of chores")).fetchSemanticsNodes().isNotEmpty() }
        assertEquals(node, rule.onNodeWithContentDescription("Node: Any node").box())

        rule.onNodeWithContentDescription("Node: Any node").performClick()
        rule.onAllNodes(hasText("willow")).onLast().performClick()
        rule.waitForIdle()

        assertEquals(node, rule.onNodeWithContentDescription("Node: willow").box())
    }

    private fun androidx.compose.ui.test.junit4.ComposeContentTestRule.onAllNodesWithContentDescriptionPrefix(prefix: String) = onAllNodes(described(prefix)).fetchSemanticsNodes()
}
