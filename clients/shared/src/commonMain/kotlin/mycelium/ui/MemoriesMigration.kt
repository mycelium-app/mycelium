package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import mycelium.api.ApiException
import mycelium.api.ControlPlaneUnreachable
import mycelium.api.MemoriesApp
import mycelium.api.MemoriesRow
import mycelium.state.Choice
import mycelium.state.Store

private const val MemoriesAppList = "memories-app"

private const val Stay = ""

@Composable
fun MemoriesMigration(store: Store) {
    val state by store.state.collectAsState()

    MigrationSection(store, "Memories", MemoriesAppList, "the Memories connection", state.memoriesApp, store::refreshMemoriesApp) { app ->
        MemoriesConnection(store, app)
    }
}

@Composable
private fun MemoriesConnection(store: Store, app: MemoriesApp) {
    val colors = MyTheme.colors
    val scope = rememberCoroutineScope()
    var chosen by remember { mutableStateOf<String?>(null) }
    var connecting by remember { mutableStateOf(false) }
    var failure by remember { mutableStateOf<String?>(null) }
    var confirmingMove by remember { mutableStateOf(false) }
    var confirmingGoBack by remember { mutableStateOf(false) }
    var showingRefused by remember { mutableStateOf(false) }
    val machineName = app.machine?.name.orEmpty()

    fun disconnect() {
        store.act {
            store.changeMemoriesApp({ shown -> shown.copy(state = "not_connected", machine = null, error = null, moveState = "idle", moveError = null, rows = emptyList()) }) {
                store.api.disconnectMemories()
            }
        }
    }

    fun startMove() {
        store.act {
            store.changeMemoriesApp({ shown -> shown.copy(moveState = "moving", moveError = null, problems = emptyList(), rows = shown.rows.map { it.copy(state = if (it.stays) "stays" else "waiting", there = 0) }) }) {
                store.api.startMemoriesMove()
            }
        }
    }

    LaunchedEffect(app.refused.isEmpty()) {
        if (app.refused.isEmpty()) {
            showingRefused = false
        }
    }

    if (app.state == "not_connected") {
        val machine = app.machines.firstOrNull { it.id == chosen } ?: app.machines.firstOrNull()

        fun connect() {
            if (connecting || machine == null) {
                return
            }

            failure = null
            connecting = true

            scope.launch {
                try {
                    store.api.connectMemories(machine.id)
                    store.refreshMemoriesApp()
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (refused: ApiException) {
                    failure = refused.message
                } catch (_: Exception) {
                    failure = ControlPlaneUnreachable
                } finally {
                    connecting = false
                }
            }
        }

        Column(Modifier.widthIn(max = Tokens.Size.FormColumn), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            Label("Machine with Memories", style = Tokens.Type.MetaStrong, color = colors.textMuted)

            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f)) {
                    OptionMenu("Machine with Memories", app.machines.map { Choice(it.id, it.name) }, machine?.id, { chosen = it; failure = null }, label = "Choose a machine", variant = ButtonVariant.Outline, fill = true)
                }

                MyButton(::connect, text = "Connect", variant = ButtonVariant.Primary, icon = if (connecting) MyIcon.Working else null, stateDescription = if (connecting) "Connecting" else null)
            }

            if (app.machines.isEmpty()) {
                Label("No machine has Memories yet. Install Mycelium Runtime on one of your machines, and open Memories there.", Modifier.semantics { liveRegion = LiveRegionMode.Polite }, Tokens.Type.Meta, colors.textMuted)
            }

            (failure ?: app.error)?.let {
                Label(it, Modifier.semantics { liveRegion = LiveRegionMode.Assertive }, Tokens.Type.Meta, colors.statusFailed)
            }
        }

        return
    }

    if (app.state == "waiting") {
        MigrationHeader("Memories", machineName, "Allow Mycelium in the Memories window, under To check", onCancel = ::disconnect)

        return
    }

    val cancel = {
        store.act {
            store.changeMemoriesApp({ shown -> shown.copy(moveState = "cancelled", rows = shown.rows.map { it.copy(state = "none") }) }) {
                store.api.cancelMemoriesMove()
            }
        }
    }
    val offSince = app.offSince
    val note = when {
        offSince != null && app.inUse -> "Off since ${utcMoment(offSince)}. Agents recall from the copy in Mycelium."
        offSince != null -> "Off since ${utcMoment(offSince)}."
        else -> app.inUseSince?.let { "In use since ${utcMoment(it)}" }
    }

    MigrationHeader(
        "Memories",
        machineName,
        note,
        onCancel = cancel.takeIf { app.moving },
        menu = { close ->
            if (app.inUse) {
                MenuItem("Go back to Mycelium's copies", onClick = { close(); confirmingGoBack = true }, leading = MyIcon.Move)
            } else {
                MenuItem("Disconnect", onClick = { close(); disconnect() }, leading = MyIcon.Close)
            }
        },
    ) {
        if (!app.inUse) {
            MyButton({ confirmingMove = true }, text = "Move to Memories", variant = ButtonVariant.Primary)
        }
    }

    MoveErrorBanner(app.moveState, app.moveError, ::startMove)

    val choosing = !app.inUse && !app.moving
    val choices = listOf(Choice(Stay, "Stay in Mycelium")) + app.groups.map { Choice(it.id, it.name) }

    fun choose(row: MemoriesRow, choice: String) {
        val groupId = choice.takeIf { it != Stay }

        if (groupId == row.toGroup) {
            return
        }

        val to = groupId?.let { JsonObject(mapOf("group" to JsonPrimitive(it))) }

        store.act {
            store.changeMemoriesApp({ shown -> shown.copy(rows = shown.rows.map { if (it.key == row.key) it.copy(to = to) else it }) }) {
                store.api.chooseMemoriesPlace(row.key, groupId)
            }
        }
    }

    val rows = app.rows.map { row ->
        val problems = app.problems.filter { it.row == row.key }
        val control: @Composable () -> Unit = {
            if (row.canChoose) {
                val current = row.toGroup ?: Stay
                val chosenName = choices.firstOrNull { it.id == current }?.name.orEmpty()

                OptionMenu("Goes to", choices, current, { choose(row, it) }, description = "Goes to, ${row.name}: $chosenName", variant = ButtonVariant.Outline, size = ButtonSize.Sm, fill = true)
            } else {
                Label(if (row.stays) "Stay in Mycelium" else "Every group", color = colors.textMuted)
            }
        }

        MigrationRow(
            key = row.key,
            name = row.name,
            here = row.here,
            there = row.there,
            status = when {
                row.state == "waiting" -> "Waiting"
                row.state == "importing" -> "Importing"
                row.state == "failed" -> "Not imported"
                problems.isNotEmpty() -> notImported(problems.size.toLong(), problems.map { it.reason })
                choosing -> ""
                row.state == "stays" || row.stays -> "Stay in Mycelium"
                else -> "Imported"
            },
            importing = row.state == "importing",
            problems = problems.map { "${it.text}: ${it.reason}" },
            control = control.takeIf { choosing },
        )
    }
    val learned = MigrationRow("learned", "Learned since then", app.waiting, null, "Move when $machineName is back")
    val refused = MigrationRow("refused", "Refused by Memories", app.refused.size.toLong(), null, "", control = {
        MyButton({ showingRefused = true }, text = "Show", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
    })

    MigrationTable(
        "In Memories",
        if (choosing) "Goes to" else "Status",
        if (choosing) 124.dp else 96.dp,
        moved = app.inUse || app.rows.any { it.state != "none" },
        rows = rows + listOfNotNull(learned.takeIf { app.waiting > 0 }, refused.takeIf { app.refused.isNotEmpty() }),
    )

    if (confirmingMove) {
        ConfirmDialog(
            "Move to Memories?",
            "Agents will save and recall memories in Memories from now on. Mycelium keeps a copy for when $machineName is off, and its own memories become read-only.\n\nAgents will no longer recall memories of other groups, unless you allow it under Access in Memories.",
            "Move to Memories",
            onDismiss = { confirmingMove = false },
            onConfirm = { confirmingMove = false; startMove() },
            variant = ButtonVariant.Primary,
        )
    }

    if (confirmingGoBack) {
        ConfirmDialog(
            "Go back to Mycelium's copies?",
            "Agents will use Mycelium's own memories again, with what they learned since the move. Changes made in Memories stay there.",
            "Go back",
            onDismiss = { confirmingGoBack = false },
            onConfirm = {
                confirmingGoBack = false
                store.act {
                    store.changeMemoriesApp({ shown -> shown.copy(state = "not_connected", machine = null, offSince = null, inUseSince = null, moveState = "idle", moveError = null, rows = emptyList(), waiting = 0, refused = emptyList(), problems = emptyList()) }) {
                        store.api.goBackFromMemories()
                    }
                }
            },
        )
    }

    if (showingRefused && app.refused.isNotEmpty()) {
        Dialog(onDismiss = { showingRefused = false }) {
            Label("Refused by Memories", Modifier.semantics { heading() }, Tokens.Type.Title)

            Column(Modifier.fillMaxWidth().heightIn(max = Tokens.Size.MenuList).verticalScrollWithBar(), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
                for (memory in app.refused) {
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.Top) {
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                            Label(memory.text)
                            Label(memory.reason, style = Tokens.Type.Meta, color = colors.textMuted)
                        }

                        MyButton(
                            {
                                store.act {
                                    store.changeMemoriesApp({ shown -> shown.copy(refused = shown.refused.filterNot { it.id == memory.id }) }) {
                                        store.api.deleteRefusedMemory(memory.id)
                                    }
                                }
                            },
                            text = "Remove",
                            description = "Remove ${memory.text}",
                            variant = ButtonVariant.Outline,
                            size = ButtonSize.Sm,
                        )
                    }
                }
            }

            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                MyButton({ showingRefused = false }, text = "Close", muted = true)
            }
        }
    }
}
