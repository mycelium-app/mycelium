package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import mycelium.api.Group
import mycelium.api.KnowledgeCollection
import mycelium.state.AppState
import mycelium.state.Store

private const val AccessLabel = "Who can read and edit"

@Composable
internal fun CollectionDialog(store: Store, state: AppState, collection: KnowledgeCollection?, colours: Map<String?, Color>, onDismiss: () -> Unit) {
    val colors = MyTheme.colors
    var name by remember { mutableStateOf(collection?.name.orEmpty()) }
    var restricted by remember { mutableStateOf(collection?.restricted == true) }
    var chosen by remember { mutableStateOf(collection?.groupIds.orEmpty().toSet()) }
    var checked by remember { mutableStateOf(false) }
    val nameProblem = if (checked && name.isBlank()) "Enter a name for the collection" else null
    val groupProblem = if (checked && restricted && chosen.isEmpty()) "Choose a group, or choose Everyone" else null

    fun save() {
        checked = true

        if (name.isBlank() || (restricted && chosen.isEmpty())) {
            return
        }

        val groupIds = if (restricted) state.groups.keys.filter { it in chosen } else emptyList()

        if (collection == null) {
            store.knowledge.createCollection(name.trim(), restricted, groupIds)
        } else {
            store.knowledge.updateCollection(collection, name.trim(), restricted, groupIds)
        }

        onDismiss()
    }

    Dialog(onDismiss, width = Tokens.Size.Popover) {
        Label(collection?.name ?: "New collection", Modifier.semantics { heading() }, Tokens.Type.Title)
        TextInput(name, { name = it }, label = "Name", error = nameProblem, onSubmit = ::save)

        Column(Modifier.selectableGroup().semantics { contentDescription = AccessLabel }, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            Label(AccessLabel, style = Tokens.Type.MetaStrong, color = colors.textMuted)
            RadioRow(!restricted, { restricted = false }) { Label("Everyone") }
            RadioRow(restricted, { restricted = true }) { Label("Only these groups") }

            if (restricted) {
                FlowRow(
                    Modifier.fillMaxWidth().padding(start = Tokens.Space.S1 + Tokens.Size.IconMd + Tokens.Space.S2, top = Tokens.Space.S1),
                    horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5),
                    verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5),
                ) {
                    for (group in state.groups.values.sortedBy { it.name.lowercase() }) {
                        GroupTick(group, colours[group.id] ?: colors.textMuted, group.id in chosen) { chosen = if (group.id in chosen) chosen - group.id else chosen + group.id }
                    }
                }
            }

            groupProblem?.let { Label(it, Modifier.semantics { liveRegion = LiveRegionMode.Assertive }, Tokens.Type.MetaStrong, colors.statusFailed) }
        }

        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            MyButton(onDismiss, text = "Cancel", muted = true)
            MyButton(::save, text = "Save", variant = ButtonVariant.Outline)
        }
    }
}

@Composable
private fun GroupTick(group: Group, colour: Color, ticked: Boolean, onToggle: () -> Unit) {
    val colors = MyTheme.colors

    Row(
        Modifier
            .heightIn(min = touchMin(Tokens.Size.ControlMd))
            .pressable(onToggle, role = Role.Checkbox, shape = RoundedCornerShape(Tokens.Radius.Full), base = colors.bgHover, selected = ticked)
            .semantics { toggleableState = ToggleableState(ticked) }
            .padding(horizontal = Tokens.Space.S2_5),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Dot(colour, size = Tokens.Space.S2)
        Label(group.name, color = if (ticked) colors.text else colors.textMuted, maxLines = 1)

        if (ticked) {
            Icon(MyIcon.Check, colors.text, Tokens.Size.IconSm)
        }
    }
}
