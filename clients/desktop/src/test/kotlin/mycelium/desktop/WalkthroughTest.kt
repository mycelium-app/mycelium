package mycelium.desktop

import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.MouseButton
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.isHeading
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.geometry.Offset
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
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val Chat = """{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/backups","title":"Backups","status":"done","acp_session_id":"s","created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z"}"""

private const val Walkthrough = """{"id":"w1","conversation_id":"c1","created_at":"2026-10-23T10:00:00Z","steps":[
{"title":"Add the shared strings file","key":false,"section":"Strings","icon":"data","explanation":"A new file holds every screen's copy.","files":[{"path":"src/strings.ts","diff":"+export const strings = {}"}]},
{"title":"Restore reads its copy from strings","key":true,"section":"Strings","icon":"data","explanation":"The change itself.","files":[{"path":"src/Screen.tsx","diff":"-const title = \"Restore\"\n+const title = strings.title"}]},
{"title":"Tests","key":false,"section":"Checks","icon":"tests","explanation":"","files":[]},
{"title":"Loose end","key":false,"explanation":"","files":[]}]}"""

@OptIn(ExperimentalTestApi::class)
class WalkthroughTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private val requests = CopyOnWriteArrayList<Pair<String, String>>()
    private var uncovered = "[]"
    private var notes = "[]"

    private fun show(walkthrough: String) {
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            requests += "${request.method.value} $path" to String(request.body.toByteArray())
            val reply = when {
                path.endsWith("/experiments") -> EnabledExperiments
                path.contains("/reviewed/") -> walkthrough
                path.endsWith("/uncovered") -> uncovered
                path.endsWith("/notes") && request.method == HttpMethod.Get -> notes
                path.endsWith("/notes") -> String(request.body.toByteArray()).replaceFirst("{", "{\"id\":\"n1\",\"sent\":false,")
                path.endsWith("/walkthrough") -> walkthrough
                path.endsWith("/git/status") -> """{"branch":"main","ahead":0,"behind":0,"files":[{"path":"src/Screen.tsx","staged":false,"unstaged":true,"untracked":false,"additions":1,"deletions":1}]}"""
                path.endsWith("/git/changes-layout") -> """{"files":[{"path":"src/Screen.tsx","staged":false,"unstaged":true,"untracked":false,"added":1,"removed":1,"rows":3,"hunks":[0],"fingerprint":"f1"}]}"""
                path.endsWith("/git/changes-rows") -> """{"ranges":[{"path":"src/Screen.tsx","from":0,"fingerprint":"f1","rows":[{"k":"h","t":"@@ -1 +1 @@"},{"k":"d","o":1,"t":"const title = 1"},{"k":"a","n":1,"t":"const title = 2"}]}]}"""
                path.endsWith("/goal") -> "null"
                path.endsWith("/nodes") -> "[]"
                path.endsWith("/conversations") -> "[$Chat]"
                path.endsWith("/conversations/c1") -> Chat
                path.endsWith("/events") || path.endsWith("/queue") -> "[]"
                else -> "{}"
            }

            respond(reply, HttpStatusCode.OK, json)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }

        rule.setContent { MyceliumTheme(true) { Shell(store, HandsOffPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = Route.Chat("c1")) } }
    }

    private fun assertOnStep(number: Int) {
        val title = listOf("Add the shared strings file", "Restore reads its copy from strings", "Tests", "Loose end")[number - 1]
        rule.onNode(hasContentDescription("Step $number: $title", substring = true) and hasClickAction()).assertIsSelected()
    }

    private fun openWalkthrough() {
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Walkthrough").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Walkthrough").performClick()
    }

    @Test
    fun aConversationWithoutAWalkthroughHasNoTabs() {
        show("null")
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Set a goal").fetchSemanticsNodes().isNotEmpty() }

        assertEquals(0, rule.onAllNodesWithText("Walkthrough").fetchSemanticsNodes().size)
    }

    @Test
    fun onceAWalkthroughExistsTheHeaderOffersConversationAndWalkthroughTabs() {
        show(Walkthrough)
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Walkthrough").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithText("Conversation").assertIsDisplayed()
        rule.onNodeWithText("Walkthrough").assertIsDisplayed()
    }

    @Test
    fun theWalkthroughTabListsTheStepsInOrderGroupedUnderSectionHeadingsWithTheKeyStepMarkedInWords() {
        show(Walkthrough)
        openWalkthrough()

        rule.onNodeWithContentDescription("Step 1: Add the shared strings file", substring = true).assertIsDisplayed()
        rule.onNodeWithContentDescription("Step 2: Restore reads its copy from strings, key change", substring = true).assertIsDisplayed()
        rule.onNodeWithContentDescription("Step 3: Tests", substring = true).assertIsDisplayed()
    }

    @Test
    fun theFirstStepShowsItsExplanationAndItsDiff() {
        show(Walkthrough)
        openWalkthrough()

        rule.onNodeWithText("A new file holds every screen's copy.").assertIsDisplayed()
        rule.onNodeWithText("export const strings = {}").assertIsDisplayed()
        assertOnStep(1)
    }

    @Test
    fun nextMovesOnAndPreviousGoesBackAndTheKeyChangeSaysSo() {
        show(Walkthrough)
        openWalkthrough()

        rule.onNodeWithContentDescription("Next step").performClick()

        assertOnStep(2)
        rule.onNodeWithText("const title = strings.title").assertIsDisplayed()
        rule.onNodeWithText("const title = \"Restore\"").assertIsDisplayed()

        rule.onNodeWithContentDescription("Previous step").performClick()
        assertOnStep(1)
    }

    @Test
    fun choosingAStepFromTheListShowsItAndNextOnTheLastStepStaysThere() {
        show(Walkthrough)
        openWalkthrough()

        rule.onNodeWithContentDescription("Step 4: Loose end", substring = true).performClick()

        assertOnStep(4)
        rule.onNodeWithContentDescription("Next step").performClick()
        assertOnStep(4)
    }

    @Test
    fun theReviewedToggleInAStepRowSavesTheStepAndCountsItOnce() {
        show(Walkthrough)
        openWalkthrough()
        rule.onNodeWithText("0 of 4 reviewed").assertIsDisplayed()

        rule.onNode(isToggleable() and hasContentDescription("Reviewed: Tests")).assertIsOff().performClick()

        rule.onNode(isToggleable() and hasContentDescription("Reviewed: Tests")).assertIsOn()
        rule.onNodeWithText("1 of 4 reviewed").assertIsDisplayed()
        assertOnStep(1)
        rule.waitUntil(5_000) { requests.any { it.first == "PUT /api/v1/walkthroughs/w1/reviewed/2" } }
    }

    @Test
    fun aSectionWhoseStepsAreAllReviewedShowsAsReviewed() {
        show(Walkthrough.replace("\"created_at\":", "\"reviewed\":[0],\"created_at\":"))
        openWalkthrough()
        assertEquals(0, rule.onAllNodesWithContentDescription("Strings, reviewed").fetchSemanticsNodes().size)

        rule.onNode(isToggleable() and hasContentDescription("Reviewed: Restore reads its copy from strings")).performClick()

        rule.onNode(isHeading() and hasContentDescription("Strings, reviewed")).assertExists()
    }

    @Test
    fun approvingAStepSavesItAndOpensTheNextUnreviewedStep() {
        show(Walkthrough.replace("\"created_at\":", "\"reviewed\":[1],\"created_at\":"))
        openWalkthrough()

        rule.onNode(hasText("Approve") and hasClickAction()).performClick()

        assertOnStep(3)
        rule.onNode(isToggleable() and hasContentDescription("Reviewed: Add the shared strings file")).assertIsOn()
        rule.waitUntil(5_000) { requests.any { it.first == "PUT /api/v1/walkthroughs/w1/reviewed/0" } }
    }

    @Test
    fun anApprovedStepCanBeClearedFromItsDetail() {
        show(Walkthrough.replace("\"created_at\":", "\"reviewed\":[0],\"created_at\":"))
        openWalkthrough()

        rule.onNode(hasText("Approved") and hasClickAction()).performClick()

        rule.onNode(isToggleable() and hasContentDescription("Reviewed: Add the shared strings file")).assertIsOff()
        rule.waitUntil(5_000) { requests.any { it.first == "DELETE /api/v1/walkthroughs/w1/reviewed/0" } }
    }

    @Test
    fun theDownArrowAndJMoveToTheNextStepAndTheUpArrowAndKGoBack() {
        show(Walkthrough)
        openWalkthrough()
        rule.onNodeWithContentDescription("Step 1: Add the shared strings file", substring = true).performClick()
        rule.onNodeWithContentDescription("Step 1: Add the shared strings file", substring = true).performKeyInput { pressKey(Key.DirectionDown) }
        assertOnStep(2)

        rule.onNodeWithContentDescription("Step 2: Restore reads its copy from strings", substring = true).performKeyInput { pressKey(Key.J) }
        assertOnStep(3)

        rule.onNodeWithContentDescription("Step 3: Tests", substring = true).performKeyInput { pressKey(Key.K) }
        assertOnStep(2)

        rule.onNodeWithContentDescription("Step 2: Restore reads its copy from strings", substring = true).performKeyInput { pressKey(Key.DirectionUp) }
        assertOnStep(1)
    }

    @Test
    fun theScopePickerOffersThreeScopesAndIterateQueuesAPromptForTheChosenOne() {
        show(Walkthrough)
        openWalkthrough()

        rule.onNodeWithContentDescription("Walkthrough scope: This branch").performClick()
        rule.onNodeWithText("Uncommitted changes").assertIsDisplayed()
        rule.onNodeWithText("Last commit").assertIsDisplayed()
        rule.onNodeWithText("Last commit").performClick()
        rule.onNodeWithText("Iterate").performClick()
        rule.onNodeWithContentDescription("Iterate with this comment").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/conversations/c1/prompt" } }
        val prompt = requests.first { it.first == "POST /api/v1/conversations/c1/prompt" }.second
        assertTrue(prompt.contains("the last commit") && prompt.contains("walkthrough tool"), prompt)
    }

    @Test
    fun thePickerShowsTheScopeLastChosenForTheConversationAfterLeavingTheTab() {
        show(Walkthrough)
        openWalkthrough()
        rule.onNodeWithContentDescription("Walkthrough scope: This branch").performClick()
        rule.onNodeWithText("Uncommitted changes").performClick()

        rule.onNodeWithText("Conversation").performClick()
        rule.onNodeWithText("Walkthrough").performClick()

        rule.onNodeWithContentDescription("Walkthrough scope: Uncommitted changes").assertIsDisplayed()
    }

    @Test
    fun theHeaderNamesTheScopeTheWalkthroughCovers() {
        show(Walkthrough.replaceFirst("\"created_at\"", "\"scope\":\"staged\",\"created_at\""))
        openWalkthrough()

        rule.onNodeWithContentDescription("Walkthrough scope: Staged changes").assertIsDisplayed()
    }

    @Test
    fun aRangeWalkthroughNamesItsRangeAndIterateKeepsIt() {
        show(Walkthrough.replaceFirst("\"created_at\"", "\"scope\":\"branch\",\"revision\":\"main..topic\",\"created_at\""))
        openWalkthrough()

        rule.onNodeWithContentDescription("Walkthrough scope: main..topic").assertIsDisplayed()
        rule.onNodeWithText("Iterate").performClick()
        rule.onNodeWithContentDescription("Iterate with this comment").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/conversations/c1/prompt" } }
        val prompt = requests.first { it.first == "POST /api/v1/conversations/c1/prompt" }.second
        assertTrue(prompt.contains("scope \\\"branch\\\" and revision \\\"main..topic\\\""), prompt)
    }

    @Test
    fun theConversationTabBringsTheConversationBack() {
        show(Walkthrough)
        openWalkthrough()

        rule.onNodeWithText("Conversation").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Set a goal").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(0, rule.onAllNodesWithText("0 of 4 reviewed").fetchSemanticsNodes().size)
    }

    @Test
    fun dismissingTheWalkthroughHidesItsTabAndSavesTheDismissal() {
        show(Walkthrough)
        openWalkthrough()

        rule.onNodeWithContentDescription("Dismiss walkthrough").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "PUT /api/v1/walkthroughs/w1/dismissal" } }
        assertEquals(0, rule.onAllNodesWithText("Walkthrough").fetchSemanticsNodes().size)
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Set a goal").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun aMiddleClickOnTheWalkthroughTabDismissesIt() {
        show(Walkthrough)
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Dismiss walkthrough").fetchSemanticsNodes().isNotEmpty() }

        rule.onNode(hasText("Walkthrough") and hasAnyAncestor(hasContentDescription("Main view tabs"))).performMouseInput { moveTo(center); press(MouseButton.Tertiary); release(MouseButton.Tertiary) }

        rule.waitUntil(5_000) { requests.any { it.first == "PUT /api/v1/walkthroughs/w1/dismissal" } }
    }

    @Test
    fun aDiffTabOpenedFromGitSitsAfterTheWalkthroughTab() {
        show(Walkthrough)
        openWalkthrough()
        rule.onNodeWithContentDescription("Open git").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Show the changes to src/Screen.tsx").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Show the changes to src/Screen.tsx").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Close Changes").fetchSemanticsNodes().isNotEmpty() }
        rule.waitUntil(5_000) { rule.onAllNodesWithText("const title = 2", substring = true, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Dismiss walkthrough").assertIsDisplayed()
        rule.onNodeWithText("Walkthrough").performClick()
        assertOnStep(1)
    }

    @Test
    fun aDismissedWalkthroughIsNotOfferedInTheMoreMenu() {
        show(Walkthrough.replace("\"steps\"", "\"dismissed\":true,\"steps\""))
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Set a goal").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithContentDescription("More").performClick()

        assertEquals(0, rule.onAllNodesWithText("Show walkthrough").fetchSemanticsNodes().size)
    }

    @Test
    fun aFileWithNoChangeInTheScopeSaysSoInsteadOfShowingZeroCounts() {
        show(Walkthrough.replace("\"files\":[]},\n{\"title\":\"Loose end\"", "\"files\":[{\"path\":\"src/untouched.ts\",\"diff\":\"\",\"unchanged\":true}]},\n{\"title\":\"Loose end\""))
        openWalkthrough()

        rule.onNodeWithContentDescription("Step 3: Tests", substring = true).performClick()

        rule.onNodeWithText("src/untouched.ts").assertIsDisplayed()
        rule.onNodeWithText("No changes to this file in this scope").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("+0", substring = true).fetchSemanticsNodes().size)
    }

    @Test
    fun aNoteAboutTheDiffsIsShownAboveTheStep() {
        show(Walkthrough.replace("\"steps\"", "\"note\":\"The changes in this scope could not be read from the node, so the diffs are as the agent wrote them.\",\"steps\""))
        openWalkthrough()

        rule.onNodeWithText("could not be read from the node", substring = true).assertIsDisplayed()
    }

    @Test
    fun changesNoStepCoversAreListedInAFinalNotCoveredYetStepThatIsNotReviewed() {
        uncovered = """[{"path":"src/new.ts","diff":"@@ -0,0 +1 @@\n+added later","unchanged":false}]"""
        show(Walkthrough)
        openWalkthrough()

        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Step 5: Not covered yet").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithContentDescription("Step 5: Not covered yet").performClick()

        rule.onNodeWithText("src/new.ts").assertIsDisplayed()
        rule.onNodeWithText("0 of 4 reviewed").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithContentDescription("Reviewed: Not covered yet").fetchSemanticsNodes().size)
    }

    @Test
    fun aWalkthroughThatCoversEverythingHasNoNotCoveredYetStep() {
        show(Walkthrough)
        openWalkthrough()

        assertOnStep(1)
        assertEquals(0, rule.onAllNodesWithContentDescription("Not covered yet", substring = true).fetchSemanticsNodes().size)
    }

    private fun noteBody(): String = requests.last { it.first == "POST /api/v1/walkthroughs/w1/notes" }.second

    @Test
    fun aFreeNoteOnAStepIsSavedAndListedOnTheStep() {
        show(Walkthrough)
        openWalkthrough()

        rule.onNodeWithContentDescription("Note on this step").performTextInput("Is this file needed?")
        rule.onNodeWithText("Add note").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/walkthroughs/w1/notes" } }
        assertTrue(noteBody().contains("\"step\":0") && noteBody().contains("Is this file needed?"), noteBody())
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Note: Step 1 'Add the shared strings file': Is this file needed?").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun iterateSendsTheNotesAndAsksForARevision() {
        show(Walkthrough)
        openWalkthrough()
        rule.onNodeWithContentDescription("Note on this step").performTextInput("Split this step in two")
        rule.onNodeWithText("Add note").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Note: Step 1 'Add the shared strings file': Split this step in two").fetchSemanticsNodes().isNotEmpty() }

        rule.onNodeWithText("Iterate").performClick()
        rule.onNodeWithContentDescription("Iterate with this comment").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/conversations/c1/prompt" } }
        val prompt = requests.first { it.first == "POST /api/v1/conversations/c1/prompt" }.second
        assertTrue(prompt.contains("Split this step in two") && prompt.contains("Revise the current walkthrough"), prompt)
    }

    @Test
    fun iterateWithACommentSendsItAndAsksForARevision() {
        show(Walkthrough)
        openWalkthrough()

        rule.onNodeWithText("Iterate").performClick()
        rule.onNodeWithContentDescription("Comment for the agent (optional)").performTextInput("Shorter steps please")
        rule.onNodeWithContentDescription("Iterate with this comment").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/conversations/c1/prompt" } }
        val prompt = requests.first { it.first == "POST /api/v1/conversations/c1/prompt" }.second
        assertTrue(prompt.contains("Shorter steps please") && prompt.contains("Revise the current walkthrough"), prompt)
    }

    @Test
    fun addingAnEmptyNoteSaysWhatToDo() {
        show(Walkthrough)
        openWalkthrough()

        rule.onNodeWithText("Add note").performClick()

        rule.onNodeWithText("Enter a note to add to this step.").assertIsDisplayed()
        assertEquals(0, requests.count { it.first == "POST /api/v1/walkthroughs/w1/notes" })
    }

    @Test
    fun linesSelectedInAStepsDiffAreAnnotatedWithTheirLineNumbers() {
        val numbered = Walkthrough.replace("\"diff\":\"+export const strings = {}\"", "\"diff\":\"@@ -1,2 +1,2 @@\\n context line\\n-old title line\\n+new title line\"")
        show(numbered)
        openWalkthrough()

        rule.onNodeWithText("new title line").performMouseInput {
            moveTo(Offset(width * 0.1f, centerY))
            press()
            moveTo(Offset(width * 0.5f, centerY))
            moveTo(Offset(width * 0.9f, centerY))
            release()
        }
        rule.onNodeWithText("Add to message").performClick()
        rule.onNodeWithContentDescription("Comment").performTextInput("Keep the old copy")
        rule.onNodeWithText("Add").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/walkthroughs/w1/notes" } }
        assertTrue(noteBody().contains("\"file\":\"src/strings.ts\"") && noteBody().contains("\"line_start\":2") && noteBody().contains("Keep the old copy"), noteBody())
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Note: Step 1 'Add the shared strings file', src/strings.ts line 2: Keep the old copy").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun theNextMessageCarriesTheNotesInAClearBlockAndTheyAreMarkedSent() {
        notes = """[{"id":"n1","step":1,"file":"src/Screen.tsx","line_start":12,"line_end":18,"quote":"const title","comment":"Keep the old copy","sent":false},{"id":"n2","step":0,"comment":"Is this file needed?","sent":false}]"""
        show(Walkthrough)
        openWalkthrough()
        rule.onNodeWithText("Conversation").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Set a goal").fetchSemanticsNodes().isNotEmpty() }

        rule.onNode(hasSetTextAction()).performTextInput("Looks good otherwise")
        rule.onNodeWithContentDescription("Send").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/conversations/c1/prompt" } }
        val prompt = requests.first { it.first == "POST /api/v1/conversations/c1/prompt" }.second
        assertTrue(prompt.contains("Notes on the walkthrough:"), prompt)
        assertTrue(prompt.contains("Step 2 'Restore reads its copy from strings', src/Screen.tsx lines 12-18: Keep the old copy"), prompt)
        assertTrue(prompt.contains("Step 1 'Add the shared strings file': Is this file needed?") && prompt.contains("Looks good otherwise"), prompt)
        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/walkthroughs/w1/notes/sent" } }
    }

    @Test
    fun notesAlreadySentAreNotSentAgain() {
        notes = """[{"id":"n2","step":0,"comment":"Is this file needed?","sent":true}]"""
        show(Walkthrough)
        openWalkthrough()
        rule.onNodeWithText("Conversation").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithContentDescription("Set a goal").fetchSemanticsNodes().isNotEmpty() }

        rule.onNode(hasSetTextAction()).performTextInput("Thanks")
        rule.onNodeWithContentDescription("Send").performClick()

        rule.waitUntil(5_000) { requests.any { it.first == "POST /api/v1/conversations/c1/prompt" } }
        assertEquals(0, requests.count { it.second.contains("Notes on the walkthrough:") })
    }
}
