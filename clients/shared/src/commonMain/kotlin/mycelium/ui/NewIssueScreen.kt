package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import mycelium.api.GroupIssueDraft
import mycelium.state.AppState
import mycelium.state.Choice
import mycelium.state.IssueComposerView
import mycelium.state.Store
import mycelium.state.chosenGroups

private val NewIssueSide = 240.dp

private val FloatingIssueWidth = 420.dp

private const val IssueDraftLoad = "issue-draft"

@Composable
fun NewIssueScreen(store: Store, state: AppState, onCancel: () -> Unit, onOpened: (String) -> Unit) {
    val touch = LocalTouch.current
    val group = draftGroupId(state)?.let { state.groups[it] }

    LaunchedEffect(Unit) {
        store.showIssueComposer(IssueComposerView.Open)
        store.load(IssueDraftLoad) { store.refreshIssueDraft() }
    }

    Column(Modifier.fillMaxSize()) {
        Bar {
            OpenListButton()
            Label("Issues", Modifier.pressable(onCancel, description = "Back to issues", shape = ControlShape).padding(horizontal = Tokens.Space.S1), Tokens.Type.Title, maxLines = 1)
            Label("/ New issue", Modifier.weight(1f), Tokens.Type.Ui, MyTheme.colors.textMuted, maxLines = 1)
        }

        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = if (touch) Tokens.Space.S3 else Tokens.Space.S8, vertical = Tokens.Space.S6), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
            Label(group?.let { "New issue in ${it.name}" } ?: "New issue", Modifier.semantics { heading() }, Tokens.Type.Display)
            IssueComposer(store, state, stacked = touch, onOpened = onOpened, onCancel = onCancel)
        }
    }
}

@Composable
fun FloatingIssueComposer(store: Store, state: AppState, phone: Boolean, onExpand: () -> Unit, onOpened: (String) -> Unit) {
    val draft = state.issueDraft

    if (draft == GroupIssueDraft() || state.issueComposer == IssueComposerView.Closed) {
        return
    }

    val colors = MyTheme.colors
    val shape = if (phone) RoundedCornerShape(topStart = Tokens.Radius.Card, topEnd = Tokens.Radius.Card) else RoundedCornerShape(Tokens.Radius.Card)
    val title = draft.title.ifBlank { "New issue" }
    val group = draftGroupId(state)?.let { state.groups[it] }
    val hide = { store.showIssueComposer(IssueComposerView.Closed) }

    BoxWithConstraints(Modifier.fillMaxSize().padding(if (phone) 0.dp else Tokens.Space.S4), contentAlignment = if (phone) Alignment.BottomCenter else Alignment.BottomEnd) {
        val window = Modifier
            .then(if (phone) Modifier.fillMaxWidth() else Modifier.width(FloatingIssueWidth))
            .heightIn(max = maxHeight * 0.8f)
            .shadow(Tokens.Space.S2, shape, ambientColor = colors.shadowFloat, spotColor = colors.shadowFloat)
            .background(colors.bgRaised, shape)
            .border(Tokens.Size.Hairline, colors.borderControl, shape)
            .then(if (phone) Modifier.navigationBarsPadding() else Modifier)

        if (state.issueComposer == IssueComposerView.Collapsed) {
            Row(window.padding(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                Row(
                    Modifier.weight(1f).pressable({ store.showIssueComposer(IssueComposerView.Open) }, description = "Show the draft issue: $title", shape = ControlShape).padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1_5),
                    horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(MyIcon.Issue, colors.textMuted, Tokens.Size.IconMd)
                    Label(title, Modifier.weight(1f), Tokens.Type.Ui, maxLines = 1)
                    Icon(MyIcon.ChevronUp, colors.textMuted, Tokens.Size.IconMd)
                }

                MyButton(hide, icon = MyIcon.Close, description = "Hide the draft issue", muted = true)
            }
        } else {
            Column(window) {
                Row(Modifier.fillMaxWidth().padding(start = Tokens.Space.S3, top = Tokens.Space.S1, end = Tokens.Space.S1, bottom = Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                    Label(group?.let { "New issue in ${it.name}" } ?: "New issue", Modifier.weight(1f).semantics { heading() }, Tokens.Type.Title, maxLines = 1)
                    MyButton({ store.showIssueComposer(IssueComposerView.Collapsed) }, icon = MyIcon.ChevronDown, description = "Collapse the draft issue", muted = true)
                    MyButton(onExpand, icon = MyIcon.Expand, description = "Open the draft issue as a page", muted = true)
                    MyButton(hide, icon = MyIcon.Close, description = "Hide the draft issue", muted = true)
                }

                Hairline()

                Column(Modifier.verticalScroll(rememberScrollState()).padding(Tokens.Space.S3)) {
                    IssueComposer(store, state, stacked = true, onOpened = onOpened, onCancel = null)
                }
            }
        }
    }
}

@Composable
private fun draftGroupId(state: AppState): String? = state.issueDraft.groupId?.takeIf { it in state.groups } ?: chosenGroups(LocalGroupFilter.current).singleOrNull()?.takeIf { it in state.groups }

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun IssueComposer(store: Store, state: AppState, stacked: Boolean, onOpened: (String) -> Unit, onCancel: (() -> Unit)?) {
    val colors = MyTheme.colors
    val groups = state.groups.values.sortedBy { it.name.lowercase() }
    val single = chosenGroups(LocalGroupFilter.current).singleOrNull()?.takeIf { it in state.groups }
    val draft = state.issueDraft
    val groupId = draftGroupId(state)
    val title = draft.title
    var body by remember { mutableStateOf(TextFieldValue(draft.body, TextRange(draft.body.length))) }
    val labels = draft.labels
    val projectId = draft.projectId
    val types = groupId?.let { state.issueTypes[it] }.orEmpty().sortedBy { it.position }
    val typeId = draft.typeId?.takeIf { chosen -> types.any { it.id == chosen } }
    var titleError by remember { mutableStateOf<String?>(null) }
    var groupError by remember { mutableStateOf<String?>(null) }
    var typeError by remember { mutableStateOf<String?>(null) }
    val group = groupId?.let { state.groups[it] }
    val knownLabels = state.groupIssues.values.filter { it.groupId == groupId }.flatMap { it.labels }.distinct().sortedBy { it.lowercase() }
    val projects = state.projects.values.filter { groupId == null || it.groupId == groupId }.sortedBy { it.name.lowercase() }

    LaunchedEffect(Unit) {
        store.load { store.refreshGroups() }
        store.load { store.refreshProjects() }
        store.load { store.refreshIssueTypes() }
    }

    LaunchedEffect(draft.body) {
        if (draft.body != body.text) {
            body = TextFieldValue(draft.body, TextRange(draft.body.length))
        }
    }

    val create = { keepWriting: Boolean ->
        titleError = if (title.isBlank()) "Enter a title for the issue." else null
        groupError = if (groupId == null) "Choose the group the issue belongs to." else null
        typeError = if (groupId != null && typeId == null) "Choose a type for the issue." else null
        val chosen = groupId

        if (titleError == null && typeId != null && chosen != null) {
            if (keepWriting) {
                store.openIssue(chosen, title, body.text, labels, projectId, typeId, next = GroupIssueDraft(groupId = chosen, projectId = projectId, typeId = typeId)) {}
            } else {
                store.openIssue(chosen, title, body.text, labels, projectId, typeId, onOpened = onOpened)
            }
        }
    }

    val form: @Composable (Modifier) -> Unit = { modifier ->
        Column(modifier, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
            TextInput(title, { store.editIssueDraft { draft -> draft.copy(title = it) }; titleError = null }, label = "Title", modifier = Modifier.fillMaxWidth(), error = titleError, errorAbove = true)

            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                Label("Description", style = Tokens.Type.MetaStrong, color = colors.textMuted)
                CompositionLocalProvider(LocalRemoteImages provides remember { store.issueImages() }) {
                    MarkdownEditor(body, { edited -> body = edited; store.editIssueDraft { it.copy(body = edited.text) } }, label = "Description", upload = store::uploadIssueImage, placeholder = "What happens, and what should happen instead", minHeight = if (onCancel == null) 96.dp else 160.dp)
                }
            }
        }
    }

    val actions: @Composable () -> Unit = {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End)) {
            if (draft != GroupIssueDraft()) {
                MyButton({ store.discardIssueDraft(); onCancel?.invoke() }, text = "Discard draft", muted = true)
                Spacer(Modifier.weight(1f))
            }

            if (onCancel != null) {
                MyButton(onCancel, text = "Cancel", variant = ButtonVariant.Outline)
            }

            SplitButton("Create issue", { create(false) }, listOf(SplitAlternative("Create and new", { create(true) })))
        }
    }

    val side: @Composable (Modifier) -> Unit = { modifier ->
        Column(modifier, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
            if (single == null) {
                NewIssueField("Group", groupError) {
                    OptionPicker("Group", groups.map { it.id to it.name }, groupId) { store.editIssueDraft { draft -> draft.copy(groupId = it, projectId = null, typeId = null) }; groupError = null }
                }
            }

            NewIssueField("Type", typeError) {
                OptionPicker("Type", types.map { it.id to it.name }, typeId) { store.editIssueDraft { draft -> draft.copy(typeId = it) }; typeError = null }
            }

            NewIssueField("Labels") {
                var picking by remember { mutableStateOf(false) }

                Box {
                    if (labels.isEmpty()) {
                        MyButton({ picking = true }, text = "Add labels", icon = MyIcon.Tag, size = ButtonSize.Sm, muted = true)
                    } else {
                        FlowRow(Modifier.pressable({ picking = true }, description = "Labels: ${labels.joinToString()}. Change", shape = ControlShape), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                            labels.forEach { IssueLabel(it) }
                        }
                    }

                    if (picking) {
                        MenuPopup(onDismiss = { picking = false }) {
                            LabelPicker(knownLabels, labels) { picked -> store.editIssueDraft { it.copy(labels = picked) }; picking = false }
                        }
                    }
                }
            }

            NewIssueField("Project") {
                OptionPicker("Project", listOf<Pair<String?, String>>(null to "None") + projects.map { it.id to it.name }, projectId) { picked ->
                    val pickedGroup = picked?.let { state.projects[it]?.groupId }
                    store.editIssueDraft { draft -> draft.copy(projectId = picked, groupId = pickedGroup ?: draft.groupId) }
                    if (pickedGroup != null) {
                        groupError = null
                    }
                }
            }

            if (onCancel != null) {
                Label("Assistants in ${group?.name ?: "the group"} read it and pick it up. They can comment and move its status. They can't edit or delete what you write.", style = Tokens.Type.Ui, color = colors.textMuted)
            }
        }
    }

    if (stacked) {
        Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
            form(Modifier.fillMaxWidth())
            side(Modifier.fillMaxWidth())
            actions()
        }
    } else {
        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S6)) {
            Column(Modifier.weight(1f).widthIn(max = Tokens.Size.Measure), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
                form(Modifier.fillMaxWidth())
                actions()
            }


            side(Modifier.width(NewIssueSide))
        }
    }
}

@Composable
private fun NewIssueField(title: String, error: String? = null, content: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5)) {
        Label(title, Modifier.semantics { heading() }, Tokens.Type.MetaStrong, MyTheme.colors.textMuted)
        error?.let { Label(it, style = Tokens.Type.MetaStrong, color = MyTheme.colors.statusFailed) }
        content()
        Hairline(Modifier.padding(top = Tokens.Space.S1_5))
    }
}

@Composable
private fun <T> OptionPicker(name: String, options: List<Pair<T, String>>, current: T, onPick: (T) -> Unit) {
    val choices = options.map { (value, label) -> Choice(value?.toString().orEmpty(), label) }
    val shown = options.firstOrNull { it.first == current }

    OptionMenu(name, choices, shown?.first?.toString().orEmpty(), { picked -> options.firstOrNull { it.first?.toString().orEmpty() == picked }?.let { onPick(it.first) } }, size = ButtonSize.Sm, buttonText = shown?.second ?: "Choose")
}
