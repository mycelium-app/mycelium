package mycelium.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selectableGroup
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import kotlinx.coroutines.delay
import mycelium.Platform
import mycelium.api.ModelProviderUsage
import mycelium.state.AppState
import mycelium.state.HoursView
import mycelium.state.Store
import mycelium.state.agentAccounts
import mycelium.state.appsLinkVisible
import mycelium.state.chatAccountFirst
import mycelium.state.closedNotice
import mycelium.state.fiveHourBars
import mycelium.state.groupChoiceOf
import mycelium.state.inGroup

@Composable
internal fun NavRail(
    store: Store,
    platform: Platform,
    state: AppState,
    route: Route,
    onRoute: (Route) -> Unit,
    tab: String,
    highlightedMode: String?,
    onMode: (String) -> Unit,
    scope: String,
    hours: HoursView,
    sidebarShown: Boolean,
    onToggleSidebar: (() -> Unit)?,
) {
    val colors = MyTheme.colors
    val inbox = rememberInbox(store, state)
    val openIssues = state.groupIssues.values.filter { it.open && inGroup(it.groupId, scope) }
    val everythingClosed = closedNotice(hours, groupChoiceOf(scope), 0, platform)?.let { it.groupId == null } == true
    val appClosed = !hours.appOpen
    val appearance = LocalAppearance.current
    val chooseMode by rememberUpdatedState(onMode)

    LaunchedEffect(state.streamOpenings) {
        store.load(IssuesList) { store.refreshGroupIssues() }
    }

    Row(Modifier.fillMaxHeight()) {
        BoxWithConstraints(Modifier.width(Tokens.Size.NavRail).fillMaxHeight().background(colors.bgChrome)) {
            Column(
                Modifier.verticalScroll(rememberScrollState()).heightIn(min = maxHeight).width(Tokens.Size.NavRail).padding(vertical = Tokens.Space.S1),
                verticalArrangement = Arrangement.SpaceBetween,
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                    if (onToggleSidebar != null) {
                        val toggle = if (sidebarShown) "Hide the sidebar" else "Show the sidebar"

                        RailButton(onToggleSidebar, MyIcon.PanelLeft, toggle, tooltip = "$toggle (Ctrl or Cmd+B)")
                    }

                    if (!everythingClosed && !(tab == ChatsMode && appClosed)) {
                        if (tab == ChatsMode) {
                            RailButton({ onRoute(Route.NewChat) }, MyIcon.Plus, "New chat", selected = route == Route.NewChat)
                        } else {
                            RailButton({ onRoute(Route.New) }, MyIcon.Plus, "New conversation", selected = route == Route.New)
                        }
                    }

                    Column(Modifier.semantics { contentDescription = "Sidebar mode"; selectableGroup() }, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                        for ((mode, icon) in listOf(WorkspacesMode to MyIcon.Folder, ChatsMode to MyIcon.Chat, SwarmMode to MyIcon.Swarm)) {
                            val on = highlightedMode == mode
                            val sidebar = if (sidebarShown) "Sidebar shown" else "Sidebar hidden"

                            MyButton({ chooseMode(mode) }, Modifier.semantics { selected = on }, icon = icon, description = mode, size = ButtonSize.Lg, muted = true, selected = on, role = Role.RadioButton, stateDescription = sidebar.takeIf { on && onToggleSidebar != null })
                        }
                    }

                    if (!everythingClosed) {
                        Hairline(Modifier.width(Tokens.Space.S6))

                        Box {
                            RailButton({ onRoute(Route.Inbox) }, MyIcon.Home, "Inbox", selected = route == Route.Inbox)

                            if (inbox.isNotEmpty()) {
                                CountBadge(inbox.size, "${inbox.size} waiting", Modifier.align(Alignment.TopEnd))
                            }
                        }

                        val fresh = openIssues.any { it.unread }

                        Box {
                            RailButton({ onRoute(Route.Issues) }, MyIcon.Issue, "Issues", selected = route == Route.Issues || route is Route.Issue || route == Route.NewIssue, stateDescription = if (fresh) "Something new" else null)

                            if (fresh) {
                                Box(Modifier.align(Alignment.TopEnd).padding(Tokens.Space.S1)) {
                                    Dot(colors.statusWorking)
                                }
                            }
                        }

                        RailButton({ onRoute(Route.Archive) }, MyIcon.Clock, "History", selected = route == Route.Archive)

                        if (appsLinkVisible(state.chatToolServers)) {
                            RailButton({ onRoute(Route.Apps) }, MyIcon.AppWindow, "Apps", selected = route == Route.Apps || route is Route.App)
                        }

                        RailButton({ onRoute(Route.Artifacts()) }, MyIcon.Layers, "Artefacts", selected = pageTabOf(route) == ArtefactsTab)
                        RailButton({ onRoute(Route.Firewall()) }, MyIcon.Shield, "Firewall", selected = route is Route.Firewall)
                    }
                }

                Column(Modifier.padding(top = Tokens.Space.S2), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                    if (platform.reportsScreen) {
                        RailButton(platform::reportScreen, MyIcon.Camera, "Report from anywhere")
                    }

                    RailButton({ onRoute(Route.Wellness()) }, MyIcon.Leaf, "Wellness & Learning", selected = route is Route.Wellness, tint = colors.leaf)
                    UsageBars(store, state, route, onRoute)
                    RailButton(appearance.onToggleDark, if (appearance.dark) MyIcon.Sun else MyIcon.Moon, if (appearance.dark) "Switch to light mode" else "Switch to dark mode")
                    RailButton({ onRoute(Route.Activity()) }, MyIcon.Activity, "Activity", selected = route is Route.Activity)
                    RailButton({ onRoute(Route.Settings) }, MyIcon.Settings, "Settings", selected = route == Route.Settings)
                }
            }
        }

        VerticalHairline()
    }
}

@Composable
private fun RailButton(onClick: () -> Unit, icon: MyIcon, description: String, selected: Boolean = false, tooltip: String = description, tint: androidx.compose.ui.graphics.Color? = null, stateDescription: String? = null) {
    MyButton(onClick, Modifier.semantics { this.selected = selected }, icon = icon, description = description, size = ButtonSize.Lg, muted = true, selected = selected, tooltip = tooltip, iconColour = tint, stateDescription = stateDescription)
}

@Composable
private fun UsageBars(store: Store, state: AppState, route: Route, onRoute: (Route) -> Unit) {
    val colors = MyTheme.colors
    val bars = fiveHourBars(agentAccounts(state.nodes.values))
    val fills = bars.map { meterColour(it.percent, it.attention) }
    val source = remember { MutableInteractionSource() }
    val cardSource = remember { MutableInteractionSource() }
    val overBars by source.collectIsHoveredAsState()
    val focused by source.collectIsFocusedAsState()
    val overCard by cardSource.collectIsHoveredAsState()
    val touch = LocalTouch.current
    var open by remember { mutableStateOf(false) }
    var sheetOpen by remember { mutableStateOf(false) }
    var providerUsage by remember(store) { mutableStateOf(emptyList<ModelProviderUsage>()) }
    val resets = remember { UseResets() }

    LaunchedEffect(overBars, focused, overCard) {
        if (overBars || focused || overCard) {
            open = true
        } else {
            delay(UsageCardGraceMillis)
            open = false
        }
    }

    LaunchedEffect(store, open, sheetOpen) {
        while (open || sheetOpen) {
            attempt { providerUsage = store.api.modelProviderUsage() }
            delay(MinuteMillis)
        }
    }

    val current = viewedConversation(route, state)?.let { state.conversations[it] }
    val card: @Composable (Boolean, () -> Unit) -> Unit = { inSheet, onOpenHistory ->
        UsageCard(
            chatAccountFirst(agentAccounts(state.nodes.values), current?.agent, current?.let { state.nodes[it.nodeId]?.name }, current?.account),
            providers = providerUsage,
            currentProviderId = current?.providerId,
            onOpenHistory = onOpenHistory,
            resets = resets,
            inSheet = inSheet,
        )
    }

    val buttonSize = touchMin(Tokens.Size.ControlLg)

    Box(
        Modifier
            .size(buttonSize)
            .pressable(
                { if (touch) sheetOpen = true else onRoute(Route.UsageHistory()) },
                description = "Usage",
                shape = ControlShape,
                selected = route is Route.UsageHistory,
                stateDescription = bars.joinToString(", ") { "${it.account} ${it.percent}% of 5 hours" }.ifEmpty { null },
                source = source,
            ),
        contentAlignment = Alignment.Center,
    ) {
        if (bars.isEmpty()) {
            Icon(MyIcon.Gauge, colors.textMuted, Tokens.Size.IconMd)
        } else {
            val gap = UsageBarGap
            val width = ((UsageBarsWidth - gap * (bars.size - 1)) / bars.size).coerceIn(Tokens.Size.Hairline, UsageBarWidth)
            val track = colors.border

            Canvas(Modifier.size(width * bars.size + gap * (bars.size - 1), Tokens.Size.IconMd)) {
                val radius = CornerRadius(Tokens.Size.Hairline.toPx())

                bars.forEachIndexed { index, bar ->
                    val left = index * (width + gap).toPx()
                    val filled = (size.height * bar.percent / 100f).coerceAtLeast(UsageBarFloor.toPx())

                    drawRoundRect(track, Offset(left, 0f), Size(width.toPx(), size.height), radius)
                    drawRoundRect(fills[index], Offset(left, size.height - filled), Size(width.toPx(), filled), radius)
                }
            }
        }

        if (open && !touch && resets.pending == null) {
            val gap = with(LocalDensity.current) { Tokens.Space.S1.roundToPx() }

            Popup(popupPositionProvider = remember(gap) { BesideAnchor(gap) }, properties = PopupProperties(focusable = false)) {
                Box(Modifier.width(Tokens.Size.Menu).hoverable(cardSource)) {
                    card(false) { onRoute(Route.UsageHistory()) }
                }
            }
        }

        if (sheetOpen && resets.pending == null) {
            BottomSheet({ sheetOpen = false }) {
                Box(Modifier.padding(horizontal = Tokens.Space.S2)) {
                    card(true) {
                        sheetOpen = false
                        onRoute(Route.UsageHistory())
                    }
                }
            }
        }

        UseResetDialog(resets) { account, key, creditId -> useBankedReset(store, account, key, creditId) }
    }
}

private const val UsageCardGraceMillis = 300L
private val UsageBarsWidth: Dp = 24.dp
private val UsageBarWidth: Dp = 4.dp
private val UsageBarGap: Dp = 2.dp
private val UsageBarFloor: Dp = 2.dp
