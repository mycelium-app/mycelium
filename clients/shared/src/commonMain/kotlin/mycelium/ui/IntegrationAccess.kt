package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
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
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive
import mycelium.api.AccessScope
import mycelium.api.ChatToolServer
import mycelium.api.FieldLimit
import mycelium.api.FillIn
import mycelium.api.GroupLimits
import mycelium.api.Refuse
import mycelium.api.CloudModels
import mycelium.api.EuModels
import mycelium.api.GroupScope
import mycelium.api.LocalModels
import mycelium.api.ZdrModels
import mycelium.state.RowVerb
import mycelium.state.Store
import mycelium.state.allows
import mycelium.state.withAccess
import mycelium.state.hiddenRows
import mycelium.state.limitsIn
import mycelium.state.withLimits

data class AccessPlace(val scope: AccessScope, val name: String, val icon: MyIcon)

fun accessPlaces(groups: List<mycelium.api.Group>): List<AccessPlace> =
    listOf(
        AccessPlace(AccessScope(CloudModels), "Cloud models", MyIcon.Sliders),
        AccessPlace(AccessScope(ZdrModels), "ZDR models", MyIcon.Shield),
        AccessPlace(AccessScope(EuModels), "EU models", MyIcon.Globe),
        AccessPlace(AccessScope(LocalModels), "Local models", MyIcon.Laptop),
    ) +
        groups.sortedBy { it.name.lowercase() }.map { AccessPlace(AccessScope(GroupScope, it.id), it.name, MyIcon.Layers) }

private fun accessKey(server: ChatToolServer, scope: AccessScope): String = "access:${server.id}:${scope.kind}:${scope.groupId.orEmpty()}"

private fun limitsKey(server: ChatToolServer, groupId: String): String = "limits:${server.id}:$groupId"

internal const val PendingShownAfterMillis = 500L

@Composable
internal fun shownAfterDelay(busy: Boolean): Boolean {
    var shown by remember { mutableStateOf(false) }

    LaunchedEffect(busy) {
        shown = false

        if (busy) {
            delay(PendingShownAfterMillis)
            shown = true
        }
    }

    return busy && shown
}

@Composable
fun IntegrationAccess(store: Store, servers: List<ChatToolServer>, onUpdate: ((List<ChatToolServer>) -> List<ChatToolServer>) -> Unit) {
    val state by store.state.collectAsState()
    val pending by store.rowActions.pending.collectAsState()
    val busy = hiddenRows(pending)
    val places = accessPlaces(state.groups.values.toList())
    var chosen by remember { mutableStateOf(places.first().scope) }
    val place = places.firstOrNull { it.scope == chosen } ?: places.first()
    val accounts = integrationsOf(servers).flatMap { integration -> integration.accounts.map { integration.name to it } }
    var drafts by remember(chosen) { mutableStateOf(mapOf<String, List<String>>()) }

    LaunchedEffect(Unit) {
        store.act { store.refreshGroups() }
    }

    fun set(targets: List<ChatToolServer>, allowed: Boolean) {
        val scope = place.scope
        val changing = targets.filter { it.allows(scope) != allowed }
        val ids = changing.map { it.id }.toSet()

        if (changing.isEmpty()) {
            return
        }

        onUpdate { current -> current.map { if (it.id in ids) it.withAccess(scope, allowed) else it } }
        store.rowActions.run(RowVerb.Update, changing.associate { accessKey(it, scope) to "${accountTitle(it)} for ${place.name}" }, noun = "access") { key ->
            val server = changing.first { accessKey(it, scope) == key }

            try {
                val saved = store.api.setIntegrationAccess(server.id, scope, allowed)

                onUpdate { current -> current.map { if (it.id == saved.id) saved else it } }
            } catch (failure: Exception) {
                onUpdate { current -> current.map { if (it.id == server.id) it.withAccess(scope, !allowed) else it } }

                throw failure
            }
        }
    }

    fun limit(server: ChatToolServer, limits: GroupLimits) {
        val before = server.limitsIn(limits.groupId)

        onUpdate { current -> current.map { if (it.id == server.id) it.withLimits(limits) else it } }
        store.rowActions.run(RowVerb.Update, mapOf(limitsKey(server, limits.groupId) to "${accountTitle(server)} limits for ${place.name}"), noun = "limits") {
            try {
                val saved = store.api.setIntegrationLimits(server.id, limits)

                onUpdate { current -> current.map { if (it.id == saved.id) saved else it } }
            } catch (failure: Exception) {
                onUpdate { current -> current.map { if (it.id == server.id) it.withLimits(before) else it } }

                throw failure
            }
        }
    }

    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val narrow = maxWidth < 560.dp
        val nav: @Composable (Modifier) -> Unit = { modifier ->
            Column(modifier, verticalArrangement = Arrangement.spacedBy(2.dp)) {
                for ((heading, inGroup) in places.groupBy { if (it.scope.kind == GroupScope) "Groups" else "Models" }) {
                    Label(heading, Modifier.padding(start = Tokens.Space.S2, top = Tokens.Space.S2, bottom = Tokens.Space.S1).semantics { heading() }, Tokens.Type.MetaStrong, MyTheme.colors.textMuted)

                    for (entry in inGroup) {
                        val isChosen = entry.scope == place.scope

                        Row(
                            Modifier
                                .fillMaxWidth()
                                .heightIn(min = rowHeight())
                                .pressable({ chosen = entry.scope }, role = Role.Tab, selected = isChosen, shape = ControlShape)
                                .semantics { selected = isChosen }
                                .padding(horizontal = Tokens.Space.S2),
                            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(entry.icon, MyTheme.colors.textMuted, Tokens.Size.IconSm)
                            Label(entry.name, Modifier.weight(1f), maxLines = 1)
                            Label("${servers.count { it.allows(entry.scope) }} of ${servers.size}", style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
                        }
                    }
                }
            }
        }
        val list: @Composable (Modifier) -> Unit = { modifier ->
            Column(modifier, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                    Label(place.name, Modifier.weight(1f).semantics { heading() }, Tokens.Type.UiStrong, maxLines = 1)
                    MyButton({ set(servers, true) }, text = "Allow all", size = ButtonSize.Sm, muted = true)
                    MyButton({ set(servers, false) }, text = "Block all", size = ButtonSize.Sm, muted = true)
                }

                Label(
                    when (place.scope.kind) {
                        CloudModels -> "Agents on Claude, Codex and other hosted models. A tool also needs the conversation's group to allow it."
                        ZdrModels -> "Chats on model providers set to zero data retention or private. A tool also needs the conversation's group to allow it."
                        EuModels -> "Chats on model providers hosted in the EU. A tool also needs the conversation's group to allow it."
                        LocalModels -> "Chats on model providers marked private. A tool also needs the conversation's group to allow it."
                        else -> "Conversations in ${place.name}, and Platform Chats presets acting as ${place.name}."
                    },
                    style = Tokens.Type.Meta,
                    color = MyTheme.colors.textMuted,
                )

                Column {
                    for ((name, server) in accounts) {
                        val on = server.allows(place.scope)
                        val groupId = place.scope.groupId.takeIf { place.scope.kind == GroupScope }
                        val limits = groupId?.takeIf { on }?.let { server.limitsIn(it) }
                        val draft = drafts[server.id].orEmpty()
                        val saving = shownAfterDelay(accessKey(server, place.scope) in busy || groupId?.let { limitsKey(server, it) } in busy)
                        val notIn = if (place.scope.kind == GroupScope) emptyList() else state.groups.values.filter { !server.allows(AccessScope(GroupScope, it.id)) }.map { it.name }.sortedBy { it.lowercase() }

                        Row(Modifier.fillMaxWidth().heightIn(min = 44.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                                Label(name, style = Tokens.Type.UiStrong, maxLines = 1)
                                Label(accountTitle(server), Modifier.weight(1f, fill = false), style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
                            }

                            if (notIn.isNotEmpty()) {
                                Label("Not in ${notIn.joinToString(", ")}", style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
                            }

                            if (limits != null && limits.limits.isNotEmpty()) {
                                Label(if (limits.limits.size == 1) "1 field limited" else "${limits.limits.size} fields limited", style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
                            } else if (limits != null && draft.isEmpty()) {
                                LimitAField(server, emptyList()) { field -> drafts = drafts + (server.id to listOf(field)) }
                            }

                            if (saving) {
                                Label("Saving", style = Tokens.Type.Meta, color = MyTheme.colors.textFaint, maxLines = 1)
                            }

                            Checkbox(on, "$name ${accountTitle(server)} for ${if (place.name.take(2).all { it.isUpperCase() }) place.name else place.name.replaceFirstChar { it.lowercase() }}", { set(listOf(server), !on) }, checkedState = "On", uncheckedState = "Off")
                        }

                        if (limits != null && (limits.limits.isNotEmpty() || draft.isNotEmpty())) {
                            FieldLimits(server, limits, draft, narrow, { drafts = drafts + (server.id to it) }) { limit(server, it) }
                            Spacer(Modifier.height(Tokens.Space.S2))
                        }

                        Hairline()
                    }
                }
            }
        }

        if (narrow) {
            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4)) {
                nav(Modifier.fillMaxWidth())
                list(Modifier.fillMaxWidth())
            }
        } else {
            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S6)) {
                nav(Modifier.width(200.dp))
                list(Modifier.weight(1f))
            }
        }
    }
}

private fun shown(value: JsonElement): String = (value as? JsonPrimitive)?.content ?: value.toString()

@Composable
private fun LimitAField(server: ChatToolServer, limited: List<String>, onChoose: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    val fields = server.tools.flatMap { it.fields }.distinct().sorted() - limited.toSet()

    if (fields.isEmpty()) {
        return
    }

    Box {
        MyButton({ open = true }, text = "Limit a field", icon = MyIcon.Plus, size = ButtonSize.Sm, muted = true, description = "Limit a field of ${accountTitle(server)}")

        if (open) {
            MenuPopup(onDismiss = { open = false }) {
                MenuLabel("Field")

                for (field in fields) {
                    MenuItem(field, onClick = { open = false; onChoose(field) })
                }
            }
        }
    }
}

@Composable
private fun FieldLimits(server: ChatToolServer, limits: GroupLimits, drafts: List<String>, narrow: Boolean, onDrafts: (List<String>) -> Unit, onChange: (GroupLimits) -> Unit) {
    val colors = MyTheme.colors
    val fields = limits.limits.map { it.field }
    val untaken = server.tools.mapNotNull { tool -> fields.filter { it !in tool.fields }.takeIf { it.isNotEmpty() }?.let { tool.name to it } }

    fun replace(field: String, change: (FieldLimit?) -> FieldLimit?) {
        val changed = change(limits.limits.firstOrNull { it.field == field })
        val updated = when {
            changed == null -> limits.limits.filter { it.field != field }
            field in fields -> limits.limits.map { if (it.field == field) changed else it }
            else -> limits.limits + changed
        }

        onChange(limits.copy(limits = updated))
    }

    Column(
        Modifier.fillMaxWidth().background(colors.bgPanel, FloatShape).padding(horizontal = Tokens.Space.S3, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
    ) {
        for (field in fields + drafts) {
            val saved = limits.limits.firstOrNull { it.field == field }
            var adding by remember(server.id, field) { mutableStateOf("") }

            fun add() {
                val value = adding.trim()

                if (value.isEmpty()) {
                    return
                }

                adding = ""

                if (saved == null) {
                    onDrafts(drafts - field)
                }

                replace(field) { it?.copy(allowed = (it.allowed + JsonPrimitive(value)).distinct(), whenMissing = Refuse) ?: FieldLimit(field, listOf(JsonPrimitive(value)), FillIn) }
            }

            val values: @Composable (Modifier) -> Unit = { modifier ->
                FlowRow(modifier, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                    for (value in saved?.allowed.orEmpty()) {
                        Row(Modifier.background(colors.bgSelected, ControlShape).padding(start = Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
                            Label(shown(value), style = Tokens.Type.Ui, maxLines = 1)
                            MyButton({ replace(field) { limit -> limit?.copy(allowed = limit.allowed - value)?.takeIf { it.allowed.isNotEmpty() } } }, icon = MyIcon.Close, description = "Remove ${shown(value)} from $field", size = ButtonSize.Sm, muted = true)
                        }
                    }

                    TextInput(adding, { adding = it }, "Add a value to $field", Modifier.width(140.dp), placeholder = "Add a value…", showLabel = false, onSubmit = ::add)
                }
            }
            val missing: @Composable () -> Unit = {
                if (saved != null) {
                    Segmented(listOf("Fill in", "Refuse"), if (saved.whenMissing == FillIn) "Fill in" else "Refuse", { choice -> replace(field) { it?.copy(whenMissing = if (choice == "Fill in") FillIn else Refuse) } }, "When a call leaves out $field")
                }
            }
            val remove: @Composable () -> Unit = {
                MyButton({ if (saved == null) onDrafts(drafts - field) else replace(field) { null } }, icon = MyIcon.Close, description = "Remove the $field limit", muted = true)
            }

            if (narrow) {
                Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Label(field, Modifier.weight(1f), Tokens.Type.Code, maxLines = 1)
                        remove()
                    }

                    values(Modifier.fillMaxWidth())
                    missing()
                }
            } else {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
                    Label(field, Modifier.width(110.dp), Tokens.Type.Code, maxLines = 1)
                    values(Modifier.weight(1f))
                    missing()
                    remove()
                }
            }
        }

        for ((tool, notTaken) in untaken) {
            val blocked = tool in limits.blockedTools
            val note = "Takes no ${notTaken.joinToString(" or ")}, so it would reach every ${notTaken.joinToString(" and ")}"
            val choice: @Composable () -> Unit = {
                Segmented(listOf("Allow", "Block"), if (blocked) "Block" else "Allow", { picked -> onChange(limits.copy(blockedTools = if (picked == "Block") (limits.blockedTools + tool).distinct() else limits.blockedTools - tool)) }, "$tool in this group")
            }

            if (narrow) {
                Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                    Label(tool, style = Tokens.Type.Code, maxLines = 1)
                    Label(note, style = Tokens.Type.Meta, color = colors.textMuted)
                    choice()
                }
            } else {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
                    Label(tool, Modifier.width(110.dp), Tokens.Type.Code, maxLines = 1)
                    Label(note, Modifier.weight(1f), Tokens.Type.Meta, colors.textMuted)
                    choice()
                }
            }
        }

        LimitAField(server, fields + drafts) { onDrafts(drafts + it) }
    }
}
