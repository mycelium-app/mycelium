package mycelium.ui

import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import mycelium.api.GroupIssue
import mycelium.api.IssueStatus
import mycelium.state.AppState
import mycelium.state.Choice
import mycelium.state.IssueAuthorYou
import mycelium.state.IssueContext
import mycelium.state.IssueSort
import mycelium.state.PendingPrefix
import mycelium.state.Store
import mycelium.state.hiddenRows
import mycelium.state.inGroup
import mycelium.state.issueMatches
import mycelium.state.parseIssueQuery
import mycelium.state.qualifierValue
import mycelium.state.sortedIssues
import mycelium.state.utcStamp
import mycelium.state.withQualifier

private const val DefaultIssueQuery = "is:open"
private const val SkeletonRows = 3

fun issueContext(state: AppState, issue: GroupIssue) = IssueContext(issue.projectId?.let { state.projects[it]?.name }, state.groups[issue.groupId]?.name, issue.participants)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun IssuesScreen(store: Store, state: AppState, onOpen: (String) -> Unit, onNew: () -> Unit) {
    val colors = MyTheme.colors
    val touch = LocalTouch.current
    val group = LocalGroupFilter.current
    var query by remember { mutableStateOf(DefaultIssueQuery) }
    var sort by remember { mutableStateOf(IssueSort.Newest) }
    val loaded by store.loaded.collectAsState()
    val loadFailures by store.loadFailures.collectAsState()
    val pending by store.rowActions.pending.collectAsState()
    val load = { store.load(IssuesList) { store.refreshGroupIssues() } }

    LaunchedEffect(Unit) {
        load()
    }

    val inScope = state.groupIssues.values.filter { inGroup(it.groupId, group) }
    val parsed = parseIssueQuery(query)
    val matching = inScope.filter { issueMatches(parsed, it, issueContext(state, it)) }
    val openCount = matching.count { it.open }
    val closedCount = matching.size - openCount
    val shown = sortedIssues(matching.filter { parsed.open == null || it.open == parsed.open }, sort)
    val labels = inScope.flatMap { it.labels }.groupingBy { it }.eachCount().toList().sortedBy { it.first.lowercase() }
    val groups = inScope.mapNotNull { state.groups[it.groupId]?.name }.distinct().sortedBy { it.lowercase() }
    val chosenGroup = qualifierValue(query, "group")
    val projects = inScope.filter { issue -> chosenGroup == null || state.groups[issue.groupId]?.name.equals(chosenGroup, ignoreCase = true) }.mapNotNull { issue -> issue.projectId?.let { state.projects[it]?.name } }.distinct().sortedBy { it.lowercase() }
    val authors = (listOf(IssueAuthorYou) + inScope.flatMap { it.participants }).distinct()
    val busy = hiddenRows(pending)

    Column(Modifier.fillMaxSize()) {
        Bar {
            OpenListButton()
            BarTitle("Issues")
        }

        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(if (touch) Tokens.Space.S3 else Tokens.Space.S8, Tokens.Space.S6), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4)) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                TextInput(query, { query = it }, label = "Search issues", modifier = Modifier.weight(1f), showLabel = false, leadingIcon = MyIcon.Search, placeholder = "is:open label:UX")

                if (!touch) {
                    LabelsMenu(labels, qualifierValue(query, "label")) { query = withQualifier(query, "label", it) }
                }

                MyButton(onNew, text = "New issue", variant = ButtonVariant.Primary)
            }

            Column(Modifier.fillMaxWidth().border(Tokens.Size.Hairline, colors.border, FloatShape)) {
                FlowRow(
                    Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S1_5),
                    horizontalArrangement = Arrangement.spacedBy(if (touch) Tokens.Space.S1 else Tokens.Space.S4),
                    verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
                    itemVerticalAlignment = Alignment.CenterVertically,
                ) {
                    StateTab(MyIcon.Issue, "$openCount Open", parsed.open == true) { query = withQualifier(query, "is", "open") }
                    StateTab(MyIcon.CircleCheck, "$closedCount Closed", parsed.open == false) { query = withQualifier(query, "is", "closed") }

                    if (!touch) {
                        Spacer(Modifier.weight(1f))
                    }

                    FilterMenu("Author", authors, qualifierValue(query, "author")) { query = withQualifier(query, "author", it) }
                    FilterMenu("Label", labels.map { it.first }, qualifierValue(query, "label")) { query = withQualifier(query, "label", it) }
                    FilterMenu("Group", groups, chosenGroup) { query = withQualifier(query, "group", it) }
                    FilterMenu("Project", projects, qualifierValue(query, "project")) { query = withQualifier(query, "project", it) }
                    FilterMenu("Status", IssueStatus.entries.map { it.label }, qualifierValue(query, "status")) { query = withQualifier(query, "status", it) }
                    SortMenu(sort) { sort = it }
                }

                when {
                    IssuesList !in loaded && inScope.isEmpty() && IssuesList !in loadFailures -> repeat(SkeletonRows) { IssueRowSkeleton() }
                    IssuesList in loadFailures && inScope.isEmpty() -> {
                        Hairline()
                        LoadFailedState("issues", load, Modifier.fillMaxWidth().heightIn(min = 160.dp))
                    }
                    shown.isEmpty() -> {
                        Hairline()
                        EmptyState(if (inScope.isEmpty()) "No issues yet. Open one and the group's assistants pick it up." else "No issue matches.", Modifier.fillMaxWidth().heightIn(min = 160.dp))
                    }
                    else -> {
                        val (pinned, rest) = shown.partition { it.pinnedAt != null }

                        if (pinned.isNotEmpty()) {
                            Hairline()
                            Label("Pinned", Modifier.padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S1_5).semantics { heading() }, Tokens.Type.Meta, colors.textMuted)
                        }

                        for (issue in pinned + rest) {
                            Hairline()
                            IssueRow(store, state, issue, busy = issue.id in busy || issue.id.startsWith(PendingPrefix), onOpen = { onOpen(issue.id) })
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun StateTab(icon: MyIcon, text: String, selected: Boolean, onClick: () -> Unit) {
    val colors = MyTheme.colors
    val tint = if (selected) colors.text else colors.textMuted

    Row(
        Modifier.heightIn(min = touchMin(Tokens.Size.ControlMd)).pressable(onClick, role = Role.Tab, selected = false, shape = ControlShape).padding(horizontal = Tokens.Space.S1),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, tint, Tokens.Size.IconSm)
        Label(text, style = if (selected) Tokens.Type.UiStrong.copy(fontWeight = FontWeight.SemiBold) else Tokens.Type.Ui, color = tint, maxLines = 1)
    }
}

@Composable
private fun FilterMenu(name: String, options: List<String>, current: String?, onSelect: (String?) -> Unit) {
    val choices = listOf(Choice("", "Any ${name.lowercase()}")) + options.map { Choice(it, it) }
    val chosen = options.firstOrNull { it.equals(current, ignoreCase = true) } ?: ""

    OptionMenu(name, choices, chosen, { onSelect(it.ifEmpty { null }) }, title = "Filter by ${name.lowercase()}", size = ButtonSize.Sm, buttonText = current ?: name, description = "$name: ${current ?: "any"}")
}

@Composable
private fun SortMenu(sort: IssueSort, onSelect: (IssueSort) -> Unit) {
    var open by remember { mutableStateOf(false) }

    Box {
        MyButton({ open = true }, text = sort.label, description = "Sort: ${sort.label}", size = ButtonSize.Sm, muted = true, trailingIcon = MyIcon.ChevronDown, selected = open)

        if (open) {
            MenuPopup(onDismiss = { open = false }) {
                MenuLabel("Sort by")

                for (option in IssueSort.entries) {
                    MenuItem(option.label, onClick = { open = false; onSelect(option) }, checked = option == sort)
                }
            }
        }
    }
}

@Composable
private fun LabelsMenu(labels: List<Pair<String, Int>>, current: String?, onSelect: (String?) -> Unit) {
    var open by remember { mutableStateOf(false) }

    Box {
        MyButton({ open = true }, text = "Labels", icon = MyIcon.Tag, variant = ButtonVariant.Outline, selected = open)

        if (open) {
            MenuPopup(onDismiss = { open = false }) {
                MenuLabel("Labels in use")

                if (labels.isEmpty()) {
                    MenuItem("No labels yet", onClick = { open = false }, greyed = true)
                }

                for ((label, count) in labels) {
                    MenuItem(label, onClick = { open = false; onSelect(if (label.equals(current, ignoreCase = true)) null else label) }, checked = label.equals(current, ignoreCase = true), hint = count.toString())
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun IssueRow(store: Store, state: AppState, issue: GroupIssue, busy: Boolean, onOpen: () -> Unit) {
    val menu = rememberRowMenuState()
    val colors = MyTheme.colors
    val touch = LocalTouch.current
    val project = issue.projectId?.let { state.projects[it] }
    val place = listOfNotNull(state.groups[issue.groupId]?.name, project?.name).joinToString(" / ")
    val stamp = utcStamp(if (issue.open) issue.createdAt else issue.closedAt ?: issue.updatedAt)
    val opened = if (issue.open) "opened $stamp by you" else "closed $stamp"
    val title = if (issue.unread) Tokens.Type.Title else Tokens.Type.Title.copy(fontWeight = FontWeight.Normal)
    val progress: @Composable () -> Unit = {
        IssueStatusPill(issue.status)

        if (issue.comments > 0) {
            Row(Modifier.semantics { contentDescription = "${issue.comments} comments" }, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                Icon(MyIcon.Chat, colors.textMuted, Tokens.Size.IconSm)
                Label(issue.comments.toString(), style = Tokens.Type.Meta, color = colors.textMuted)
            }
        }
    }

    Row(
        Modifier.fillMaxWidth().rowContextMenu(menu).pressable(onOpen, description = "#${issue.number} ${issue.title}${if (issue.unread) ", unread" else ""}", stateDescription = if (busy) "Saving" else null).padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S3),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.width(20.dp), contentAlignment = Alignment.Center) {
            Icon(if (issue.open) MyIcon.Issue else MyIcon.CircleCheck, if (issue.open) colors.statusDone else colors.textMuted)
        }

        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5)) {
            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
                if (project != null) {
                    ProjectIcon(project)
                }

                if (place.isNotEmpty()) {
                    Label(place, Modifier.weight(1f, fill = false), Tokens.Type.Meta, colors.textMuted, maxLines = 1)
                }

                Label(if (issue.number == 0) "Opening" else "#${issue.number}", style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
            }

            if (touch) {
                Label(issue.title, style = title, color = if (busy) colors.textMuted else colors.text, maxLines = 1)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5), itemVerticalAlignment = Alignment.CenterVertically) {
                    progress()
                    Label(stamp, style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)

                    for (label in issue.labels) {
                        IssueLabel(label)
                    }
                }
            } else {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5), itemVerticalAlignment = Alignment.CenterVertically) {
                    Label(issue.title, style = title, color = if (busy) colors.textMuted else colors.text)

                    for (label in issue.labels) {
                        IssueLabel(label)
                    }
                }

                Label(opened, style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
            }
        }

        if (!touch) {
            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3), verticalAlignment = Alignment.CenterVertically) {
                progress()
            }
        }
    }

    RowMenuPopup(menu) { close ->
        IssuePinItem(store, issue, close)
    }
}

@Composable
private fun IssueRowSkeleton() {
    Hairline()
    Row(Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S3).semantics { contentDescription = "Loading issues" }, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3), verticalAlignment = Alignment.CenterVertically) {
        SkeletonBlock(Modifier.size(Tokens.Size.IconMd))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5)) {
            SkeletonBlock(Modifier.widthIn(max = 160.dp).fillMaxWidth(0.25f).height(Tokens.Space.S3))
            SkeletonBlock(Modifier.fillMaxWidth(0.55f).height(Tokens.Space.S4))
            SkeletonBlock(Modifier.widthIn(max = 200.dp).fillMaxWidth(0.3f).height(Tokens.Space.S3))
        }
        SkeletonBlock(Modifier.width(64.dp).height(18.dp))
    }
}
