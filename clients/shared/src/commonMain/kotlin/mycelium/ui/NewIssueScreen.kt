package mycelium.ui

import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import mycelium.state.AppState
import mycelium.state.Store
import mycelium.state.chosenGroups

private val NewIssueSide = 240.dp

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun NewIssueScreen(store: Store, state: AppState, onCancel: () -> Unit, onOpened: (String) -> Unit) {
    val colors = MyTheme.colors
    val touch = LocalTouch.current
    val filter = LocalGroupFilter.current
    val groups = state.groups.values.sortedBy { it.name.lowercase() }
    val single = chosenGroups(filter).singleOrNull()?.takeIf { it in state.groups }
    var groupId by remember { mutableStateOf(single) }
    var title by remember { mutableStateOf("") }
    var body by remember { mutableStateOf(TextFieldValue("")) }
    var labels by remember { mutableStateOf(emptyList<String>()) }
    var projectId by remember { mutableStateOf<String?>(null) }
    var titleError by remember { mutableStateOf<String?>(null) }
    var groupError by remember { mutableStateOf<String?>(null) }
    val group = groupId?.let { state.groups[it] }
    val knownLabels = state.groupIssues.values.filter { it.groupId == groupId }.flatMap { it.labels }.distinct().sortedBy { it.lowercase() }
    val projects = state.projects.values.filter { groupId == null || it.groupId == groupId }.sortedBy { it.name.lowercase() }

    val create = {
        titleError = if (title.isBlank()) "Enter a title for the issue." else null
        groupError = if (groupId == null) "Choose the group the issue belongs to." else null
        val chosen = groupId

        if (titleError == null && chosen != null) {
            store.openIssue(chosen, title, body.text, labels, projectId, onOpened)
        }
    }

    Column(Modifier.fillMaxSize()) {
        Bar {
            OpenListButton()
            Label("Issues", Modifier.pressable(onCancel, description = "Back to issues", shape = ControlShape).padding(horizontal = Tokens.Space.S1), Tokens.Type.Title, maxLines = 1)
            Label("/ New issue", Modifier.weight(1f), Tokens.Type.Ui, colors.textMuted, maxLines = 1)
        }

        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = if (touch) Tokens.Space.S3 else Tokens.Space.S8, vertical = Tokens.Space.S6), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
            Label(group?.let { "New issue in ${it.name}" } ?: "New issue", Modifier.semantics { heading() }, Tokens.Type.Display)

            val form: @Composable (Modifier) -> Unit = { modifier ->
                Column(modifier, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
                    TextInput(title, { title = it; titleError = null }, label = "Title", modifier = Modifier.fillMaxWidth(), error = titleError, errorAbove = true)

                    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                        Label("Description", style = Tokens.Type.MetaStrong, color = colors.textMuted)
                        MarkdownEditor(body, { body = it }, label = "Description", upload = store::uploadIssueImage, placeholder = "What happens, and what should happen instead", minHeight = 160.dp)
                    }
                }
            }

            val actions: @Composable () -> Unit = {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End)) {
                    MyButton(onCancel, text = "Cancel", variant = ButtonVariant.Outline)
                    MyButton(create, text = "Create issue", variant = ButtonVariant.Primary)
                }
            }

            val side: @Composable (Modifier) -> Unit = { modifier ->
                Column(modifier, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
                    if (single == null) {
                        NewIssueField("Group", groupError) {
                            OptionPicker("Group", groups.map { it.id to it.name }, groupId) { groupId = it; groupError = null; projectId = null }
                        }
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
                                    LabelPicker(knownLabels, labels) { picked -> labels = picked; picking = false }
                                }
                            }
                        }
                    }

                    NewIssueField("Project") {
                        OptionPicker("Project", listOf<Pair<String?, String>>(null to "None") + projects.map { it.id to it.name }, projectId) { projectId = it }
                    }

                    Label("Assistants in ${group?.name ?: "the group"} read it and pick it up. They can comment and move its status. They can't edit or delete what you write.", style = Tokens.Type.Ui, color = colors.textMuted)
                }
            }

            if (touch) {
                form(Modifier.fillMaxWidth())
                side(Modifier.fillMaxWidth())
                actions()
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
    var open by remember { mutableStateOf(false) }
    val shown = options.firstOrNull { it.first == current }?.second ?: "Choose"

    Box {
        MyButton({ open = true }, text = shown, description = "$name: $shown", size = ButtonSize.Sm, muted = current == null, trailingIcon = MyIcon.ChevronDown, selected = open)

        if (open) {
            MenuPopup(onDismiss = { open = false }) {
                MenuLabel(name)

                for ((value, label) in options) {
                    MenuItem(label, onClick = { open = false; onPick(value) }, checked = value == current)
                }
            }
        }
    }
}
