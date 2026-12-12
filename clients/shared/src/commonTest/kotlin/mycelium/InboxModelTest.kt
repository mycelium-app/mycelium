package mycelium

import mycelium.api.Assistant
import mycelium.api.ApiAccessRequest
import mycelium.api.Conversation
import mycelium.api.ConversationStatus
import mycelium.api.InstructionProposal
import mycelium.api.MessageProposal
import mycelium.api.StartProposal
import mycelium.api.StartProposalStep
import mycelium.api.Event
import mycelium.api.EventKinds
import mycelium.api.MyceliumJson
import mycelium.state.ThreadBuilder
import mycelium.state.AppState
import mycelium.ui.InboxRequest
import mycelium.ui.inboxItems
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class InboxModelTest {
    private fun waiting(id: String, assistantId: String) = Conversation(
        id = id, owner = "u", nodeId = "n", agent = "claude", cwd = "/work", title = id, status = ConversationStatus.Input,
        createdAt = "2026-10-22T10:00:00Z", updatedAt = "2026-10-22T10:00:00Z", assistantId = assistantId,
    )

    @Test
    fun anAssistantConversationWaitingForAReplyIsInNeedsYou() {
        val state = AppState(
            conversations = listOf(waiting("archivist-chat", "archivist")).associateBy { it.id },
            events = mapOf("archivist-chat" to emptyList()),
            assistants = listOf(
                Assistant("archivist", "Archivist", createdAt = "2026-10-01T00:00:00Z"),
            ).associateBy { it.id },
        )

        assertEquals(listOf("archivist-chat"), inboxItems(state).map { it.conversation?.id })
    }

    @Test
    fun anAssistantConversationIsTitledWithTheAssistantsNameAndNotItsFolder() {
        val inFolder = waiting("archivist-chat", "7c6bd1e0-8c21-417b-9eee-f6e1337a5a3f").copy(cwd = "/var/lib/mycelium/assistants/7c6bd1e0-8c21-417b-9eee-f6e1337a5a3f")
        val state = AppState(
            conversations = mapOf(inFolder.id to inFolder),
            events = mapOf(inFolder.id to emptyList()),
            assistants = listOf(Assistant("7c6bd1e0-8c21-417b-9eee-f6e1337a5a3f", "Release captain", createdAt = "2026-10-01T00:00:00Z")).associateBy { it.id },
        )
        val shown = inboxItems(state).single()

        assertEquals(listOf("Release captain"), listOfNotNull(shown.projectName, shown.name))
    }

    private fun conversation(id: String, status: ConversationStatus, managedBy: String? = null, archivedAt: String? = null) = Conversation(
        id = id, owner = "u", nodeId = "n", agent = "claude", cwd = "/work", title = id, status = status, managedBy = managedBy, archivedAt = archivedAt,
        createdAt = "2026-10-22T10:00:00Z", updatedAt = "2026-10-22T10:00:00Z",
    )

    private fun startProposal(id: String, conversationId: String, state: String = "proposed") = StartProposal(
        id = id, conversationId = conversationId, kind = "subagent", title = "Review the schema", steps = listOf(StartProposalStep("review", "Review the schema")),
        state = state, createdAt = "2026-10-22T10:01:00Z",
    )

    private fun messageProposal(id: String, conversationId: String, state: String = "proposed") = MessageProposal(
        id = id, conversationId = conversationId, targetId = "t", targetTitle = "Target", targetNode = "atlas", message = "Hello", reason = "Because", state = state, createdAt = "2026-10-22T10:01:00Z",
    )

    @Test
    fun aStartProposalWaitingInAWorkingConversationIsInNeedsYouUntilItIsDecided() {
        val chats = mapOf("w" to conversation("w", ConversationStatus.Working))

        assertEquals(listOf("w/start-p1"), inboxItems(AppState(conversations = chats, startProposals = mapOf("p1" to startProposal("p1", "w")))).map { it.key })
        assertTrue(inboxItems(AppState(conversations = chats, startProposals = mapOf("p1" to startProposal("p1", "w", "started")))).isEmpty())
        assertTrue(inboxItems(AppState(conversations = chats, startProposals = mapOf("p1" to startProposal("p1", "w", "declined")))).isEmpty())
    }

    @Test
    fun aMessageProposalWaitingInAnAssistantManagedReviewConversationIsInNeedsYou() {
        val chats = mapOf("r" to conversation("r", ConversationStatus.Review, managedBy = "assistant"))

        assertEquals(listOf("r/message-m1"), inboxItems(AppState(conversations = chats, messageProposals = mapOf("m1" to messageProposal("m1", "r")))).map { it.key })
        assertTrue(inboxItems(AppState(conversations = chats, messageProposals = mapOf("m1" to messageProposal("m1", "r", "sent")))).isEmpty())
    }

    @Test
    fun aMessageProposalItemIsNamedByItsAssistantAndCarriesItsOwnReason() {
        val chats = mapOf("w" to conversation("w", ConversationStatus.Working).copy(assistantId = "archivist"))
        val assistants = mapOf("archivist" to Assistant("archivist", "Archivist", createdAt = "2026-10-01T00:00:00Z"))
        val item = inboxItems(AppState(conversations = chats, assistants = assistants, messageProposals = mapOf("m1" to messageProposal("m1", "w")))).single()

        assertEquals("Archivist", item.name)
        assertEquals("Because", item.context)
    }

    @Test
    fun aProposalOfAnArchivedOrUnknownConversationIsNotInNeedsYou() {
        val chats = mapOf("a" to conversation("a", ConversationStatus.Working, archivedAt = "2026-10-22T11:00:00Z"))
        val proposals = mapOf("p1" to startProposal("p1", "a"), "p2" to startProposal("p2", "gone"))

        assertTrue(inboxItems(AppState(conversations = chats, startProposals = proposals)).isEmpty())
    }

    @Test
    fun anApiAccessRequestAndAnInstructionProposalWaitingInAWorkingConversationAreInNeedsYou() {
        val chats = mapOf("w" to conversation("w", ConversationStatus.Working))
        val access = ApiAccessRequest("a1", "w", listOf("read"), 1, "Needed", "requested", "2026-10-22T10:02:00Z")
        val edit = InstructionProposal("i1", "w", "w", "global", "Global", "rev", "old", "new", "Tidy", "proposed", createdAt = "2026-10-22T10:03:00Z")

        assertEquals(listOf("w/instructions-i1", "w/api-access-a1"), inboxItems(AppState(conversations = chats, apiAccessRequests = mapOf("a1" to access), instructionProposals = mapOf("i1" to edit))).map { it.key })
    }

    @Test
    fun aProposalIsListedOnceWhenItsConversationAlsoWaitsOnThePerson() {
        val chats = mapOf("i" to conversation("i", ConversationStatus.Input))
        val items = inboxItems(AppState(conversations = chats, startProposals = mapOf("p1" to startProposal("p1", "i"))))

        assertEquals(listOf("i/start-p1"), items.map { it.key })
    }

    @Test
    fun aWaitingConversationShowsNoFlagBeforeItsThreadLoadsAndItsApprovalAfter() {
        val chats = mapOf("i" to conversation("i", ConversationStatus.Input))
        val asked = Event("i", 1, EventKinds.PermissionRequest, MyceliumJson.parseToJsonElement("""{"request_id":"r1","toolCall":{"toolCallId":"t1","title":"git commit"},"options":[]}"""))

        assertTrue(inboxItems(AppState(conversations = chats)).isEmpty())
        assertTrue(inboxItems(AppState(conversations = chats, events = mapOf("i" to listOf(asked)))).single().request is InboxRequest.Approval)
    }

    @Test
    fun aFlaggedConversationShowsItsFlagBeforeItsThreadLoads() {
        val chats = mapOf("f" to conversation("f", ConversationStatus.Working).copy(flaggedAt = "2026-10-22T10:05:00Z", flagReason = "Pick a name"))

        assertTrue(inboxItems(AppState(conversations = chats)).single().request is InboxRequest.Flag)
    }

    @Test
    fun aStreamingConversationLeavesTheThreadsOfOtherWaitingConversationsAsTheyWere() {
        val chats = mapOf("a" to conversation("a", ConversationStatus.Working), "b" to conversation("b", ConversationStatus.Working))
        val proposals = (1..12).associate { "m$it" to messageProposal("m$it", "a") }
        val reply = { conversationId: String, seq: Long -> Event(conversationId, seq, EventKinds.AcpUpdate, MyceliumJson.parseToJsonElement("""{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"word $seq "}}}""")) }
        val waitingOn = (1L..600L).map { reply("a", it) }
        val builders = mutableMapOf<String, ThreadBuilder>()

        val before = inboxItems(AppState(conversations = chats, events = mapOf("a" to waitingOn, "b" to listOf(reply("b", 1))), messageProposals = proposals), builders)
        val streamed = AppState(conversations = chats, events = mapOf("a" to waitingOn, "b" to listOf(reply("b", 1), reply("b", 2))), messageProposals = proposals)
        val after = inboxItems(streamed, builders)

        assertEquals(inboxItems(streamed), after)
        assertTrue(after.zip(before).all { (now, earlier) -> now.thread === earlier.thread })
    }
}
