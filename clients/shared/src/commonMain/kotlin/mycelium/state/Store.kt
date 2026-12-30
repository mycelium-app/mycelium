package mycelium.state

import mycelium.api.LoginState
import mycelium.api.NewSwarmPost
import mycelium.api.SwarmAgent
import mycelium.api.SwarmPost
import mycelium.api.SwarmSettings
import mycelium.api.CreateGroupIssueRequest
import mycelium.api.GroupIssue
import mycelium.api.GroupIssueDraft
import mycelium.api.IssueView
import mycelium.api.CreateIssueViewRequest
import mycelium.api.UpdateIssueViewRequest
import mycelium.api.IssueEntry
import mycelium.api.IssueEntryKind
import mycelium.api.UpdateGroupIssueRequest
import mycelium.api.CreateIssueTypeRequest
import mycelium.api.IssueRelation
import mycelium.api.IssueType
import mycelium.api.UpdateIssueTypeRequest
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.getAndUpdate
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.flow.updateAndGet
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.sync.withPermit
import kotlin.random.Random
import kotlin.time.TimeMark
import kotlin.time.TimeSource
import mycelium.DefaultEventPageSize
import mycelium.ErrorReporting
import mycelium.Platform
import mycelium.api.Directories
import mycelium.api.DirectoryEntry
import mycelium.api.Experiments
import mycelium.api.ApiException
import mycelium.api.ConnectionLost
import mycelium.api.ControlPlaneUnreachable
import mycelium.api.newClientId
import mycelium.api.reusingIdAfterDroppedConnection
import mycelium.api.RemoteImageResult
import mycelium.api.Artifact
import mycelium.api.ArtefactsApp
import mycelium.api.MemoriesApp
import mycelium.api.MemoryApproval
import mycelium.api.ArtifactAccessRequest
import mycelium.api.CreateArtifactRequest
import mycelium.api.PatchArtifactRequest
import mycelium.api.Assistant
import mycelium.api.AssistantSecret
import mycelium.api.Conversation
import mycelium.api.ConversationStatus
import mycelium.api.CreateGroupConnectionRequest
import mycelium.api.Duty
import mycelium.api.GroupConnection
import mycelium.api.SetMessengerRequest
import mycelium.api.CreateProjectRequest
import mycelium.api.DeclineInstructionProposalRequest
import mycelium.api.InstructionProposal
import mycelium.api.ConfirmScheduleRequest
import mycelium.api.ContinueRequest
import mycelium.api.CreateScheduleRequest
import mycelium.api.ApiAccessRequest
import mycelium.api.SshAccessRequest
import mycelium.api.MessageProposal
import mycelium.api.StartEnvironmentRequest
import mycelium.api.StartProposal
import mycelium.api.StartProposalChoice
import mycelium.api.MoveProgress
import mycelium.api.MoveRequest
import mycelium.api.MoveState
import mycelium.api.PatchScheduleRequest
import mycelium.api.Schedule
import mycelium.api.SaveTodosRequest
import mycelium.api.SetGoalRequest
import mycelium.api.TodoItem
import mycelium.api.ScheduleRun
import mycelium.api.Project
import mycelium.api.QueuedPrompt
import mycelium.api.MyceliumApi
import mycelium.api.StreamMessage
import mycelium.api.WalkthroughNote
import mycelium.api.WalkthroughNoteRequest
import mycelium.api.NodeResources
import mycelium.api.EventKinds
import mycelium.api.FellBehindCloseCode
import mycelium.api.StreamClosed
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.encodeToString
import mycelium.api.MyceliumJson
import mycelium.api.PatchConversationRequest
import kotlin.time.Clock
import kotlin.time.Instant
import mycelium.api.Hours
import kotlin.io.encoding.Base64

private const val FirstRetryMillis = 250L
private const val TerminalLayoutSaveDelay = 500L
private const val IssueDraftSaveDelay = 500L
private const val IssueImageScope = "issues"
private const val PendingSwarmPost = "pending-swarm-"
private const val IssuesShowOnlyTheirImages = "Issues show only images uploaded to them."
private const val ActionItemTerminalCols = 80
private const val ActionItemTerminalRows = 24
private const val LongestRetryMillis = 15_000L
private const val StableConnectionMillis = 10_000L
private const val ProposalDecided = "proposal_not_proposed"
private const val ChangeDecided = "change_not_proposed"
private const val RecentConnectAttemptMillis = 5_000L
private const val TokenRateRefreshMillis = 10_000L
private const val RecentlyHeardMillis = 5_000L
private const val ConcurrentOpens = 3
private const val MaxCachedAttachments = 20

private const val MaxCachedAvatars = 200
private const val MaxCachedPreviews = 200
private const val ConversationCachePreference = "conversation-cache"
private const val OutboxPreference = "outbox"
private const val Offline = "You are offline."

private const val CloneWaitMillis = 600_000L
private const val ClonePollMillis = 2_000L

class Store(
    val api: MyceliumApi,
    private val scope: CoroutineScope,
    private val platform: Platform? = null,
    private val stream: (suspend () -> Unit) -> Flow<StreamMessage> = api::stream,
    private val timeSource: TimeSource = TimeSource.Monotonic,
    private val report: (kind: String, message: String, detail: Map<String, Any?>) -> Unit = { _, _, _ -> },
) {
    private val eventPageSize = platform?.eventPageSize ?: DefaultEventPageSize
    private val mutableState = MutableStateFlow(AppState())
    private val mutableProblem = MutableStateFlow<String?>(null)
    private var streaming: Job? = null
    private var issueDraftSave: Job? = null
    private var issueDraftEdits = 0
    private var connectAttemptedAt = timeSource.markNow()
    private val startedAt = timeSource.markNow()
    private var listShownReported = false
    private var lastHeardAt = timeSource.markNow()
    private val streamedConversations = MutableStateFlow<Set<String>>(emptySet())
    private val sendsInFlight = MutableStateFlow<Set<Pair<String, String>>>(emptySet())
    private val typed = Channel<Pair<String, String>>(Channel.UNLIMITED)
    private val attachmentCache = mutableMapOf<String, ByteArray>()
    private val remoteImageCache = mutableMapOf<Pair<String, String>, ByteArray>()
    private val previewCache = LinkedHashMap<String, ByteArray>()
    private val memoriesAppLock = Mutex()
    private var memoriesAppAsked = 0
    private var memoriesAppChanges = 0
    private val experimentsLock = Mutex()
    private val swarmSettingsLock = Mutex()
    private val issueDraftLock = Mutex()

    val wellness = WellnessStore(api, scope, platform)
    val speech = SpeechStore(api, platform)
    val learning = LearningStore(api, scope)
    val composerDrafts = ComposerDrafts()
    val heldState = HeldState()
    val pinDismissals = PinDismissals()
    val rowActions = RowActions(scope)
    val knowledge = KnowledgeStore(api, scope, rowActions)
    val firewall = FirewallStore(api, scope, rowActions)

    var viewing: String? = null

    private val mutableOpenRequests = MutableSharedFlow<String>(extraBufferCapacity = 1)
    val openRequests: SharedFlow<String> = mutableOpenRequests.asSharedFlow()
    private val mutableScreenRequests = MutableSharedFlow<String>(extraBufferCapacity = 1)
    val screenRequests: SharedFlow<String> = mutableScreenRequests.asSharedFlow()

    val state: StateFlow<AppState> = mutableState.asStateFlow()
    val problem: StateFlow<String?> = mutableProblem.asStateFlow()
    private val mutableRetryable = MutableStateFlow<(suspend () -> Unit)?>(null)
    val retryable: StateFlow<(suspend () -> Unit)?> = mutableRetryable.asStateFlow()
    private val mutableLoaded = MutableStateFlow<Set<String>>(emptySet())
    val loaded: StateFlow<Set<String>> = mutableLoaded.asStateFlow()
    private val mutableLoadFailures = MutableStateFlow<Set<String>>(emptySet())
    val loadFailures: StateFlow<Set<String>> = mutableLoadFailures.asStateFlow()
    private val mutableWalkthroughScopes = MutableStateFlow<Map<String, WalkthroughScope>>(emptyMap())
    val walkthroughScopes: StateFlow<Map<String, WalkthroughScope>> = mutableWalkthroughScopes.asStateFlow()
    private val mutableDiffTabs = MutableStateFlow<Map<String, DiffTabs>>(emptyMap())
    val diffTabs: StateFlow<Map<String, DiffTabs>> = mutableDiffTabs.asStateFlow()
    private val mutableChangesFile = MutableStateFlow<Map<String, String>>(emptyMap())
    val changesFile: StateFlow<Map<String, String>> = mutableChangesFile.asStateFlow()
    private val mutableWalkthroughNotes = MutableStateFlow<Map<String, List<WalkthroughNote>>>(emptyMap())
    val walkthroughNotes: StateFlow<Map<String, List<WalkthroughNote>>> = mutableWalkthroughNotes.asStateFlow()

    init {
        val cached = cachedConversations()
        val kept = keptOutbox()

        if (kept.isNotEmpty()) {
            mutableState.update { it.copy(outbox = kept) }
        }

        if (cached.isNotEmpty()) {
            mutableState.update { it.copy(conversations = merged(it.conversations, cached)) }
            report("timing", "conversation list shown from cache", mapOf("ms" to startedAt.elapsedNow().inWholeMilliseconds, "conversations" to cached.size))
        }

        scope.launch {
            state.map { it.outbox }.distinctUntilChanged().drop(1).collect(::keepOutbox)
        }

        scope.launch {
            var carried: Pair<String, String>? = null

            while (true) {
                val (terminalId, first) = carried ?: typed.receive()
                var text = first
                carried = null

                while (true) {
                    val next = typed.tryReceive().getOrNull() ?: break

                    if (next.first != terminalId) {
                        carried = next
                        break
                    }

                    text += next.second
                }

                guarded { api.terminalInput(terminalId, Base64.encode(text.encodeToByteArray())) }
            }
        }
    }

    fun start() {
        if (streaming != null) {
            return
        }

        streaming = scope.launch {
            var retry = FirstRetryMillis
            var fellBehindRetry = FirstRetryMillis
            var attempt = 0
            var lostAt: TimeMark? = null

            while (true) {
                connectAttemptedAt = timeSource.markNow()
                attempt += 1
                var connectedAt: TimeMark? = null
                var fellBehind = false

                try {
                    coroutineScope {
                        stream {
                            connectedAt = timeSource.markNow()
                            lastHeardAt = connectedAt
                            streamedConversations.value = emptySet()
                            mutableState.update { it.copy(connected = true, streamOpenings = it.streamOpenings + 1) }
                            report("connection", "open", mapOf("attempt" to attempt, "down_for_ms" to lostAt?.elapsedNow()?.inWholeMilliseconds))
                            act { refreshErrorReporting() }
                            attempt = 0
                            lostAt = null
                            launch { refreshOverStream() }
                            resendOffline()
                        }.collect { message ->
                            lastHeardAt = timeSource.markNow()
                            receive(message)
                        }

                        coroutineContext.cancelChildren()
                    }
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (closed: StreamClosed) {
                    fellBehind = closed.code == FellBehindCloseCode
                    report("connection", "closed", mapOf("close_code" to closed.code, "reason" to closed.reason, "up_for_ms" to connectedAt?.elapsedNow()?.inWholeMilliseconds))
                } catch (failed: Exception) {
                    report("connection", "failed", mapOf("error" to failed::class.simpleName, "reason" to failed.message, "attempt" to attempt, "up_for_ms" to connectedAt?.elapsedNow()?.inWholeMilliseconds))
                }

                if (fellBehind) {
                    val stayedUp = connectedAt?.elapsedNow()?.inWholeMilliseconds ?: 0

                    if (stayedUp < StableConnectionMillis) {
                        delay(jittered(fellBehindRetry))
                        fellBehindRetry = minOf(fellBehindRetry * 2, LongestRetryMillis)
                    } else {
                        fellBehindRetry = FirstRetryMillis
                    }

                    continue
                }

                if (lostAt == null) {
                    lostAt = timeSource.markNow()
                }

                mutableState.update { it.copy(connected = false) }

                val upFor = connectedAt?.elapsedNow()

                if (upFor != null && upFor.inWholeMilliseconds >= StableConnectionMillis) {
                    retry = FirstRetryMillis
                } else {
                    delay(jittered(retry))
                    retry = minOf(retry * 2, LongestRetryMillis)
                }
            }
        }
    }

    private suspend fun refreshOverStream() = coroutineScope {
        launch { refreshExperiments() }
        launch { loadArtefactsApp() }
        launch { orNull { refreshMemoriesApp() } }
        launch { wellness.load() }
        launch { speech.load() }

        val listRequestId = newRequestId()
        val conversations = async { untilLoaded { api.conversationPage(requestId = listRequestId) } }
        val nodes = async { untilLoaded { api.nodes() } }

        val page = conversations.await()
        val listed = page.conversations

        mutableState.update { it.copy(conversations = merged(it.conversations, listed), nextConversations = page.next, settledCount = page.counts?.settled) }
        cacheConversations(listed)

        if (!listShownReported) {
            listShownReported = true
            report("timing", "conversation list shown", mapOf("ms" to startedAt.elapsedNow().inWholeMilliseconds, "request_id" to listRequestId, "conversations" to listed.size))
        }

        val opening = Semaphore(ConcurrentOpens)

        state.value.openedConversations.forEach { id ->
            launch { opening.withPermit { untilLoaded { open(id) } } }
        }

        val listedNodes = nodes.await()

        mutableState.update { it.copy(nodes = listedNodes.associateBy { n -> n.id }) }
    }

    private suspend fun <T> untilLoaded(block: suspend () -> T): T {
        var retry = FirstRetryMillis

        while (true) {
            try {
                return block()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                delay(jittered(retry))
                retry = minOf(retry * 2, LongestRetryMillis)
            }
        }
    }

    private fun jittered(millis: Long): Long = millis * 3 / 4 + Random.nextLong(millis / 2 + 1)

    fun receive(message: StreamMessage) {
        val before = state.value
        mutableState.update { reduce(it, message) }

        if (message is StreamMessage.ConversationChanged) {
            streamedConversations.update { it + message.conversation.id }
        }

        if (message is StreamMessage.WalkthroughNotesChanged) {
            mutableWalkthroughNotes.update { it + (message.conversationId to message.notes) }
        }

        if (message is StreamMessage.AssistantActionsChanged) {
            act { refreshAssistantActions(message.assistantId) }
        }

        if (message is StreamMessage.DutyChanged) {
            act { refreshDuty(message.assistantId) }
        }

        if (message is StreamMessage.SwarmChanged) {
            swarmChanged()
        }

        if (message is StreamMessage.SwarmUsageChanged) {
            swarmUsageChanges.tryEmit(Unit)
        }

        if (message is StreamMessage.KnowledgeChanged) {
            knowledge.changed(message.pageId)
        }

        if (message is StreamMessage.FirewallEventAdded) {
            firewall.eventAdded(message.event)
        }

        if (message is StreamMessage.FirewallRulesChanged) {
            firewall.rulesChanged()
        }

        if (message is StreamMessage.ScreenOpened) {
            mutableScreenRequests.tryEmit(message.route)
        }

        if (message is StreamMessage.WellnessChanged) {
            act { refreshGroups() }
            wellness.reload()
            learning.reload()
        }

        if (message is StreamMessage.AppsChanged && mutableState.value.apps != null) {
            act { refreshApps() }
        }

        if (message is StreamMessage.ErrorReportingChanged) {
            act { refreshErrorReporting() }
        }

        if (message is StreamMessage.MemoriesAppChanged) {
            scope.launch { orNull { refreshMemoriesApp() } }
        }

        if (message is StreamMessage.ArtefactsAppChanged) {
            act {
                refreshArtefactsApp()

                if (state.value.artefactsApp?.moving != true) {
                    refreshArtifacts()
                }
            }
        }

        announceFinished(before, message)
    }

    fun openScreen(route: String) {
        mutableScreenRequests.tryEmit(route)
    }

    fun openFromNotification(conversationId: String) {
        mutableOpenRequests.tryEmit(conversationId)
    }

    private fun announceFinished(before: AppState, message: StreamMessage) {
        val platform = platform ?: return

        if (message !is StreamMessage.ConversationChanged) {
            return
        }

        val updated = message.conversation
        val previous = before.conversations[updated.id] ?: return
        val flagged = previous.flaggedAt == null && updated.flaggedAt != null
        val addedItem = updated.actionItems.firstOrNull { added -> previous.actionItems.none { it.id == added.id } }

        val queued = !before.queues[updated.id].isNullOrEmpty()

        val finished = finishedWording(updated.status).takeIf { previous.status == ConversationStatus.Working && updated.sideKind == null && !queued && !updated.inSwarm }
        val outcome = if (flagged) updated.flagReason else addedItem?.text ?: finished

        if (outcome == null) {
            return
        }

        if (updated.id == viewing && platform.windowFocused()) {
            return
        }

        val node = before.nodes[updated.nodeId]?.name
        val wantsSound = platform.loadPreference(NotifySoundPreference) != false.toString()

        val ping = updated.assistantId != null
        val title = updated.assistantId?.let { before.assistants[it]?.name } ?: updated.title

        val closed = hoursView().closed(updated.groupId)

        if (if (ping) wellness.holdsPings(closed) else wellness.holdsNotifications(closed)) {
            wellness.hold(HeldNotification(title, updated.id, updated.groupId), ping)

            return
        }

        if (platform.loadPreference(NotifyFinishedPreference) != false.toString()) {
            platform.notify(title, listOfNotNull(outcome, node).joinToString(" · "), updated.id, wantsSound)
        }

        if (wantsSound) {
            platform.chime()
        }
    }

    fun stop() {
        streaming?.cancel()
        streaming = null
    }

    fun reconnect() {
        if (streaming == null) {
            return
        }

        val connected = state.value.connected
        val healthy = connected && lastHeardAt.elapsedNow().inWholeMilliseconds < RecentlyHeardMillis
        val connecting = !connected && connectAttemptedAt.elapsedNow().inWholeMilliseconds < RecentConnectAttemptMillis

        if (healthy || connecting) {
            return
        }

        stop()
        start()
    }

    suspend fun refresh() {
        refreshExperiments()
        wellness.load()
        speech.load()
        val page = api.conversationPage()
        val nodes = api.nodes()

        mutableState.update { it.copy(conversations = merged(it.conversations, page.conversations), nextConversations = page.next, settledCount = page.counts?.settled, nodes = nodes.associateBy { n -> n.id }) }
    }

    private var loadingMoreConversations = false

    fun loadMoreConversations() {
        val next = state.value.nextConversations ?: return

        if (loadingMoreConversations) {
            return
        }

        loadingMoreConversations = true
        act {
            try {
                val page = api.conversationPage(cursor = next)
                mutableState.update { it.copy(conversations = merged(it.conversations, page.conversations), nextConversations = page.next) }
            } finally {
                loadingMoreConversations = false
            }
        }
    }

    fun loadConversationsWhere(parent: String? = null, assistant: String? = null, query: String? = null, status: String? = null, limit: Int? = null) {
        act {
            val found = api.conversationsWhere(parent = parent, assistant = assistant, query = query, status = status, limit = limit)
            mutableState.update { it.copy(conversations = merged(it.conversations, found)) }
        }
    }

    suspend fun loadConversationWithAncestors(id: String) {
        var next: String? = id

        while (next != null && next !in state.value.conversations) {
            val loaded = api.conversation(next)
            mutableState.update { it.copy(conversations = merged(it.conversations, listOf(loaded))) }
            next = loaded.parentId
        }
    }

    private fun merged(held: Map<String, Conversation>, loaded: List<Conversation>): Map<String, Conversation> =
        held + loaded.associate { c -> c.id to (held[c.id]?.takeIf { kept -> kept.updatedAt > c.updatedAt } ?: c) }

    private fun cacheConversations(listed: List<Conversation>) {
        platform?.savePreference(ConversationCachePreference, MyceliumJson.encodeToString(listed))
    }

    private fun cachedConversations(): List<Conversation> =
        platform?.loadPreference(ConversationCachePreference)?.let { runCatching { MyceliumJson.decodeFromString<List<Conversation>>(it) }.getOrNull() }.orEmpty()

    private fun keepOutbox(outbox: Map<String, List<Outgoing>>) {
        val kept = outbox.mapValues { (_, waiting) -> waiting.filter { it.files.isEmpty() } }.filterValues { it.isNotEmpty() }

        platform?.savePreference(OutboxPreference, MyceliumJson.encodeToString(kept))
    }

    private fun keptOutbox(): Map<String, List<Outgoing>> {
        val stored = platform?.loadPreference(OutboxPreference) ?: return emptyMap()
        val kept = runCatching { MyceliumJson.decodeFromString<Map<String, List<Outgoing>>>(stored) }.getOrNull().orEmpty()

        return kept.mapValues { (_, waiting) -> waiting.map { it.copy(failure = it.failure ?: Offline) } }
    }

    private fun updateOutbox(change: (Map<String, List<Outgoing>>) -> Map<String, List<Outgoing>>) {
        val updated = mutableState.updateAndGet { it.copy(outbox = change(it.outbox)) }

        keepOutbox(updated.outbox)
    }

    private fun Map<String, List<Outgoing>>.replacing(target: String, clientId: String, change: (Outgoing) -> Outgoing?): Map<String, List<Outgoing>> =
        this + (target to this[target].orEmpty().mapNotNull { if (it.clientId == clientId) change(it) else it })

    private fun deliver(target: String, outgoing: Outgoing, settled: () -> Unit = {}) {
        var takingOver = state.value.conversations[target]?.takeIf { it.managedBy != null }

        takingOver?.let { managed -> mutableState.update { it.copy(conversations = it.conversations + (target to managed.copy(managedBy = null, swarmMember = false, flaggedAt = null, flagReason = null))) } }
        scope.launch {
            try {
                if (takingOver != null) {
                    val taken = api.patchConversation(target, PatchConversationRequest(takeOver = true))

                    takingOver = null
                    mutableState.update { it.copy(conversations = it.conversations + (target to taken)) }
                }

                if (outgoing.assistant) {
                    reusingIdAfterDroppedConnection { api.promptAssistant(target, outgoing.text, outgoing.clientId, outgoing.model, outgoing.nodeId) }
                    updateOutbox { it.replacing(target, outgoing.clientId) { null } }
                    refreshAssistants()
                } else {
                    val attachments = outgoing.files.map { file -> api.uploadAttachment(target, file.name, file.mediaType, file.bytes) }
                    val queuedNotice = reusingIdAfterDroppedConnection { api.sendPrompt(target, outgoing.text, attachments, clientId = outgoing.clientId) }

                    if (queuedNotice != null) {
                        mutableProblem.value = queuedNotice
                    }
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                val reason = if (failure is ApiException && failure !is ConnectionLost) failure.message else Offline

                takingOver?.let { managed ->
                    mutableState.update { current ->
                        val latest = current.conversations[target] ?: managed

                        current.copy(conversations = current.conversations + (target to latest.copy(managedBy = managed.managedBy, swarmMember = managed.swarmMember, flaggedAt = managed.flaggedAt, flagReason = managed.flagReason)))
                    }
                }

                updateOutbox { it.replacing(target, outgoing.clientId) { held -> held.copy(failure = reason) } }
            } finally {
                settled()
            }
        }
    }

    fun retry(target: String, clientId: String) {
        val outgoing = state.value.outbox[target].orEmpty().firstOrNull { it.clientId == clientId } ?: return

        updateOutbox { it.replacing(target, clientId) { held -> held.copy(failure = null) } }
        deliver(target, outgoing.copy(failure = null))
    }

    fun discard(target: String, clientId: String) {
        updateOutbox { it.replacing(target, clientId) { null }.filterValues { waiting -> waiting.isNotEmpty() } }
    }

    fun moveQueued(conversationId: String, queueId: String, index: Int) {
        changeQueue(conversationId, queueId, "Not moved.", { movedTo(it, queueId, index) }) { api.moveQueued(conversationId, queueId, index) }
    }

    fun removeQueued(conversationId: String, queueId: String) {
        changeQueue(conversationId, queueId, "Not removed.", { queue -> queue.filterNot { it.id == queueId } }) { api.removeQueued(conversationId, queueId) }
    }

    fun sendQueuedNow(conversationId: String, queueId: String) {
        changeQueue(conversationId, queueId, "Not sent.", { queue -> queue.filterNot { it.id == queueId } }) { api.sendQueuedNow(conversationId, queueId) }
    }

    private fun changeQueue(conversationId: String, queueId: String, refused: String, change: (List<QueuedPrompt>) -> List<QueuedPrompt>, request: suspend () -> Unit) {
        val before = state.value.queues[conversationId].orEmpty()

        mutableState.update { it.copy(queues = it.queues + (conversationId to change(before)), queueFailures = it.queueFailures - queueId) }
        scope.launch {
            try {
                request()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                val reason = (failure as? ApiException)?.message ?: ControlPlaneUnreachable
                val retry = { changeQueue(conversationId, queueId, refused, change, request) }

                mutableState.update { it.copy(queues = it.queues + (conversationId to before), queueFailures = it.queueFailures + (queueId to QueueFailure("$refused $reason", retry))) }
            }
        }
    }

    fun dismissSecretRequest(assistantId: String, name: String) {
        val key = "$assistantId/$name"
        val assistant = state.value.assistants[assistantId] ?: return
        val request = assistant.secrets.firstOrNull { it.name == name } ?: return

        mutableState.update { current ->
            val latest = current.assistants[assistantId] ?: assistant

            current.copy(assistants = current.assistants + (assistantId to latest.copy(secrets = latest.secrets.filterNot { it.name == name })), secretRequestFailures = current.secretRequestFailures - key)
        }
        scope.launch {
            try {
                api.deleteAssistantSecret(assistantId, name)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (gone: ApiException) {
                if (gone.status != 404) {
                    restoreSecretRequest(assistantId, request, "Not dismissed. ${gone.message}")
                }
            } catch (_: Exception) {
                restoreSecretRequest(assistantId, request, "Not dismissed. $ControlPlaneUnreachable")
            }
        }
    }

    private fun restoreSecretRequest(assistantId: String, request: AssistantSecret, reason: String) {
        mutableState.update { current ->
            val assistant = current.assistants[assistantId] ?: return@update current
            val restored = assistant.copy(secrets = assistant.secrets.filterNot { it.name == request.name } + request)

            current.copy(assistants = current.assistants + (assistantId to restored), secretRequestFailures = current.secretRequestFailures + ("$assistantId/${request.name}" to QueueFailure(reason) { dismissSecretRequest(assistantId, request.name) }))
        }
    }

    private fun resendOffline() {
        for ((target, waiting) in state.value.outbox) {
            for (outgoing in waiting.filter { it.failure == Offline }) {
                retry(target, outgoing.clientId)
            }
        }
    }

    suspend fun refreshNodes() {
        val nodes = api.nodes()

        mutableState.update { it.copy(nodes = nodes.associateBy { n -> n.id }) }
    }

    suspend fun refreshExperiments() {
        val experiments = orNull { api.experiments() } ?: Experiments()

        mutableState.update { it.copy(experiments = experiments) }
    }

    fun updateExperiments(change: (Experiments) -> Experiments) {
        act {
            experimentsLock.withLock {
                val before = state.value.experiments
                val changed = change(before)

                mutableState.update { it.copy(experiments = changed) }

                try {
                    val saved = api.saveExperiments(changed)

                    mutableState.update { it.copy(experiments = saved) }
                } catch (failure: Exception) {
                    mutableState.update { it.copy(experiments = before) }
                    throw failure
                }
            }
        }
    }

    suspend fun refreshSwarmSettings() {
        val settings = api.swarmSettings()

        mutableState.update { it.copy(swarmSettings = settings) }
    }

    fun updateSwarmSettings(change: (SwarmSettings) -> SwarmSettings) {
        act {
            swarmSettingsLock.withLock {
                val before = state.value.swarmSettings ?: return@withLock
                val changed = change(before)

                mutableState.update { it.copy(swarmSettings = changed) }

                try {
                    val saved = api.putSwarmSettings(changed)

                    mutableState.update { it.copy(swarmSettings = saved) }
                } catch (failure: Exception) {
                    mutableState.update { it.copy(swarmSettings = before) }
                    throw failure
                }
            }
        }
    }

    suspend fun watchNode(id: String) {
        val watched = try {
            api.watchNode(id)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            return
        }

        mutableState.update {
            val held = it.resources[id]

            it.copy(resources = it.resources + (id to NodeResources(watched.latest ?: held?.latest, watched.history.ifEmpty { held?.history.orEmpty() })))
        }
    }

    suspend fun refreshProjects() {
        val projects = api.projects()

        mutableState.update { it.copy(projects = projects.associateBy { p -> p.id }) }
    }

    suspend fun refreshGroups() {
        val groups = api.groups()

        mutableState.update { it.copy(groups = groups.associateBy { group -> group.id }) }
    }

    suspend fun saveGroupHours(id: String, hours: Hours) {
        val group = api.saveGroupHours(id, hours)

        mutableState.update { it.copy(groups = it.groups + (group.id to group)) }
    }

    suspend fun openGroupOutOfHours(id: String, reason: String) {
        api.openGroup(id, reason)
        refreshGroups()
        wellness.reload()
    }

    suspend fun closeGroupOpening(id: String) {
        api.closeGroupOpening(id)
        refreshGroups()
        wellness.reload()
    }

    fun hoursView(now: Instant = Clock.System.now()): HoursView = hoursViewOf(wellness.state.value.settings, state.value.joinableGroups, now, localTimeOf(platform, now))

    suspend fun refreshMemoryBanks() {
        val banks = orNull { api.memoryBanks() } ?: return

        mutableState.update { it.copy(memoryBanks = banks.associateBy { bank -> bank.id }) }
    }

    suspend fun loadAssistants() {
        val assistants = api.assistants()

        mutableState.update { it.copy(assistants = assistants.associateBy { assistant -> assistant.id }) }
    }

    suspend fun refreshAssistants() {
        val assistants = orNull { api.assistants() } ?: return

        mutableState.update { it.copy(assistants = assistants.associateBy { assistant -> assistant.id }) }
    }

    suspend fun agentSettings(): mycelium.api.AgentSettings? = orNull { api.agentSettings() }

    suspend fun accountPrices(): List<mycelium.api.AccountPrice>? = orNull { api.accountPrices() }

    suspend fun refreshAssistantActions(assistantId: String) {
        val actions = orNull { api.assistantActions(assistantId) } ?: return

        mutableState.update { it.copy(assistantActions = it.assistantActions + (assistantId to actions)) }
    }

    private val swarmUsageChanges = MutableSharedFlow<Unit>(extraBufferCapacity = 1, onBufferOverflow = BufferOverflow.DROP_OLDEST)
    private var swarmRefreshing = false
    private var swarmStale = false

    suspend fun refreshSwarm() {
        val swarm = api.swarm()

        mutableState.update { it.copy(swarm = swarm) }
    }

    suspend fun refreshSwarmPosts() {
        val posts = api.swarmPosts()

        mutableState.update { current -> current.copy(swarmPosts = posts.fold(current.swarmPosts.filter { it.id.startsWith(PendingSwarmPost) }) { list, post -> withSwarmPost(list, post) }) }
    }

    suspend fun refreshSwarmUsage() {
        val usage = api.swarmUsage()

        mutableState.update { it.copy(swarmUsage = usage) }
    }

    suspend fun followSwarmUsage(): Unit = coroutineScope {
        load { refreshSwarmUsage() }

        launch {
            state.map { swarmTokensAMinute(it.swarmUsage).isNotEmpty() }.distinctUntilChanged().collectLatest { writing ->
                while (writing) {
                    delay(TokenRateRefreshMillis)
                    orNull { refreshSwarmUsage() }
                }
            }
        }

        swarmUsageChanges.collect { orNull { refreshSwarmUsage() } }
    }

    private val mutableSwarmMoment = MutableStateFlow<Long?>(null)
    val swarmMoment: StateFlow<Long?> = mutableSwarmMoment

    suspend fun openSwarmHistory() {
        val known = state.value.swarmHistory?.let { Instant.parse(it.until).toEpochMilliseconds() }
        mutableSwarmMoment.update { it ?: known }

        val history = api.swarmHistory()

        mutableSwarmMoment.update { chosen -> chosen?.takeIf { it != known } ?: Instant.parse(history.until).toEpochMilliseconds() }
        mutableState.update { it.copy(swarmHistory = history) }
    }

    fun showSwarmAt(moment: Long) {
        mutableSwarmMoment.update { it?.let { moment } }
    }

    fun closeSwarmHistory() {
        mutableSwarmMoment.value = null
    }

    suspend fun loadOlderSwarmPosts() {
        val oldest = state.value.swarmPosts.lastOrNull { !it.id.startsWith(PendingSwarmPost) } ?: return
        val older = api.swarmPosts(before = oldest.createdAt)

        mutableState.update { current -> current.copy(swarmPosts = older.fold(current.swarmPosts) { list, post -> withSwarmPost(list, post) }) }
    }

    private fun swarmChanged() {
        if (swarmRefreshing) {
            swarmStale = true

            return
        }

        swarmRefreshing = true
        scope.launch {
            try {
                do {
                    swarmStale = false
                    orNull { refreshSwarm() }
                } while (swarmStale)
            } finally {
                swarmRefreshing = false
            }
        }
    }

    fun postToSwarm(text: String, groupId: String?) {
        val body = text.trim()

        if (body.isEmpty()) {
            return
        }

        val pending = SwarmPost(
            id = "$PendingSwarmPost${newClientId()}",
            authorKind = "person",
            authorName = "You",
            groupId = groupId,
            groupName = groupId?.let { state.value.groups[it]?.name },
            text = body,
            createdAt = Clock.System.now().toString(),
        )

        mutableState.update { it.copy(swarmPosts = withSwarmPost(it.swarmPosts, pending), swarmPostFailure = null) }
        scope.launch {
            val failure = try {
                val posted = api.postToSwarm(NewSwarmPost(body, groupId))

                mutableState.update { current -> current.copy(swarmPosts = withSwarmPost(current.swarmPosts.filterNot { it.id == pending.id }, posted)) }
                null
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (refused: ApiException) {
                refused.message
            } catch (_: Exception) {
                ControlPlaneUnreachable
            }

            if (failure != null) {
                mutableState.update { current ->
                    current.copy(swarmPosts = current.swarmPosts.filterNot { it.id == pending.id }, swarmPostFailure = QueueFailure("Not posted. $failure") { postToSwarm(body, groupId) })
                }
            }
        }
    }

    fun stopSwarmAgent(agentId: String) {
        val agent = state.value.swarm?.agents?.firstOrNull { it.id == agentId } ?: return

        setSwarmAgent(agent.copy(status = "idle", doing = null), failure = null)
        scope.launch {
            val failure = refusalOf { api.stopSwarmAgent(agentId) }

            if (failure != null) {
                setSwarmAgent(agent, QueueFailure("Not stopped. $failure") { stopSwarmAgent(agentId) })
            }
        }
    }

    private fun setSwarmAgent(agent: SwarmAgent, failure: QueueFailure?) {
        mutableState.update { current ->
            val swarm = current.swarm ?: return@update current
            val failures = if (failure == null) current.swarmStopFailures - agent.id else current.swarmStopFailures + (agent.id to failure)

            current.copy(swarm = swarm.copy(agents = swarm.agents.map { if (it.id == agent.id) agent else it }), swarmStopFailures = failures)
        }
    }

    suspend fun createOverseer() {
        val overseer = api.createOverseer()

        mutableState.update { it.copy(assistants = it.assistants + (overseer.id to overseer)) }
        refreshSwarm()
    }

    suspend fun refreshDuty(assistantId: String) {
        val duty = orNull { api.duty(assistantId) }
        val results = orNull { api.dutyResults(assistantId) }.orEmpty()

        mutableState.update { state ->
            val duties = if (duty == null) state.duties - assistantId else state.duties + (assistantId to duty)

            state.copy(duties = duties, dutyResults = state.dutyResults + (assistantId to results))
        }
    }

    suspend fun setDuty(assistantId: String, change: suspend () -> Duty) {
        val duty = change()

        mutableState.update { it.copy(duties = it.duties + (assistantId to duty)) }
    }

    fun changeDuty(holderId: String, refusal: String, expected: Duty?, change: suspend () -> Duty?) {
        val before = state.value.duties[holderId]

        showDuty(holderId, expected, failure = null)
        scope.launch {
            val failure = refusalOf { showDuty(holderId, change(), failure = null) }

            if (failure != null) {
                showDuty(holderId, before, QueueFailure("$refusal $failure") { changeDuty(holderId, refusal, expected, change) })
            }
        }
    }

    private fun showDuty(holderId: String, duty: Duty?, failure: QueueFailure?) {
        mutableState.update { current ->
            val duties = if (duty == null) current.duties - holderId else current.duties + (holderId to duty)
            val failures = if (failure == null) current.dutyFailures - holderId else current.dutyFailures + (holderId to failure)

            current.copy(duties = duties, dutyFailures = failures)
        }
    }

    private suspend fun refusalOf(change: suspend () -> Unit): String? = try {
        change()
        null
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (refused: ApiException) {
        refused.message
    } catch (_: Exception) {
        ControlPlaneUnreachable
    }

    suspend fun refreshActionProposals(assistantId: String) {
        val proposals = orNull { api.actionProposals(assistantId) } ?: return

        mutableState.update { it.copy(actionProposals = it.actionProposals + proposals.associateBy { proposal -> proposal.id }) }
    }

    suspend fun refreshFeed() {
        val feed = orNull { api.inboxFeed() } ?: return

        mutableState.update { it.copy(feedPosts = mergedFeed(feed.posts, it.feedPosts)) }
    }

    suspend fun refreshGroupIssues() {
        val issues = api.groupIssues()

        mutableState.update { state -> state.copy(groupIssues = issues.associateBy { it.id } + state.groupIssues.filterKeys { it.startsWith(PendingPrefix) }) }
    }

    suspend fun refreshGroupIssue(id: String) {
        val detail = api.groupIssue(id)

        mutableState.update { it.copy(groupIssues = it.groupIssues + (id to detail.issue), issueEntries = it.issueEntries + (id to detail.entries), issueReplies = it.issueReplies + (id to detail.replying)) }
    }

    fun markIssueRead(issue: GroupIssue) {
        if (!issue.unread || issue.id.startsWith(PendingPrefix)) {
            return
        }

        mutableState.update { it.copy(groupIssues = it.groupIssues + (issue.id to issue.copy(unread = false))) }
        scope.launch { orNull { api.readGroupIssue(issue.id) } }
    }

    fun markIssuesRead(issues: List<GroupIssue>) {
        val unread = issues.filter { it.unread && !it.id.startsWith(PendingPrefix) }

        if (unread.isEmpty()) {
            return
        }

        mutableState.update { state -> state.copy(groupIssues = state.groupIssues + unread.associate { it.id to it.copy(unread = false) }) }
        act {
            val read = api.readGroupIssues(unread.map { it.id })
            mutableState.update { state -> state.copy(groupIssues = state.groupIssues + read.associateBy { it.id }) }
        }
    }

    private fun issueAction(verb: RowVerb, key: String, issue: GroupIssue, apply: (AppState) -> AppState, request: suspend () -> Unit) {
        rowActions.run(verb, mapOf(key to "#${issue.number} ${issue.title}"), noun = "issue") {
            val before = mutableState.value
            mutableState.update(apply)

            try {
                request()
            } catch (failure: Exception) {
                mutableState.update { it.restoringIssue(before, issue.id, key) }

                throw failure
            }
        }
    }

    suspend fun refreshIssueDraft() {
        val edits = issueDraftEdits
        val saved = api.groupIssueDraft()

        if (edits == issueDraftEdits) {
            mutableState.update { it.copy(issueDraft = saved) }
        }
    }

    fun editIssueDraft(change: (GroupIssueDraft) -> GroupIssueDraft) {
        val before = mutableState.value.issueDraft
        val draft = mutableState.updateAndGet { it.copy(issueDraft = change(it.issueDraft)) }.issueDraft

        if (draft == before) {
            return
        }

        val edit = ++issueDraftEdits
        issueDraftSave?.cancel()
        issueDraftSave = scope.launch {
            delay(IssueDraftSaveDelay)
            act {
                issueDraftLock.withLock {
                    if (edit == issueDraftEdits) {
                        api.saveGroupIssueDraft(draft)
                    }
                }
            }
        }
    }

    fun discardIssueDraft() {
        issueDraftEdits++
        issueDraftSave?.cancel()
        mutableState.update { it.copy(issueDraft = GroupIssueDraft()) }
        act { issueDraftLock.withLock { api.discardGroupIssueDraft() } }
    }

    fun showIssueComposer(view: IssueComposerView) {
        mutableState.update { it.copy(issueComposer = view) }
    }

    fun openIssue(groupId: String, title: String, body: String, labels: List<String>, projectId: String?, typeId: String?, next: GroupIssueDraft = GroupIssueDraft(), onOpened: (String) -> Unit) {
        val key = PendingPrefix + newClientId()
        val now = Clock.System.now().toString()
        val draft = GroupIssue(key, groupId, 0, title.trim(), body, labels = labels, projectId = projectId, typeId = typeId, createdAt = now, updatedAt = now)
        val unsent = mutableState.value.issueDraft

        issueDraftEdits++
        issueDraftSave?.cancel()
        onOpened(key)
        rowActions.run(RowVerb.Open, mapOf(key to title.trim()), noun = "issue") {
            mutableState.update { it.copy(groupIssues = it.groupIssues + (key to draft), issueEntries = it.issueEntries + (key to emptyList()), issueDraft = next) }

            try {
                val opened = api.createGroupIssue(CreateGroupIssueRequest(groupId, title.trim(), body, labels, projectId, typeId))

                mutableState.update {
                    it.copy(
                        groupIssues = it.groupIssues - key + (opened.id to opened),
                        issueEntries = it.issueEntries - key + (opened.id to it.issueEntries[opened.id].orEmpty()),
                        issueRedirects = it.issueRedirects + (key to opened.id),
                    )
                }

                val following = mutableState.value.issueDraft

                if (following != GroupIssueDraft()) {
                    act { issueDraftLock.withLock { api.saveGroupIssueDraft(following) } }
                }
            } catch (failure: Exception) {
                mutableState.update { it.copy(groupIssues = it.groupIssues - key, issueEntries = it.issueEntries - key) }
                editIssueDraft { unsent }

                throw failure
            }
        }
    }

    suspend fun createIssue(request: CreateGroupIssueRequest): GroupIssue {
        val opened = api.createGroupIssue(request)

        mutableState.update { it.copy(groupIssues = it.groupIssues + (opened.id to opened)) }

        return opened
    }

    fun updateIssue(issue: GroupIssue, request: UpdateGroupIssueRequest, verb: RowVerb = RowVerb.Update) {
        val changed = issue.copy(
            title = request.title ?: issue.title,
            body = request.body ?: issue.body,
            open = request.open ?: issue.open,
            status = request.status ?: issue.status,
            labels = request.labels ?: issue.labels,
            typeId = request.typeId ?: issue.typeId,
            collapsed = request.collapsed ?: issue.collapsed,
            pinnedAt = when (request.pinned) {
                null -> issue.pinnedAt
                true -> issue.pinnedAt ?: Clock.System.now().toString()
                false -> null
            },
        )

        issueAction(verb, issue.id, issue, { it.copy(groupIssues = it.groupIssues + (issue.id to changed)) }) {
            val updated = api.updateGroupIssue(issue.id, request)
            mutableState.update { it.copy(groupIssues = it.groupIssues + (updated.id to updated)) }
        }
    }

    fun setIssueOpen(issue: GroupIssue, open: Boolean) = updateIssue(issue, UpdateGroupIssueRequest(open = open), if (open) RowVerb.Reopen else RowVerb.Close)

    fun setIssuePinned(issue: GroupIssue, pinned: Boolean) = updateIssue(issue, UpdateGroupIssueRequest(pinned = pinned), if (pinned) RowVerb.Pin else RowVerb.Unpin)

    fun setIssueCollapsed(issue: GroupIssue, collapsed: Boolean) = updateIssue(issue, UpdateGroupIssueRequest(collapsed = collapsed))

    fun linkIssue(issue: GroupIssue, relation: IssueRelation, other: GroupIssue) {
        issueAction(RowVerb.Update, issue.id, issue, { it }) {
            val linked = api.linkGroupIssue(issue.id, relation, other.id)
            mutableState.update { it.copy(groupIssues = it.groupIssues + (linked.id to linked)) }
        }
    }

    fun unlinkIssue(issue: GroupIssue, relation: IssueRelation, otherId: String) {
        issueAction(RowVerb.Update, issue.id, issue, { it }) {
            val unlinked = api.unlinkGroupIssue(issue.id, relation, otherId)
            mutableState.update { it.copy(groupIssues = it.groupIssues + (unlinked.id to unlinked)) }
        }
    }

    suspend fun refreshIssueTypes() {
        val types = api.issueTypes()

        mutableState.update { it.copy(issueTypes = types.groupBy { type -> type.groupId }) }
    }

    suspend fun createIssueType(groupId: String, name: String, colour: String) {
        api.createIssueType(CreateIssueTypeRequest(groupId, name.trim(), colour))
        refreshIssueTypes()
    }

    suspend fun updateIssueType(type: IssueType, name: String? = null, colour: String? = null) {
        api.updateIssueType(type.id, UpdateIssueTypeRequest(name?.trim(), colour))
        refreshIssueTypes()
    }

    suspend fun orderIssueTypes(groupId: String, ids: List<String>) {
        val ordered = api.orderIssueTypes(groupId, ids)

        mutableState.update { it.copy(issueTypes = it.issueTypes + (groupId to ordered)) }
    }

    suspend fun deleteIssueType(type: IssueType, moveTo: String?) {
        api.deleteIssueType(type.id, moveTo)
        refreshIssueTypes()
    }

    suspend fun refreshIssueViews() {
        val views = api.issueViews()

        mutableState.update { it.copy(issueViews = views) }
    }

    private fun issueViewAction(verb: RowVerb, key: String, name: String, apply: (List<IssueView>) -> List<IssueView>, undo: (List<IssueView>) -> List<IssueView>, request: suspend () -> Unit) {
        rowActions.run(verb, mapOf(key to name), noun = "view") {
            mutableState.update { it.copy(issueViews = apply(it.issueViews)) }

            try {
                request()
            } catch (failure: Exception) {
                mutableState.update { it.copy(issueViews = undo(it.issueViews)) }

                throw failure
            }
        }
    }

    fun saveIssueView(name: String, query: String, position: Int? = null) {
        val key = PendingPrefix + newClientId()
        val shown = IssueView(key, name.trim(), query.trim(), position ?: ((mutableState.value.issueViews.maxOfOrNull { it.position } ?: -1) + 1))

        issueViewAction(RowVerb.Update, key, shown.name, { views -> views + shown }, { views -> views.filterNot { it.id == key } }) {
            val saved = api.createIssueView(CreateIssueViewRequest(shown.name, shown.query, position))

            mutableState.update { state -> state.copy(issueViews = state.issueViews.filterNot { it.id == key || it.id == saved.id } + saved) }
        }
    }

    fun updateIssueView(view: IssueView, name: String? = null, query: String? = null) {
        val changed = view.copy(name = name?.trim() ?: view.name, query = query?.trim() ?: view.query)

        issueViewAction(RowVerb.Update, view.id, view.name, { views -> views.map { if (it.id == view.id) changed else it } }, { views -> views.map { if (it.id == view.id) view else it } }) {
            api.updateIssueView(view.id, UpdateIssueViewRequest(name?.trim(), query?.trim()))
        }
    }

    fun deleteIssueView(view: IssueView) {
        issueViewAction(RowVerb.Delete, view.id, view.name, { views -> views.filterNot { it.id == view.id } }, { views -> views + view }) {
            api.deleteIssueView(view.id)
        }
        rowActions.offerUndo("Deleted view ${view.name}") { saveIssueView(view.name, view.query, view.position) }
    }

    fun deleteIssue(issue: GroupIssue, onDeleted: () -> Unit) {
        onDeleted()
        issueAction(RowVerb.Delete, issue.id, issue, { it.copy(groupIssues = it.groupIssues - issue.id, issueEntries = it.issueEntries - issue.id) }) {
            api.deleteGroupIssue(issue.id)
        }
    }

    fun commentOnIssue(issue: GroupIssue, body: String) {
        val key = PendingPrefix + newClientId()
        val draft = IssueEntry(key, issue.id, IssueEntryKind.Comment, body = body, createdAt = Clock.System.now().toString())

        issueAction(RowVerb.Comment, key, issue, { it.copy(issueEntries = it.issueEntries + (issue.id to it.issueEntries[issue.id].orEmpty() + draft)) }) {
            val posted = api.commentOnIssue(issue.id, body)
            mutableState.update { state -> state.copy(issueEntries = state.issueEntries + (issue.id to state.issueEntries[issue.id].orEmpty().filter { it.id != key })).withIssueEntry(posted) }
        }
    }

    fun editIssueComment(issue: GroupIssue, entry: IssueEntry, body: String) {
        issueAction(RowVerb.Update, entry.id, issue, { state -> state.copy(issueEntries = state.issueEntries + (issue.id to state.issueEntries[issue.id].orEmpty().map { if (it.id == entry.id) it.copy(body = body) else it })) }) {
            val edited = api.editIssueComment(issue.id, entry.id, body)
            mutableState.update { it.withIssueEntry(edited) }
        }
    }

    fun deleteIssueComment(issue: GroupIssue, entry: IssueEntry) {
        issueAction(RowVerb.Delete, entry.id, issue, { state -> state.copy(issueEntries = state.issueEntries + (issue.id to state.issueEntries[issue.id].orEmpty().filter { it.id != entry.id })) }) {
            api.deleteIssueComment(issue.id, entry.id)
        }
    }

    suspend fun uploadIssueFile(file: PickedFile, onProgress: (Int) -> Unit): String {
        val uploaded = api.uploadIssueFile(file.name, file.mediaType, file.bytes, onProgress)

        return if (isImage(uploaded.mediaType) && uploaded.mediaType != "image/svg+xml") imageMarkdown(file.name, uploaded.sha256) else fileMarkdown(file.name, uploaded.sha256, uploaded.mediaType, uploaded.size)
    }

    suspend fun refreshAssistantChanges() {
        val changes = orNull { api.assistantChanges() } ?: return

        mutableState.update { it.copy(assistantChanges = it.assistantChanges + changes.associateBy { change -> change.id }) }
    }

    fun approveAssistantChange(change: mycelium.api.AssistantChange) = decideAssistantChange(change, "approved", if (change.kind == "duty") "Not approved." else "Not created.") {
        api.approveAssistantChange(change.id)
    }

    fun declineAssistantChange(change: mycelium.api.AssistantChange) = decideAssistantChange(change, "declined", "Not declined.") {
        api.declineAssistantChange(change.id)
    }

    private fun decideAssistantChange(change: mycelium.api.AssistantChange, decided: String, refusal: String, decide: suspend () -> mycelium.api.AssistantChange) {
        setAssistantChange(change.copy(state = decided), failure = null)
        scope.launch {
            val failure = try {
                setAssistantChange(decide(), failure = null)
                null
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (refused: ApiException) {
                refused.message.takeIf { refused.code != ChangeDecided }
            } catch (_: Exception) {
                ControlPlaneUnreachable
            }

            if (failure != null) {
                setAssistantChange(change, QueueFailure("$refusal $failure") { decideAssistantChange(change, decided, refusal, decide) })
            } else {
                refreshAssistantChanges()
                orNull { refreshAssistants() }
            }
        }
    }

    private fun setAssistantChange(change: mycelium.api.AssistantChange, failure: QueueFailure?) {
        mutableState.update {
            val failures = if (failure == null) it.assistantChangeFailures - change.id else it.assistantChangeFailures + (change.id to failure)

            it.copy(assistantChanges = it.assistantChanges + (change.id to change), assistantChangeFailures = failures)
        }
    }

    suspend fun createAssistant(request: mycelium.api.CreateAssistantRequest): mycelium.api.Assistant {
        val assistant = api.createAssistant(request)

        mutableState.update { it.copy(assistants = it.assistants + (assistant.id to assistant)) }

        return assistant
    }

    suspend fun patchAssistant(assistant: mycelium.api.Assistant, request: mycelium.api.PatchAssistantRequest): mycelium.api.Assistant = keepAssistant(api.patchAssistant(assistant.id, request))

    suspend fun uploadAssistantAvatar(assistant: mycelium.api.Assistant, mediaType: String, bytes: ByteArray): mycelium.api.Assistant = keepAssistant(api.uploadAssistantAvatar(assistant.id, mediaType, bytes))

    private fun keepAssistant(changed: mycelium.api.Assistant): mycelium.api.Assistant {
        mutableState.update { it.copy(assistants = it.assistants + (changed.id to changed)) }

        return changed
    }

    fun promptAssistant(assistant: mycelium.api.Assistant, text: String, model: mycelium.api.ModelChoice? = null, nodeId: String? = null) {
        val prompt = text.trim()
        val sending = assistant.id to prompt
        val alreadyInFlight = sendsInFlight.getAndUpdate { it + sending }

        if (sending in alreadyInFlight) {
            return
        }

        val outgoing = Outgoing(newClientId(), prompt, assistant = true, model = model, nodeId = nodeId)

        updateOutbox { it + (assistant.id to it[assistant.id].orEmpty() + outgoing) }
        deliver(assistant.id, outgoing) { sendsInFlight.update { it - sending } }
    }

    fun clearAssistant(assistant: mycelium.api.Assistant) {
        act {
            val cleared = api.clearAssistant(assistant.id)

            mutableState.update { it.copy(assistants = it.assistants + (cleared.id to cleared)) }
        }
    }

    suspend fun createProject(request: CreateProjectRequest): Project {
        val project = try {
            api.createProject(request)
        } catch (failure: CancellationException) {
            throw failure
        } catch (failure: Exception) {
            val unanswered = failure !is ApiException || (failure.status >= 500 && failure.code == "unknown")

            if (!unanswered || request.repository == null) {
                throw failure
            }

            awaitProjectOf(request) ?: throw failure
        }

        mutableState.update { it.copy(projects = it.projects + (project.id to project)) }

        return project
    }

    private suspend fun awaitProjectOf(request: CreateProjectRequest): Project? = withTimeoutOrNull(CloneWaitMillis) {
        var found: Project? = null

        while (found == null) {
            found = runCatching { api.projects() }.getOrNull()?.firstOrNull { it.nodeId == request.nodeId && it.repository == request.repository }

            if (found == null) {
                delay(ClonePollMillis)
            }
        }

        found
    }

    suspend fun createDirectory(nodeId: String, path: String, name: String): DirectoryEntry = api.createDirectory(nodeId, path, name)

    suspend fun directories(nodeId: String, path: String): Directories = api.directories(nodeId, path)

    suspend fun requestMove(conversationId: String, request: MoveRequest): MoveProgress {
        val progress = api.requestMove(conversationId, request)

        mutableState.update { it.copy(moves = it.moves + (conversationId to progress)) }

        return progress
    }

    suspend fun cancelMove(conversationId: String) {
        api.cancelMove(conversationId)

        mutableState.update { held -> held.moves[conversationId]?.let { held.copy(moves = held.moves + (conversationId to it.copy(state = MoveState.Cancelled))) } ?: held }
    }

    suspend fun saveTodos(conversationId: String, todos: List<PlanEntry>, tellAgent: Boolean) {
        val items = todos.map { entry ->
            val status = when (entry.status) {
                PlanStatus.Done -> "completed"
                PlanStatus.Running -> "in_progress"
                PlanStatus.Pending -> "pending"
            }

            TodoItem(entry.content, status, entry.description)
        }

        api.saveTodos(conversationId, SaveTodosRequest(items, tellAgent))
    }

    suspend fun setGoal(conversationId: String, text: String, limits: GoalLimits) {
        val goal = api.setGoal(conversationId, SetGoalRequest(text, limits.tokenBudget, limits.timeLimitSeconds, limits.fiveHourPercent, limits.weeklyPercent, limits.repeatLimit))

        mutableState.update { it.copy(goals = it.goals + (conversationId to goal)) }
    }

    suspend fun pauseGoal(conversationId: String, paused: Boolean) {
        val goal = api.pauseGoal(conversationId, paused)

        mutableState.update { it.copy(goals = it.goals + (conversationId to goal)) }
    }

    suspend fun sendGoalAgain(conversationId: String) {
        val goal = api.sendGoalAgain(conversationId)

        mutableState.update { it.copy(goals = it.goals + (conversationId to goal)) }
    }

    suspend fun nudgeGoal(conversationId: String) {
        val goal = api.nudgeGoal(conversationId)

        mutableState.update { it.copy(goals = it.goals + (conversationId to goal)) }
    }

    suspend fun continueGoal(conversationId: String, note: String?) {
        val goal = api.continueGoal(conversationId, note)

        mutableState.update { it.copy(goals = it.goals + (conversationId to goal)) }
    }

    suspend fun clearGoal(conversationId: String) {
        api.clearGoal(conversationId)

        mutableState.update { it.copy(goals = it.goals - conversationId) }
    }

    suspend fun setProjectGroup(projectId: String, groupId: String?): Project = keepProject(api.setProjectGroup(projectId, groupId))

    suspend fun setProjectIcon(projectId: String, icon: String?): Project = keepProject(api.setProjectIcon(projectId, icon))

    suspend fun setProjectTestCommand(projectId: String, testCommand: String): Project = keepProject(api.setProjectTestCommand(projectId, testCommand))

    suspend fun setProjectSync(projectId: String, limitBytes: Long? = null, leftOut: List<String>? = null): Project = keepProject(api.setProjectSync(projectId, limitBytes, leftOut))

    suspend fun archiveProject(projectId: String, archived: Boolean): Project = keepProject(api.archiveProject(projectId, archived))

    suspend fun removeProject(projectId: String) {
        api.removeProject(projectId)
        mutableState.update { it.copy(projects = it.projects - projectId) }
    }

    suspend fun uploadProjectAvatar(projectId: String, mediaType: String, bytes: ByteArray): Project = keepProject(api.uploadProjectAvatar(projectId, mediaType, bytes))

    suspend fun addCheckout(projectId: String, nodeId: String, path: String? = null, newFolder: String? = null): Project = keepProject(api.checkoutProject(projectId, nodeId, path, newFolder))

    suspend fun removeCheckout(projectId: String, nodeId: String) {
        api.removeCheckout(projectId, nodeId)
        refreshProjects()
    }

    private fun keepProject(project: Project): Project {
        mutableState.update { it.copy(projects = it.projects + (project.id to project)) }

        return project
    }

    suspend fun refreshInstructionProposals() {
        val proposals = api.instructionProposals()

        mutableState.update { it.copy(instructionProposals = proposals.associateBy { proposal -> proposal.id }) }
    }

    suspend fun approveInstructionProposal(proposal: InstructionProposal) {
        val approved = api.approveInstructionProposal(proposal.id)

        mutableState.update { it.copy(instructionProposals = it.instructionProposals + (approved.id to approved)) }
    }

    suspend fun declineInstructionProposal(proposal: InstructionProposal, note: String?, redo: Boolean, notify: Boolean = true) {
        val declined = api.declineInstructionProposal(proposal.id, DeclineInstructionProposalRequest(note?.trim()?.takeIf { it.isNotEmpty() }, redo, notify))

        mutableState.update { it.copy(instructionProposals = it.instructionProposals + (declined.id to declined)) }
    }

    suspend fun refreshConversationConnections() {
        val connections = api.conversationConnections()

        mutableState.update { it.copy(conversationConnections = connections.associateBy { connection -> connection.id }) }
    }

    suspend fun revokeConversationConnection(id: String) {
        api.revokeConversationConnection(id)
        mutableState.update { it.copy(conversationConnections = it.conversationConnections - id) }
    }

    suspend fun refreshGroupConnections() {
        val connections = api.groupConnections()

        mutableState.update { it.copy(groupConnections = connections.associateBy { connection -> connection.id }) }
    }

    suspend fun connectGroups(request: CreateGroupConnectionRequest) {
        val connection = api.connectGroups(request)

        mutableState.update { it.copy(groupConnections = it.groupConnections + (connection.id to connection)) }
    }

    fun setMessenger(connection: GroupConnection, agentId: String?) {
        showMessenger(connection.copy(messengerId = agentId), failure = null)
        scope.launch {
            val failure = refusalOf { showMessenger(api.setMessenger(connection.id, SetMessengerRequest(agentId)), failure = null) }

            if (failure != null) {
                showMessenger(connection, QueueFailure("The messenger was not changed. $failure") { setMessenger(connection, agentId) })
            }
        }
    }

    private fun showMessenger(connection: GroupConnection, failure: QueueFailure?) {
        mutableState.update { current ->
            val failures = if (failure == null) current.messengerFailures - connection.id else current.messengerFailures + (connection.id to failure)

            current.copy(groupConnections = current.groupConnections + (connection.id to connection), messengerFailures = failures)
        }
    }

    suspend fun revokeGroupConnection(id: String) {
        api.revokeGroupConnection(id)
        mutableState.update { it.copy(groupConnections = it.groupConnections - id) }
    }

    suspend fun approveAndConnectMessageProposal(proposal: MessageProposal) {
        decidingMessage {
            val sent = api.approveAndConnectMessageProposal(proposal.id)

            mutableState.update { it.copy(messageProposals = it.messageProposals + (sent.id to sent)) }
            refreshConversationConnections()
        }
    }

    suspend fun approveAndConnectGroupsMessageProposal(proposal: MessageProposal) {
        decidingMessage {
            val sent = api.approveAndConnectGroups(proposal.id)

            mutableState.update { it.copy(messageProposals = it.messageProposals + (sent.id to sent)) }
            refreshGroupConnections()
        }
    }

    suspend fun refreshMessageProposals() {
        val proposals = api.messageProposals()

        mutableState.update { it.copy(messageProposals = proposals.associateBy { proposal -> proposal.id }) }
    }

    private suspend fun decidingMessage(decision: suspend () -> Unit) = refreshingWhenDecided(decision) { refreshMessageProposals() }

    suspend fun approveMessageProposal(proposal: MessageProposal) {
        decidingMessage {
            val sent = api.approveMessageProposal(proposal.id)

            mutableState.update { it.copy(messageProposals = it.messageProposals + (sent.id to sent)) }
        }
    }

    suspend fun declineMessageProposal(proposal: MessageProposal) {
        decidingMessage {
            val declined = api.declineMessageProposal(proposal.id)

            mutableState.update { it.copy(messageProposals = it.messageProposals + (declined.id to declined)) }
        }
    }

    suspend fun refreshStartProposals() {
        val proposals = api.startProposals()

        mutableState.update { it.copy(startProposals = proposals.associateBy { proposal -> proposal.id }) }
    }

    private suspend fun decidingStart(decision: suspend () -> Unit) = refreshingWhenDecided(decision) { refreshStartProposals() }

    private suspend fun refreshingWhenDecided(decision: suspend () -> Unit, refresh: suspend () -> Unit) {
        try {
            decision()
        } catch (decided: ApiException) {
            if (decided.code != ProposalDecided) {
                throw decided
            }

            refresh()
        }
    }

    suspend fun approveStartProposal(proposal: StartProposal, choices: Map<String, StartProposalChoice>) {
        decidingStart {
            val started = api.approveStartProposal(proposal.id, choices)

            mutableState.update { it.copy(startProposals = it.startProposals + (started.id to started)) }
        }
    }

    suspend fun connectStartProposal(proposal: StartProposal, choices: Map<String, StartProposalChoice>) {
        decidingStart {
            val started = api.approveAndConnectStartProposal(proposal.id, choices)

            mutableState.update { it.copy(startProposals = it.startProposals + (started.id to started)) }
            refreshConversationConnections()
        }
    }

    suspend fun declineStartProposal(proposal: StartProposal) {
        decidingStart {
            val declined = api.declineStartProposal(proposal.id)

            mutableState.update { it.copy(startProposals = it.startProposals + (declined.id to declined)) }
        }
    }

    suspend fun refreshArtifactAccessRequests() {
        val requests = api.artifactAccessRequests()
        mutableState.update { it.copy(artifactAccessRequests = requests.associateBy { request -> request.id }) }
    }

    suspend fun decideArtifactAccessRequest(request: ArtifactAccessRequest, approve: Boolean, project: Boolean = false) {
        val decided = if (approve) api.approveArtifactAccessRequest(request.id, project) else api.declineArtifactAccessRequest(request.id)
        mutableState.update { it.copy(artifactAccessRequests = it.artifactAccessRequests + (decided.id to decided)) }
    }

    suspend fun refreshApiAccessRequests() {
        val requests = api.apiAccessRequests()

        mutableState.update { it.copy(apiAccessRequests = requests.associateBy { request -> request.id }) }
    }

    suspend fun approveApiAccessRequest(request: ApiAccessRequest, scopes: List<String>) {
        val approved = api.approveApiAccessRequest(request.id, scopes)

        mutableState.update { it.copy(apiAccessRequests = it.apiAccessRequests + (approved.id to approved)) }
    }

    suspend fun declineApiAccessRequest(request: ApiAccessRequest) {
        val declined = api.declineApiAccessRequest(request.id)

        mutableState.update { it.copy(apiAccessRequests = it.apiAccessRequests + (declined.id to declined)) }
    }

    suspend fun refreshMemoryApprovals() {
        val approvals = api.memoryApprovals()

        mutableState.update { it.copy(memoryApprovals = approvals.associateBy { approval -> approval.id }) }
    }

    suspend fun approveMemoryApproval(approval: MemoryApproval) {
        val approved = api.approveMemoryApproval(approval.id)

        mutableState.update { it.copy(memoryApprovals = it.memoryApprovals + (approved.id to approved)) }
    }

    suspend fun declineMemoryApproval(approval: MemoryApproval) {
        val declined = api.declineMemoryApproval(approval.id)

        mutableState.update { it.copy(memoryApprovals = it.memoryApprovals + (declined.id to declined)) }
    }

    suspend fun refreshSshAccessRequests() {
        val requests = api.sshAccessRequests()

        mutableState.update { it.copy(sshAccessRequests = requests.associateBy { request -> request.id }) }
    }

    suspend fun approveSshAccessRequest(request: SshAccessRequest, minutes: Int) {
        val approved = api.approveSshAccessRequest(request.id, minutes)

        mutableState.update { it.copy(sshAccessRequests = it.sshAccessRequests + (approved.id to approved)) }
    }

    suspend fun declineSshAccessRequest(request: SshAccessRequest) {
        val declined = api.declineSshAccessRequest(request.id)

        mutableState.update { it.copy(sshAccessRequests = it.sshAccessRequests + (declined.id to declined)) }
    }

    suspend fun revokeSshAccessRequest(request: SshAccessRequest) {
        val revoked = api.revokeSshAccessRequest(request.id)

        mutableState.update { it.copy(sshAccessRequests = it.sshAccessRequests + (revoked.id to revoked)) }
    }

    suspend fun refreshPendingJoins() {
        val joins = api.pendingDevices()

        mutableState.update { it.copy(pendingJoins = joins.associateBy { device -> device.userCode }) }
    }

    suspend fun answerJoin(userCode: String, approve: Boolean) {
        if (approve) {
            api.approveDevice(userCode)
        } else {
            api.denyDevice(userCode)
        }

        mutableState.update { it.copy(pendingJoins = it.pendingJoins - userCode) }
    }

    private suspend fun loadArtefactsApp() {
        try {
            refreshArtefactsApp()

            if (state.value.artefactsApp?.inUse == true) {
                refreshArtifacts()
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
        }
    }

    suspend fun refreshArtefactsApp() {
        val app = api.artefactsApp()

        mutableState.update { it.copy(artefactsApp = app) }
    }

    suspend fun refreshMemoriesApp() {
        val asked = ++memoriesAppAsked

        memoriesAppLock.withLock {
            if (asked != memoriesAppAsked) {
                return
            }

            val changes = memoriesAppChanges
            val app = api.memoriesApp()

            if (changes == memoriesAppChanges) {
                mutableState.update { it.copy(memoriesApp = app) }
            }
        }
    }

    suspend fun changeMemoriesApp(shown: (MemoriesApp) -> MemoriesApp, send: suspend () -> Unit) {
        memoriesAppChanges++
        showAtOnce({ it.memoriesApp }, { state, app -> state.copy(memoriesApp = app) }, shown, send)
    }

    suspend fun changeArtefactsApp(shown: (ArtefactsApp) -> ArtefactsApp, send: suspend () -> Unit) {
        showAtOnce({ it.artefactsApp }, { state, app -> state.copy(artefactsApp = app) }, shown, send)
    }

    private suspend fun <T : Any> showAtOnce(read: (AppState) -> T?, write: (AppState, T) -> AppState, shown: (T) -> T, send: suspend () -> Unit) {
        val before = read(state.value) ?: return
        val after = shown(before)

        mutableState.update { write(it, after) }

        try {
            send()
        } catch (failure: Exception) {
            mutableState.update { if (read(it) == after) write(it, before) else it }

            throw failure
        }
    }

    suspend fun refreshArtifacts() {
        val artifacts = api.artifacts()

        mutableState.update { it.copy(artifacts = artifacts.associateBy { artifact -> artifact.id }) }
    }

    fun shareChatToolServers(servers: List<mycelium.api.ChatToolServer>) {
        mutableState.update { it.copy(chatToolServers = servers) }
    }

    suspend fun refreshChatToolServers() {
        val servers = api.chatToolServers()

        shareChatToolServers(servers)
    }

    suspend fun refreshMentionTriggers() {
        val triggers = api.mentionTriggers()

        mutableState.update { it.copy(mentionTriggers = triggers) }
    }

    suspend fun addMentionRule(request: mycelium.api.SaveMentionTriggerRequest): mycelium.api.MentionTrigger {
        val created = api.createMentionTrigger(request)

        refreshMentionTriggers()

        return created
    }

    suspend fun saveMentionRule(id: String, request: mycelium.api.SaveMentionTriggerRequest) {
        api.saveMentionTrigger(id, request)
        refreshMentionTriggers()
    }

    suspend fun moveMentionRule(integration: String, id: String, to: Int) {
        val ids = state.value.mentionTriggers.filter { it.integration == integration }.sortedBy { it.position }.map { it.id }.toMutableList()

        if (id !in ids) {
            return
        }

        ids.remove(id)
        ids.add(to.coerceIn(0, ids.size), id)
        val ordered = api.orderMentionTriggers(mycelium.api.OrderMentionTriggersRequest(integration, ids))

        mutableState.update { it.copy(mentionTriggers = ordered) }
    }

    suspend fun removeMentionRule(id: String) {
        api.deleteMentionTrigger(id)
        refreshMentionTriggers()
    }

    suspend fun refreshApps() {
        val apps = api.apps()

        mutableState.update { it.copy(apps = apps) }
    }

    suspend fun refreshUsageAccounts() {
        val accounts = api.usageHistory("today").accounts

        mutableState.update { it.copy(usageAccounts = accounts) }
    }

    suspend fun refreshErrorReporting() {
        val platform = platform ?: return
        val reporting = api.clientErrorReporting(clientKind(platform.device().os))

        platform.reportErrors(reporting.dsn?.let { ErrorReporting(it, reporting.environment, reporting.user) })
    }

    suspend fun createArtifact(request: CreateArtifactRequest): Artifact {
        val created = api.createArtifact(request)

        mutableState.update { it.copy(artifacts = it.artifacts + (created.id to created)) }

        return created
    }

    suspend fun renameArtifact(artifact: Artifact, title: String) {
        val changed = api.editArtifact(artifact.id, PatchArtifactRequest(title = title))

        mutableState.update { it.copy(artifacts = it.artifacts + (changed.id to changed)) }
    }

    suspend fun setArtifactDesignSystem(artifact: Artifact, designSystemId: String?) {
        val changed = api.editArtifact(artifact.id, PatchArtifactRequest(designSystemId = designSystemId.orEmpty()))

        mutableState.update { it.copy(artifacts = it.artifacts + (changed.id to changed)) }
    }

    suspend fun setArtifactPublic(artifact: Artifact, isPublic: Boolean) {
        val changed = api.editArtifact(artifact.id, PatchArtifactRequest(isPublic = isPublic))

        mutableState.update { it.copy(artifacts = it.artifacts + (changed.id to changed)) }
    }

    suspend fun deleteArtifact(artifact: Artifact) {
        api.deleteArtifact(artifact.id)

        mutableState.update { it.copy(artifacts = it.artifacts - artifact.id) }
    }

    suspend fun refreshWorkflows() {
        val workflows = api.workflows()
        mutableState.update { it.copy(workflows = workflows.associateBy { workflow -> workflow.id }) }
    }

    suspend fun refreshWorkflow(id: String) {
        val workflow = api.workflow(id)

        mutableState.update { it.copy(workflows = it.workflows + (workflow.id to workflow)) }
    }

    suspend fun controlWorkflow(id: String, request: mycelium.api.WorkflowControlRequest) {
        val workflow = api.controlWorkflow(id, request)

        mutableState.update { it.copy(workflows = it.workflows + (workflow.id to workflow)) }
    }

    suspend fun refreshSchedules() {
        val schedules = api.schedules()
        val runs = api.scheduleRuns()

        mutableState.update { it.copy(schedules = schedules.associateBy { s -> s.id }, scheduleRuns = runs) }
    }

    suspend fun createSchedule(request: CreateScheduleRequest): Schedule {
        val schedule = api.createSchedule(request)

        mutableState.update { it.copy(schedules = it.schedules + (schedule.id to schedule)) }

        return schedule
    }

    suspend fun pauseSchedule(schedule: Schedule, paused: Boolean) {
        val changed = api.pauseSchedule(schedule.id, paused)

        mutableState.update { it.copy(schedules = it.schedules + (changed.id to changed)) }
    }

    suspend fun editSchedule(schedule: Schedule, request: PatchScheduleRequest) {
        val changed = api.editSchedule(schedule.id, request)

        mutableState.update { it.copy(schedules = it.schedules + (changed.id to changed)) }
    }

    suspend fun runSchedule(schedule: Schedule): ScheduleRun {
        val run = api.runSchedule(schedule.id)

        refreshSchedules()

        return run
    }

    suspend fun confirmSchedule(schedule: Schedule, request: ConfirmScheduleRequest) {
        val confirmed = api.confirmSchedule(schedule.id, request)

        mutableState.update { it.copy(schedules = it.schedules + (confirmed.id to confirmed)) }
    }

    suspend fun declineSchedule(schedule: Schedule) {
        api.declineSchedule(schedule.id)

        mutableState.update { it.copy(schedules = it.schedules - schedule.id) }
    }

    suspend fun setTimeZone(timeZone: String) {
        api.setTimeZone(timeZone)
    }

    suspend fun deleteSchedule(schedule: Schedule) {
        api.deleteSchedule(schedule.id)

        mutableState.update { it.copy(schedules = it.schedules - schedule.id, scheduleRuns = it.scheduleRuns.filter { run -> run.scheduleId != schedule.id }) }
    }

    suspend fun loadOlder(conversationId: String) {
        val oldest = state.value.events[conversationId]?.firstOrNull()?.seq ?: return
        var claimed = false

        mutableState.update {
            claimed = conversationId !in it.loadingOlderEvents && it.hasOlderEvents(conversationId)

            if (claimed) it.copy(loadingOlderEvents = it.loadingOlderEvents + conversationId) else it
        }

        if (!claimed) {
            return
        }

        try {
            val page = api.events(conversationId, before = oldest, limit = eventPageSize)

            mutableState.update {
                it.copy(
                    events = it.events + (conversationId to mergeEvents(it.events[conversationId].orEmpty(), page)),
                    completeHistories = if (page.isEmpty()) it.completeHistories + conversationId else it.completeHistories,
                )
            }
        } finally {
            mutableState.update { it.copy(loadingOlderEvents = it.loadingOlderEvents - conversationId) }
        }
    }

    suspend fun open(conversationId: String) {
        val openedAt = timeSource.markNow()
        val eventsRequestId = newRequestId()
        val reopened = conversationId in state.value.openedConversations
        val after = if (reopened) state.value.events[conversationId]?.lastOrNull()?.seq ?: 0 else 0
        mutableState.update { it.copy(openedConversations = it.openedConversations + conversationId) }

        coroutineScope {
            launch {
                val fetched = mutableListOf<mycelium.api.Event>()
                val caughtUp = if (reopened) api.events(conversationId, after, eventPageSize, requestId = eventsRequestId) else emptyList()
                val gapped = reopened && caughtUp.size >= eventPageSize

                if (reopened && !gapped) {
                    fetched += caughtUp
                } else {
                    fetched += api.events(conversationId, before = Long.MAX_VALUE, limit = eventPageSize, requestId = eventsRequestId)
                }

                mutableState.update {
                    val delivered = fetched.filter { event -> event.kind == EventKinds.UserMessage }.mapNotNull { event -> (event.payload as? JsonObject)?.string("text") }
                    val outbox = delivered.fold(it.outbox) { waiting, text -> waiting.withoutFirst(conversationId, text) }

                    val kept = if (gapped) it.events[conversationId].orEmpty().filter { event -> event.seq > (fetched.maxOfOrNull { newest -> newest.seq } ?: 0) } else it.events[conversationId].orEmpty()

                    it.copy(
                        events = it.events + (conversationId to mergeEvents(kept, fetched)),
                        completeHistories = if (gapped) it.completeHistories - conversationId else it.completeHistories,
                        outbox = outbox,
                    )
                }

                report("timing", "conversation opened", mapOf("ms" to openedAt.elapsedNow().inWholeMilliseconds, "request_id" to eventsRequestId, "events" to fetched.size, "reopened" to reopened))
            }

            launch {
                val sessionUpdates = orNull { api.sessionUpdates(conversationId) }.orEmpty()
                mutableState.update { it.copy(sessionUpdates = it.sessionUpdates + (conversationId to sessionUpdates)) }
            }

            launch {
                val queue = api.queue(conversationId)
                mutableState.update { it.copy(queues = it.queues + (conversationId to queue.sortedBy { q -> q.position })) }
            }

            launch {
                val goal = orNull { api.goal(conversationId) }
                mutableState.update { it.copy(goals = if (goal == null) it.goals - conversationId else it.goals + (conversationId to goal)) }
            }

            launch { loadEnvironment(conversationId) }

            launch {
                val walkthrough = orNull { api.walkthrough(conversationId) }
                mutableState.update { it.copy(walkthroughs = if (walkthrough == null) it.walkthroughs - conversationId else it.walkthroughs + (conversationId to walkthrough)) }

                walkthrough?.let { loadWalkthroughNotes(conversationId, it.id) }
            }
        }

        val conversation = state.value.conversations[conversationId]

        if (conversation != null && conversation.waitsToBeOpened) {
            api.markOpened(conversationId)
        }
    }

    fun send(conversationId: String, text: String, files: List<PickedFile> = emptyList()) {
        val prompt = text.trim()
        val sending = conversationId to "$prompt\u0000${files.joinToString { it.name }}"
        val alreadyInFlight = sendsInFlight.getAndUpdate { it + sending }

        if (sending in alreadyInFlight) {
            return
        }

        val outgoing = Outgoing(newClientId(), prompt, files = files)

        updateOutbox { it + (conversationId to it[conversationId].orEmpty() + outgoing) }
        deliver(conversationId, outgoing) { sendsInFlight.update { it - sending } }
    }

    fun chooseWalkthroughScope(conversationId: String, walkthroughScope: WalkthroughScope) {
        mutableWalkthroughScopes.update { it + (conversationId to walkthroughScope) }
    }

    fun iterateWalkthrough(conversationId: String, comment: String, covered: WalkthroughTarget) {
        val target = mutableWalkthroughScopes.value[conversationId]?.target() ?: covered
        val revising = comment.isNotEmpty() || mutableWalkthroughNotes.value[conversationId].orEmpty().any { !it.sent }
        val prompt = listOf(iterateWalkthroughPrompt(target, revising), comment).filter { it.isNotEmpty() }.joinToString("\n\n")

        send(conversationId, withWalkthroughNotes(conversationId, prompt))
    }

    fun addWalkthroughNote(conversationId: String, walkthroughId: String, request: WalkthroughNoteRequest) {
        act {
            val note = api.addWalkthroughNote(walkthroughId, request)
            mutableWalkthroughNotes.update { it + (conversationId to it[conversationId].orEmpty().filter { held -> held.id != note.id } + note) }
        }
    }

    suspend fun loadWalkthroughNotes(conversationId: String, walkthroughId: String) {
        val notes = orNull { api.walkthroughNotes(walkthroughId) } ?: return
        mutableWalkthroughNotes.update { it + (conversationId to notes) }
    }

    fun withWalkthroughNotes(conversationId: String, message: String): String {
        val walkthrough = state.value.walkthroughs[conversationId] ?: return message
        val block = walkthroughNotesBlock(walkthrough, mutableWalkthroughNotes.value[conversationId].orEmpty()) ?: return message

        mutableWalkthroughNotes.update { it + (conversationId to it[conversationId].orEmpty().map { note -> note.copy(sent = true) }) }
        act { api.markWalkthroughNotesSent(walkthrough.id) }

        return listOf(block, message.trim()).filter { it.isNotEmpty() }.joinToString("\n\n")
    }

    fun removeWalkthroughNote(conversationId: String, walkthroughId: String, note: WalkthroughNote) {
        mutableWalkthroughNotes.update { it + (conversationId to it[conversationId].orEmpty() - note) }
        act { api.removeWalkthroughNote(walkthroughId, note.id) }
    }

    fun openDiffTab(conversationId: String, tab: DiffTab) {
        mutableDiffTabs.update { it + (conversationId to (it[conversationId] ?: DiffTabs()).opened(tab)) }
    }

    fun focusDiffTab(conversationId: String, key: String?) {
        mutableDiffTabs.update { it + (conversationId to (it[conversationId] ?: DiffTabs()).copy(active = key)) }
    }

    fun revealedInDiffTab(conversationId: String, key: String) {
        mutableDiffTabs.update { it + (conversationId to (it[conversationId] ?: DiffTabs()).revealed(key)) }
    }

    fun viewingChangesFile(conversationId: String, path: String?) {
        mutableChangesFile.update { if (path == null) it - conversationId else it + (conversationId to path) }
    }

    fun closeDiffTab(conversationId: String, key: String) {
        mutableDiffTabs.update { it + (conversationId to (it[conversationId] ?: DiffTabs()).closed(key)) }
    }

    fun setWalkthroughDismissed(conversationId: String, dismissed: Boolean) {
        val walkthrough = state.value.walkthroughs[conversationId] ?: return
        mutableState.update { it.copy(walkthroughs = it.walkthroughs + (conversationId to walkthrough.copy(dismissed = dismissed))) }
        act { if (dismissed) api.dismissWalkthrough(walkthrough.id) else api.reopenWalkthrough(walkthrough.id) }
    }

    fun setWalkthroughStepReviewed(conversationId: String, step: Int, reviewed: Boolean) {
        val walkthrough = state.value.walkthroughs[conversationId] ?: return
        val steps = if (reviewed) (walkthrough.reviewed + step).distinct().sorted() else walkthrough.reviewed - step
        mutableState.update { it.copy(walkthroughs = it.walkthroughs + (conversationId to walkthrough.copy(reviewed = steps))) }
        act { api.reviewWalkthroughStep(walkthrough.id, step, reviewed) }
    }

    private val avatarCache = mutableMapOf<Pair<String, String>, ByteArray>()

    suspend fun forgeAvatarBytes(forgeId: String, url: String): ByteArray? {
        val key = forgeId to url
        avatarCache[key]?.let { return it }

        val bytes = orNull { api.forgeAvatar(forgeId, url) } ?: return null

        if (avatarCache.size >= MaxCachedAvatars) {
            avatarCache.clear()
        }

        avatarCache[key] = bytes

        return bytes
    }

    suspend fun attachmentBytes(sha256: String): ByteArray? {
        attachmentCache[sha256]?.let { return it }
        state.value.outbox.values.flatten().flatMap { it.files }.firstOrNull { sha256Hex(it.bytes) == sha256 }?.let { return it.bytes }

        val bytes = orNull { api.attachmentBytes(sha256) } ?: return null

        if (attachmentCache.size >= MaxCachedAttachments) {
            attachmentCache.clear()
        }

        attachmentCache[sha256] = bytes

        return bytes
    }

    fun remoteImages(conversationId: String) = RemoteImages(
        fetch = { url -> remoteImage(conversationId, url) { api.remoteImage(conversationId, url) } },
        load = { url -> remoteImage(conversationId, url) { api.loadRemoteImage(conversationId, url) } },
    )

    fun issueImages(): RemoteImages {
        val artefactOnly: suspend (String) -> RemoteImageResult = { url ->
            if (url.startsWith(ArtefactImagePrefix)) remoteImage(IssueImageScope, url) { api.artifactImage(url) } else RemoteImageResult.Refused(IssuesShowOnlyTheirImages)
        }

        return RemoteImages(fetch = artefactOnly, load = artefactOnly)
    }

    private suspend fun remoteImage(conversationId: String, url: String, request: suspend () -> RemoteImageResult): RemoteImageResult {
        val key = conversationId to url
        remoteImageCache[key]?.let { return RemoteImageResult.Bytes(it) }

        val result = try {
            request()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failed: ApiException) {
            RemoteImageResult.Refused(failed.message)
        } catch (_: Exception) {
            RemoteImageResult.Refused(ControlPlaneUnreachable)
        }

        if (result is RemoteImageResult.Bytes) {
            if (remoteImageCache.size >= MaxCachedAttachments) {
                remoteImageCache.clear()
            }

            remoteImageCache[key] = result.bytes
        }

        return result
    }

    suspend fun artifactThumbnail(artifact: Artifact): ByteArray? {
        val version = artifact.thumbnailVersion ?: return null

        return cachedPreview("thumbnail:${artifact.id}:$version") { api.artifactThumbnail(artifact.id) }
    }

    suspend fun artifactContent(artifact: Artifact): ByteArray? = cachedPreview("content:${artifact.id}:${artifact.latestVersion}") { api.artifactContent(artifact.id, artifact.latestVersion) }

    private suspend fun cachedPreview(key: String, fetch: suspend () -> ByteArray): ByteArray? {
        previewCache[key]?.let { return it }

        val bytes = orNull { fetch() } ?: return null

        if (previewCache.size >= MaxCachedPreviews) {
            previewCache.remove(previewCache.keys.first())
        }

        previewCache[key] = bytes

        return bytes
    }

    val terminalWorkspaces = mutableMapOf<String, TerminalWorkspace>()
    private val terminalLayoutSaves = mutableMapOf<String, Job>()

    suspend fun loadTerminalWorkspace(conversationId: String): TerminalWorkspace {
        terminalWorkspaces[conversationId]?.let { return it }

        val workspace = api.terminalLayout(conversationId).restored()
        terminalWorkspaces[conversationId] = workspace

        return workspace
    }

    fun keepTerminalWorkspace(conversationId: String, workspace: TerminalWorkspace) {
        if (terminalWorkspaces.put(conversationId, workspace) == workspace) {
            return
        }

        terminalLayoutSaves[conversationId]?.cancel()
        terminalLayoutSaves[conversationId] = scope.launch {
            delay(TerminalLayoutSaveDelay)
            orNull { api.saveTerminalLayout(conversationId, workspace.saved()) }
        }
    }

    fun typeIntoTerminal(terminalId: String, text: String) {
        typed.trySend(terminalId to text)
    }

    fun stopTerminal(terminalId: String) {
        val exited = terminalId in state.value.exitedTerminals
        mutableState.update { it.copy(terminalOutput = it.terminalOutput - terminalId, exitedTerminals = it.exitedTerminals - terminalId) }

        if (!exited) {
            act { api.stopTerminal(terminalId) }
        }
    }

    suspend fun loadEnvironment(conversationId: String) {
        val environment = orNull { api.environment(conversationId) }
        val actions = if (environment == null) emptyList() else orNull { api.environmentActions(conversationId) }.orEmpty()

        mutableState.update {
            it.copy(
                environments = if (environment == null) it.environments - conversationId else it.environments + (conversationId to environment),
                environmentActions = it.environmentActions + (conversationId to actions),
            )
        }
    }

    suspend fun loadLastEnvironmentNode() {
        val last = orNull { api.lastEnvironmentNode() }

        mutableState.update { it.copy(lastEnvironmentNodeId = last?.nodeId) }
    }

    fun startEnvironment(conversationId: String, apps: List<String>? = null, nodeId: String? = null) {
        act {
            val environment = api.startEnvironment(conversationId, StartEnvironmentRequest(apps = apps, nodeId = nodeId))

            mutableState.update { it.copy(environments = it.environments + (conversationId to environment), environmentActions = it.environmentActions - conversationId, lastEnvironmentNodeId = environment.nodeId) }
        }
    }

    fun stopEnvironment(conversationId: String) {
        act {
            api.stopEnvironment(conversationId)
            loadEnvironment(conversationId)
        }
    }

    fun takeOverEnvironment(conversationId: String) {
        act {
            val environment = api.takeOverEnvironment(conversationId)

            mutableState.update { it.copy(environments = it.environments + (conversationId to environment)) }
        }
    }

    fun handBackEnvironment(conversationId: String) {
        act {
            val environment = api.handBackEnvironment(conversationId)

            mutableState.update { it.copy(environments = it.environments + (conversationId to environment)) }
        }
    }

    fun stopBrowserTask(conversationId: String) {
        act {
            val environment = api.stopBrowserTask(conversationId)

            mutableState.update { it.copy(environments = it.environments + (conversationId to environment)) }
        }
    }

    fun openEnvironmentApp(conversationId: String, app: String) {
        act {
            val environment = api.openEnvironmentApp(conversationId, app)

            mutableState.update {
                val recent = (listOf(app) + it.recentEnvironmentApps[conversationId].orEmpty().filter { id -> id != app }).take(EnvironmentRecentAppsShown)

                it.copy(environments = it.environments + (conversationId to environment), recentEnvironmentApps = it.recentEnvironmentApps + (conversationId to recent))
            }
        }
    }

    fun focusEnvironmentWindow(conversationId: String, window: Long) {
        act {
            val environment = api.focusEnvironmentWindow(conversationId, window)

            mutableState.update { it.copy(environments = it.environments + (conversationId to environment)) }
        }
    }

    fun checkEnvironment(nodeId: String) {
        act {
            val capability = api.checkEnvironment(nodeId)

            if (capability != null) {
                mutableState.update { held -> held.nodes[nodeId]?.let { node -> held.copy(nodes = held.nodes + (nodeId to node.copy(environment = capability))) } ?: held }
            }
        }
    }

    fun rename(conversation: Conversation, title: String) {
        if (title.isNotEmpty()) {
            mutableState.update { it.copy(conversations = it.conversations + (conversation.id to conversation.copy(title = title, titleUserSet = true))) }
        }

        act {
            try {
                val request = if (title.isEmpty()) PatchConversationRequest(clearTitle = true) else PatchConversationRequest(title = title)
                val renamed = api.patchConversation(conversation.id, request)
                mutableState.update { it.copy(conversations = it.conversations + (renamed.id to renamed)) }
            } catch (failure: Exception) {
                mutableState.update { it.copy(conversations = it.conversations + (conversation.id to conversation)) }
                throw failure
            }
        }
    }

    fun pin(conversation: Conversation, pinned: Boolean) {
        act {
            val updated = api.patchConversation(conversation.id, PatchConversationRequest(pinned = pinned))
            mutableState.update { it.copy(conversations = it.conversations + (updated.id to updated)) }
        }
    }

    fun setArchived(conversations: Collection<Conversation>, archived: Boolean, onChanged: (Conversation) -> Unit = {}) {
        rowActions.run(if (archived) RowVerb.Archive else RowVerb.Restore, conversations.associate { it.id to it.title }) { id ->
            val updated = api.patchConversation(id, PatchConversationRequest(archived = archived))
            mutableState.update { it.copy(conversations = it.conversations + (updated.id to updated)) }
            onChanged(updated)
        }
    }

    fun deleteConversations(conversations: Collection<Conversation>, onDeleted: (String) -> Unit = {}) {
        rowActions.run(RowVerb.Delete, conversations.associate { it.id to it.title }) { id ->
            api.deleteConversation(id)
            mutableState.update { it.copy(conversations = it.conversations - id) }
            onDeleted(id)
        }
    }

    fun completeActionItem(conversation: Conversation, itemId: String) {
        act {
            val updated = api.completeActionItem(conversation.id, itemId)
            mutableState.update { it.copy(conversations = it.conversations + (updated.id to updated)) }
        }
    }

    fun runActionItem(conversation: Conversation, itemId: String) {
        scope.launch {
            mutableState.update { it.copy(actionItemFailures = it.actionItemFailures - itemId) }

            try {
                val updated = api.runActionItem(conversation.id, itemId, ActionItemTerminalCols, ActionItemTerminalRows)
                mutableState.update { it.copy(conversations = it.conversations + (updated.id to updated)) }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: ApiException) {
                mutableState.update { it.copy(actionItemFailures = it.actionItemFailures + (itemId to failure.message)) }
            } catch (_: Exception) {
                mutableState.update { it.copy(actionItemFailures = it.actionItemFailures + (itemId to ControlPlaneUnreachable)) }
            }
        }
    }

    fun stopActionItemRun(terminalId: String) {
        act { api.stopTerminal(terminalId) }
    }

    val terminalRequests = mutableSetOf<String>()

    fun openActionItemTerminal(conversationId: String, terminalId: String, onOpen: () -> Unit) {
        act {
            keepTerminalWorkspace(conversationId, loadTerminalWorkspace(conversationId).focusing(terminalId))
            terminalRequests += conversationId
            onOpen()
        }
    }

    fun takeTerminalRequest(conversationId: String): Boolean = terminalRequests.remove(conversationId)

    fun snooze(conversation: Conversation, until: String?) {
        act {
            val request = if (until == null) PatchConversationRequest(clearSnooze = true) else PatchConversationRequest(snoozedUntil = until)
            val updated = api.patchConversation(conversation.id, request)
            mutableState.update { it.copy(conversations = it.conversations + (updated.id to updated)) }
        }
    }

    fun takeOver(conversation: Conversation) {
        act {
            val updated = api.patchConversation(conversation.id, PatchConversationRequest(takeOver = true))
            mutableState.update { it.copy(conversations = it.conversations + (updated.id to updated)) }
        }
    }

    fun manageByAssistant(conversation: Conversation, assistant: Assistant) {
        act {
            val updated = api.patchConversation(conversation.id, PatchConversationRequest(manageByAssistant = assistant.id))
            mutableState.update { it.copy(conversations = it.conversations + (updated.id to updated)) }
        }
    }

    fun clearFlag(conversationId: String) {
        act {
            val updated = api.patchConversation(conversationId, PatchConversationRequest(clearFlag = true))
            mutableState.update { it.copy(conversations = it.conversations + (updated.id to updated)) }
        }
    }

    fun dismiss(conversation: Conversation) {
        rowActions.run(RowVerb.Dismiss, mapOf(dismissKey(conversation.id) to conversation.title)) {
            val updated = api.patchConversation(conversation.id, PatchConversationRequest(clearFlag = true, dismiss = true))
            mutableState.update { it.copy(conversations = it.conversations + (updated.id to updated)) }
        }
    }

    fun setConversationProject(conversation: Conversation, projectId: String?) {
        mutableState.update { it.copy(conversations = it.conversations + (conversation.id to conversation.copy(projectId = projectId))) }

        act {
            try {
                val request = if (projectId == null) PatchConversationRequest(clearProject = true) else PatchConversationRequest(projectId = projectId)
                val moved = api.patchConversation(conversation.id, request)
                mutableState.update { it.copy(conversations = it.conversations + (moved.id to moved)) }
            } catch (failure: Exception) {
                mutableState.update { it.copy(conversations = it.conversations + (conversation.id to conversation)) }
                throw failure
            }
        }
    }

    suspend fun continueOn(id: String, choice: String) {
        val conversation = mutableState.value.conversations[id] ?: return
        val request = when {
            choice.startsWith(RoutingPrefix) -> ContinueRequest(conversation.agent, routing = choice.removePrefix(RoutingPrefix))
            choice.startsWith(ContinueAccountPrefix) -> accountRequest(conversation.agent, choice.removePrefix(ContinueAccountPrefix))
            choice.startsWith(ContinueAgentPrefix) -> choice.removePrefix(ContinueAgentPrefix).let { accountRequest(it.substringBefore(':'), it.substringAfter(':')) }
            choice.startsWith(ContinueNodePrefix) -> choice.removePrefix(ContinueNodePrefix).split(':', limit = 3).let { accountRequest(it[1], it[2]).copy(nodeId = it[0]) }
            choice.startsWith(ContinueModelPrefix) -> choice.removePrefix(ContinueModelPrefix).let { modelRequest(conversation, it.substringBefore(':'), it.substringAfter(':')) }
            choice.startsWith(ContinueChatPrefix) -> choice.removePrefix(ContinueChatPrefix).let { ContinueRequest("chat", providerId = it.substringBefore(':'), model = it.substringAfter(':')) }
            else -> return
        }
        val continued = api.continueConversation(id, request)

        mutableState.update { it.copy(conversations = it.conversations + (continued.id to continued)) }
    }

    private fun modelRequest(conversation: Conversation, agent: String, model: String): ContinueRequest {
        val named = mutableState.value.nodes[conversation.nodeId]?.logins.orEmpty().any { it.agent == agent && it.state == LoginState.SignedIn && it.account != null }

        return if (named) ContinueRequest(agent, model = model.ifEmpty { null }, routing = anyAccountId(agent).removePrefix(RoutingPrefix)) else ContinueRequest(agent, model = model.ifEmpty { null }, useDefaultAccount = true)
    }

    private fun accountRequest(agent: String, account: String): ContinueRequest =
        if (account == DefaultAccountId) ContinueRequest(agent, useDefaultAccount = true) else ContinueRequest(agent, account = account)

    fun closeSession(conversation: Conversation) {
        act { api.closeSession(conversation.id) }
    }

    fun dismissFailure(conversation: Conversation) {
        act { api.dismissConversation(conversation.id) }
    }

    fun act(block: suspend () -> Unit) = load(block = block)

    fun load(list: String? = null, block: suspend () -> Unit) {
        scope.launch {
            mutableProblem.value = null
            mutableRetryable.value = null

            try {
                block()
                list?.let { name ->
                    mutableLoaded.update { it + name }
                    mutableLoadFailures.update { it - name }
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                val firstLoad = list != null && list !in mutableLoaded.value

                if (firstLoad) {
                    mutableLoadFailures.update { it + list.orEmpty() }
                } else {
                    mutableProblem.value = (failure as? ApiException)?.message ?: ControlPlaneUnreachable
                    mutableRetryable.value = block
                }
            }
        }
    }

    fun retryProblem() {
        val block = mutableRetryable.value ?: return

        load(block = block)
    }

    private suspend fun guarded(block: suspend () -> Unit) {
        try {
            block()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: ApiException) {
            mutableProblem.value = failure.message
        } catch (_: Exception) {
            mutableProblem.value = ControlPlaneUnreachable
        }
    }

    private suspend fun <T> orNull(block: suspend () -> T?): T? =
        try {
            block()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            null
        }

    fun dismissProblem() {
        mutableProblem.value = null
        mutableRetryable.value = null
    }
}
