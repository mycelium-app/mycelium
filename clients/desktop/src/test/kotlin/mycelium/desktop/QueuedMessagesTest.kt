package mycelium.desktop

import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import mycelium.api.Attachment
import mycelium.api.Conversation
import mycelium.api.ConversationStatus
import mycelium.api.MyceliumApi
import mycelium.api.QueuedPrompt
import mycelium.api.StreamMessage
import mycelium.state.Outgoing
import mycelium.state.SessionOptions
import mycelium.state.Store
import mycelium.ui.Composer
import mycelium.ui.LocalAttachmentBytes
import mycelium.ui.LocalPlatform
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.QueueEdit
import mycelium.ui.QueuedMessages
import org.junit.Rule
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class QueuedMessagesTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val platform = AppsPlatform()

    private val conversation = Conversation("c1", "u", "n", "claude", "/work", "t", ConversationStatus.Working, createdAt = "2026-10-22T10:00:00Z", updatedAt = "2026-10-22T10:00:00Z")
    private val queue = listOf(
        QueuedPrompt("q1", "c1", 1, "Open a merge request", "2026-10-22T10:00:00Z"),
        QueuedPrompt("q2", "c1", 2, "Check the Android strings", "2026-10-22T10:00:00Z"),
    )

    private fun queued(count: Int) = (1..count).map { QueuedPrompt("q$it", "c1", it, "Queued message number $it", "2026-10-22T10:00:00Z") }

    private fun showing(content: @Composable () -> Unit) {
        rule.setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalPlatform provides platform, LocalTouch provides false, LocalAttachmentBytes provides { testPng(96, 64) }) {
                    content()
                }
            }
        }
    }

    private fun show(
        queued: List<QueuedPrompt> = queue,
        sendNow: (String) -> Unit = {},
        edit: (QueuedPrompt) -> Unit = {},
        move: (String, Int) -> Unit = { _, _ -> },
        remove: (String) -> Unit = {},
        parked: List<Outgoing> = emptyList(),
    ) {
        showing { QueuedMessages(queued, emptyMap(), sendNow, edit, move, remove, parked) }
    }

    private fun showComposer(queueEdit: QueueEdit, initialText: String) {
        showing {
            Composer(
                conversation = conversation, working = true, queue = queue, onSend = {}, onStop = {}, onEditQueued = {},
                options = SessionOptions(emptyList(), null, emptyList(), null, emptyList()), commands = emptyList(),
                onSetMode = {}, onSetModel = {}, onSetSetting = { _, _ -> }, onSearchFiles = { emptyList() },
                queueEdit = queueEdit, initialText = TextFieldValue(initialText, TextRange(initialText.length)),
            )
        }
    }

    private fun openActions(number: Int) {
        rule.onNodeWithContentDescription("Actions for queued message $number").performClick()
    }

    @Test
    fun aMessageSentWhileATurnRunsWaitsAfterTheQueueAsSending() {
        show(parked = listOf(Outgoing("c-3", "this ui makes no sense")))

        rule.onNodeWithText("this ui makes no sense").assertExists()
        rule.onNodeWithText("Sending").assertExists()
    }

    @Test
    fun onlyTheNextThreeShowFollowedByHowManyMoreAreQueued() {
        show(queued = queued(5))

        rule.onNodeWithText("Queued message number 3").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Queued message number 4").fetchSemanticsNodes().size)
        rule.onNodeWithText("2 more queued").performClick()
        rule.onNodeWithText("Queued message number 5").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("2 more queued").fetchSemanticsNodes().size)
    }

    @Test
    fun threeQueuedMessagesShowWithoutAMoreRow() {
        show(queued = queued(3))

        rule.onNodeWithText("Queued message number 3").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("more queued", substring = true).fetchSemanticsNodes().size)
    }

    @Test
    fun queuedPreviewsRenderInlineMarkdownAndEditingKeepsTheOriginalText() {
        val text = "**Read** [the docs](https://example.com/docs) and `check` the plan"
        val edited = mutableListOf<String>()
        show(queued = listOf(queue.first().copy(text = text)), edit = { edited += it.text })

        rule.onNodeWithText("Read the docs and check the plan").assertIsDisplayed()
        rule.onNodeWithText(text).assertDoesNotExist()
        openActions(1)
        rule.onNodeWithText("Edit").performClick()
        assertEquals(listOf(text), edited)
    }

    @Test
    fun formattedQueuedPreviewsStillEllipsiseAfterTwoLines() {
        val text = "**Review** " + "the release notes ".repeat(100)
        show(queued = listOf(queue.first().copy(text = text)))
        val results = mutableListOf<androidx.compose.ui.text.TextLayoutResult>()
        val node = rule.onNodeWithText("Review " + "the release notes ".repeat(100).trimEnd()).fetchSemanticsNode()
        node.config[androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult].action?.invoke(results)

        assertEquals(2, results.single().lineCount)
        assertTrue(results.single().multiParagraph.didExceedMaxLines)
        assertEquals(androidx.compose.ui.text.style.TextOverflow.Ellipsis, results.single().layoutInput.overflow)
    }

    @Test
    fun sendNowSendsOnlyThatMessageAndTheMenuOffersEditAndRemove() {
        val sent = mutableListOf<String>()
        val removed = mutableListOf<String>()
        val edited = mutableListOf<String>()
        show(sendNow = { sent += it }, edit = { edited += it.id }, remove = { removed += it })

        rule.onNodeWithContentDescription("Send queued message 2 now").performClick()
        openActions(1)
        rule.onNodeWithText("Edit").performClick()
        openActions(1)
        rule.onNodeWithText("Remove").performClick()

        assertEquals(listOf("q2"), sent)
        assertEquals(listOf("q1"), edited)
        assertEquals(listOf("q1"), removed)
    }

    @Test
    fun moveToFrontPutsALaterMessageFirst() {
        val moved = mutableListOf<Pair<String, Int>>()
        show(queued = queued(3), move = { id, to -> moved += id to to })

        openActions(3)
        rule.onNodeWithText("Move to front").performClick()

        assertEquals(listOf("q3" to 0), moved)
    }

    @Test
    fun moveDownAsksForTheMessageToSitOnePlaceLowerAndTheFirstRowCannotMoveUp() {
        val moves = mutableListOf<Pair<String, Int>>()
        show(move = { id, index -> moves += id to index })

        openActions(1)
        assertEquals(0, rule.onAllNodesWithText("Move up").fetchSemanticsNodes().size)
        rule.onNodeWithText("Move down").performClick()
        openActions(2)
        rule.onNodeWithText("Move up").performClick()

        assertEquals(listOf("q1" to 1, "q2" to 0), moves)
    }

    @Test
    fun aQueuedMessageWithAnImageShowsItsThumbnailWholeAtFortyEightDp() {
        val shot = Attachment("a".repeat(64), "shot.png", "image/png", 10)
        show(queued = listOf(QueuedPrompt("q1", "c1", 1, "The header overlaps the clock", "2026-10-22T10:00:00Z", listOf(shot))))

        rule.waitUntil(5_000) { rule.onAllNodesWithTag("queued-thumbnail").fetchSemanticsNodes().isNotEmpty() }
        val thumbnail = rule.onNodeWithTag("queued-thumbnail").getBoundsInRoot()

        rule.onNodeWithContentDescription("shot.png").assertIsDisplayed()
        assertEquals(48f, thumbnail.height.value, 0.5f)
        assertTrue(abs(thumbnail.width.value - 48f * 96f / 64f) <= 1f)
    }

    @Test
    fun aMessageBeingEditedHasNoRowMenuOrSendNow() {
        show(queued = listOf(queue[0], queue[1].copy(editing = true)))

        assertEquals(0, rule.onAllNodesWithContentDescription("Send queued message 2 now").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithContentDescription("Actions for queued message 2").fetchSemanticsNodes().size)
        assertEquals(1, rule.onAllNodesWithContentDescription("Actions for queued message 1").fetchSemanticsNodes().size)
    }

    @Test
    fun everyQueuedMessageHasItsActionsInTheSamePlaceAndEditingOneDoesNotMoveItsText() {
        var shown by mutableStateOf(queue)
        showing { QueuedMessages(shown, emptyMap(), {}, {}, { _, _ -> }, {}) }
        val first = rule.onNodeWithContentDescription("Send queued message 1 now").getUnclippedBoundsInRoot()
        val second = rule.onNodeWithContentDescription("Send queued message 2 now").getUnclippedBoundsInRoot()
        val text = rule.onNodeWithText("Check the Android strings").getUnclippedBoundsInRoot()

        assertEquals(first.left, second.left)
        assertEquals(first.right, second.right)

        shown = listOf(queue[0], queue[1].copy(editing = true))
        rule.waitForIdle()

        assertEquals(text, rule.onNodeWithText("Check the Android strings").getUnclippedBoundsInRoot())
    }

    @Test
    fun sendNowLeavesTheQueueAtOnceAndARefusalPutsTheMessageBackWithTheReasonAndTryAgain() {
        var refuse = true
        val sent = java.util.concurrent.CopyOnWriteArrayList<String>()
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            val json = headersOf(HttpHeaders.ContentType, "application/json")

            if (path.endsWith("/send-now")) {
                sent += path

                if (refuse) {
                    return@MockEngine respond("""{"error":"usage_limit","message":"Every account is at its usage limit."}""", HttpStatusCode.Conflict, json)
                }
            }

            respond("{}", HttpStatusCode.OK, json)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        store.receive(StreamMessage.QueueChanged("c1", queued(3)))

        showing {
            val state by store.state.collectAsState()

            QueuedMessages(state.queues["c1"].orEmpty(), state.queueFailures, { store.sendQueuedNow("c1", it) }, {}, { _, _ -> }, {})
        }

        rule.onNodeWithContentDescription("Send queued message 2 now").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Try again").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithText("Not sent. Every account is at its usage limit.").assertIsDisplayed()
        assertEquals(listOf("q1", "q2", "q3"), store.state.value.queues["c1"].orEmpty().map { it.id })

        refuse = false
        rule.onNodeWithText("Try again").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Queued message number 2").fetchSemanticsNodes().isEmpty() }

        assertEquals(listOf("q1", "q3"), store.state.value.queues["c1"].orEmpty().map { it.id })
        assertEquals(0, rule.onAllNodesWithText("Try again").fetchSemanticsNodes().size)
        rule.waitUntil(5_000) { sent.size == 2 }
    }

    @Test
    fun anEditStripNamesTheMessageHidesSendAndSavesTheFieldText() {
        val saved = mutableListOf<String>()
        showComposer(QueueEdit(2, { saved += it }, {}), "Check the strings again")

        rule.onNodeWithText("Editing queued message 2").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithContentDescription("Queue message").fetchSemanticsNodes().size)
        rule.onNodeWithContentDescription("Stop the agent").assertIsDisplayed()

        rule.onNodeWithText("Save").performClick()

        assertEquals(listOf("Check the strings again"), saved)
    }

    @Test
    fun escapeInTheFieldCancelsTheEdit() {
        var cancelled = 0
        showComposer(QueueEdit(1, {}, { cancelled++ }), "half edited")

        rule.onNodeWithContentDescription("Message").performClick()
        rule.onNodeWithContentDescription("Message").performKeyInput { pressKey(Key.Escape) }

        assertEquals(1, cancelled)
    }
}
