package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import mycelium.api.Memory
import mycelium.state.Choice
import mycelium.state.Store

@Composable
fun MemoriesSettings(store: Store) {
    val colors = MyTheme.colors
    val touch = LocalTouch.current
    val live by store.state.collectAsState()
    var memories by remember { mutableStateOf<List<Memory>>(emptyList()) }
    var loaded by remember { mutableStateOf(false) }
    var loadingBanks by remember(store) { mutableStateOf(true) }
    var query by remember { mutableStateOf("") }
    var editing by remember { mutableStateOf<Memory?>(null) }
    var draft by remember { mutableStateOf("") }
    var deleting by remember { mutableStateOf<Memory?>(null) }
    var moving by remember { mutableStateOf<Memory?>(null) }
    var destination by remember { mutableStateOf<String?>(null) }
    var failure by remember { mutableStateOf<String?>(null) }
    var retry by remember { mutableStateOf(0) }
    val inUseSince = live.memoriesApp?.inUseSince
    val places = live.memoriesApp?.groups.orEmpty().associate { "place:${it.id}" to it.name }

    val searching = query.isNotBlank()
    val shown = if (searching) {
        memories.filter { it.id !in live.removedMemories }
    } else {
        val held = memories.map { it.id }.toSet()
        val arrived = live.memories.values.filter { it.id !in held }.sortedByDescending { it.createdAt }

        (arrived + memories.map { live.memories[it.id] ?: it }).filter { it.id !in live.removedMemories }
    }

    LaunchedEffect(store) {
        store.act {
            try {
                store.refreshGroups()
                store.refreshMemoryBanks()
            } finally {
                loadingBanks = false
            }
        }
    }

    LaunchedEffect(store) {
        attempt { store.refreshMemoriesApp() }
    }

    LaunchedEffect(query, if (searching) live.memoryRevision else 0, retry, inUseSince) {
        failure = null

        failure = attempt("Could not load memories. Check your connection and try again.") {
            memories = store.api.memories(query)
            loaded = true
        }
    }

    Column(Modifier.widthIn(max = Tokens.Size.Page).fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3), verticalAlignment = Alignment.CenterVertically) {
            if (!touch) {
                Label("Memories", Modifier.weight(1f).semantics { heading() }, Tokens.Type.UiStrong)
            }

            ListSearch(query, { query = it }, "memories")
        }

        MemoryBanksBlock(store)

        failure?.let { message ->
            ErrorBanner(message, onDismiss = { failure = null })
            MyButton({ retry++ }, text = "Retry", variant = ButtonVariant.Outline)
        }

        Column(Modifier.fillMaxWidth()) {
            if (loaded && shown.isEmpty() && failure == null) {
                Label(
                    if (query.isBlank()) "Nothing remembered yet." else "No memories match.",
                    color = colors.textMuted,
                )
            }

            for (memory in shown) {
                Column(Modifier.fillMaxWidth().padding(vertical = Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5)) {
                    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.Top) {
                        Label(memory.text, Modifier.weight(1f).padding(top = Tokens.Space.S1))
                        if (inUseSince == null) {
                            RowMenu(memory.text) { close ->
                                MenuItem("Edit", {
                                    close()
                                    editing = memory
                                    draft = memory.text
                                    deleting = null
                                })
                                MenuItem("Move to bank", {
                                    close()
                                    moving = memory
                                    destination = memory.bankId
                                })
                                MenuItem("Delete", {
                                    close()
                                    deleting = memory
                                    editing = null
                                })
                            }
                        }
                    }

                    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                        val bank = memory.bankId?.let { live.memoryBanks[it] }

                        if (bank != null) {
                            Tag(bank.name)
                        } else {
                            for (scope in memory.scopes) {
                                Tag(places[scope] ?: scope)
                            }
                        }

                        val origin = memory.source.summary.ifEmpty { memory.createdBy }

                        Label("$origin  ·  ${timestamp(memory.createdAt)}", Modifier.weight(1f, fill = false), Tokens.Type.Meta, colors.textMuted, maxLines = 1)

                        val conversationId = memory.conversationId
                        val title = memory.source.conversationTitle

                        if (conversationId != null && title != null) {
                            MyButton({ store.act { store.open(conversationId) } }, text = title, size = ButtonSize.Sm, muted = true)
                        }
                    }
                }

                Hairline()
            }
        }
    }

    editing?.let { memory ->
        RenameDialog(
            "Edit memory",
            "Memory text",
            draft,
            { draft = it },
            {
                store.act {
                    val saved = store.api.updateMemory(memory.id, draft.trim())
                    memories = memories.map { if (it.id == saved.id) saved else it }
                    editing = null
                }
            },
            { editing = null },
        )
    }

    deleting?.let { memory ->
        ConfirmDialog("Delete this memory?", "Agents will no longer recall it.", "Delete memory", { deleting = null }) {
            store.act {
                store.api.deleteMemory(memory.id)
                memories = memories.filter { it.id != memory.id }
                deleting = null
            }
        }
    }

    moving?.let { memory ->
        Dialog(onDismiss = { moving = null }) {
            val noBank = "none"
            val choices = listOf(Choice(noBank, "No bank")) + live.memoryBanks.values.sortedBy { it.name.lowercase() }.map { Choice(it.id, it.name) }

            Label("Move to bank", Modifier.semantics { heading() }, Tokens.Type.UiStrong)
            OptionMenu("Bank", choices, destination ?: noBank, { destination = it.takeIf { id -> id != noBank } }, width = Tokens.Size.AccountControl, loading = loadingBanks)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                MyButton({
                    store.act {
                        val moved = store.api.moveMemory(memory.id, destination)
                        memories = memories.map { if (it.id == moved.id) moved else it }
                        moving = null
                    }
                }, text = "Move memory", variant = ButtonVariant.Outline)
                MyButton({ moving = null }, text = "Cancel", muted = true)
            }
        }
    }
}
