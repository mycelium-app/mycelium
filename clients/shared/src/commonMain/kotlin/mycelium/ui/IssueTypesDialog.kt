package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import mycelium.api.IssueType
import mycelium.state.AppState
import mycelium.state.Choice
import mycelium.state.Store

private const val LabelsTab = "Labels"
private const val TypesTab = "Types"
private val TypeNameWidth = 160.dp

@Composable
fun LabelsAndTypesDialog(store: Store, state: AppState, groupIds: List<String>, labels: List<Pair<String, Int>>, currentLabel: String?, onFilterLabel: (String?) -> Unit, onDismiss: () -> Unit) {
    var tab by remember { mutableStateOf(LabelsTab) }

    Dialog(onDismiss = onDismiss) {
        Label("Labels and types", Modifier.semantics { heading() }, Tokens.Type.Title)
        TabRow(listOf(LabelsTab, TypesTab), tab, { tab = it }, groupLabel = "Labels and types")

        if (tab == LabelsTab) {
            LabelsInUse(labels, currentLabel) { label -> onFilterLabel(label); onDismiss() }
        } else {
            GroupTypes(store, state, groupIds)
        }

        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            MyButton(onDismiss, text = "Done", variant = ButtonVariant.Outline)
        }
    }
}

@Composable
private fun LabelsInUse(labels: List<Pair<String, Int>>, current: String?, onSelect: (String?) -> Unit) {
    if (labels.isEmpty()) {
        Label("No labels yet. Add them on an issue.", style = Tokens.Type.Ui, color = MyTheme.colors.textMuted)

        return
    }

    Column {
        for ((label, count) in labels) {
            val chosen = label.equals(current, ignoreCase = true)

            MenuItem(label, onClick = { onSelect(if (chosen) null else label) }, checked = chosen, hint = count.toString(), leadingContent = { IssueLabel(label) }, description = "Show issues labelled $label")
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun GroupTypes(store: Store, state: AppState, groupIds: List<String>) {
    val colors = MyTheme.colors
    val groups = groupIds.mapNotNull { state.groups[it] }.sortedBy { it.name.lowercase() }
    var groupId by remember { mutableStateOf(groups.firstOrNull()?.id) }
    val types = groupId?.let { state.issueTypes[it] }.orEmpty().sortedBy { it.position }
    var adding by remember { mutableStateOf("") }
    var colour by remember { mutableStateOf(IssueTypeColours.first().name.lowercase()) }
    var error by remember { mutableStateOf<String?>(null) }
    var deleting by remember { mutableStateOf<IssueType?>(null) }

    if (groups.isEmpty() || groupId == null) {
        Label("Create a group first. Each group has its own types.", style = Tokens.Type.Ui, color = colors.textMuted)

        return
    }

    if (groups.size > 1) {
        OptionMenu("Group", groups.map { Choice(it.id, it.name) }, groupId, { groupId = it }, size = ButtonSize.Sm, buttonText = state.groups[groupId]?.name, description = "Group: ${state.groups[groupId]?.name}")
    }

    Column {
        types.forEachIndexed { index, type ->
            TypeRow(store, state, type, first = index == 0, last = index == types.lastIndex, onMove = { step ->
                val ids = types.map { it.id }.toMutableList()
                ids.add(index + step, ids.removeAt(index))
                store.act { store.orderIssueTypes(type.groupId, ids) }
            }, onDelete = { deleting = type })
        }
    }

    val add = {
        val name = adding.trim()

        when {
            name.isEmpty() -> error = "Enter a name for the type."
            types.any { it.name.equals(name, ignoreCase = true) } -> error = "${state.groups[groupId]?.name ?: "This group"} already has a type called $name."
            else -> {
                val chosenGroup = groupId

                if (chosenGroup != null) {
                    store.act { store.createIssueType(chosenGroup, name, colour) }
                }

                adding = ""
                error = null
            }
        }
    }

    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2), itemVerticalAlignment = Alignment.Bottom) {
        TextInput(adding, { adding = it; error = null }, label = "New type", modifier = Modifier.widthIn(min = TypeNameWidth).weight(1f), placeholder = "Chore", error = error, onSubmit = add)
        ColourMenu(colour) { colour = it }
        MyButton(add, text = "Add type", icon = MyIcon.Plus, variant = ButtonVariant.Outline)
    }

    deleting?.let { type ->
        DeleteTypeDialog(store, state, type, types.filter { it.id != type.id }) { deleting = null }
    }
}

@Composable
private fun TypeRow(store: Store, state: AppState, type: IssueType, first: Boolean, last: Boolean, onMove: (Int) -> Unit, onDelete: () -> Unit) {
    val count = state.groupIssues.values.count { it.typeId == type.id }
    var renaming by remember(type.id) { mutableStateOf(false) }

    Row(Modifier.fillMaxWidth().heightIn(min = rowHeight()), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
        if (renaming) {
            RenameField(type.name, "Type name", { name ->
                renaming = false

                if (!name.isNullOrEmpty() && name != type.name) {
                    store.act { store.updateIssueType(type, name = name) }
                }
            }, Modifier.weight(1f))
        } else {
            IssueTypePill(type)
            Label(if (count == 1) "1 issue" else "$count issues", Modifier.weight(1f), Tokens.Type.Meta, MyTheme.colors.textMuted, maxLines = 1)
        }

        MyButton({ if (!first) onMove(-1) }, icon = MyIcon.ArrowUp, description = "Move ${type.name} up", size = ButtonSize.Sm, muted = true, stateDescription = if (first) "First" else null)
        MyButton({ if (!last) onMove(1) }, icon = MyIcon.ArrowDown, description = "Move ${type.name} down", size = ButtonSize.Sm, muted = true, stateDescription = if (last) "Last" else null)

        RowMenu(type.name) { close ->
            MenuItem("Rename", onClick = { close(); renaming = true }, leading = MyIcon.Pencil)
            MenuLabel("Colour")

            for (accent in IssueTypeColours) {
                val name = accent.name.lowercase()

                MenuItem(accent.label, onClick = { close(); store.act { store.updateIssueType(type, colour = name) } }, checked = type.colour == name, leadingColour = issueTypeHue(name))
            }

            MenuItem("Delete", onClick = { close(); onDelete() }, leading = MyIcon.Trash)
        }
    }
}

@Composable
private fun ColourMenu(colour: String, onPick: (String) -> Unit) {
    val choices = IssueTypeColours.map { Choice(it.name.lowercase(), it.label) }

    OptionMenu("Colour", choices, colour, onPick, size = ButtonSize.Md, variant = ButtonVariant.Outline, description = "Colour: ${choices.firstOrNull { it.id == colour }?.name}")
}

@Composable
private fun DeleteTypeDialog(store: Store, state: AppState, type: IssueType, others: List<IssueType>, onDismiss: () -> Unit) {
    val count = state.groupIssues.values.count { it.typeId == type.id }
    var target by remember { mutableStateOf(others.firstOrNull { it.name.equals("Task", ignoreCase = true) }?.id ?: others.firstOrNull()?.id) }

    Dialog(onDismiss = onDismiss) {
        Label("Delete the ${type.name} type?", Modifier.semantics { heading() }, Tokens.Type.Title)

        when {
            others.isEmpty() -> Label("A group needs at least one type. Add another type before you delete this one.", style = Tokens.Type.Ui, color = MyTheme.colors.textMuted)
            count == 0 -> Label("No issues use it.", style = Tokens.Type.Ui, color = MyTheme.colors.textMuted)
            else -> Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5)) {
                Label(if (count == 1) "1 issue is a ${type.name}. Move it to:" else "$count issues are ${type.name}. Move them to:", style = Tokens.Type.Ui)
                OptionMenu("Move to", others.map { Choice(it.id, it.name) }, target, { target = it }, size = ButtonSize.Sm, variant = ButtonVariant.Outline, description = "Move its issues to ${others.firstOrNull { it.id == target }?.name}")
            }
        }

        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End)) {
            MyButton(onDismiss, text = "Cancel", muted = true)

            if (others.isNotEmpty()) {
                MyButton({ onDismiss(); store.act { store.deleteIssueType(type, target.takeIf { count > 0 }) } }, text = "Delete type", variant = ButtonVariant.Danger)
            }
        }
    }
}
