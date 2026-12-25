package mycelium.state

import kotlin.time.Clock
import kotlin.time.Instant
import mycelium.api.Conversation
import mycelium.api.ConversationStatus
import mycelium.api.NodeSummary

const val ChatAgent = "chat"

const val SubagentKind = "subagent"
const val StartedSubagentStepKey = "subagent"

const val TodayName = "Today"
const val ThisWeekName = "This week"
const val OlderName = "Older"

private const val SecondsPerDay = 86_400L
private const val DaysInWeek = 7

data class ChatSection(val name: String, val rows: List<Conversation>)

enum class ConversationPlace { None, Scratch, Folder }

val Conversation.runsOnModel: Boolean get() = agent == ChatAgent

val Conversation.place: ConversationPlace
    get() = when {
        scratch -> ConversationPlace.Scratch
        runsOnModel -> ConversationPlace.None
        else -> ConversationPlace.Folder
    }

val Conversation.hasWorkspace: Boolean get() = place == ConversationPlace.Folder

val Conversation.hasSession: Boolean get() = !runsOnModel

fun Conversation.sessionOpenOn(node: NodeSummary?): Boolean = hasSession && node != null && node.online && id in node.sessions

val Conversation.isAssistantSession: Boolean get() = assistantId != null

val Conversation.inSwarm: Boolean get() = swarmMember ?: (managedBy != null && flaggedAt == null)

val Conversation.waitsToBeOpened: Boolean get() = status == ConversationStatus.Review || unread

val Conversation.readOnly: Boolean get() = sideKind == SubagentKind

fun pinnedChats(conversations: Collection<Conversation>): List<Conversation> =
    conversations.filter { !it.hasWorkspace && !it.isAssistantSession && !it.inSwarm && it.archivedAt == null && it.pinnedAt != null && it.parentId == null }.sortedBy { it.pinnedAt }

fun chatSections(conversations: Collection<Conversation>, now: Instant = Clock.System.now()): List<ChatSection> {
    val active = conversations.filter { !it.hasWorkspace && !it.isAssistantSession && !it.inSwarm && it.archivedAt == null && it.pinnedAt == null }
    val activeIds = active.map { it.id }.toSet()
    val today = (now.epochSeconds).floorDiv(SecondsPerDay)

    val named = active
        .filter { it.parentId == null || it.parentId !in activeIds }
        .sortedByDescending { it.updatedAt }
        .groupBy { chat ->
            val daysAgo = instantOrNull(chat.updatedAt)?.let { today - it.epochSeconds.floorDiv(SecondsPerDay) }

            when {
                daysAgo == null || daysAgo >= DaysInWeek -> OlderName
                daysAgo >= 1 -> ThisWeekName
                else -> TodayName
            }
        }

    return listOf(TodayName, ThisWeekName, OlderName).mapNotNull { name -> named[name]?.let { ChatSection(name, it) } }
}
