package mycelium.state

import kotlin.time.Clock
import kotlin.time.Duration.Companion.hours
import kotlin.time.Instant
import mycelium.api.Artifact
import mycelium.api.ArtifactAccessRequest
import mycelium.api.Conversation
import mycelium.api.Workflow
import mycelium.api.WorkflowKinds
import mycelium.api.ConversationStatus
import kotlin.io.encoding.Base64
import kotlinx.serialization.SerialName
import mycelium.api.ModelChoice
import kotlinx.serialization.Serializable
import kotlinx.serialization.Transient
import kotlinx.serialization.json.JsonObject
import mycelium.api.Event
import mycelium.api.Goal
import mycelium.api.Group
import mycelium.api.InstructionProposal
import mycelium.api.Memory
import mycelium.api.ApiAccessRequest
import mycelium.api.MemoryApproval
import mycelium.api.SshAccessRequest
import mycelium.api.MessageProposal
import mycelium.api.StartProposal
import mycelium.api.MoveProgress
import mycelium.api.Walkthrough
import mycelium.api.EventKinds
import mycelium.api.CpuPoint
import mycelium.api.NodeResources
import mycelium.api.NodeSummary
import mycelium.api.Project
import mycelium.api.Schedule
import mycelium.api.ScheduleRun
import mycelium.api.QueuedPrompt
import mycelium.api.StreamMessage

const val TerminalChunkLimit = 1024
const val ResourceHistoryLimit = 200
const val EnvironmentActionLimit = 50

data class TerminalFeed(val received: Int = 0, val chunks: List<String> = emptyList(), val offsets: List<Long?> = emptyList()) {
    fun after(end: Long, consumed: Int = 0): List<ByteArray> = chunks.mapIndexedNotNull { index, chunk ->
        if (index < chunks.size - (received - consumed).coerceIn(0, chunks.size)) return@mapIndexedNotNull null

        val bytes = Base64.decode(chunk)
        val skipped = offsets.getOrNull(index)?.let { start -> (end - start).coerceIn(0, bytes.size.toLong()).toInt() } ?: 0

        if (skipped >= bytes.size) null else bytes.copyOfRange(skipped, bytes.size)
    }

    fun unseen(consumed: Int): List<String> = chunks.takeLast((received - consumed).coerceIn(0, chunks.size))

    fun with(chunk: String, offset: Long? = null): TerminalFeed = TerminalFeed(received + 1, (chunks + chunk).takeLast(TerminalChunkLimit), (offsets + offset).takeLast(TerminalChunkLimit))
}

enum class IssueComposerView { Open, Collapsed, Closed }

data class AppState(
    val experiments: mycelium.api.Experiments = mycelium.api.Experiments(),
    val conversations: Map<String, Conversation> = emptyMap(),
    val nodes: Map<String, NodeSummary> = emptyMap(),
    val resources: Map<String, NodeResources> = emptyMap(),
    val projects: Map<String, Project> = emptyMap(),
    val groups: Map<String, Group> = emptyMap(),
    val forges: List<mycelium.api.Forge>? = null,
    val workflows: Map<String, Workflow> = emptyMap(),
    val schedules: Map<String, Schedule> = emptyMap(),
    val assistants: Map<String, mycelium.api.Assistant> = emptyMap(),
    val assistantActions: Map<String, List<mycelium.api.AssistantAction>> = emptyMap(),
    val duties: Map<String, mycelium.api.Duty> = emptyMap(),
    val dutyResults: Map<String, List<mycelium.api.DutyResult>> = emptyMap(),
    val actionProposals: Map<String, mycelium.api.ActionProposal> = emptyMap(),
    val assistantChanges: Map<String, mycelium.api.AssistantChange> = emptyMap(),
    val assistantChangeFailures: Map<String, QueueFailure> = emptyMap(),
    val feedPosts: List<mycelium.api.InboxPost> = emptyList(),
    val groupIssues: Map<String, mycelium.api.GroupIssue> = emptyMap(),
    val issueEntries: Map<String, List<mycelium.api.IssueEntry>> = emptyMap(),
    val issueReplies: Map<String, List<mycelium.api.IssueReplier>> = emptyMap(),
    val issueDraft: mycelium.api.GroupIssueDraft = mycelium.api.GroupIssueDraft(),
    val issueComposer: IssueComposerView = IssueComposerView.Closed,
    val issueRedirects: Map<String, String> = emptyMap(),
    val issueTypes: Map<String, List<mycelium.api.IssueType>> = emptyMap(),
    val issueViews: List<mycelium.api.IssueView> = emptyList(),
    val artifacts: Map<String, Artifact> = emptyMap(),
    val artifactAccessRequests: Map<String, ArtifactAccessRequest> = emptyMap(),
    val scheduleRuns: List<ScheduleRun> = emptyList(),
    val instructionProposals: Map<String, InstructionProposal> = emptyMap(),
    val conversationConnections: Map<String, mycelium.api.ConversationConnection> = emptyMap(),
    val groupConnections: Map<String, mycelium.api.GroupConnection> = emptyMap(),
    val messageProposals: Map<String, MessageProposal> = emptyMap(),
    val startProposals: Map<String, StartProposal> = emptyMap(),
    val apiAccessRequests: Map<String, ApiAccessRequest> = emptyMap(),
    val sshAccessRequests: Map<String, SshAccessRequest> = emptyMap(),
    val memoryApprovals: Map<String, MemoryApproval> = emptyMap(),
    val pendingJoins: Map<String, mycelium.api.PendingDevice> = emptyMap(),
    val memories: Map<String, Memory> = emptyMap(),
    val memoryBanks: Map<String, mycelium.api.MemoryBank> = emptyMap(),
    val removedMemories: Set<String> = emptySet(),
    val memoryRevision: Int = 0,
    val integrationsRevision: Int = 0,
    val artefactsApp: mycelium.api.ArtefactsApp? = null,
    val memoriesApp: mycelium.api.MemoriesApp? = null,
    val watchesRevision: Map<String, Int> = emptyMap(),
    val forgeRevision: Int = 0,
    val errorReportingRevision: Int = 0,
    val chatToolServers: List<mycelium.api.ChatToolServer> = emptyList(),
    val mentionTriggers: List<mycelium.api.MentionTrigger> = emptyList(),
    val apps: List<mycelium.api.AppSummary>? = null,
    val usageAccounts: List<mycelium.api.UsageHistoryAccount> = emptyList(),
    val events: Map<String, List<Event>> = emptyMap(),
    val outlinePages: Map<String, OutlinePage> = emptyMap(),
    val sessionUpdates: Map<String, List<JsonObject>> = emptyMap(),
    val openedConversations: Set<String> = emptySet(),
    val loadingOlderEvents: Set<String> = emptySet(),
    val completeHistories: Set<String> = emptySet(),
    val queues: Map<String, List<QueuedPrompt>> = emptyMap(),
    val queueFailures: Map<String, QueueFailure> = emptyMap(),
    val secretRequestFailures: Map<String, QueueFailure> = emptyMap(),
    val swarm: mycelium.api.Swarm? = null,
    val swarmUsage: mycelium.api.SwarmUsage? = null,
    val swarmPosts: List<mycelium.api.SwarmPost> = emptyList(),
    val swarmPostFailure: QueueFailure? = null,
    val swarmHistory: mycelium.api.SwarmHistory? = null,
    val swarmStopFailures: Map<String, QueueFailure> = emptyMap(),
    val dutyFailures: Map<String, QueueFailure> = emptyMap(),
    val messengerFailures: Map<String, QueueFailure> = emptyMap(),
    val swarmSettings: mycelium.api.SwarmSettings? = null,
    val moves: Map<String, MoveProgress> = emptyMap(),
    val goals: Map<String, Goal> = emptyMap(),
    val walkthroughs: Map<String, Walkthrough> = emptyMap(),
    val loginOutput: Map<String, String> = emptyMap(),
    val finishedLogins: Map<String, Boolean> = emptyMap(),
    val agentUpdateOutput: Map<String, String> = emptyMap(),
    val finishedAgentUpdates: Map<String, Boolean> = emptyMap(),
    val terminalOutput: Map<String, TerminalFeed> = emptyMap(),
    val exitedTerminals: Set<String> = emptySet(),
    val terminalExitCodes: Map<String, Int> = emptyMap(),
    val actionItemFailures: Map<String, String> = emptyMap(),
    val environments: Map<String, mycelium.api.Environment> = emptyMap(),
    val environmentActions: Map<String, List<mycelium.api.EnvironmentAction>> = emptyMap(),
    val lastEnvironmentNodeId: String? = null,
    val recentEnvironmentApps: Map<String, List<String>> = emptyMap(),
    val outbox: Map<String, List<Outgoing>> = emptyMap(),
    val connected: Boolean = false,
    val streamOpenings: Int = 0,
    val nextConversations: String? = null,
    val settledCount: Int? = null,
)

private fun followAssistant(state: AppState, conversation: Conversation): AppState {
    val assistant = conversation.assistantId?.let { state.assistants[it] }?.takeIf { it.conversationId == conversation.id } ?: return state
    val busy = when (conversation.status) {
        ConversationStatus.Working -> "working"
        ConversationStatus.Input -> "input"
        else -> "idle"
    }

    return state.copy(assistants = state.assistants + (assistant.id to assistant.copy(state = busy, lastActiveAt = conversation.updatedAt)))
}

data class SidebarSection(val status: ConversationStatus, val name: String, val rows: List<Conversation>)

fun reduce(state: AppState, message: StreamMessage): AppState = when (message) {
    is StreamMessage.ConversationChanged ->
        if (message.conversation.sideKind == GoalCheckKind) state else followAssistant(state.copy(conversations = state.conversations + (message.conversation.id to message.conversation)), message.conversation)

    is StreamMessage.ConversationRemoved -> {
        val id = message.conversationId

        state.copy(
            conversations = state.conversations - id,
            feedPosts = state.feedPosts.filterNot { it.conversationId == id },
            events = state.events - id,
            sessionUpdates = state.sessionUpdates - id,
            openedConversations = state.openedConversations - id,
            loadingOlderEvents = state.loadingOlderEvents - id,
            completeHistories = state.completeHistories - id,
            queues = state.queues - id,
            goals = state.goals - id,
            walkthroughs = state.walkthroughs - id,
            moves = state.moves - id,
        )
    }

    is StreamMessage.EventAppended -> {
        val id = message.event.conversationId

        val sent = (message.event.payload as? JsonObject)?.string("text").takeIf { message.event.kind == EventKinds.UserMessage }
        val outline = outlinePageFrom(message.event)
        val delivered = state.copy(outbox = state.outbox.withoutFirst(id, sent), outlinePages = if (outline != null) state.outlinePages + (id to outline) else state.outlinePages)

        if (id in state.openedConversations) {
            delivered.copy(events = state.events + (id to mergeEvents(state.events[id].orEmpty(), listOf(message.event))))
        } else {
            delivered
        }
    }

    is StreamMessage.QueueChanged -> {
        val queued = message.queue.map { it.text }
        val waiting = state.outbox[message.conversationId].orEmpty().filterNot { it.text in queued }

        state.copy(
            queues = state.queues + (message.conversationId to message.queue.sortedBy { it.position }),
            outbox = state.outbox + (message.conversationId to waiting),
        )
    }

    is StreamMessage.GoalChanged -> state.copy(goals = state.goals + (message.goal.conversationId to message.goal))

    is StreamMessage.GoalCleared -> state.copy(goals = state.goals - message.conversationId)

    is StreamMessage.WalkthroughChanged -> state.copy(walkthroughs = state.walkthroughs + (message.walkthrough.conversationId to message.walkthrough))

    is StreamMessage.WalkthroughNotesChanged -> state

    is StreamMessage.ArtefactsAppChanged -> state
    is StreamMessage.MemoriesAppChanged -> state

    is StreamMessage.MoveChanged -> state.copy(moves = state.moves + (message.progress.conversationId to message.progress))

    is StreamMessage.WorkflowChanged -> state.copy(workflows = state.workflows + (message.workflow.id to message.workflow))

    is StreamMessage.ScheduleChanged -> state.copy(schedules = state.schedules + (message.schedule.id to message.schedule))

    is StreamMessage.AssistantChanged -> state.copy(assistants = state.assistants + (message.assistant.id to message.assistant))

    is StreamMessage.AssistantActionsChanged -> state

    is StreamMessage.DutyChanged -> state

    is StreamMessage.SwarmPosted -> state.copy(swarmPosts = withSwarmPost(state.swarmPosts, message.post))

    is StreamMessage.SwarmChanged -> state

    is StreamMessage.SwarmUsageChanged -> state

    is StreamMessage.ActionProposalChanged -> state.copy(actionProposals = state.actionProposals + (message.proposal.id to message.proposal))

    is StreamMessage.AssistantChangeChanged -> state.copy(assistantChanges = state.assistantChanges + (message.change.id to message.change))
    is StreamMessage.FeedPosted -> state.copy(feedPosts = mergedFeed(listOf(message.post), state.feedPosts))
    is StreamMessage.GroupIssueChanged -> state.copy(groupIssues = state.groupIssues + (message.issue.id to message.issue))
    is StreamMessage.GroupIssueRemoved -> state.copy(groupIssues = state.groupIssues - message.issueId, issueEntries = state.issueEntries - message.issueId)
    is StreamMessage.IssueEntryChanged -> state.withIssueEntry(message.entry)
    is StreamMessage.IssueReplying -> state.copy(issueReplies = state.issueReplies + (message.issueId to message.replying))
    is StreamMessage.IssueTypesChanged -> state.copy(issueTypes = state.issueTypes + (message.groupId to message.types))
    is StreamMessage.IssueViewsChanged -> state.copy(issueViews = message.views)

    is StreamMessage.ScheduleRemoved -> state.copy(schedules = state.schedules - message.scheduleId)

    is StreamMessage.ArtifactChanged ->
        state.copy(artifacts = if (message.deleted) state.artifacts - message.artifact.id else state.artifacts + (message.artifact.id to message.artifact))

    is StreamMessage.ArtifactAccessRequestChanged -> state.copy(artifactAccessRequests = state.artifactAccessRequests + (message.request.id to message.request))

    is StreamMessage.ArtifactCommentAdded -> state

    is StreamMessage.KnowledgeChanged -> state
    is StreamMessage.FirewallEventAdded -> state
    is StreamMessage.FirewallRulesChanged -> state

    is StreamMessage.InstructionProposalChanged -> state.copy(instructionProposals = state.instructionProposals + (message.proposal.id to message.proposal))

    is StreamMessage.ConversationConnectionChanged -> state.copy(conversationConnections = if (message.connection.revokedAt == null) state.conversationConnections + (message.connection.id to message.connection) else state.conversationConnections - message.connection.id)
    is StreamMessage.GroupConnectionChanged -> state.copy(groupConnections = if (message.connection.revokedAt == null) state.groupConnections + (message.connection.id to message.connection) else state.groupConnections - message.connection.id)
    is StreamMessage.MessageProposalChanged -> state.copy(messageProposals = state.messageProposals + (message.proposal.id to message.proposal))
    is StreamMessage.StartProposalChanged -> state.copy(startProposals = state.startProposals + (message.proposal.id to message.proposal))

    is StreamMessage.ApiAccessRequestChanged -> state.copy(apiAccessRequests = state.apiAccessRequests + (message.request.id to message.request))
    is StreamMessage.SshAccessRequestChanged -> state.copy(sshAccessRequests = state.sshAccessRequests + (message.request.id to message.request))
    is StreamMessage.MemoryApprovalChanged -> state.copy(memoryApprovals = state.memoryApprovals + (message.approval.id to message.approval))
    is StreamMessage.DeviceJoinChanged -> state.copy(pendingJoins = state.pendingJoins + (message.device.userCode to message.device))
    is StreamMessage.DeviceJoinEnded -> state.copy(pendingJoins = state.pendingJoins - message.userCode)

    is StreamMessage.MemoryChanged -> state.copy(
        memories = state.memories + (message.memory.id to message.memory),
        removedMemories = state.removedMemories - message.memory.id,
        memoryRevision = state.memoryRevision + 1,
    )

    is StreamMessage.MemoryBankChanged -> state.copy(memoryBanks = state.memoryBanks + (message.bank.id to message.bank))

    is StreamMessage.MemoryBankRemoved -> state.copy(memoryBanks = state.memoryBanks - message.bankId)

    is StreamMessage.MemoryRemoved -> state.copy(
        memories = state.memories - message.memoryId,
        removedMemories = state.removedMemories + message.memoryId,
        memoryRevision = state.memoryRevision + 1,
    )

    is StreamMessage.NodeChanged -> state.copy(nodes = state.nodes + (message.node.id to message.node))

    is StreamMessage.IntegrationsChanged -> state.copy(integrationsRevision = state.integrationsRevision + 1)
    is StreamMessage.WatchesChanged -> state.copy(watchesRevision = state.watchesRevision + (message.conversationId to (state.watchesRevision[message.conversationId] ?: 0) + 1))
    is StreamMessage.ForgeChanged -> state.copy(forgeRevision = state.forgeRevision + 1)
    is StreamMessage.ErrorReportingChanged -> state.copy(errorReportingRevision = state.errorReportingRevision + 1)

    is StreamMessage.WellnessChanged -> state
    is StreamMessage.AppsChanged -> state

    is StreamMessage.ScreenOpened -> state


    is StreamMessage.NodeRemoved -> state.copy(nodes = state.nodes - message.nodeId, resources = state.resources - message.nodeId)

    is StreamMessage.NodeResourcesSampled -> {
        val held = state.resources[message.nodeId] ?: NodeResources()
        val point = CpuPoint(message.sample.atMs, message.sample.cpuPercent)
        val history = if (held.history.any { it.atMs == point.atMs }) held.history else (held.history + point).takeLast(ResourceHistoryLimit)

        state.copy(resources = state.resources + (message.nodeId to NodeResources(message.sample, history)))
    }

    is StreamMessage.LoginOutput ->
        state.copy(loginOutput = state.loginOutput + (message.loginId to state.loginOutput[message.loginId].orEmpty() + message.data))

    is StreamMessage.LoginFinished ->
        state.copy(finishedLogins = state.finishedLogins + (message.loginId to message.ok))

    is StreamMessage.AgentUpdateOutput ->
        state.copy(agentUpdateOutput = state.agentUpdateOutput + (message.updateId to state.agentUpdateOutput[message.updateId].orEmpty() + message.data))

    is StreamMessage.AgentUpdateFinished ->
        state.copy(finishedAgentUpdates = state.finishedAgentUpdates + (message.updateId to message.ok))

    is StreamMessage.TerminalOutput ->
        state.copy(terminalOutput = state.terminalOutput + (message.terminalId to (state.terminalOutput[message.terminalId] ?: TerminalFeed()).with(message.data, message.offset)))

    is StreamMessage.TerminalExited ->
        state.copy(
            exitedTerminals = state.exitedTerminals + message.terminalId,
            terminalExitCodes = if (message.exitCode == null) state.terminalExitCodes else state.terminalExitCodes + (message.terminalId to message.exitCode),
        )

    is StreamMessage.ProjectChanged ->
        state.copy(projects = state.projects + (message.project.id to message.project))

    is StreamMessage.ProjectRemoved -> state.copy(projects = state.projects - message.projectId)

    is StreamMessage.EnvironmentChanged ->
        state.copy(environments = state.environments + (message.environment.conversationId to message.environment))

    is StreamMessage.EnvironmentActed ->
        state.copy(environmentActions = state.environmentActions + (message.conversationId to (listOf(message.action) + state.environmentActions[message.conversationId].orEmpty()).take(EnvironmentActionLimit)))
}

val AppState.joinableGroups: List<Group> get() = groups.values.filter { it.builtinKey == null }.sortedBy { it.name.lowercase() }

fun AppState.conversationTitle(id: String?): String? = id?.let { conversations[it]?.title }

fun AppState.agentIsWorking(id: String): Boolean {
    val conversation = conversations[id]

    return turnIsOpen(events[id].orEmpty()) || (conversation?.agentActive == true && conversation.status == ConversationStatus.Working)
}

data class WaitingMessages(val undelivered: List<QueuedPrompt>, val first: QueuedPrompt?, val parked: List<Outgoing>, val outgoing: List<Outgoing>) {
    val queue: List<QueuedPrompt> get() = undelivered.filter { it.id != first?.id }

    val asThreadItems: List<ThreadItem>
        get() = listOfNotNull(first?.let { ThreadItem.UserMessage("queued:${it.id}", it.text, files = it.attachments) }) + outgoing.map { ThreadItem.UserMessage("outgoing:${it.clientId}", it.text, delivery = Delivery(it.clientId, it.failure)) }
}

fun AppState.waitingMessages(id: String, thread: List<ThreadItem>): WaitingMessages {
    val delivered = events[id].orEmpty().filter { it.kind == EventKinds.UserMessage }.mapNotNull { (it.payload as? JsonObject)?.string("prompt_id") }.toSet()
    val undelivered = queues[id].orEmpty().filterNot { it.id in delivered }
    val starting = thread.none { it is ThreadItem.UserMessage } && !hasOlderEvents(id)
    val first = if (starting) undelivered.minByOrNull { it.position } else null
    val parks = agentIsWorking(id) || undelivered.any { it.id != first?.id }
    val pending = outbox[id].orEmpty()

    return WaitingMessages(undelivered, first, if (parks) pending else emptyList(), if (parks) emptyList() else pending)
}

fun AppState.hasOlderEvents(id: String): Boolean {
    val oldest = events[id]?.firstOrNull()?.seq ?: return false

    return id !in completeHistories && oldest > 1
}

private const val FeedLength = 30

fun mergedFeed(arrived: List<mycelium.api.InboxPost>, held: List<mycelium.api.InboxPost>): List<mycelium.api.InboxPost> =
    (arrived + held).distinctBy { it.id }.sortedByDescending { it.createdAt }.take(FeedLength)

fun mergeEvents(existing: List<Event>, incoming: List<Event>): List<Event> {
    val appends = incoming.zipWithNext().all { (a, b) -> a.seq < b.seq } && (existing.isEmpty() || incoming.isEmpty() || existing.last().seq < incoming.first().seq)

    if (appends) {
        return existing + incoming
    }

    return (existing + incoming).associateBy { it.seq }.values.sortedBy { it.seq }
}

fun statusRank(status: ConversationStatus): Int = when (status) {
    ConversationStatus.Input -> 0
    ConversationStatus.Failed -> 1
    ConversationStatus.Review -> 2
    ConversationStatus.Working -> 3
    ConversationStatus.Done -> 4
}

fun statusSectionName(status: ConversationStatus): String = when (status) {
    ConversationStatus.Input -> "Needs input"
    ConversationStatus.Failed -> "Failed"
    ConversationStatus.Review -> "Ready to review"
    ConversationStatus.Working -> "Working"
    ConversationStatus.Done -> "Done"
}

const val AllGroups = "all"
const val NoGroup = "none"
const val PinnedName = "Pinned"
const val SettledName = "Settled"

private const val AllOpenGroups = "all-except:"

fun groupChoice(groups: Collection<String>): String = groups.joinToString(",").ifEmpty { AllGroups }

fun chosenGroups(filter: String): Set<String> = if (groupChoiceOf(filter) == AllGroups) emptySet() else filter.split(',').toSet()

fun toggledGroup(choice: String, id: String): String {
    val chosen = chosenGroups(choice)

    return if (id == AllGroups) AllGroups else groupChoice(if (id in chosen) chosen - id else chosen + id)
}

fun groupScope(selected: String, closed: Set<String>): String {
    if (selected == AllGroups) {
        return if (closed.isEmpty()) AllGroups else AllOpenGroups + closed.sorted().joinToString(",")
    }

    val open = chosenGroups(selected) - closed

    return if (open.isEmpty()) selected else groupChoice(open)
}

fun groupChoiceOf(scope: String): String = if (scope.startsWith(AllOpenGroups)) AllGroups else scope

fun groupNames(choice: String, groups: Map<String, Group>): String {
    val chosen = chosenGroups(choice)
    val named = chosen.mapNotNull { groups[it]?.name }.sortedBy { it.lowercase() }

    return (if (NoGroup in chosen) named + "No group" else named).joinToString(", ").ifEmpty { "All groups" }
}

fun inGroup(groupId: String?, filter: String): Boolean = when {
    filter.startsWith(AllOpenGroups) -> groupId == null || groupId !in filter.removePrefix(AllOpenGroups).split(',')
    else -> filter == AllGroups || (groupId ?: NoGroup) in chosenGroups(filter)
}

fun inGroupFilter(conversation: Conversation, filter: String): Boolean = inGroup(conversation.groupId, filter)

fun isWorktree(conversation: Conversation, project: Project?): Boolean {
    val folder = project?.path?.trimEnd('/') ?: return false
    val cwd = conversation.cwd.trimEnd('/')

    return cwd != folder && !cwd.startsWith("$folder/")
}

private fun topLevel(conversations: Collection<Conversation>, filter: String): List<Conversation> {
    val active = conversations.filter { it.archivedAt == null && it.hasWorkspace && !it.isAssistantSession && !it.inSwarm && !it.readOnly && inGroupFilter(it, filter) }
    val activeIds = active.map { it.id }.toSet()

    return active.filter { it.parentId == null || it.parentId !in activeIds }
}

fun needsInputIn(conversations: Collection<Conversation>, filter: String): Int =
    topLevel(conversations, filter).count { it.status == ConversationStatus.Input }

fun pinnedConversations(conversations: Collection<Conversation>, filter: String = AllGroups): List<Conversation> =
    topLevel(conversations, filter).filter { it.pinnedAt != null }.sortedBy { it.pinnedAt }

fun snoozedConversations(conversations: Collection<Conversation>, filter: String = AllGroups): List<Conversation> =
    topLevel(conversations, filter).filter { it.pinnedAt == null && it.snoozedUntil != null }.sortedBy { it.snoozedUntil }

fun sidebarSections(conversations: Collection<Conversation>, filter: String = AllGroups): List<SidebarSection> =
    topLevel(conversations, filter)
        .filter { it.pinnedAt == null && it.snoozedUntil == null }
        .groupBy { if (it.resumeAt != null && it.status == ConversationStatus.Failed) ConversationStatus.Working else it.status }
        .map { (status, rows) -> SidebarSection(status, if (status == ConversationStatus.Done) SettledName else statusSectionName(status), rows.sortedByDescending { it.updatedAt }) }
        .sortedBy { statusRank(it.status) }

data class SidebarRow(val conversation: Conversation, val depth: Int, val sideChats: Int)

fun sidebarRows(parents: List<Conversation>, conversations: Collection<Conversation>, collapsed: Set<String>, depth: Int = 0): List<SidebarRow> =
    parents.flatMap { parent ->
        val sideChats = conversations.filter { it.archivedAt == null && it.parentId == parent.id && !it.inSwarm && !it.readOnly }.sortedByDescending { it.updatedAt }
        val shown = if (parent.id in collapsed) emptyList() else sidebarRows(sideChats, conversations, collapsed, depth + 1)

        listOf(SidebarRow(parent, depth, sideChats.size)) + shown
    }

sealed interface HistoryEntry {
    val createdAt: String

    data class Subagent(val conversation: Conversation) : HistoryEntry {
        override val createdAt get() = conversation.createdAt
    }

    data class Run(val workflow: Workflow) : HistoryEntry {
        override val createdAt get() = workflow.createdAt
    }
}

data class SubagentSection(val owner: Conversation, val subagents: List<Conversation>, val workflows: List<Workflow> = emptyList()) {
    val history: List<HistoryEntry> = (subagents.map { HistoryEntry.Subagent(it) } + workflows.map { HistoryEntry.Run(it) }).sortedByDescending { it.createdAt }
}

fun subagentSections(conversations: Collection<Conversation>, conversationId: String, workflows: Collection<Workflow> = emptyList()): List<SubagentSection> {
    val byId = conversations.associateBy { it.id }

    return generateSequence(byId[conversationId]) { current -> current.parentId?.let(byId::get) }
        .map { owner -> SubagentSection(owner, subagentsOf(conversations, owner.id), workflows.filter { it.conversationId == owner.id }) }
        .filter { it.subagents.isNotEmpty() || it.workflows.isNotEmpty() }
        .toList()
}

fun subagentsOf(conversations: Collection<Conversation>, parentId: String, startedHere: Set<String> = emptySet()): List<Conversation> =
    conversations.filter { it.archivedAt == null && it.parentId == parentId && (it.readOnly || it.id in startedHere) }.sortedByDescending { it.createdAt }

private val SubagentRecentWindow = 1.hours

fun threadSubagentsOf(conversations: Collection<Conversation>, parentId: String, workflows: Collection<Workflow>, now: Instant = Clock.System.now()): List<Conversation> {
    val startedHere = workflows
        .filter { it.conversationId == parentId && it.kind == WorkflowKinds.Mycelium && it.plan.steps.singleOrNull()?.key == StartedSubagentStepKey }
        .flatMap { workflow -> workflow.steps.mapNotNull { it.conversationId } }
        .toSet()
    val subagents = subagentsOf(conversations, parentId, startedHere)
    val waiting = subagents.filter { it.status == ConversationStatus.Input }
    val running = subagents.filter { it.status == ConversationStatus.Working }
    val recentlyFinished = (subagents - waiting.toSet() - running.toSet())
        .filter { subagent -> instantOrNull(subagent.updatedAt)?.let { now - it < SubagentRecentWindow } == true }
        .sortedByDescending { it.updatedAt }

    return waiting + running + recentlyFinished
}

data class QueueFailure(val message: String, val retry: () -> Unit)

@Serializable
data class Outgoing(
    @SerialName("client_id") val clientId: String,
    val text: String,
    val failure: String? = null,
    val assistant: Boolean = false,
    val model: ModelChoice? = null,
    @SerialName("node_id") val nodeId: String? = null,
    @Transient val files: List<PickedFile> = emptyList(),
)

internal fun Map<String, List<Outgoing>>.withoutFirst(conversationId: String, text: String?): Map<String, List<Outgoing>> {
    val current = this[conversationId] ?: return this
    val index = current.indexOfFirst { it.text == text }

    if (index < 0) {
        return this
    }

    return this + (conversationId to current.filterIndexed { position, _ -> position != index })
}

fun withSwarmPost(posts: List<mycelium.api.SwarmPost>, post: mycelium.api.SwarmPost): List<mycelium.api.SwarmPost> =
    (listOf(post) + posts.filterNot { it.id == post.id }).sortedByDescending { it.createdAt }
