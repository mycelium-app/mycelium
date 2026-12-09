package mycelium.ui

import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.background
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
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.graphics.Color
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
import mycelium.api.IssueView
import mycelium.state.AppState
import mycelium.state.Choice
import mycelium.state.IssueAuthorYou
import mycelium.state.IssueContext
import mycelium.state.IssueSort
import mycelium.state.IssueTreeRow
import mycelium.state.NeedsViewPrefix
import mycelium.state.PendingPrefix
import mycelium.state.Store
import mycelium.state.blockers
import mycelium.state.hiddenRows
import mycelium.state.inGroup
import mycelium.state.issueMatches
import mycelium.state.issueTree
import mycelium.state.issueViewChips
import mycelium.state.parseIssueQuery
import mycelium.state.qualifierValue
import mycelium.state.sameIssueQuery
import mycelium.state.sortedIssues
import mycelium.state.utcStamp
import mycelium.state.withQualifier

private const val DefaultIssueQuery = "is:open"
private const val SkeletonRows = 3
private val ViewChipShape = RoundedCornerShape(percent = 50)

fun issueContext(state: AppState, issue: GroupIssue) = IssueContext(issue.projectId?.let { state.projects[it]?.name }, state.groups[issue.groupId]?.name, issue.participants, issueTypeOf(state, issue)?.name)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun IssuesScreen(store: Store, state: AppState, onOpen: (String) -> Unit, onNew: () -> Unit) {
    val colors = MyTheme.colors
    val touch = LocalTouch.current
    val group = LocalGroupFilter.current
    val memory = store.heldState.of(IssuesList) { IssuesListMemory() }
    var query by memory::query
    var sort by remember { mutableStateOf(IssueSort.Newest) }
    var selected by remember { mutableStateOf(setOf<String>()) }
    var editingLabels by remember { mutableStateOf(false) }
    var naming by remember { mutableStateOf(false) }
    val loaded by store.loaded.collectAsState()
    val loadFailures by store.loadFailures.collectAsState()
    val pending by store.rowActions.pending.collectAsState()
    val load = {
        store.load(IssuesList) {
            store.refreshGroups()
            store.refreshProjects()
            store.refreshGroupIssues()
            store.refreshIssueTypes()
            store.refreshIssueViews()
        }
    }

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
    val groupIds = state.groups.keys.filter { inGroup(it, group) }
    val chosenGroup = qualifierValue(query, "group")
    val projects = inScope.filter { issue -> chosenGroup == null || state.groups[issue.groupId]?.name.equals(chosenGroup, ignoreCase = true) }.mapNotNull { issue -> issue.projectId?.let { state.projects[it]?.name } }.distinct().sortedBy { it.lowercase() }
    val types = groupIds.flatMap { state.issueTypes[it].orEmpty() }.sortedBy { it.position }.map { it.name }.distinctBy { it.lowercase() }
    val authors = (listOf(IssueAuthorYou) + inScope.flatMap { it.participants }).distinct()
    val busy = hiddenRows(pending)
    val chosen = shown.filter { it.id in selected }
    val views = issueViewChips(labels.map { it.first }, state.issueViews)

    Column(Modifier.fillMaxSize()) {
        Bar {
            OpenListButton()
            BarTitle("Issues")
        }

        Column(Modifier.fillMaxSize().verticalScroll(memory.scroll).padding(if (touch) Tokens.Space.S3 else Tokens.Space.S8, Tokens.Space.S6), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4)) {
            FlowRow(
                Modifier.fillMaxWidth().semantics { contentDescription = "Views" },
                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                itemVerticalAlignment = Alignment.CenterVertically,
            ) {
                for (chip in views) {
                    val count = if (chip.id.startsWith(NeedsViewPrefix)) inScope.count { it.open && issueMatches(parseIssueQuery(chip.query), it, issueContext(state, it)) } else null
                    val chosenView = sameIssueQuery(chip.query, query)
                    val saving = chip.id in busy || chip.id.startsWith(PendingPrefix)
                    val view = chip.view

                    if (view == null) {
                        ViewChip(chip.name, count, chosenView, saving) { query = chip.query }
                    } else {
                        SavedViewChip(store, view, chosenView, saving, query) { query = view.query }
                    }
                }

                ViewChip("Save view", null, selected = false, busy = false, icon = MyIcon.Plus) { naming = true }
            }

            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                TextInput(query, { query = it }, label = "Search issues", modifier = Modifier.weight(1f), showLabel = false, leadingIcon = MyIcon.Search, placeholder = "is:open type:Bug")

                if (!touch) {
                    MyButton({ editingLabels = true }, text = "Labels and types", icon = MyIcon.Tag, variant = ButtonVariant.Outline, selected = editingLabels)
                }

                MyButton(onNew, text = "New issue", variant = ButtonVariant.Primary)
            }

            Column(Modifier.fillMaxWidth().background(colors.bgRaised, FloatShape)) {
                FlowRow(
                    Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1_5),
                    horizontalArrangement = Arrangement.spacedBy(if (touch) Tokens.Space.S1 else Tokens.Space.S4),
                    verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
                    itemVerticalAlignment = Alignment.CenterVertically,
                ) {
                    Checkbox(
                        shown.isNotEmpty() && chosen.size == shown.size,
                        "Select all shown issues",
                        { selected = if (chosen.size == shown.size) emptySet() else shown.map { it.id }.toSet() },
                        checkedState = "Selected",
                        uncheckedState = "Not selected",
                        partly = chosen.isNotEmpty() && chosen.size < shown.size,
                        partlyState = "Some selected",
                    )
                    StateTab(MyIcon.Issue, "$openCount Open", parsed.open == true) { query = withQualifier(query, "is", "open") }
                    StateTab(MyIcon.CircleCheck, "$closedCount Closed", parsed.open == false) { query = withQualifier(query, "is", "closed") }

                    if (!touch) {
                        Spacer(Modifier.weight(1f))
                    }

                    FilterMenu("Author", authors, qualifierValue(query, "author")) { query = withQualifier(query, "author", it) }
                    FilterMenu("Label", labels.map { it.first }, qualifierValue(query, "label")) { query = withQualifier(query, "label", it) }
                    FilterMenu("Type", types, qualifierValue(query, "type")) { query = withQualifier(query, "type", it) }
                    FilterMenu("Group", groups, chosenGroup) { query = withQualifier(query, "group", it) }
                    FilterMenu("Project", projects, qualifierValue(query, "project")) { query = withQualifier(query, "project", it) }
                    FilterMenu("Status", IssueStatus.entries.map { it.label }, qualifierValue(query, "status")) { query = withQualifier(query, "status", it) }
                    SortMenu(sort) { sort = it }

                    if (touch) {
                        MyButton({ editingLabels = true }, text = "Labels and types", icon = MyIcon.Tag, size = ButtonSize.Sm, muted = true)
                    }
                }

                if (chosen.isNotEmpty()) {
                    Hairline()
                    FlowRow(
                        Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S1_5).semantics { contentDescription = "Selected issues" },
                        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
                        itemVerticalAlignment = Alignment.CenterVertically,
                    ) {
                        Label("${chosen.size} selected", style = Tokens.Type.UiStrong)
                        MyButton({ store.markIssuesRead(chosen); selected = emptySet() }, text = "Mark as read", icon = MyIcon.Check, variant = ButtonVariant.Outline, size = ButtonSize.Sm)
                        MyButton({ selected = emptySet() }, icon = MyIcon.Close, description = "Clear selection", size = ButtonSize.Sm, muted = true)
                    }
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

                        for (row in pinned.map { IssueTreeRow(it, 0, false) } + issueTree(rest)) {
                            val issue = row.issue

                            Hairline()
                            IssueRow(
                                store,
                                state,
                                row,
                                selected = issue.id in selected,
                                busy = issue.id in busy || issue.id.startsWith(PendingPrefix),
                                onSelect = { selected = if (issue.id in selected) selected - issue.id else selected + issue.id },
                                onOpen = { onOpen(issue.id) },
                            )
                        }
                    }
                }
            }
        }
    }

    if (editingLabels) {
        LabelsAndTypesDialog(store, state, groupIds, labels, qualifierValue(query, "label"), onFilterLabel = { query = withQualifier(query, "label", it) }, onDismiss = { editingLabels = false })
    }

    if (naming) {
        ViewNameDialog("Save view", "") { name ->
            naming = false
            name?.let { store.saveIssueView(it, query) }
        }
    }
}

class IssuesListMemory {
    var query by mutableStateOf(DefaultIssueQuery)
    val scroll = ScrollState(0)
}

@Composable
private fun ViewNameDialog(title: String, initial: String, onDone: (String?) -> Unit) {
    var name by remember { mutableStateOf(initial) }
    var failure by remember { mutableStateOf<String?>(null) }
    val save = {
        if (name.isBlank()) {
            failure = "Enter a name for the view"
        } else {
            onDone(name.trim())
        }
    }

    RenameDialog(title, "View name", name, { name = it; failure = null }, save, onDismiss = { onDone(null) }, failure = failure, onDismissFailure = { failure = null })
}

@Composable
private fun ViewChip(text: String, count: Int?, selected: Boolean, busy: Boolean, modifier: Modifier = Modifier, icon: MyIcon? = null, onClick: () -> Unit) {
    val colors = MyTheme.colors
    val tint = if (selected && !busy) colors.text else colors.textMuted
    val description = listOfNotNull(text, count?.let { "$it open" }).joinToString(", ")

    Row(
        modifier
            .heightIn(min = touchMin(Tokens.Size.ControlMd))
            .pressable(onClick, description = description, shape = ViewChipShape, base = if (icon != null) Color.Transparent else if (selected) colors.bgSelected else colors.bgRaised, selected = selected, stateDescription = if (busy) "Saving" else if (icon != null) null else if (selected) "Selected" else "Not selected")
            .padding(horizontal = Tokens.Space.S3),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) {
            Icon(icon, colors.textMuted, Tokens.Size.IconSm)
        }

        Label(text, style = Tokens.Type.UiStrong, color = tint, maxLines = 1)

        if (count != null) {
            Label(count.toString(), style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
        }
    }
}

@Composable
private fun SavedViewChip(store: Store, view: IssueView, selected: Boolean, busy: Boolean, query: String, onClick: () -> Unit) {
    val menu = rememberRowMenuState()
    var renaming by remember(view.id) { mutableStateOf(false) }

    Box(if (view.id.startsWith(PendingPrefix)) Modifier else Modifier.rowContextMenu(menu)) {
        ViewChip(view.name, null, selected, busy, onClick = onClick)

        RowMenuPopup(menu) { close ->
            MenuItem("Rename", onClick = { close(); renaming = true }, leading = MyIcon.Pencil)
            MenuItem("Update to current filter", onClick = { close(); store.updateIssueView(view, query = query) }, leading = MyIcon.Refresh)
            Hairline(Modifier.padding(vertical = Tokens.Space.S1))
            MenuItem("Delete view", onClick = { close(); store.deleteIssueView(view) }, leading = MyIcon.Trash, danger = true)
        }
    }

    if (renaming) {
        ViewNameDialog("Rename view", view.name) { name ->
            renaming = false
            name?.takeIf { it != view.name }?.let { store.updateIssueView(view, name = it) }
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

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun IssueRow(store: Store, state: AppState, row: IssueTreeRow, selected: Boolean, busy: Boolean, onSelect: () -> Unit, onOpen: () -> Unit) {
    val issue = row.issue
    val menu = rememberRowMenuState()
    val colors = MyTheme.colors
    val touch = LocalTouch.current
    val project = issue.projectId?.let { state.projects[it] }
    val type = issueTypeOf(state, issue)
    val place = listOfNotNull(state.groups[issue.groupId]?.name, project?.name).joinToString(" / ")
    val stamp = utcStamp(if (issue.open) issue.createdAt else issue.closedAt ?: issue.updatedAt)
    val opened = if (issue.open) "opened $stamp by ${issue.author ?: "you"}" else "closed $stamp"
    val blockers = issue.blockers()
    val blockedBy = blockers.takeIf { issue.open && it.isNotEmpty() }?.joinToString(", ", prefix = "Blocked by ") { "#${it.number}" }
    val title = if (issue.unread) Tokens.Type.Title else Tokens.Type.Title.copy(fontWeight = FontWeight.Normal)
    val indent = (if (touch) Tokens.Space.S4 else Tokens.Size.ControlMd) * row.depth
    val description = listOfNotNull("#${issue.number} ${issue.title}", type?.name, "unread".takeIf { issue.unread }, blockedBy).joinToString(", ")
    val progress: @Composable () -> Unit = {
        if (issue.subIssues > 0) {
            SubIssueProgress(issue)
        }

        IssueStatusPill(issue.status)

        if (issue.comments > 0) {
            Row(Modifier.semantics { contentDescription = "${issue.comments} comments" }, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                Icon(MyIcon.Chat, colors.textMuted, Tokens.Size.IconSm)
                Label(issue.comments.toString(), style = Tokens.Type.Meta, color = colors.textMuted)
            }
        }
    }
    val heading: @Composable () -> Unit = {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5), itemVerticalAlignment = Alignment.CenterVertically) {
            if (type != null) {
                IssueTypePill(type)
            }

            Label(issue.title, style = title, color = if (busy) colors.textMuted else colors.text, maxLines = if (touch) 1 else Int.MAX_VALUE)

            if (issue.unread) {
                UnreadDot(colors.statusWorking)
            }

            if (!touch) {
                for (label in issue.labels) {
                    IssueLabel(label)
                }
            }
        }
    }

    Box(Modifier.fillMaxWidth().rowContextMenu(menu)) {
        Row(Modifier.fillMaxWidth().padding(start = Tokens.Space.S2 + indent), verticalAlignment = Alignment.CenterVertically) {
            Checkbox(selected, "Select #${issue.number} ${issue.title}", onSelect, checkedState = "Selected", uncheckedState = "Not selected")

            if (row.hasChildren) {
                MyButton({ store.setIssueCollapsed(issue, !issue.collapsed) }, icon = if (issue.collapsed) MyIcon.ChevronRight else MyIcon.ChevronDown, description = "${if (issue.collapsed) "Show" else "Hide"} the sub-issues of #${issue.number}", size = ButtonSize.Sm, muted = true, stateDescription = if (issue.collapsed) "Collapsed" else "Expanded")
            }

            Row(
                Modifier.weight(1f).pressable(onOpen, description = description, stateDescription = if (busy) "Saving" else null).padding(start = Tokens.Space.S1, end = Tokens.Space.S4, top = Tokens.Space.S3, bottom = Tokens.Space.S3),
                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(Modifier.width(20.dp), contentAlignment = Alignment.Center) {
                    IssueStateIcon(issue)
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

                    heading()

                    if (touch) {
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5), itemVerticalAlignment = Alignment.CenterVertically) {
                            progress()
                            Label(stamp, style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)

                            for (label in issue.labels) {
                                IssueLabel(label)
                            }
                        }

                        blockedBy?.let { Label(it, style = Tokens.Type.Meta, color = colors.statusAttention, maxLines = 1) }
                    } else {
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), itemVerticalAlignment = Alignment.CenterVertically) {
                            Label(opened, style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                            blockedBy?.let {
                                Label("·", style = Tokens.Type.Meta, color = colors.textMuted)
                                Label(it, style = Tokens.Type.Meta, color = colors.statusAttention, maxLines = 1)
                            }
                        }
                    }
                }

                if (!touch) {
                    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3), verticalAlignment = Alignment.CenterVertically) {
                        progress()
                    }
                }
            }
        }

        RowMenuPopup(menu) { close ->
            IssuePinItem(store, issue, close)
        }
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
