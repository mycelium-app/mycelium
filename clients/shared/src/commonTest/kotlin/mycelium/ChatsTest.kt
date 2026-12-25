package mycelium

import mycelium.api.Conversation
import mycelium.api.ConversationStatus
import mycelium.state.chatSections
import mycelium.state.runsOnModel
import mycelium.state.needsInputIn
import mycelium.state.pinnedChats
import mycelium.state.pinnedConversations
import mycelium.state.sidebarRows
import mycelium.state.sidebarSections
import mycelium.state.snoozedConversations
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import kotlin.time.Instant

private val Now = Instant.parse("2026-10-23T12:00:00Z")

private fun conversation(id: String, agent: String = "chat", updatedAt: String = "2026-10-23T10:00:00Z", archivedAt: String? = null, parentId: String? = null) =
    Conversation(id, "u", "n", agent, "", "Title $id", ConversationStatus.Done, createdAt = updatedAt, updatedAt = updatedAt, archivedAt = archivedAt, parentId = parentId, sideKind = parentId?.let { "side" })

class ChatsTest {
    @Test
    fun chatsGroupIntoTodayThisWeekAndOlderNewestFirst() {
        val all = listOf(
            conversation("old", updatedAt = "2026-10-01T10:00:00Z"),
            conversation("week", updatedAt = "2026-10-20T10:00:00Z"),
            conversation("early", updatedAt = "2026-10-23T01:00:00Z"),
            conversation("late", updatedAt = "2026-10-23T11:00:00Z"),
        )

        val sections = chatSections(all, Now)

        assertEquals(listOf("Today", "This week", "Older"), sections.map { it.name })
        assertEquals(listOf("late", "early"), sections[0].rows.map { it.id })
        assertEquals(listOf("week"), sections[1].rows.map { it.id })
        assertEquals(listOf("old"), sections[2].rows.map { it.id })
    }

    @Test
    fun emptyGroupsAreLeftOut() {
        assertEquals(listOf("Older"), chatSections(listOf(conversation("old", updatedAt = "2026-01-01T00:00:00Z")), Now).map { it.name })
    }

    @Test
    fun archivedChatsAndWorkspaceConversationsAreNotListed() {
        val all = listOf(conversation("archived", archivedAt = "2026-10-23T11:00:00Z"), conversation("work", agent = "claude"))

        assertTrue(chatSections(all, Now).isEmpty())
    }

    @Test
    fun aSideChatLeavesTheGroupsAndSitsUnderItsParent() {
        val all = listOf(conversation("parent"), conversation("side", parentId = "parent"))

        assertEquals(listOf("parent"), chatSections(all, Now).single().rows.map { it.id })
    }

    @Test
    fun chatsNeverAppearAmongTheWorkspaceConversations() {
        val all = listOf(conversation("chat"), conversation("work", agent = "claude"))

        assertEquals(listOf("work"), sidebarSections(all).flatMap { it.rows }.map { it.id })
        assertTrue(all[0].runsOnModel)
    }

    @Test
    fun needsInputCountsOnlyTopLevelConversationsWaitingInThatGroup() {
        val waiting = conversation("a", agent = "claude").copy(status = ConversationStatus.Input, groupId = "g1")
        val all = listOf(
            waiting,
            waiting.copy(id = "b"),
            waiting.copy(id = "c", groupId = "g2"),
            waiting.copy(id = "d", status = ConversationStatus.Done),
            waiting.copy(id = "e", archivedAt = "2026-10-23T11:00:00Z"),
            waiting.copy(id = "f", parentId = "a", sideKind = "side"),
        )

        assertEquals(2, needsInputIn(all, "g1"))
    }

    @Test
    fun swarmAgentsAreNotCountedPinnedOrSnoozedUntilTheyAreFlagged() {
        val agent = conversation("a", agent = "claude").copy(status = ConversationStatus.Input, groupId = "g1", managedBy = "elsewhere")
        val flagged = agent.copy(flaggedAt = "2026-10-23T11:00:00Z")
        val pinned = "2026-10-23T09:00:00Z"
        val chat = conversation("c", agent = "chat").copy(managedBy = "elsewhere", pinnedAt = pinned)

        assertEquals(0, needsInputIn(listOf(agent), "g1"))
        assertEquals(1, needsInputIn(listOf(flagged), "g1"))
        assertTrue(pinnedConversations(listOf(agent.copy(pinnedAt = pinned))).isEmpty())
        assertTrue(snoozedConversations(listOf(agent.copy(snoozedUntil = "2026-10-24T09:00:00Z"))).isEmpty())
        assertTrue(pinnedChats(listOf(chat)).isEmpty())
        assertEquals(listOf("c"), pinnedChats(listOf(chat.copy(flaggedAt = pinned))).map { it.id })
    }

    @Test
    fun aSwarmAgentIsNotNestedUnderItsParentButItsOwnSideChatIsListed() {
        val parent = conversation("parent", agent = "claude")
        val agent = conversation("agent", agent = "claude").copy(parentId = "parent", managedBy = "parent")
        val side = conversation("side", agent = "claude").copy(parentId = "agent", sideKind = "side")
        val all = listOf(parent, agent, side)

        assertEquals(setOf("parent", "side"), sidebarRows(sidebarSections(all).flatMap { it.rows }, all, emptySet()).map { it.conversation.id }.toSet())
    }
}
