package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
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
import mycelium.api.AccessScope
import mycelium.api.ChatToolServer
import mycelium.api.CloudModels
import mycelium.api.GroupScope
import mycelium.api.LocalModels
import mycelium.state.RowVerb
import mycelium.state.Store
import mycelium.state.hiddenRows

data class AccessPlace(val scope: AccessScope, val name: String, val icon: MyIcon)

fun accessPlaces(groups: List<mycelium.api.Group>): List<AccessPlace> =
    listOf(AccessPlace(AccessScope(CloudModels), "Cloud models", MyIcon.Sliders), AccessPlace(AccessScope(LocalModels), "Local models", MyIcon.Laptop)) +
        groups.sortedBy { it.name.lowercase() }.map { AccessPlace(AccessScope(GroupScope, it.id), it.name, MyIcon.Layers) }

fun ChatToolServer.allows(scope: AccessScope): Boolean = when (scope.kind) {
    CloudModels -> !blocked.cloud
    LocalModels -> !blocked.local
    else -> scope.groupId !in blocked.groups
}

fun ChatToolServer.withAccess(scope: AccessScope, allowed: Boolean): ChatToolServer = when (scope.kind) {
    CloudModels -> copy(blocked = blocked.copy(cloud = !allowed))
    LocalModels -> copy(blocked = blocked.copy(local = !allowed))
    else -> copy(blocked = blocked.copy(groups = if (allowed) blocked.groups - scope.groupId.orEmpty() else (blocked.groups + scope.groupId.orEmpty()).distinct()))
}

private fun accessKey(server: ChatToolServer, scope: AccessScope): String = "access:${server.id}:${scope.kind}:${scope.groupId.orEmpty()}"

private const val PendingShownAfterMillis = 500L

@Composable
private fun shownAfterDelay(busy: Boolean): Boolean {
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
                        LocalModels -> "Chats on model providers marked private. A tool also needs the conversation's group to allow it."
                        else -> "Conversations in ${place.name}. A tool also needs the conversation's model to allow it."
                    },
                    style = Tokens.Type.Meta,
                    color = MyTheme.colors.textMuted,
                )

                Column {
                    for ((name, server) in accounts) {
                        val on = server.allows(place.scope)
                        val saving = shownAfterDelay(accessKey(server, place.scope) in busy)
                        val notIn = if (place.scope.kind == GroupScope) emptyList() else server.blocked.groups.mapNotNull { state.groups[it]?.name }.sortedBy { it.lowercase() }

                        Row(Modifier.fillMaxWidth().heightIn(min = 44.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                                Label(name, style = Tokens.Type.UiStrong, maxLines = 1)
                                Label(accountTitle(server), Modifier.weight(1f, fill = false), style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
                            }

                            if (notIn.isNotEmpty()) {
                                Label("Not in ${notIn.joinToString(", ")}", style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
                            }

                            if (saving) {
                                Label("Saving", style = Tokens.Type.Meta, color = MyTheme.colors.textFaint, maxLines = 1)
                            }

                            Checkbox(on, "$name ${accountTitle(server)} for ${place.name.replaceFirstChar { it.lowercase() }}", { set(listOf(server), !on) }, checkedState = "On", uncheckedState = "Off")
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
