package mycelium.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import mycelium.api.GroupIssue
import mycelium.api.IssueView
import mycelium.state.AppState
import mycelium.state.BuiltInViewPrefix
import mycelium.state.NeedsViewPrefix
import mycelium.state.PendingPrefix
import mycelium.state.Store
import mycelium.state.builtInIssueViews
import mycelium.state.chosenIssueView
import mycelium.state.hiddenRows
import mycelium.state.inGroup
import mycelium.state.issueMatches
import mycelium.state.parseIssueQuery
import mycelium.state.qualifierValue
import mycelium.state.savedIssueViews
import mycelium.state.withQualifier

private const val ClosedView = "${BuiltInViewPrefix}closed"

private fun viewIcon(id: String): MyIcon = when (id) {
    ClosedView -> MyIcon.Archive
    "${NeedsViewPrefix}needs you" -> MyIcon.Person
    "${NeedsViewPrefix}needs testing" -> MyIcon.CircleCheck
    else -> if (id.startsWith(NeedsViewPrefix)) MyIcon.Tag else MyIcon.Circle
}

@Composable
fun IssuesSidebar(store: Store, state: AppState, scope: String, onRoute: (Route) -> Unit, modifier: Modifier = Modifier) {
    val memory = store.heldState.of(IssuesList) { IssuesListMemory() }
    val query = memory.query
    val pending by store.rowActions.pending.collectAsState()
    val busy = hiddenRows(pending)
    var naming by remember { mutableStateOf(false) }
    val inScope = state.groupIssues.values.filter { inGroup(it.groupId, scope) }
    val builtIn = builtInIssueViews(inScope.flatMap { it.labels })
    val saved = savedIssueViews(state.issueViews)
    val chosen = chosenIssueView(builtIn + saved, query)
    val project = qualifierValue(query, "project")
    val group = qualifierValue(query, "group")
    val named = inScope.filter { group == null || state.groups[it.groupId]?.name.equals(group, ignoreCase = true) }.mapNotNull { issue -> issue.projectId?.let { state.projects[it]?.name } }
    val projects = (listOfNotNull(project) + named).distinctBy { it.lowercase() }.sortedBy { it.lowercase() }

    fun matching(text: String): List<GroupIssue> {
        val parsed = parseIssueQuery(text)

        return inScope.filter { (parsed.open == null || it.open == parsed.open) && issueMatches(parsed, it, issueContext(state, it)) }
    }

    fun show(text: String) {
        memory.query = text
        onRoute(Route.Issues)
    }

    TabSidebar(modifier) {
        for (view in builtIn) {
            val scoped = withQualifier(view.query, "project", project)

            SidebarItem(view.name, viewIcon(view.id), view == chosen, { show(scoped) }, count = if (view.id == ClosedView) 0 else matching(scoped).size)
        }

        SidebarHeading("Views") {
            MyButton({ naming = true }, text = "Save view", size = ButtonSize.Sm, muted = true)
        }

        for (chip in saved) {
            chip.view?.let { SavedView(store, it, chip == chosen, busy = it.id in busy || it.id.startsWith(PendingPrefix), query) { show(it.query) } }
        }

        if (projects.isNotEmpty()) {
            SidebarHeading("Projects")
        }

        for (name in projects) {
            val selected = name.equals(project, ignoreCase = true)

            SidebarProject(name, state.projects.values, selected, { show(withQualifier(query, "project", name.takeUnless { selected })) }, count = matching(withQualifier(query, "project", name)).size)
        }
    }

    if (naming) {
        ViewNameDialog("Save view", "") { name ->
            naming = false
            name?.let { store.saveIssueView(it, query) }
        }
    }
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
private fun SavedView(store: Store, view: IssueView, selected: Boolean, busy: Boolean, query: String, onClick: () -> Unit) {
    val menu = rememberRowMenuState()
    var renaming by remember(view.id) { mutableStateOf(false) }

    Box(if (view.id.startsWith(PendingPrefix)) Modifier else Modifier.rowContextMenu(menu)) {
        SidebarItem(view.name, MyIcon.Tag, selected, onClick, busy = busy)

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
