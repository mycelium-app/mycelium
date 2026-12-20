package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.Image
import androidx.compose.foundation.text.BasicText
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import mycelium.api.Assistant
import mycelium.api.PatchAssistantRequest
import mycelium.api.ConversationStatus
import mycelium.state.sessionOpenOn
import mycelium.state.AllGroups
import mycelium.state.AllStates
import mycelium.state.dutyLine
import mycelium.state.ArchivedState
import mycelium.state.AppState
import mycelium.state.Choice
import mycelium.state.GroupByGroup
import mycelium.state.GroupByNone
import mycelium.state.GroupByState
import mycelium.state.NoGroup
import mycelium.state.groupChoiceOf
import mycelium.state.groupNames
import mycelium.state.groupScope
import mycelium.state.Store
import mycelium.state.assistantRows
import mycelium.state.assistantStateName
import mycelium.state.ago

private val StateChoices = listOf(Choice(AllStates, "All states"), Choice("working", "Working"), Choice("input", "Needs input"), Choice("idle", "Idle"), Choice(ArchivedState, "Archived"))
private val GroupByChoices = listOf(Choice(GroupByNone, "No grouping"), Choice(GroupByGroup, "Group"), Choice(GroupByState, "State"))

@Composable
internal fun AssistantAvatar(assistant: Assistant, size: androidx.compose.ui.unit.Dp = Tokens.Size.Avatar) {
    val colors = MyTheme.colors
    val tint = namedColour(assistant.colour)
    val foreground = if (tint != null) colors.bgContent else colors.textMuted
    val sha256 = assistant.avatarSha256
    val named = projectIconNamed(assistant.icon)
    val drawn = rememberAvatar(sha256)

    Box(Modifier.size(size).clip(CircleShape).background(tint ?: colors.bgSelected).clearAndSetSemantics {}, contentAlignment = Alignment.Center) {
        if (sha256 != null && drawn != null) {
            Image(drawn, contentDescription = null, Modifier.size(size), contentScale = ContentScale.Crop)
        } else if (sha256 == null && named != null) {
            StrokedPaths(named.paths.asList(), foreground, size * AvatarIconScale)
        } else {
            val fontSize = with(LocalDensity.current) { (size * AvatarLetterScale).toSp() }

            Label(assistant.name.trim().take(1).uppercase(), style = Tokens.Type.MetaStrong.copy(fontSize = fontSize, lineHeight = fontSize), color = foreground)
        }
    }
}

private const val AvatarIconScale = 0.6f
private const val AvatarLetterScale = 0.6f

@Composable
internal fun AssistantStateMark(state: String) {
    when (state) {
        "working" -> StatusMark(assistantStateName(state), Tone.Working, MyIcon.Working)
        "input" -> StatusMark(assistantStateName(state), Tone.Attention, MyIcon.Alert)
        else -> Label(assistantStateName(state), color = MyTheme.colors.textMuted)
    }
}

@Composable
internal fun AssistantMenuItems(store: Store, state: AppState, assistant: Assistant, close: () -> Unit, onSettings: () -> Unit) {
    if (assistant.archivedAt != null) {
        MenuItem("Restore", onClick = { close(); store.act { store.patchAssistant(assistant, PatchAssistantRequest(archived = false)) } }, leading = MyIcon.Archive)

        return
    }

    val conversation = assistant.conversationId?.let { state.conversations[it] }

    MenuItem(if (assistant.pinnedAt == null) "Pin" else "Unpin", onClick = { close(); store.act { store.patchAssistant(assistant, PatchAssistantRequest(pinned = assistant.pinnedAt == null)) } }, leading = MyIcon.Pin)

    if (conversation != null && conversation.sessionOpenOn(state.nodes[conversation.nodeId])) {
        MenuItem("Close session", onClick = { close(); store.act { store.api.closeSession(conversation.id) } }, leading = MyIcon.Stop)
    }

    if (conversation?.status == ConversationStatus.Failed) {
        MenuItem("Retry", onClick = { close(); store.act { store.api.retryConversation(conversation.id) } }, leading = MyIcon.Refresh)
        MenuItem("Dismiss", onClick = { close(); store.dismissFailure(conversation) }, leading = MyIcon.Check)
    }

    if (assistant.conversationId != null) {
        MenuItem("Clear", onClick = { close(); store.clearAssistant(assistant) }, leading = MyIcon.Eraser)
    }

    MenuItem("Settings", onClick = { close(); onSettings() }, leading = MyIcon.Sliders)

    if (assistant.builtinKey != null) {
        return
    }

    MenuItem("Archive", onClick = { close(); store.act { store.patchAssistant(assistant, PatchAssistantRequest(archived = true)) } }, leading = MyIcon.Archive)
}

internal fun LazyListScope.sidebarAssistantItems(store: Store, state: AppState, assistants: List<Assistant>, route: Route, onRoute: (Route) -> Unit, showGroup: Boolean, team: Boolean = false) {
    item(key = if (team) "team-label" else "assistants-label") {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Label(if (team) "Team" else "Assistants", Modifier.weight(1f).padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1).semantics { heading() }, Tokens.Type.Meta, MyTheme.colors.textMuted)
            MyButton({ onRoute(if (team) Route.Team else Route.Assistants) }, text = "Show all", size = ButtonSize.Sm, muted = true, description = if (team) "Show all team agents" else "Show all assistants")

            if (team) {
                MyButton({ onRoute(Route.NewTeamAgent) }, icon = MyIcon.Plus, size = ButtonSize.Sm, muted = true, description = "New team agent")
            }
        }
    }

    for (assistant in assistants) {
    item(key = "assistant-${assistant.id}") {
        val menu = rememberRowMenuState()

        val groupName = assistant.groupId?.takeIf { showGroup }?.let { state.groups[it]?.name }
        val shownName = listOfNotNull(groupName, assistant.name).joinToString(" ")
        val pingHeld = store.wellness.holdsPings(LocalHoursView.current?.closed(assistant.groupId) == true)
        val unread = state.conversations[assistant.conversationId]?.unread == true && !pingHeld
        val line = assistant.duty?.let { dutyLine(it) }

        Box(Modifier.fillMaxWidth().rowContextMenu(menu), contentAlignment = Alignment.CenterStart) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .heightIn(min = rowHeight())
                    .pressable({ onRoute(Route.Assistant(assistant.id)) }, description = "$shownName${if (unread) ", unread" else ""}, ${line ?: assistantStateName(assistant.state)}${if (assistant.pinnedAt != null) ", pinned" else ""}", selected = route == Route.Assistant(assistant.id) || menu.open, shape = BlockShape)
                    .padding(horizontal = Tokens.Space.S2),
                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                AssistantAvatar(assistant)

                Column(Modifier.weight(1f).padding(vertical = if (line == null) 0.dp else Tokens.Space.S1)) {
                    BasicText(
                        buildAnnotatedString {
                            if (groupName != null) {
                                withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) { append(groupName) }
                                append(" ")
                            }

                            append(assistant.name)
                        },
                        style = Tokens.Type.Ui.themed().copy(color = MyTheme.colors.text, fontWeight = if (unread) FontWeight.SemiBold else null),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )

                    line?.let { Label(it, style = Tokens.Type.Meta, color = MyTheme.colors.textMuted) }
                }

                when {
                    line != null -> if (unread) UnreadDot()
                    assistant.state == "working" -> Icon(MyIcon.Working, MyTheme.colors.statusWorking, Tokens.Size.IconSm)
                    assistant.state == "input" -> Icon(MyIcon.Alert, MyTheme.colors.statusAttention, Tokens.Size.IconSm)
                    else -> if (unread) UnreadDot() else assistant.lastActiveAt?.let { Label(ago(it), style = Tokens.Type.Meta, color = MyTheme.colors.textFaint, maxLines = 1) }
                }

                if (assistant.pinnedAt != null) {
                    Icon(MyIcon.Pin, MyTheme.colors.textMuted, Tokens.Size.IconSm)
                }
            }

            RowMenuPopup(menu) { close ->
                AssistantMenuItems(store, state, assistant, close, onSettings = { onRoute(Route.AssistantSettings(assistant.id)) })
            }
        }
    }

    }

}

private const val AssistantsList = "assistants"

@Composable
fun AssistantsScreen(store: Store, state: AppState, onOpen: (Assistant) -> Unit, onSettings: (Assistant) -> Unit, onNew: () -> Unit, creating: Boolean = false, onCloseNew: () -> Unit = {}, team: Boolean = false) {
    val colors = MyTheme.colors
    val sidebarGroup = LocalGroupFilter.current
    var query by remember { mutableStateOf("") }
    val closedGroups = LocalHoursView.current?.closedGroupIds.orEmpty()
    var group by remember(sidebarGroup) { mutableStateOf(groupChoiceOf(sidebarGroup)) }
    var showing by remember { mutableStateOf(AllStates) }
    var groupBy by remember { mutableStateOf(GroupByNone) }
    val menus = remember { mutableMapOf<String, RowMenuState>() }

    var archived by remember { mutableStateOf(emptyList<Assistant>()) }

    val loadFailures by store.loadFailures.collectAsState()
    val load = { store.load(AssistantsList) { store.loadAssistants() } }

    LaunchedEffect(Unit) {
        load()
    }

    LaunchedEffect(showing) {
        if (showing == ArchivedState) {
            store.act { archived = store.api.assistants(archived = true) }
        }
    }

    val groupChoices = listOf(Choice(AllGroups, "All groups")) + state.groups.values.filter { it.id !in closedGroups }.sortedBy { it.name.lowercase() }.map { Choice(it.id, it.name) } + Choice(NoGroup, "No group")
    val noun = if (team) "team agent" else "assistant"
    val newLabel = "New $noun"
    val listed = (archived.associateBy { it.id } + state.assistants).values.filter { (it.duty != null) == team }
    val sections = assistantRows(listed, state.groups, query, groupScope(group, closedGroups), showing, groupBy)

    Column(Modifier.fillMaxSize()) {
        Bar {
            OpenListButton()
            BarTitle(if (team) "Team" else "Assistants")
            Box(Modifier.weight(1f))
            MyButton(onNew, text = newLabel, icon = MyIcon.Plus, variant = ButtonVariant.Outline)
        }

        Column(Modifier.weight(1f).fillMaxWidth().verticalScrollWithBar().padding(Tokens.Space.S4), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                ListSearch(query, { query = it }, if (team) "team agents" else "assistants")
                OptionMenu("Group", groupChoices, group, { group = it }, title = "Show", icon = MyIcon.Group, buttonText = groupNames(group, state.groups))
                OptionMenu("State", StateChoices, showing, { showing = it }, title = "State")
                OptionMenu("Group by", GroupByChoices, groupBy, { groupBy = it }, title = "Group by")
            }

            if (sections.isEmpty() && AssistantsList in loadFailures && state.assistants.isEmpty()) {
                LoadFailedState("assistants", load)
            } else if (sections.isEmpty()) {
                val none = listed.isEmpty()

                EmptyState(if (none) "No ${noun}s. Choose $newLabel to add one." else "No $noun matches.") {
                    if (none) {
                        MyButton(onNew, text = newLabel, icon = MyIcon.Plus, variant = ButtonVariant.Outline)
                    }
                }
            }

            for (section in sections) {
                section.title?.let { Label(it, Modifier.semantics { heading() }, Tokens.Type.UiStrong, colors.textMuted) }

                val assistants = section.rows

                Table(
                    listOf(
                        Col("Name", 100.dp, weight = 1f),
                        Col("Description", 120.dp, weight = 1f, priority = 1),
                        Col("State", 110.dp, preferred = 110.dp),
                        Col("Wakes", 88.dp, max = 160.dp, priority = 1),
                        Col("Last active", 88.dp, max = 120.dp),
                        Col("", 24.dp, preferred = 24.dp, priority = 1),
                        ActionColumn,
                    ),
                    assistants.size,
                    { row, column ->
                        val assistant = assistants[row]

                        when (column) {
                            0 -> TableCell.Slot(assistant.name, Tokens.Space.S8) {
                                Row(
                                    Modifier.rowContextMenu(menus.getOrPut(assistant.id) { RowMenuState() }).pressable({ onOpen(assistant) }, role = Role.Button, description = "Open ${assistant.name}", shape = BlockShape).padding(vertical = Tokens.Space.S1),
                                    horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    AssistantAvatar(assistant)
                                    Label(assistant.name, maxLines = 1)

                                    if (assistant.builtinKey != null) {
                                        Tag("Built in")
                                    }
                                }
                            }

                            1 -> TableCell.Text(assistant.description.orEmpty(), color = colors.textMuted)
                            2 -> assistant.duty?.let { TableCell.Text(dutyLine(it), color = colors.textMuted) } ?: TableCell.Slot { AssistantStateMark(assistant.state) }
                            3 -> TableCell.Text(assistant.wakes ?: "Never", color = colors.textMuted)
                            4 -> TableCell.Text(assistant.lastActiveAt?.let { ago(it) } ?: "Never", color = colors.textMuted)
                            5 -> TableCell.Slot {
                                if (assistant.pinnedAt != null) {
                                    Icon(MyIcon.Pin, colors.textMuted, Tokens.Size.IconSm)
                                }
                            }

                            else -> TableCell.Slot {
                                RowMenu(assistant.name, menus.getOrPut(assistant.id) { RowMenuState() }) { close ->
                                    AssistantMenuItems(store, state, assistant, close, onSettings = { onSettings(assistant) })
                                }
                            }
                        }
                    },
                    lazy = false,
                )
            }
        }
    }

    if (creating) {
        if (team) {
            NewTeamAgentDialog(store, state, onDismiss = onCloseNew, onCreated = { created -> onCloseNew(); onOpen(created) })
        } else {
            NewAssistantDialog(store, state, onDismiss = onCloseNew, onCreated = { created -> onCloseNew(); onOpen(created) })
        }
    }
}
