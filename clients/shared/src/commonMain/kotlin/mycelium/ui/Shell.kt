package mycelium.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.backhandler.BackHandler
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.isSecondaryPressed
import androidx.compose.ui.input.pointer.pointerHoverIcon
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import kotlin.math.absoluteValue
import kotlin.math.roundToInt
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import mycelium.Platform
import mycelium.api.Conversation
import mycelium.api.ConversationStatus
import mycelium.api.Me
import mycelium.api.ModelProviderUsage
import mycelium.state.conversationPullRequestText
import mycelium.state.VoiceAssistantKey
import mycelium.state.VoicePhase
import mycelium.state.hiddenRows
import mycelium.state.inGroup
import mycelium.state.withoutConversations
import mycelium.state.wakePhraseName
import mycelium.api.NodeSummary
import mycelium.api.Project
import mycelium.state.AllGroups
import mycelium.state.AppState
import mycelium.state.BreakPhase
import mycelium.state.Choice
import mycelium.state.HoursAction
import mycelium.state.HoursView
import mycelium.state.IdeLauncher
import mycelium.state.NoGroup
import mycelium.state.PinnedName
import mycelium.state.SidebarSection
import mycelium.state.Store
import mycelium.state.agentAccounts
import mycelium.state.agentName
import mycelium.state.appsLinkVisible
import mycelium.state.chatAccountFirst
import mycelium.state.chatSections
import mycelium.state.clockTime
import mycelium.state.closedNotice
import mycelium.state.chosenGroups
import mycelium.state.groupChoice
import mycelium.state.groupChoiceOf
import mycelium.state.groupNames
import mycelium.state.groupScope
import mycelium.state.hoursNotice
import mycelium.state.hasSession
import mycelium.state.sessionOpenOn
import mycelium.state.hasWorkspace
import mycelium.state.isLaptop
import mycelium.state.readOnly
import mycelium.state.isWorktree
import mycelium.state.needsInputIn
import mycelium.state.toggledGroup
import mycelium.state.pinnedChats
import mycelium.state.pinnedConversations
import mycelium.state.snoozedConversations
import mycelium.state.managedConversations
import mycelium.state.statusRank
import mycelium.state.projectName
import mycelium.state.resetBefore
import mycelium.state.sidebarAssistants
import mycelium.state.sidebarClosedLine
import mycelium.state.sidebarRows
import mycelium.state.sidebarSections
import mycelium.state.statusSectionName
import mycelium.state.untilEarliestOpening
import mycelium.state.workingBehindClosedDoors
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.foundation.gestures.detectDragGestures

sealed interface Route {
    data object Empty : Route

    data object Inbox : Route

    data object Issues : Route

    data class Issue(val id: String) : Route

    data object NewIssue : Route

    data class Chat(val id: String) : Route

    data object New : Route

    data object NewChat : Route

    data class NewIn(val projectId: String) : Route

    data object Wellness : Route

    data class Project(val id: String) : Route

    data object Archive : Route

    data object Apps : Route

    data class App(val uuid: String, val tab: String = AppOverviewTab, val deployment: String? = null, val viewing: Boolean = false) : Route

    data object Artifacts : Route

    data class Artefact(val id: String) : Route

    data object Activity : Route

    data object UsageHistory : Route

    data object Assistants : Route

    data class Assistant(val id: String) : Route

    data class VirtualChat(val assistantId: String, val chatId: String) : Route

    data object NewAssistant : Route

    data class AssistantSettings(val id: String, val section: AssistantSection = AssistantSection.Identity) : Route

    data object Settings : Route
}

@Composable
fun Shell(store: Store, platform: Platform, me: Me, onSignOut: () -> Unit, initialRoute: Route = Route.Inbox) {
    val wellness by store.wellness.state.collectAsState()
    val onBreak = (wellness.clock.phase == BreakPhase.OnBreak && wellness.breakEndsAt != null) || (wellness.clock.phase == BreakPhase.Noting && wellness.ended != null)

    CompositionLocalProvider(LocalAttachmentBytes provides store::attachmentBytes, LocalForgeAvatar provides store::forgeAvatarBytes) {
        Box(Modifier.noticingInput(store.wellness).voiceShortcut(store.voice).focusProperties { onEnter = { if (onBreak) cancelFocusChange() } }.focusGroup().then(if (onBreak) Modifier.clearAndSetSemantics {} else Modifier)) {
            ShellFor(store, platform, me, onSignOut, initialRoute)
        }

        BreakScreen(store, platform)
    }
}

@Composable
private fun ShellFor(store: Store, platform: Platform, me: Me, onSignOut: () -> Unit, initialRoute: Route) {
    LaunchedEffect(Unit) {
        platform.timeZone()?.let { zone -> store.act { store.setTimeZone(zone) } }
    }

    if (LocalTouch.current) {
        PhoneShell(store, platform, me, onSignOut, initialRoute)

        return
    }

    val state by store.state.collectAsState()
    val hours = rememberHoursView(store)
    val groupFilter = rememberGroupFilter(platform, state, hours)
    val shownScope = groupScope(groupFilter.value, hours.closedGroupIds)
    var openRequest by remember { mutableStateOf<OpenRequest?>(null) }
    var route by remember { mutableStateOf(initialRoute) }

    LaunchedEffect(store) {
        store.openRequests.collect { route = Route.Chat(it) }
    }

    val chatWindows by platform.chatWindows.collectAsState()
    var shownWindows by remember { mutableStateOf(chatWindows) }

    LaunchedEffect(chatWindows) {
        (shownWindows - chatWindows).lastOrNull()?.let { route = Route.Chat(it) }
        shownWindows = chatWindows
    }

    @Composable
    fun ChatWindow(id: String) {
        Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent)) {
            RouteContent(store, state, platform, me, Route.Chat(id), shownScope, hours, groupFilter.choose, onOpenOutOfHours = { openRequest = OpenRequest(it) }, onRoute = { route = it }, onSignOut = onSignOut, phone = false, window = id)
        }
    }

    val windowChat = platform.windowChat

    if (windowChat != null) {
        ChatWindow(windowChat)

        return
    }

    platform.ChatWindows { id -> ChatWindow(id) }

    SideEffect {
        store.viewing = viewedConversation(route, state)
        store.wellness.presence = activityTargetOf(route, state)
    }
    val colors = MyTheme.colors
    var sidebarWidth by remember { mutableStateOf(platform.loadPreference(SidebarWidthPreference)?.toFloatOrNull()?.dp ?: Tokens.Size.Sidebar) }
    val density = LocalDensity.current

    fun resize(width: Dp) {
        sidebarWidth = width.coerceIn(Tokens.Size.SidebarMin, Tokens.Size.SidebarMax)
        platform.savePreference(SidebarWidthPreference, sidebarWidth.value.toString())
    }

    var sidebarHidden by remember { mutableStateOf(platform.loadPreference(SidebarHiddenPreference) == true.toString()) }
    val demand = remember { PanelDemand() }
    var overlayOpen by remember { mutableStateOf(false) }
    val overlayFocus = remember { FocusRequester() }

    BoxWithConstraints(Modifier.fillMaxSize().background(colors.bgContent)) {
        val fits = sidebarDocks(maxWidth, sidebarWidth, demand.width)
        val docked = fits && !sidebarHidden

        fun setSidebarHidden(hidden: Boolean) {
            sidebarHidden = hidden
            platform.savePreference(SidebarHiddenPreference, hidden.toString())
        }

        fun showSidebar() {
            if (fits) {
                setSidebarHidden(false)
            } else {
                overlayOpen = true
            }
        }

        fun hideSidebar() {
            if (docked) {
                setSidebarHidden(true)
            } else {
                overlayOpen = false
            }
        }

        fun toggleSidebar() {
            if (docked || overlayOpen) {
                hideSidebar()
            } else {
                showSidebar()
            }
        }

        LaunchedEffect(docked) {
            if (docked) {
                overlayOpen = false
            }
        }

        LaunchedEffect(overlayOpen) {
            if (overlayOpen) {
                runCatching { overlayFocus.requestFocus() }
            }
        }

        Row(
            Modifier.fillMaxSize().onKeyEvent { event ->
                if (isSidebarToggle(event)) {
                    toggleSidebar()
                    true
                } else {
                    false
                }
            },
        ) {
            if (docked) {
                CompositionLocalProvider(LocalPlatform provides platform) {
                    Sidebar(
                        store = store,
                        platform = platform,
                        shellState = state,
                        route = route,
                        onRoute = { route = it },
                        groupFilter = groupFilter,
                        hours = hours,
                        onOpenOutOfHours = { openRequest = OpenRequest(it) },
                        onHide = ::hideSidebar,
                        modifier = Modifier.width(sidebarWidth).fillMaxHeight(),
                        narrow = sidebarWidth < Tokens.Size.Sidebar,
                    )
                }

                ResizeHandle("Resize the sidebar") { moved -> resize(sidebarWidth + moved) }
            }

            Column(Modifier.weight(1f).fillMaxHeight()) {
                if (!state.connected) {
                    ReconnectingBanner()
                }

                Box(Modifier.weight(1f).fillMaxWidth()) {
                    CompositionLocalProvider(LocalOpenList provides (if (docked) null else ::showSidebar), LocalPanelDemand provides demand) {
                        RouteContent(store, state, platform, me, route, shownScope, hours, groupFilter.choose, onOpenOutOfHours = { openRequest = OpenRequest(it) }, onRoute = { route = it }, onSignOut = onSignOut, phone = false)
                    }
                }
            }
        }

        if (!docked && overlayOpen) {
            Box(
                Modifier
                    .fillMaxSize()
                    .background(Color.Black.copy(alpha = 0.32f))
                    .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, role = Role.Button, onClickLabel = "Hide the sidebar") { overlayOpen = false },
            )

            CompositionLocalProvider(LocalPlatform provides platform) {
                Sidebar(
                    store = store,
                    platform = platform,
                    shellState = state,
                    route = route,
                    onRoute = { route = it; overlayOpen = false },
                    groupFilter = groupFilter,
                    hours = hours,
                    onOpenOutOfHours = { openRequest = OpenRequest(it) },
                    onHide = ::hideSidebar,
                    narrow = sidebarWidth < Tokens.Size.Sidebar,
                    modifier = Modifier
                        .width(sidebarWidth)
                        .fillMaxHeight()
                        .focusRequester(overlayFocus)
                        .focusable()
                        .onPreviewKeyEvent { event ->
                            if (event.type == KeyEventType.KeyDown && event.key == Key.Escape) {
                                overlayOpen = false
                                true
                            } else if (isSidebarToggle(event)) {
                                toggleSidebar()
                                true
                            } else {
                                false
                            }
                        },
                )
            }
        }
    }

    OpenOutOfHoursHost(store, platform, hours, openRequest, onDismiss = { openRequest = null }, onOpened = groupFilter.choose)
}

@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun PhoneShell(store: Store, platform: Platform, me: Me, onSignOut: () -> Unit, initialRoute: Route = Route.Inbox) {
    val state by store.state.collectAsState()
    val hours = rememberHoursView(store)
    val groupFilter = rememberGroupFilter(platform, state, hours)
    val shownScope = groupScope(groupFilter.value, hours.closedGroupIds)
    var openRequest by remember { mutableStateOf<OpenRequest?>(null) }
    var route by remember { mutableStateOf(initialRoute) }

    LaunchedEffect(store) {
        store.openRequests.collect { route = Route.Chat(it) }
    }

    SideEffect {
        store.viewing = viewedConversation(route, state)
        store.wellness.presence = activityTargetOf(route, state)
    }
    var drawerOpen by remember { mutableStateOf(false) }
    val progress = remember { Animatable(0f) }
    val scope = rememberCoroutineScope()
    val reducedMotion = LocalReducedMotion.current
    val drawerShown by remember { derivedStateOf { progress.value > 0f } }
    val density = LocalDensity.current

    suspend fun settle(open: Boolean) {
        drawerOpen = open
        val target = if (open) 1f else 0f
        if (reducedMotion) progress.snapTo(target) else progress.animateTo(target)
    }

    LaunchedEffect(drawerOpen) { settle(drawerOpen) }

    val focusManager = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current

    LaunchedEffect(drawerShown) {
        if (drawerShown) {
            keyboard?.hide()
            focusManager.clearFocus()
        }
    }

    BackHandler(enabled = drawerOpen) { drawerOpen = false }

    BoxWithConstraints(Modifier.fillMaxSize().background(MyTheme.colors.bgContent)) {
        val drawerWidth = minOf(Tokens.Size.Sidebar + Tokens.Space.S8 * 2, maxWidth * 0.86f)
        val drawerWidthPx = with(density) { drawerWidth.toPx() }
        fun dragBy(delta: Float) {
            scope.launch { progress.snapTo((progress.value + delta / drawerWidthPx).coerceIn(0f, 1f)) }
        }

        suspend fun release(velocity: Float) {
            settle(velocity > Tokens.Size.DrawerFlingVelocity || (velocity > -Tokens.Size.DrawerFlingVelocity && progress.value > 0.5f))
        }

        val drag = Modifier.draggable(
            state = rememberDraggableState { delta -> dragBy(delta) },
            orientation = Orientation.Horizontal,
            onDragStopped = { velocity -> release(velocity) },
        )
        val openDrag = Modifier.pointerInput(drawerWidthPx) {
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false)
                val tracker = VelocityTracker()
                var travelled = Offset.Zero
                var dragging = false

                tracker.addPosition(down.uptimeMillis, down.position)

                while (true) {
                    val event = awaitPointerEvent()
                    val change = event.changes.firstOrNull { it.id == down.id } ?: return@awaitEachGesture

                    if (!change.pressed) {
                        break
                    }

                    if (!dragging && change.isConsumed) {
                        return@awaitEachGesture
                    }

                    if (!dragging) {
                        travelled += change.positionChange()

                        if (travelled.getDistance() < viewConfiguration.touchSlop) {
                            continue
                        }

                        if (travelled.x <= 0f || travelled.x < travelled.y.absoluteValue * 2f) {
                            return@awaitEachGesture
                        }

                        dragging = true
                        dragBy(travelled.x)
                        tracker.addPosition(change.uptimeMillis, change.position)
                        change.consume()
                        continue
                    }

                    tracker.addPosition(change.uptimeMillis, change.position)
                    dragBy(change.positionChange().x)
                    change.consume()
                }

                if (dragging) {
                    scope.launch { release(tracker.calculateVelocity().x) }
                }
            }
        }

        CompositionLocalProvider(LocalOpenList provides { drawerOpen = true }) {
            Column(Modifier.fillMaxSize()) {
                if (!state.connected) {
                    ReconnectingBanner()
                }

                Box(Modifier.weight(1f).fillMaxWidth().then(if (route is Route.Artefact) Modifier else openDrag)) {
                    RouteContent(store, state, platform, me, route, shownScope, hours, groupFilter.choose, onOpenOutOfHours = { openRequest = OpenRequest(it) }, onRoute = { route = it }, onSignOut = onSignOut, phone = true)
                }
            }
        }

        if (drawerShown) {
            Box(
                Modifier
                    .fillMaxSize()
                    .graphicsLayer { alpha = progress.value }
                    .background(Color.Black.copy(alpha = 0.32f))
                    .then(drag)
                    .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, role = Role.Button, onClickLabel = "Close conversations") { drawerOpen = false },
            )

            CompositionLocalProvider(LocalPlatform provides platform) {
                Sidebar(
                    store = store,
                    platform = platform,
                    shellState = state,
                    route = route,
                    onRoute = { route = it; drawerOpen = false },
                    groupFilter = groupFilter,
                    hours = hours,
                    onOpenOutOfHours = { openRequest = OpenRequest(it) },
                    modifier = Modifier
                        .width(drawerWidth)
                        .fillMaxHeight()
                        .offset { IntOffset((-(1f - progress.value) * drawerWidthPx).roundToInt(), 0) }
                        .then(drag),
                )
            }
        }
    }

    OpenOutOfHoursHost(store, platform, hours, openRequest, onDismiss = { openRequest = null }, onOpened = groupFilter.choose)
}

@Composable
private fun RouteContent(store: Store, state: AppState, platform: Platform, me: Me, route: Route, groupFilter: String, hours: HoursView, onChooseGroup: (String) -> Unit, onOpenOutOfHours: (String?) -> Unit, onRoute: (Route) -> Unit, onSignOut: () -> Unit, phone: Boolean, window: String? = null) {
    var settingsStart by remember { mutableStateOf<SettingsSection?>(null) }
    var settingsGroup by remember { mutableStateOf<String?>(null) }
    var settingsGroupTab by remember { mutableStateOf<String?>(null) }
    var settingsRequest by remember { mutableStateOf(0) }
    var settingsIntegration by remember { mutableStateOf<IntegrationStart?>(null) }
    var settingsNode by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(store) {
        store.screenRequests.collect { path ->
            val target = screenTarget(path) ?: return@collect

            settingsStart = target.second
            settingsGroupTab = path.trim('/').split('/').getOrNull(2)
            settingsNode = null
            settingsRequest += 1
            onRoute(target.first)
        }
    }

    LaunchedEffect(route) {
        if (route != Route.Settings) {
            settingsStart = null
            settingsGroup = null
            settingsGroupTab = null
            settingsIntegration = null
            settingsNode = null
        }
    }

    val openNodes: (String?) -> Unit = { id ->
        settingsStart = SettingsSection.AccountsAndNodes
        settingsNode = id
        onRoute(Route.Settings)
    }

    val reviewInstructions: (String?) -> Unit = { layer ->
        val conversation = (route as? Route.Chat)?.let { state.conversations[it.id] }
        val group = reviewedGroup(layer, state.groups.values, conversation?.groupId)

        settingsStart = if (group != null) SettingsSection.Groups else SettingsSection.Instructions
        settingsGroup = group?.id
        settingsGroupTab = if (group != null) GroupInstructionsTab else null
        onRoute(Route.Settings)
    }

    val ides = if (platform.opensIdes) remember(platform) { IdeLauncher(store, platform) { settingsStart = SettingsSection.Ides; onRoute(Route.Settings) } } else null
    val appDeployments = remember(store) { store.api::appDeployment }

    LaunchedEffect(store, state.integrationsRevision) {
        attempt { store.refreshChatToolServers() }
    }

    CompositionLocalProvider(LocalPlatform provides platform, LocalBrowserTasks provides browserTasks(store, state), LocalMessageProposals provides messageProposals(store, state), LocalStartProposals provides startProposals(store, state), LocalApiAccessRequests provides apiAccessRequests(store, state), LocalArtifactAccessControls provides ArtifactAccessControls(store, state), LocalSshAccessRequests provides sshAccessRequests(store, state), LocalArtifactOpener provides artifactOpener(state) { onRoute(Route.Artefact(it)) }, LocalReviewInstructions provides reviewInstructions, LocalOpenIntegrationSettings provides { start -> settingsStart = SettingsSection.ChatTools; settingsIntegration = start; onRoute(Route.Settings) }, LocalGroupFilter provides groupFilter, LocalHoursView provides hours, LocalIdes provides ides, LocalAppsOpener provides { onRoute(Route.Apps) }, LocalAppOpener provides { uuid, deployment -> onRoute(Route.App(uuid, if (deployment != null) AppLogsTab else AppOverviewTab, deployment)) }, LocalAppViewer provides { uuid -> onRoute(Route.App(uuid, viewing = true)) }, LocalAppDeployments provides appDeployments) {
        val selected = routeGroup(route, state, groupFilter)
        val closed = closedNotice(hours, selected, workingBehindClosedDoors(state.conversations.values, hours, selected), platform).takeIf { route.opensBehindHours() }
        val notice = hoursNotice(hours, groupChoiceOf(groupFilter), platform)

        Column(Modifier.fillMaxSize()) {
            notice?.let { shown ->
                HoursBanner(shown) {
                    if (shown.action == HoursAction.CloseNow) {
                        store.act { store.closeGroupOpening(shown.groupId) }
                    } else {
                        settingsStart = SettingsSection.Groups
                        settingsGroup = shown.groupId
                        settingsGroupTab = GroupHoursTab
                        onRoute(Route.Settings)
                    }
                }
            }

            Box(Modifier.weight(1f).fillMaxWidth()) {
                if (closed != null) {
                    ClosedScreen(closed, onSelect = onChooseGroup, onOpenOutOfHours = { onOpenOutOfHours(closed.groupId) })
                } else when (route) {
                    Route.Inbox -> InboxScreen(store, state, onOpenConversation = { onRoute(Route.Chat(it)) }, onOpenNodes = { openNodes(null) }, onOpenUsageHistory = { onRoute(Route.UsageHistory) })
                    Route.Issues -> IssuesScreen(store, state, onOpen = { onRoute(Route.Issue(it)) }, onNew = { onRoute(Route.NewIssue) })
                    is Route.Issue -> IssueScreen(store, state, route.id, onBack = { onRoute(Route.Issues) }, onRedirect = { onRoute(Route.Issue(it)) }, onOpenConversation = { onRoute(Route.Chat(it)) }, onOpenIssue = { onRoute(Route.Issue(it)) })
                    Route.NewIssue -> NewIssueScreen(store, state, onCancel = { onRoute(Route.Issues) }, onOpened = { onRoute(Route.Issue(it)) })
                    Route.Empty, Route.New -> NewConversationScreen(store, state, onCreated = { onRoute(Route.Chat(it.id)) }, onOpenNodes = { openNodes(null) })
                    is Route.Chat -> {
                        val chatWindows by platform.chatWindows.collectAsState()

                        ConversationScreen(
                            store,
                            state,
                            route.id,
                            onArchived = { if (window != null) platform.closeChatWindow(window) else onRoute(Route.Empty) },
                            onOpenNodes = { openNodes(null) },
                            onOpenNode = openNodes,
                            onOpenConversation = { onRoute(Route.Chat(it)) },
                            onOpenArtefact = { onRoute(Route.Artefact(it)) },
                            windowItem = when {
                                window != null -> WindowItem("Show in main window", MyIcon.PopIn) { platform.closeChatWindow(window) }
                                platform.opensChatWindows -> WindowItem("Open in new window", MyIcon.PopOut) { platform.openChatWindow(route.id) }
                                else -> null
                            },
                            elsewhere = if (window == null && route.id in chatWindows) Elsewhere({ platform.focusChatWindow(route.id) }, { platform.closeChatWindow(route.id) }) else null,
                        )
                    }
                    Route.NewChat -> NewChatScreen(store, onCreated = { onRoute(Route.Chat(it.id)) }, onOpenSettings = { onRoute(Route.Settings) }, onOpenNodes = { openNodes(null) })
                    is Route.NewIn -> NewConversationScreen(store, state, onCreated = { onRoute(Route.Chat(it.id)) }, projectId = route.projectId, onOpenNodes = { openNodes(null) })
                    Route.Wellness -> WellnessScreen(store, platform, onOpenAssistant = { onRoute(Route.Assistant(it)) }, onOpenConversation = { onRoute(Route.Chat(it)) })
                    is Route.Project -> ProjectPage(store, state, route.id, onBack = { onRoute(Route.Archive) }, onNewConversation = { onRoute(Route.NewIn(it)) })
                    Route.Archive -> ArchiveScreen(store, state, onOpen = { onRoute(Route.Chat(it)) })
                    Route.Apps -> AppsScreen(store, state, platform, onOpenApp = { onRoute(Route.App(it)) }, onViewApp = { onRoute(Route.App(it, viewing = true)) }, onOpenConversation = { onRoute(Route.Chat(it)) }, onNewConversation = { onRoute(Route.New) })
                    is Route.App -> AppPage(store, state, platform, route.uuid, route.tab, route.deployment, onBack = { onRoute(Route.Apps) }, onOpenConversation = { onRoute(Route.Chat(it)) }, startViewing = route.viewing, onOpenNodes = { openNodes(null) })
                    Route.Artifacts -> ArtifactsScreen(store, state, me, platform, onOpen = { onRoute(Route.Artefact(it)) })
                    is Route.Artefact -> ArtefactFullView(store, state, platform, route.id, onBack = { onRoute(Route.Artifacts) }, onOpenNodes = { openNodes(null) }, onOpenConversation = { onRoute(Route.Chat(it)) }, onOpenProjects = { onRoute(Route.Archive) })
                    Route.Assistants, Route.NewAssistant -> AssistantsScreen(store, state, onOpen = { onRoute(Route.Assistant(it.id)) }, onSettings = { onRoute(Route.AssistantSettings(it.id)) }, onNew = { onRoute(Route.NewAssistant) }, creating = route == Route.NewAssistant, onCloseNew = { onRoute(Route.Assistants) })
                    is Route.Assistant -> AssistantScreen(store, state, route.id, onOpenSettings = { onRoute(Route.AssistantSettings(route.id)) }, onManageActions = { onRoute(Route.AssistantSettings(route.id, AssistantSection.SchedulesAndActions)) }, onBack = { onRoute(Route.Assistants) }, onOpenConversation = { onRoute(Route.Chat(it)) }, onOpenArtefact = { onRoute(Route.Artefact(it)) })
                    is Route.VirtualChat -> VirtualChatScreen(store, state, route.assistantId, route.chatId, onBack = { onRoute(Route.Assistant(route.assistantId)) }, onOpenConversation = { onRoute(Route.Chat(it)) })
                    is Route.AssistantSettings -> AssistantSettingsScreen(store, state, route.id, route.section, onDone = { onRoute(Route.Assistants) }, onBack = { onRoute(Route.Assistant(route.id)) })
                    Route.Activity -> ActivityScreen(store, state, onOpenConversation = { onRoute(Route.Chat(it)) })
                    Route.UsageHistory -> UsageHistoryScreen(store)
                    Route.Settings -> CompositionLocalProvider(LocalOpenConversation provides { onRoute(Route.Chat(it)) }) { key(settingsRequest) { SettingsScreen(store, me, store.api.baseUrl, startOn = settingsStart, startGroup = settingsGroup, startGroupTab = settingsGroupTab, startIntegration = settingsIntegration, startNode = settingsNode, onSignOut = onSignOut) } }
                }

                state.newVirtualChatFor?.let { state.assistants[it] }?.let { assistant ->
                    NewVirtualChatDialog(store, assistant, onDismiss = { store.askNewVirtualChat(null) }, onCreated = { chat ->
                        store.askNewVirtualChat(null)
                        onRoute(Route.VirtualChat(assistant.id, chat.id))
                    })
                }
            }
        }

        if (route != Route.NewIssue) {
            FloatingIssueComposer(store, state, phone, onExpand = { onRoute(Route.NewIssue) }, onOpened = { onRoute(Route.Issue(it)) })
        }

        WellnessPresence(store, platform, phone, raised = route is Route.Chat || route is Route.New || route is Route.NewIn || route == Route.NewChat || route is Route.Assistant)
    }
}

internal fun screenTarget(path: String): Pair<Route, SettingsSection?>? {
    val parts = path.trim('/').split('/')
    val argument = parts.getOrNull(1)

    return when (parts[0]) {
        "settings" -> {
            val key = when (argument) {
                "privacy" -> "voice"
                "providers" -> if (parts.getOrNull(2) in setOf(SpeechAnchor, AddSpeechProviderAnchor)) "chat-models" else "accounts-and-nodes"
                "accounts", "nodes" -> "accounts-and-nodes"
                else -> argument
            }

            Route.Settings to key?.let { SettingsSection.entries.firstOrNull { section -> settingsKey(section) == it } }
        }
        "chat" -> argument?.let { Route.Chat(it) to null }
        "assistant" -> argument?.let { Route.Assistant(it) to null }
        "assistants" -> Route.Assistants to null
        "project" -> argument?.let { Route.Project(it) to null }
        "inbox" -> Route.Inbox to null
        "issues" -> Route.Issues to null
        "issue" -> argument?.let { Route.Issue(it) to null }
        "new" -> Route.New to null
        "nodes" -> Route.Settings to SettingsSection.AccountsAndNodes
        "schedules" -> Route.Settings to SettingsSection.Schedules
        "wellness" -> Route.Wellness to null
        "projects" -> Route.Archive to null
        "archive" -> Route.Archive to null
        "artifacts" -> Route.Artifacts to null
        "activity" -> Route.Activity to null
        "usage" -> Route.UsageHistory to null
        else -> null
    }
}

internal fun settingsKey(section: SettingsSection): String = section.label.lowercase().replace(' ', '-')

private fun Route.opensBehindHours(): Boolean = this !in HoursExemptRoutes

private val HoursExemptRoutes = setOf(Route.Settings, Route.Wellness, Route.Activity, Route.UsageHistory)

private fun routeGroup(route: Route, state: AppState, selected: String): String = when (route) {
    is Route.Chat -> state.conversations[route.id]?.groupId ?: NoGroup
    is Route.Assistant -> state.assistants[route.id]?.groupId ?: NoGroup
    Route.NewChat -> NoGroup
    else -> groupChoiceOf(selected)
}

private const val LoadMoreWithinRows = 10
private const val WorkspacesMode = "Workspaces"
private const val ChatsMode = "Chats"

@Composable
private fun Sidebar(store: Store, platform: Platform, shellState: AppState, route: Route, onRoute: (Route) -> Unit, groupFilter: GroupFilterChoice, hours: HoursView, onOpenOutOfHours: (String?) -> Unit, modifier: Modifier = Modifier, narrow: Boolean = false, onHide: (() -> Unit)? = null) {
    val colors = MyTheme.colors
    val pending by store.rowActions.pending.collectAsState()
    val state = shellState.withoutConversations(hiddenRows(pending))
    var settledOpen by remember { mutableStateOf(platform.loadPreference(SettledOpenPreference) == true.toString()) }
    var linksCollapsed by remember { mutableStateOf(platform.loadPreference(LinksCollapsedPreference) == true.toString()) }
    var managedOpen by remember { mutableStateOf(platform.loadPreference(ManagedOpenPreference) == true.toString()) }
    val scope = groupScope(groupFilter.value, hours.closedGroupIds)
    val groupsShown = groupChoiceOf(scope)
    val closedNotice = closedNotice(hours, groupsShown, 0, platform)
    val closedLine = sidebarClosedLine(hours, groupsShown, platform)
    val everythingClosed = closedNotice != null && closedNotice.groupId == null
    val appClosed = !hours.appOpen
    val workspaceConversations = if (appClosed) state.conversations.values.filter { it.groupId != null } else state.conversations.values
    val pinned = pinnedConversations(workspaceConversations, scope)
    val sections = sidebarSections(workspaceConversations, scope)
    val snoozed = snoozedConversations(workspaceConversations, scope)
    val managed = managedConversations(workspaceConversations, scope)
    val openChats = if (appClosed) emptyList() else state.conversations.values.filterNot { hours.closed(it.groupId) }
    val pinnedChatRows = pinnedChats(openChats)
    val chats = chatSections(openChats)
    val inbox = rememberInbox(store, state)
    val openIssues = state.groupIssues.values.filter { it.open && inGroup(it.groupId, scope) }

    LaunchedEffect(state.streamOpenings) {
        store.load(IssuesList) { store.refreshGroupIssues() }
    }

    LaunchedEffect(Unit) {
        store.load { store.refreshGroups() }
        store.load { store.refreshProjects() }
    }

    LaunchedEffect(Unit) {
        store.load { store.refreshAssistants() }
    }
    var collapsed by remember { mutableStateOf(emptySet<String>()) }
    var usageOpen by remember { mutableStateOf(platform.loadPreference(UsageOpenPreference) == true.toString()) }
    var providerUsage by remember(store) { mutableStateOf(emptyList<ModelProviderUsage>()) }
    val voice by store.voice.state.collectAsState()
    val voiceAssistant = state.assistants.values.firstOrNull { it.builtinKey == VoiceAssistantKey }

    LaunchedEffect(voiceAssistant?.id) {
        store.voice.onOpenThread { voiceAssistant?.let { onRoute(Route.Assistant(it.id)) } }
    }

    LaunchedEffect(store, usageOpen) {
        if (usageOpen) {
            while (true) {
                attempt {
                    providerUsage = store.api.modelProviderUsage()
                }

                delay(MinuteMillis)
            }
        }
    }

    var mode by remember { mutableStateOf(if (route == Route.NewChat || (route as? Route.Chat)?.let { state.conversations[it.id]?.hasWorkspace } == false) ChatsMode else WorkspacesMode) }
    var lastOpened by remember { mutableStateOf(mapOf(WorkspacesMode to Route.New, ChatsMode to Route.NewChat)) }
    val openedMode = when (route) {
        Route.NewChat -> ChatsMode
        is Route.Chat -> state.conversations[route.id]?.let { if (it.hasWorkspace) WorkspacesMode else ChatsMode }
        Route.Settings, Route.Activity, Route.UsageHistory, Route.Empty -> null
        Route.Assistants, is Route.Assistant, Route.NewAssistant, is Route.AssistantSettings -> null
        else -> WorkspacesMode
    }

    LaunchedEffect(route, openedMode) {
        if (openedMode != null) {
            mode = openedMode
            lastOpened = lastOpened + (openedMode to route)
        }
    }

    Column(modifier.background(colors.bgPanel)) {
        Row(Modifier.fillMaxWidth().padding(Tokens.Space.S1_5), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
            if (onHide != null) {
                MyButton(onHide, icon = MyIcon.PanelLeft, description = "Hide the sidebar", tooltip = "Hide the sidebar (Ctrl or Cmd+B)", muted = true)
            }

            Segmented(listOf(WorkspacesMode, ChatsMode), mode, { chosen -> mode = chosen; lastOpened[chosen]?.let(onRoute) }, groupLabel = "Sidebar mode", modifier = Modifier.weight(1f), stretch = true)
        }

        if (mode == WorkspacesMode && state.groups.isNotEmpty()) {
            val openGroups = state.groups.values.filter { it.id !in hours.closedGroupIds }
            val chosen = chosenGroups(groupsShown)
            val chosenNames = groupNames(groupsShown, state.groups)
            val choices = listOf(Choice(AllGroups, "All groups")) +
                openGroups.sortedBy { it.name.lowercase() }.map { group ->
                    val waiting = needsInputIn(state.conversations.values, group.id)

                    Choice(group.id, group.name, if (waiting > 0) "$waiting needs input" else null)
                } +
                Choice(NoGroup, "No group")
            val closedCount = hours.closedGroupIds.size

            Box(Modifier.fillMaxWidth().padding(start = Tokens.Space.S1_5, end = Tokens.Space.S1_5, bottom = Tokens.Space.S1_5)) {
                OptionMenu(
                    "Group",
                    choices,
                    current = null,
                    onSelect = { groupFilter.choose(toggledGroup(groupChoice(chosen - hours.closedGroupIds), it)) },
                    title = "Show",
                    icon = groupIcon(state.groups[groupsShown]?.icon),
                    fill = true,
                    buttonText = chosenNames,
                    footer = if (closedCount == 0) null else OptionFooter("Open a closed group", "$closedCount closed${untilEarliestOpening(hours, platform)?.let { " until $it" }.orEmpty()}", MyIcon.Moon) { onOpenOutOfHours(null) },
                    chosen = chosen.ifEmpty { setOf(AllGroups) },
                )
            }
        }

        Hairline()

        Column(Modifier.fillMaxWidth().padding(Tokens.Space.S1_5)) {
            if (mode == ChatsMode) {
                if (!appClosed) {
                    SidebarLink("New chat", MyIcon.Plus, selected = route == Route.NewChat) { onRoute(Route.NewChat) }
                }
            } else if (everythingClosed) {
                SidebarLink("Wellness & Learning", MyIcon.Leaf, selected = route == Route.Wellness, tint = MyTheme.colors.leaf) { onRoute(Route.Wellness) }
            } else {
                val links = buildList {
                    add(GoToLink("New conversation", MyIcon.Plus, route == Route.New) { onRoute(Route.New) })
                    add(GoToLink("Inbox", MyIcon.Home, route == Route.Inbox, badge = inbox.size) { onRoute(Route.Inbox) })
                    add(GoToLink("Issues", MyIcon.Issue, route == Route.Issues || route is Route.Issue || route == Route.NewIssue, count = openIssues.size, fresh = openIssues.any { it.unread }) { onRoute(Route.Issues) })

                    if (state.experiments.history) {
                        add(GoToLink("History", MyIcon.Clock, route == Route.Archive) { onRoute(Route.Archive) })
                    }

                    if (appsLinkVisible(state.chatToolServers)) {
                        add(GoToLink("Apps", MyIcon.AppWindow, route == Route.Apps || route is Route.App) { onRoute(Route.Apps) })
                    }

                    add(GoToLink("Artefacts", MyIcon.Layers, route == Route.Artifacts || route is Route.Artefact) { onRoute(Route.Artifacts) })
                    add(GoToLink("Wellness & Learning", MyIcon.Leaf, route == Route.Wellness, tint = MyTheme.colors.leaf) { onRoute(Route.Wellness) })
                }

                GoToLinks(links, linksCollapsed, onToggle = { linksCollapsed = !linksCollapsed; platform.savePreference(LinksCollapsedPreference, linksCollapsed.toString()) })
            }
        }

        Hairline()

        val list = rememberLazyListState()

        LaunchedEffect(list) {
            snapshotFlow { list.layoutInfo.visibleItemsInfo.lastOrNull()?.index to list.layoutInfo.totalItemsCount }.collect { (last, total) ->
                if (last != null && last >= total - LoadMoreWithinRows) {
                    store.loadMoreConversations()
                }
            }
        }

        LaunchedEffect(managedOpen) {
            if (managedOpen) {
                store.loadConversationsWhere(managed = true)
            }
        }

        CompositionLocalProvider(LocalNarrowSidebar provides narrow) {
            LazyColumn(Modifier.weight(1f).fillMaxWidth().scrollbar(list), list, contentPadding = PaddingValues(horizontal = Tokens.Space.S1_5, vertical = Tokens.Space.S2)) {
                if (!everythingClosed && mode == WorkspacesMode) {
                    sidebarAssistantItems(store, state, sidebarAssistants(state.assistants.values, scope), route, onRoute, showGroup = chosenGroups(scope).size != 1)
                }

                if (mode == ChatsMode) {
                    if (appClosed && closedLine != null) {
                        item(key = "closed") {
                            Label(closedLine, Modifier.padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1), Tokens.Type.Meta, colors.textMuted)
                        }
                    }

                    conversationRows(PinnedName, pinnedChatRows, state, store, route, onRoute, collapsed, { collapsed = it }, inChatsSection = true)

                    for (section in chats) {
                        conversationRows(section.name, section.rows, state, store, route, onRoute, collapsed, { collapsed = it }, inChatsSection = true)
                    }
                } else {
                    item(key = "label") {
                        Row(Modifier.fillMaxWidth().heightIn(min = Tokens.Size.ControlSm), verticalAlignment = Alignment.CenterVertically) {
                            Label("Conversations", Modifier.weight(1f).padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1), Tokens.Type.Meta, colors.textMuted)
                        }
                    }

                    if (closedLine != null) {
                        item(key = "closed") {
                            Label(closedLine, Modifier.padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1), Tokens.Type.Meta, colors.textMuted)
                        }
                    }

                    conversationRows(PinnedName, pinned, state, store, route, onRoute, collapsed, { collapsed = it }, inChatsSection = false)

                    val (beforeManaged, afterManaged) = sections.partition { statusRank(it.status) <= statusRank(ConversationStatus.Working) }

                    for (section in beforeManaged + listOf(null) + afterManaged) {
                        if (section == null) {
                            managedRows(managed, managedOpen, { managedOpen = !managedOpen; platform.savePreference(ManagedOpenPreference, managedOpen.toString()) }, state, store, route, onRoute, collapsed, { collapsed = it })
                            continue
                        }

                        val settled = section.status == ConversationStatus.Done

                        item(key = "section-${section.status}") {
                            SectionHeading(section.name, open = settledOpen.takeIf { settled }, count = (state.settledCount?.takeIf { groupChoiceOf(scope) == AllGroups } ?: section.rows.size).takeIf { settled }, onToggle = { settledOpen = !settledOpen; platform.savePreference(SettledOpenPreference, settledOpen.toString()) }) {
                                StatusGlyph(section.status, Tokens.Size.IconMd)
                            }
                        }

                        if (!settled || settledOpen) {
                            conversationRows(null, section.rows, state, store, route, onRoute, collapsed, { collapsed = it }, inChatsSection = false)
                        }
                    }

                    conversationRows(SnoozedName, snoozed, state, store, route, onRoute, collapsed, { collapsed = it }, inChatsSection = false)
                }
            }
        }

        val wellness by store.wellness.state.collectAsState()

        BreakCard(wellness.clock, wellness.clock.breakLength(wellness.settings), store.wellness::snooze, store.wellness::startBreak, Modifier.padding(Tokens.Space.S1_5))

        if (usageOpen) {
            val current = viewedConversation(route, state)?.let { state.conversations[it] }

            UsageCard(chatAccountFirst(agentAccounts(state.nodes.values), current?.agent, current?.let { state.nodes[it.nodeId]?.name }, current?.account), Modifier.padding(Tokens.Space.S1_5), providerUsage, current?.providerId, onOpenHistory = { onRoute(Route.UsageHistory) }, onUseReset = { account, key, creditId -> useBankedReset(store, account, key, creditId) })
        }

        if (route != Route.Inbox) {
            OpenVoiceCard(store, platform, Modifier.padding(Tokens.Space.S1_5))
        }

        Hairline()

        Row(
            Modifier.fillMaxWidth().heightIn(min = barHeight()).padding(horizontal = Tokens.Space.S1),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val appearance = LocalAppearance.current

            Box(Modifier.weight(1f))
            if (voice.privacy.voiceEnabled) {
                val listening = voice.phase == VoicePhase.Listening
                val wakeListening = voice.device.wakePhraseEnabled && platform.hearsWakePhrase
                val name = when {
                    listening -> "Send what was heard"
                    voice.open -> "Close Voice"
                    wakeListening -> "Talk to Voice, listening for ${wakePhraseName(voice.device.wakePhrase)}"
                    else -> "Talk to Voice"
                }

                val waiting = wakeListening && voice.waitingForWakePhrase && !voice.open
                val tooltip = when {
                    waiting -> "Talk to Voice, listening for \"${wakePhraseName(voice.device.wakePhrase)}\" on this device ($VoiceShortcutLabel)"
                    voice.open && !listening -> name
                    else -> "$name ($VoiceShortcutLabel)"
                }

                Box {
                    MyButton(
                        {
                            when {
                                listening -> store.voice.stopListening()
                                voice.open -> store.voice.close()
                                else -> {
                                    usageOpen = false
                                    platform.savePreference(UsageOpenPreference, false.toString())
                                    store.voice.startListening()
                                }
                            }
                        },
                        icon = MyIcon.Microphone,
                        description = name,
                        muted = !listening,
                        selected = voice.open,
                        tooltip = tooltip,
                    )

                    if (waiting) {
                        Box(Modifier.align(Alignment.TopEnd).padding(Tokens.Space.S1).size(Tokens.Space.S1_5).background(MyTheme.colors.statusDone, CircleShape))
                    }
                }
            }

            MyButton({ usageOpen = !usageOpen; platform.savePreference(UsageOpenPreference, usageOpen.toString()); if (usageOpen) store.voice.close() }, icon = MyIcon.Gauge, description = "Usage", muted = true, selected = usageOpen || route == Route.UsageHistory)
            MyButton(appearance.onToggleDark, icon = if (appearance.dark) MyIcon.Sun else MyIcon.Moon, description = if (appearance.dark) "Switch to light mode" else "Switch to dark mode", muted = true)
            MyButton({ onRoute(Route.Activity) }, icon = MyIcon.Activity, description = "Activity", muted = true, selected = route == Route.Activity)
            MyButton({ onRoute(Route.Settings) }, icon = MyIcon.Settings, description = "Settings", muted = true, selected = route == Route.Settings)
        }
    }
}

private fun LazyListScope.conversationRows(
    title: String?,
    parents: List<Conversation>,
    state: AppState,
    store: Store,
    route: Route,
    onRoute: (Route) -> Unit,
    collapsed: Set<String>,
    onCollapsed: (Set<String>) -> Unit,
    inChatsSection: Boolean,
) {
    if (parents.isEmpty()) {
        return
    }

    if (title != null) {
        item(key = "heading-$title") {
            if (title == PinnedName) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .padding(top = Tokens.Space.S2)
                        .heightIn(min = rowHeight())
                        .padding(horizontal = Tokens.Space.S2),
                    horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(MyIcon.Pin, MyTheme.colors.textMuted, Tokens.Size.IconMd)
                    Label(title, Modifier.weight(1f).semantics { heading() }, Tokens.Type.UiStrong, MyTheme.colors.textMuted, maxLines = 1)
                }
            } else {
                Label(title, Modifier.padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1).semantics { heading() }, Tokens.Type.Meta, MyTheme.colors.textMuted)
            }
        }
    }

    items(sidebarRows(parents, state.conversations.values, collapsed), key = { it.conversation.id }) { row ->
        ConversationRow(
            row.conversation,
            if (inChatsSection) null else state.nodes[row.conversation.nodeId],
            row.conversation.projectId?.let { state.projects[it] },
            selected = row.conversation.id == (route as? Route.Chat)?.id,
            onClick = { onRoute(Route.Chat(row.conversation.id)) },
            depth = row.depth,
            sideChats = row.sideChats,
            inChatsSection = inChatsSection,
            pingHeld = row.conversation.assistantId != null && store.wellness.holdsPings(LocalHoursView.current?.closed(row.conversation.groupId) == true),
            expanded = row.conversation.id !in collapsed,
            onToggle = { onCollapsed(if (row.conversation.id in collapsed) collapsed - row.conversation.id else collapsed + row.conversation.id) },
            onPin = { store.pin(row.conversation, row.conversation.pinnedAt == null) },
            onSnooze = { until -> store.snooze(row.conversation, until) },
            onRename = { title -> store.rename(row.conversation, title) },
            onCloseSession = { store.closeSession(row.conversation) },
            onDismiss = { store.dismissFailure(row.conversation) },
            onArchive = {
                store.setArchived(listOf(row.conversation), archived = true)

                if (row.conversation.id == (route as? Route.Chat)?.id) {
                    onRoute(if (row.conversation.hasWorkspace) Route.New else Route.NewChat)
                }
            },
            onCancelResume = { store.act { store.api.cancelResume(row.conversation.id) } },
        )
    }
}

private fun LazyListScope.managedRows(
    managed: List<Conversation>,
    open: Boolean,
    onToggle: () -> Unit,
    state: AppState,
    store: Store,
    route: Route,
    onRoute: (Route) -> Unit,
    collapsed: Set<String>,
    onCollapsed: (Set<String>) -> Unit,
) {
    if (managed.isEmpty()) {
        return
    }

    item(key = "section-managed") {
        SectionHeading(ManagedName, open = open, onToggle = onToggle) {
            Icon(MyIcon.Agent, MyTheme.colors.textMuted, Tokens.Size.IconMd)
        }
    }

    if (open) {
        conversationRows(null, managed, state, store, route, onRoute, collapsed, onCollapsed, inChatsSection = false)
    }
}

@Composable
private fun SidebarLink(text: String, icon: MyIcon, selected: Boolean, tint: Color? = null, badge: Int = 0, count: Int = 0, onClick: () -> Unit) {
    val colors = MyTheme.colors

    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = rowHeight())
            .pressable(onClick, role = androidx.compose.ui.semantics.Role.Button, selected = selected, shape = BlockShape)
            .padding(horizontal = Tokens.Space.S2),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, tint ?: colors.textMuted, Tokens.Size.IconMd)
        Label(text, Modifier.weight(1f), maxLines = 1)

        if (badge > 0) {
            CountBadge(badge, "$badge waiting")
        } else if (count > 0) {
            Label(count.toString(), style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
        }
    }
}

@Composable
private fun SectionHeading(name: String, open: Boolean?, onToggle: () -> Unit, count: Int? = null, glyph: @Composable () -> Unit) {
    val counted = count?.let { "$name ($it)" } ?: name
    val folding = if (open == null) Modifier else Modifier.pressable(onToggle, description = "${count?.let { "$name, $it conversations" } ?: name}, ${if (open) "expanded" else "collapsed"}", shape = BlockShape)

    Row(
        Modifier
            .fillMaxWidth()
            .padding(top = Tokens.Space.S2)
            .heightIn(min = rowHeight())
            .then(folding)
            .padding(horizontal = Tokens.Space.S2),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        glyph()
        Label(counted, Modifier.weight(1f).semantics { heading() }, Tokens.Type.UiStrong, MyTheme.colors.textMuted, maxLines = 1)

        if (open != null) {
            Icon(if (open) MyIcon.ChevronDown else MyIcon.ChevronRight, MyTheme.colors.textMuted, Tokens.Size.IconSm)
        }
    }
}

@Composable
private fun ConversationRow(row: Conversation, node: NodeSummary?, project: Project?, selected: Boolean, onClick: () -> Unit, depth: Int = 0, sideChats: Int = 0, inChatsSection: Boolean = false, pingHeld: Boolean = false, expanded: Boolean = true, onToggle: () -> Unit = {}, onPin: () -> Unit = {}, onSnooze: (String?) -> Unit = {}, onRename: (String) -> Unit = {}, onCloseSession: () -> Unit = {}, onDismiss: () -> Unit = {}, onArchive: () -> Unit = {}, onCancelResume: () -> Unit = {}) {
    val colors = MyTheme.colors
    val platform = LocalPlatform.current
    val menu = rememberRowMenuState()
    var renaming by remember { mutableStateOf(false) }
    var snoozing by remember { mutableStateOf(false) }
    val pausedUntil = row.resumeAt?.takeIf { row.status == ConversationStatus.Failed }?.let(::resetBefore)?.let { reset -> "Paused until ${clockTime(reset) { millis -> platform?.localDateTime(millis) }}" }
    val statusName = pausedUntil ?: statusSectionName(row.status)
    val notRunning = node != null && (!node.online || row.id !in node.sessions)
    val unread = row.unread && !pingHeld
    val indent = Tokens.Space.S3 * depth
    val projectName = project?.takeIf { row.hasSession }?.name
    val shownTitle = projectName?.let { "$it ${row.title}" } ?: row.title
    val pullRequestText = conversationPullRequestText(row.pullRequestLabel, row.pullRequestState)
    val place = listOfNotNull(row.branch, pullRequestText).joinToString("  ").takeUnless { it == "main" }.orEmpty()
    val poppedOut = platform?.let { row.id in it.chatWindows.collectAsState().value } == true
    val windowSize by rememberUpdatedState(LocalWindowInfo.current.containerSize)
    var origin by remember { mutableStateOf(Offset.Zero) }

    Box(
        Modifier
            .fillMaxWidth()
            .onGloballyPositioned { origin = it.positionInWindow() }
            .then(
                if (platform?.opensChatWindows == true) {
                    Modifier.pointerInput(row.id) {
                        var pointer = Offset.Zero

                        detectDragGestures(
                            onDragStart = { pointer = it },
                            onDragEnd = {
                                val dropped = origin + pointer

                                if (dropped.x < 0 || dropped.y < 0 || dropped.x > windowSize.width || dropped.y > windowSize.height) {
                                    platform.openChatWindow(row.id, atPointer = true)
                                }
                            },
                        ) { change, moved ->
                            change.consume()
                            pointer += moved
                        }
                    }
                } else {
                    Modifier
                },
            )
            .rowContextMenu(menu),
        contentAlignment = Alignment.CenterStart,
    ) {
        if (snoozing) {
            SnoozeMenu(onSnooze = onSnooze, onDismiss = { snoozing = false })
        }

        Row(
            Modifier
                .fillMaxWidth()
                .pressable(
                    onClick,
                    selected = selected || menu.open,
                    shape = BlockShape,
                    description = "$shownTitle${if (unread) ", unread" else ""}, $statusName${row.flagReason?.let { ", $it" }.orEmpty()}, ${agentName(row.agent)}${node?.let { " on ${it.name}" }.orEmpty()}${if (notRunning) ", not running" else ""}${row.sideKind?.let { if (row.readOnly) ", subagent" else ", side chat" }.orEmpty()}${if (row.hasSession && place.isNotEmpty()) ", " + listOfNotNull(row.branch?.let { "branch $it" }, pullRequestText).joinToString(", ") else ""}${if (poppedOut) ", open in its own window" else ""}",
                )
                .padding(start = Tokens.Space.S2 + (if (inChatsSection && sideChats == 0) 0.dp else Tokens.Space.S3) + indent, end = Tokens.Space.S2, top = Tokens.Space.S1_5, bottom = Tokens.Space.S1_5),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val badge = when (row.status) {
                ConversationStatus.Working -> colors.statusWorking
                ConversationStatus.Input -> colors.statusAttention.takeUnless { pingHeld }
                ConversationStatus.Review -> colors.statusAttention.takeUnless { pingHeld || unread }
                ConversationStatus.Failed -> if (row.resumeAt != null) colors.statusAttention else colors.statusFailed
                ConversationStatus.Done -> null
            }

            val narrow = LocalNarrowSidebar.current && !inChatsSection && row.hasSession
            val end: @Composable () -> Unit = {
                Box(Modifier.testTag("row-end-slot").widthIn(min = Tokens.Size.ControlMd * 2), contentAlignment = Alignment.CenterEnd) {
                    Label(if (LocalAppearance.current.display.timestamps == TimestampStyle.Relative) "888d" else "28 May 2026 88:88", Modifier.alpha(0f).clearAndSetSemantics {}, Tokens.Type.Meta, maxLines = 1)

                    if (pausedUntil != null && row.resumeAt != null) {
                        MyButton(onCancelResume, text = "Cancel", description = "Cancel the automatic resume of ${row.title}, due at ${clockTime(row.resumeAt) { millis -> platform?.localDateTime(millis) }}", size = ButtonSize.Sm, muted = true)
                    } else {
                        Label(timestamp(row.updatedAt), style = Tokens.Type.Meta, color = colors.textFaint, maxLines = 1)
                    }
                }

                if (platform?.opensChatWindows == true) {
                    Box(Modifier.size(Tokens.Size.IconSm)) {
                        if (poppedOut) {
                            Icon(MyIcon.PopOut, colors.textMuted, Tokens.Size.IconSm)
                        }
                    }
                }

                if (inChatsSection) {
                    Box(Modifier.testTag("status-slot").size(Tokens.Size.IconSm), contentAlignment = Alignment.Center) {
                        if (badge != null) {
                            Box(Modifier.testTag("status-dot").size(Tokens.Space.S2).background(badge, CircleShape))
                        } else if (unread) {
                            UnreadDot()
                        }
                    }

                    Icon(agentIcon(row.agent), colors.textMuted, Tokens.Size.IconSm, Modifier.testTag("agent-icon"))
                } else if (unread) {
                    Box(Modifier.size(Tokens.Size.IconSm), contentAlignment = Alignment.Center) {
                        UnreadDot()
                    }
                } else {
                    Icon(agentIcon(row.agent), colors.textMuted, Tokens.Size.IconSm)
                }

                if (node != null) {
                    Icon(nodeIcon(node), nodeColour(node), Tokens.Size.IconSm)
                } else if (!inChatsSection && row.hasSession) {
                    Box(Modifier.size(Tokens.Size.IconSm))
                }
            }

            if (!inChatsSection) {
                val iconSize = if (row.hasSession) Tokens.Size.TwoLineRowIcon else Tokens.Size.IconSm

                Box(Modifier.width(Tokens.Space.S8), contentAlignment = Alignment.Center) {
                    Box {
                        if (row.readOnly) {
                            Icon(MyIcon.Agent, colors.textMuted, iconSize)
                        } else {
                            ProjectIcon(project, iconSize)
                        }

                        if (badge != null) {
                            Box(Modifier.align(Alignment.BottomEnd).offset(x = Tokens.Space.S0_5, y = Tokens.Space.S0_5).size(Tokens.Space.S2).background(badge, CircleShape))
                        }
                    }
                }
            }

            Column(Modifier.weight(1f)) {
                val title = buildAnnotatedString {
                    if (projectName != null) {
                        withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) { append(projectName) }
                        append(" ")
                    }

                    append(row.title)
                }
                val titleStyle = Tokens.Type.Ui.themed().copy(color = if (notRunning && !unread) colors.textMuted else colors.text)

                if (renaming) {
                    RenameField(row.title, "Conversation name", { title ->
                        renaming = false

                        if (title != null && title != row.title) {
                            onRename(title)
                        }
                    })
                } else {
                    BasicText(title, style = if (unread) titleStyle.copy(fontWeight = FontWeight.SemiBold) else titleStyle, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }

                if (pausedUntil != null) {
                    Label(pausedUntil, style = Tokens.Type.Meta, color = colors.statusAttention, maxLines = 1)
                }

                if (row.flagReason != null) {
                    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                        Icon(MyIcon.Agent, colors.textMuted, Tokens.Size.IconSm)
                        Label(row.flagReason, style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                    }
                }

                if (row.hasSession) {
                    Row(if (narrow) Modifier.fillMaxWidth().heightIn(min = Tokens.Size.ControlSm) else Modifier, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                        if (isWorktree(row, project)) {
                            Icon(MyIcon.Branch, colors.textMuted, Tokens.Size.IconSm)
                        }

                        Label(place, if (narrow) Modifier.weight(1f) else Modifier, style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)

                        if (narrow) {
                            end()
                        }
                    }
                }
            }

            if (!narrow) {
                end()
            }
        }

        RowMenuPopup(menu) { close ->
            MenuItem(if (row.pinnedAt == null) "Pin" else "Unpin", onClick = { close(); onPin() }, leading = MyIcon.Pin)
            MenuItem(if (row.snoozedUntil == null) "Snooze" else "Wake now", onClick = { close(); if (row.snoozedUntil == null) snoozing = true else onSnooze(null) }, leading = MyIcon.Clock)
            MenuItem("Rename", onClick = { close(); renaming = true }, leading = MyIcon.Pencil)

            if (platform?.opensChatWindows == true) {
                MenuItem("Open in new window", onClick = { close(); platform.openChatWindow(row.id) }, leading = MyIcon.PopOut)
            }

            if (row.sessionOpenOn(node)) {
                MenuItem("Close session", onClick = { close(); onCloseSession() }, leading = MyIcon.Stop)
            }

            if (row.status == ConversationStatus.Failed) {
                MenuItem("Dismiss", onClick = { close(); onDismiss() }, leading = MyIcon.Check)
            }

            MenuItem("Archive", onClick = { close(); onArchive() }, leading = MyIcon.Archive)
        }

        if (sideChats > 0) {
            MyButton(
                onToggle,
                modifier = Modifier.padding(start = indent),
                icon = if (expanded) MyIcon.ChevronDown else MyIcon.ChevronRight,
                description = if (expanded) "Collapse side chats of ${row.title}" else "Expand side chats of ${row.title}",
                size = ButtonSize.Sm,
                muted = true,
            )
        }
    }
}

@Composable
internal fun UnreadDot(colour: Color = MyTheme.colors.text) {
    Box(Modifier.testTag("unread-dot").size(Tokens.Size.Dot).background(colour, CircleShape))
}

val NodeColours = Accent.entries.filter { it != Accent.System && it != Accent.Neutral }

@Composable
fun nodeColour(node: NodeSummary): Color = namedColour(node.colour) ?: accentColour(NodeColours[node.name.hashCode().mod(NodeColours.size)])

@Composable
fun namedColour(name: String?): Color? = NodeColours.firstOrNull { it.name.lowercase() == name }?.let { accentColour(it) }

@Composable
private fun accentColour(accent: Accent): Color = if (LocalAppearance.current.dark) accent.dark else accent.light

private const val SidebarWidthPreference = "sidebar-width"

private const val SidebarHiddenPreference = "sidebar-hidden"

private fun isSidebarToggle(event: KeyEvent): Boolean =
    event.type == KeyEventType.KeyDown && event.key == Key.B && (event.isCtrlPressed || event.isMetaPressed) && !event.isShiftPressed && !event.isAltPressed

private const val UsageOpenPreference = "usage-card-open"


private const val GroupFilterPreference = "conversation-group-filter"

private const val SettledOpenPreference = "settled-open"
private const val LinksCollapsedPreference = "sidebar-links-collapsed"
private const val ManagedOpenPreference = "managed-open"
const val ManagedName = "Managed by assistant"

val LocalGroupFilter = staticCompositionLocalOf { AllGroups }

private val LocalNarrowSidebar = staticCompositionLocalOf { false }

private class GroupFilterChoice(val value: String, val choose: (String) -> Unit)

@Composable
private fun rememberGroupFilter(platform: Platform, state: AppState, hours: HoursView): GroupFilterChoice {
    var saved by remember { mutableStateOf(platform.loadPreference(GroupFilterPreference) ?: AllGroups) }
    var launched by remember { mutableStateOf(false) }
    val known = chosenGroups(saved).filter { it == NoGroup || it in state.groups }

    LaunchedEffect(state.groups.isNotEmpty()) {
        if (state.groups.isNotEmpty() && !launched) {
            launched = true
            saved = groupChoice(chosenGroups(saved) - hours.closedGroupIds)
        }
    }

    return GroupFilterChoice(if (state.groups.isEmpty() && saved != NoGroup) AllGroups else groupChoice(known)) { chosen -> saved = chosen; platform.savePreference(GroupFilterPreference, chosen) }
}

private fun viewedConversation(route: Route, state: AppState): String? =
    (route as? Route.Chat)?.id ?: (route as? Route.Assistant)?.let { state.assistants[it.id]?.conversationId }

private class GoToLink(val text: String, val icon: MyIcon, val selected: Boolean, val tint: Color? = null, val badge: Int = 0, val count: Int = 0, val fresh: Boolean = false, val onClick: () -> Unit)

@Composable
private fun GoToLinks(links: List<GoToLink>, collapsed: Boolean, onToggle: () -> Unit) {
    val colors = MyTheme.colors
    val touch = LocalTouch.current

    if (collapsed) {
        Row(Modifier.fillMaxWidth().semantics { contentDescription = "Go to" }, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5), verticalAlignment = Alignment.CenterVertically) {
            val shared = if (touch) Modifier.weight(1f) else Modifier

            for (link in links) {
                Box(shared) {
                    MyButton(link.onClick, if (touch) Modifier.fillMaxWidth() else Modifier, icon = link.icon, description = link.text, size = ButtonSize.Lg, muted = true, selected = link.selected, iconColour = link.tint, stateDescription = if (link.fresh) "Something new" else null)

                    if (link.fresh) {
                        Box(Modifier.align(Alignment.TopEnd).padding(Tokens.Space.S1)) {
                            Dot(colors.statusWorking)
                        }
                    }
                }
            }

            if (!touch) {
                Spacer(Modifier.weight(1f))
            }

            Box(shared) {
                MyButton(onToggle, if (touch) Modifier.fillMaxWidth() else Modifier, icon = MyIcon.ChevronRight, description = "Expand to labels", size = ButtonSize.Lg, muted = true, stateDescription = "Collapsed")
            }
        }

        return
    }

    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Label("Go to", Modifier.weight(1f).padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1).semantics { heading() }, Tokens.Type.Meta, colors.textMuted, maxLines = 1)
        MyButton(onToggle, icon = MyIcon.ChevronDown, description = "Collapse to icons", muted = true, stateDescription = "Expanded")
    }

    for (link in links) {
        SidebarLink(link.text, link.icon, link.selected, link.tint, link.badge, link.count, link.onClick)
    }
}
