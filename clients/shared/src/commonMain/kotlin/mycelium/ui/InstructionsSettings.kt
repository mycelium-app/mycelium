package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.unit.dp
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import kotlin.time.Instant
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.launch
import kotlinx.coroutines.supervisorScope
import mycelium.api.ApiException
import mycelium.api.Extensions
import mycelium.api.Forge
import mycelium.api.InstructionLayer
import mycelium.api.Instructions
import mycelium.api.KnowledgePageRef
import mycelium.api.SetInstructionSourceRequest
import mycelium.state.Store
import mycelium.state.heldVersion
import mycelium.state.instructionsPages
import mycelium.state.olderSessions
import mycelium.state.shortVersion
import mycelium.state.utcClock
import mycelium.state.utcDate
import mycelium.state.utcStamp

private fun forgeLabel(forge: Forge): String = "${if (forge.kind == "github") "GitHub" else "GitLab"} ${forge.account}"

@Composable
private fun ExtensionSwitch(name: String, hint: String, on: Boolean, onToggle: () -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = rowHeight()).padding(horizontal = Tokens.Space.S2), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
        Checkbox(on, name, onToggle, checkedState = "On", uncheckedState = "Off")

        Column(Modifier.weight(1f)) {
            Label(name)
            Label(hint, style = Tokens.Type.Meta, color = MyTheme.colors.textMuted)
        }
    }
}

@Composable
internal fun InstructionsEditor(layer: InstructionLayer, file: String, saveLabel: String, onSave: (String) -> Unit, actions: @Composable () -> Unit = {}, editLabel: String = "Edit ${layer.name} instructions", readOnly: Boolean = false) {
    val colors = MyTheme.colors
    var draft by remember { mutableStateOf(layer.text) }
    val viewportHeight = with(LocalDensity.current) { LocalWindowInfo.current.containerSize.height.toDp() }
    val editorCap = maxOf(Tokens.Size.InstructionsEditorCap, viewportHeight * 0.6f)

    LaunchedEffect(layer.layer, layer.version?.id) {
        draft = layer.text
    }

    Column(Modifier.fillMaxWidth().background(colors.bgPanel, ControlShape)) {
        Row(
            Modifier.fillMaxWidth().background(colors.bgPanel).padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Label(file, Modifier.weight(1f), Tokens.Type.Code, maxLines = 1)
            val written = layer.version?.let {
                if (readOnly) {
                    "edited ${utcDate(Instant.parse(it.createdAt))}, ${utcClock(it.createdAt)} UTC"
                } else {
                    "${shortVersion(it.id)} · ${timestamp(it.createdAt)}"
                }
            }

            Label(written ?: "No version yet", style = Tokens.Type.Meta, color = colors.textFaint, maxLines = 1)
        }

        Box(Modifier.fillMaxWidth().heightIn(max = editorCap).verticalScrollWithBar()) {
            BasicTextField(
                value = draft,
                onValueChange = { draft = it },
                readOnly = readOnly,
                textStyle = Tokens.Type.Code.themed().copy(color = colors.text),
                cursorBrush = SolidColor(colors.text),
                modifier = Modifier.keepsEscapeWhileFilled(draft.isNotEmpty())
                    .fillMaxWidth()
                    .heightIn(min = Tokens.Size.InstructionsEditor)
                    .padding(Tokens.Space.S3)
                    .semantics { contentDescription = editLabel },
            )
        }
    }

    FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2), itemVerticalAlignment = Alignment.CenterVertically) {
        if (!readOnly) {
            MyButton({ onSave(draft) }, text = saveLabel, variant = ButtonVariant.Outline)
        }

        actions()
    }
}

@Composable
fun InstructionsSettings(store: Store) {
    val colors = MyTheme.colors
    val state by store.state.collectAsState()
    var document by remember { mutableStateOf<Instructions?>(null) }
    var pages by remember { mutableStateOf<List<KnowledgePageRef>>(emptyList()) }
    var forges by remember { mutableStateOf<List<Forge>>(emptyList()) }
    var loadingForges by remember { mutableStateOf(true) }
    var loaded by remember { mutableStateOf(false) }
    var extensions by remember { mutableStateOf<Extensions?>(null) }
    var choosingSource by remember { mutableStateOf(false) }
    var sourceForge by remember { mutableStateOf<String?>(null) }
    var sourceRepository by remember { mutableStateOf("") }
    var sourcePath by remember { mutableStateOf("") }
    var forgeMenu by remember { mutableStateOf(false) }

    val followsArtefacts = document?.followsArtefacts == true
    val source = document?.source
    val open = artefactsOpener()

    val runner = rememberAction()

    val load = {
        store.load {
            try {
                supervisorScope {
                    val instructions = async { store.api.instructions() }
                    val collections = async { store.api.knowledgeCollections() }
                    val switches = async { store.api.extensions() }
                    joinAll(instructions, collections, switches)

                    document = instructions.await()
                    pages = instructionsPages(collections.await())
                    extensions = switches.await()
                }
            } finally {
                loaded = true
            }
        }

        store.load {
            try {
                forges = store.api.forges()
            } finally {
                loadingForges = false
            }
        }
    }

    LaunchedEffect(state.artefactsApp?.inUseSince) {
        load()
    }

    Column(Modifier.widthIn(max = Tokens.Size.Page), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4)) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            SectionTitle("Instructions", Modifier.weight(1f))

            if (document != null && !followsArtefacts) {
                RowMenu("instructions") { close ->
                    if (source != null) {
                        MenuItem("Pull from ${source.repository}", onClick = {
                            close()
                            runner {
                                document = store.api.pullInstructions()
                                pages = instructionsPages(store.api.knowledgeCollections())
                            }
                        })
                    }

                    MenuItem(if (source != null) "Change repository" else "Connect a repository", onClick = {
                        close()
                        choosingSource = !choosingSource
                        sourceForge = source?.forgeId ?: forges.firstOrNull()?.id
                        sourceRepository = source?.repository.orEmpty()
                        sourcePath = source?.path.orEmpty()
                    })
                }
            }
        }

        runner.failure?.let { ErrorBanner(it, onDismiss = { runner.failure = null }) }

        if (!loaded) {
            return@Column
        }

        if (document != null) {
            if (choosingSource && !followsArtefacts) {
                Box(Modifier.widthIn(max = Tokens.Size.FormColumn)) {
                    if (forges.isEmpty()) {
                        Label("Connect GitHub or GitLab in Settings, Forges, first.", color = colors.textMuted)

                        if (!loadingForges) {
                            return@Box
                        }
                    }

                    Column(Modifier.keptHidden(forges.isEmpty()), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
                        Box(Modifier.width(Tokens.Size.AccountControl)) {
                            val chosen = forges.firstOrNull { it.id == sourceForge }

                            MyButton(
                                { forgeMenu = true },
                                text = chosen?.let(::forgeLabel) ?: "Choose a forge",
                                description = "Forge: ${chosen?.let(::forgeLabel) ?: "none chosen"}",
                                variant = ButtonVariant.Outline,
                                size = ButtonSize.Sm,
                                trailingIcon = MyIcon.ChevronDown,
                                fill = true,
                                maxWidth = Tokens.Size.AccountControl,
                            )

                            if (forgeMenu) {
                                MenuPopup(onDismiss = { forgeMenu = false }) {
                                    MenuLabel("Forge")

                                    for (forge in forges) {
                                        MenuItem(forgeLabel(forge), onClick = { sourceForge = forge.id; forgeMenu = false }, checked = forge.id == sourceForge)
                                    }
                                }
                            }
                        }

                        TextInput(sourceRepository, { sourceRepository = it }, label = "Repository", placeholder = "owner/name", mono = true)
                        TextInput(sourcePath, { sourcePath = it }, label = "Path of the global file", placeholder = "AGENTS.md", mono = true)

                        FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                            MyButton(
                                {
                                    val forgeId = sourceForge

                                    if (forgeId == null) {
                                        runner.failure = "Choose the forge the repository is on."
                                    } else {
                                        runner {
                                            document = store.api.setInstructionSource(SetInstructionSourceRequest(forgeId, sourceRepository, sourcePath.ifBlank { null }))
                                            document = store.api.pullInstructions()
                                            choosingSource = false
                                        }
                                    }
                                },
                                text = "Connect and pull",
                                variant = ButtonVariant.Outline,
                            )

                            if (source != null) {
                                MyButton({ runner { store.api.clearInstructionSource(); document = store.api.instructions(); choosingSource = false } }, text = "Disconnect", muted = true)
                            }

                            MyButton({ choosingSource = false }, text = "Cancel", muted = true)
                        }
                    }
                }
            }
        }

        if (followsArtefacts) {
            for (layer in document?.layers.orEmpty()) {
                Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                    Label("${layer.name} instructions", Modifier.semantics { heading() }, Tokens.Type.Title)

                    InstructionsEditor(
                        layer = layer,
                        file = "${layer.name} instructions",
                        saveLabel = "",
                        onSave = {},
                        actions = {
                            layer.artefactsUrl?.let { url ->
                                MyButton({ open(url) }, text = "Open in Artefacts", icon = MyIcon.External, variant = ButtonVariant.Outline, description = "Open the ${layer.name} instructions in Artefacts")
                            }
                        },
                        editLabel = "${layer.name} instructions",
                        readOnly = true,
                    )
                }
            }
        } else if (pages.isNotEmpty()) {
            Table(
                listOf(Col("Page", 140.dp, weight = 1f), Col("Edited (UTC)", 120.dp, max = 200.dp), Col("Proposals", 72.dp, preferred = 88.dp, priority = 1)),
                pages.size,
                { row, column ->
                    val page = pages[row]
                    val waiting = state.instructionProposals.values.count { it.waiting && it.layer == page.id }

                    when (column) {
                        0 -> TableCell.Text(page.title)
                        1 -> TableCell.Text(page.editedAt?.let { utcStamp(it).removeSuffix(" UTC") } ?: "Not yet", color = colors.textMuted)
                        else -> if (waiting > 0) TableCell.Slot { CountBadge(waiting, "$waiting proposed ${if (waiting == 1) "edit" else "edits"} to the ${page.title} instructions") } else TableCell.Text("")
                    }
                },
                onRow = { row -> store.openScreen("instructions/${pages[row].id}") },
                rowDescription = { row -> "Open the ${pages[row].title} instructions" },
            )
        }

        extensions?.let { held ->
            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                Label("Mycelium extensions", Modifier.semantics { heading() }, Tokens.Type.UiStrong)

                ExtensionSwitch("Generated UI", "Teaches agents to answer with tables, charts and buttons you can press. Added to Claude Code and Codex sessions.", held.generatedUi) {
                    runner { extensions = store.api.saveExtensions(held.copy(generatedUi = !held.generatedUi)) }
                }
                ExtensionSwitch("Rich Markdown", "Tells agents which Markdown Mycelium renders: task lists, callouts, footnotes, highlighted code. Added to Claude Code and Codex sessions and to chats.", held.richMarkdown) {
                    runner { extensions = store.api.saveExtensions(held.copy(richMarkdown = !held.richMarkdown)) }
                }
                ExtensionSwitch("Mycelium tools", "Tells agents they run inside Mycelium and when to use its recall, remember and walkthrough tools. Added to Claude Code and Codex sessions.", held.myceliumTools) {
                    runner { extensions = store.api.saveExtensions(held.copy(myceliumTools = !held.myceliumTools)) }
                }
            }
        }

        Label("Node synchronisation", Modifier.semantics { heading() }, Tokens.Type.UiStrong)

        val nodes = state.nodes.values.sortedBy { it.name }

        Table(
            listOf(
                Col("Node", 120.dp, weight = 1f),
                Col("Holds", 72.dp, max = 160.dp),
                Col("Sessions on an older version", 140.dp, max = 320.dp, overflow = Overflow.Wrap, priority = 1),
                ActionColumn,
            ),
            nodes.size,
            { row, column ->
                val node = nodes[row]

                when (column) {
                    0 -> TableCell.Text(node.name)
                    1 -> {
                        val received = document?.receivedAt?.takeIf { followsArtefacts && node.instructionsRevision == document?.revision }

                        TableCell.Text(received?.let { "${utcClock(it)} UTC" } ?: heldVersion(node), Tokens.Type.Code, colors.textMuted)
                    }
                    2 -> TableCell.Text(olderSessions(node), color = colors.textMuted)
                    else -> if (node.instructionsUnmanaged.isEmpty()) {
                        TableCell.Text("")
                    } else {
                        TableCell.Slot {
                            RowMenu("instructions on ${node.name}") { close ->
                                for (file in node.instructionsUnmanaged) {
                                    MenuItem("Manage ${file.substringAfterLast('/')}", onClick = {
                                        close()
                                        runner { store.api.takeOverInstructions(node.id) }
                                    })
                                }
                            }
                        }
                    }
                }
            },
            detail = { row ->
                for (file in nodes[row].instructionsUnmanaged) {
                    Label("Not managed, left as it is: $file", Modifier.padding(horizontal = Tokens.Space.S3), style = Tokens.Type.Meta, color = colors.textMuted)

                    Label("Your file is kept as ${file.substringAfterLast('/')}.bak.", Modifier.padding(horizontal = Tokens.Space.S3), style = Tokens.Type.Meta, color = colors.textMuted)
                }
            },
        )
    }
}
