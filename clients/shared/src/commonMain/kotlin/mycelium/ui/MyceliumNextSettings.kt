package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import mycelium.api.ApiException
import mycelium.api.ArtefactsApp
import mycelium.api.ArtefactsRow
import mycelium.api.ControlPlaneUnreachable
import mycelium.api.OAuthStart
import mycelium.state.Store
import mycelium.state.dateWords
import mycelium.state.utcClock

private const val ArtefactsAppList = "artefacts-app"

private const val AddressExample = "https://artefacts.example.com"

private val RowNames = mapOf("artefacts" to "Artefacts", "pages" to "Knowledge pages", "instructions" to "Instructions", "public_links" to "Public links")

@Composable
fun MyceliumNextSettings(store: Store) {
    val state by store.state.collectAsState()
    val loadFailures by store.loadFailures.collectAsState()
    val app = state.artefactsApp
    val load = { store.load(ArtefactsAppList) { store.refreshArtefactsApp() } }

    LaunchedEffect(Unit) {
        load()
    }

    Column(Modifier.widthIn(max = Tokens.Size.Page), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4)) {
        Label("Artefacts", Modifier.semantics { heading() }, Tokens.Type.UiStrong)

        if (app != null) {
            ArtefactsConnection(store, app)
        } else if (ArtefactsAppList in loadFailures) {
            LoadFailedState("the Artefacts connection", load, Modifier.fillMaxWidth())
        }
    }
}

@Composable
private fun ArtefactsConnection(store: Store, app: ArtefactsApp) {
    val colors = MyTheme.colors
    val platform = LocalPlatform.current
    val open = artefactsOpener()
    val scope = rememberCoroutineScope()
    var address by remember { mutableStateOf("") }
    var starting by remember { mutableStateOf(false) }
    var signIn by remember { mutableStateOf<OAuthStart?>(null) }
    var failure by remember { mutableStateOf<String?>(null) }
    var confirmingMove by remember { mutableStateOf(false) }
    var confirmingGoBack by remember { mutableStateOf(false) }
    var dismissedError by remember(app.moveState) { mutableStateOf(false) }
    var showingProblems by remember { mutableStateOf<Set<String>>(emptySet()) }
    val busy = starting || signIn != null

    fun cancelSignIn() {
        val waiting = signIn ?: return

        signIn = null
        store.act { store.api.cancelChatToolServerSignIn(waiting.signIn) }
    }

    fun connect(origin: String) {
        if (starting) {
            return
        }

        cancelSignIn()
        failure = null
        starting = true

        scope.launch {
            try {
                val started = store.api.connectArtefacts(origin.trim())

                signIn = started
                platform?.openSignIn(started.authorizeUrl, ::cancelSignIn)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (refused: ApiException) {
                failure = refused.message
            } catch (_: Exception) {
                failure = ControlPlaneUnreachable
            } finally {
                starting = false
            }
        }
    }

    fun startMove() {
        store.act {
            store.changeArtefactsApp({ shown -> shown.copy(moveState = "moving", moveError = null, problems = emptyList(), rows = shown.rows.map { it.copy(state = "waiting", there = 0, failed = 0) }) }) {
                store.api.startArtefactsMove()
            }
        }
    }

    val unfinished by rememberUpdatedState(signIn?.signIn)

    DisposableEffect(Unit) {
        onDispose {
            unfinished?.let { waiting -> store.act { store.api.cancelChatToolServerSignIn(waiting) } }
        }
    }

    WatchSignIn(store, signIn?.signIn) { status ->
        signIn = null

        when {
            status == null -> failure = "This sign-in has expired. Connect again."
            status.state == "connected" -> store.act { store.refreshArtefactsApp() }
            else -> failure = status.reason ?: "The sign-in did not finish. Connect again."
        }
    }

    if (app.signInNeeded && app.connected) {
        ErrorBanner("Artefacts no longer accepts Mycelium.", onDismiss = null, detail = failure, actions = {
            MyButton({ app.origin?.let(::connect) }, text = "Connect again", variant = ButtonVariant.Outline, icon = if (busy) MyIcon.Working else null, stateDescription = if (busy) "Connecting" else null)
        })
    }

    if (!app.connected) {
        Column(Modifier.widthIn(max = Tokens.Size.FormColumn), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            Label("Address", style = Tokens.Type.MetaStrong, color = colors.textMuted)

            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.Top) {
                TextInput(address, { address = it; failure = null }, "Address", Modifier.weight(1f), placeholder = AddressExample, error = failure, showLabel = false, onSubmit = { connect(address) })
                MyButton({ connect(address) }, text = "Connect", variant = ButtonVariant.Primary, icon = if (busy) MyIcon.Working else null, stateDescription = if (busy) "Connecting" else null)
            }
        }

        return
    }

    Row(Modifier.fillMaxWidth().heightIn(min = rowHeight()), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S4), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Label(app.host.orEmpty())

            app.inUseSince?.let { since ->
                Label("In use since ${utcClock(since)} UTC, ${dateWords(since.take(10))} ${since.take(4)}", color = colors.textMuted)
            }
        }

        if (app.moving) {
            MyButton(
                {
                    store.act {
                        store.changeArtefactsApp({ shown -> shown.copy(moveState = "cancelled", rows = shown.rows.map { it.copy(state = "none") }) }) {
                            store.api.cancelArtefactsMove()
                        }
                    }
                },
                text = "Cancel",
                variant = ButtonVariant.Outline,
            )
        } else {
            RowMenu("Artefacts") { close ->
                if (app.inUse) {
                    MenuItem("Import again", onClick = { close(); startMove() }, leading = MyIcon.Archive)
                }

                if (app.inUse || app.readOnlySince != null) {
                    MenuItem("Go back to Mycelium's copies", onClick = { close(); confirmingGoBack = true }, leading = MyIcon.Move)
                }

                if (!app.inUse) {
                    MenuItem("Disconnect", onClick = {
                        close()
                        address = ""
                        store.act {
                            store.changeArtefactsApp({ shown -> shown.copy(origin = null, host = null, connected = false, signInNeeded = false, moveState = "idle", moveError = null) }) {
                                store.api.disconnectArtefacts()
                            }
                        }
                    }, leading = MyIcon.Close)
                }
            }

            if (app.inUse) {
                MyButton({ app.origin?.let { open("$it/") } }, text = "Open Artefacts", icon = MyIcon.External, variant = ButtonVariant.Outline)
            } else {
                MyButton({ confirmingMove = true }, text = "Move to Artefacts", variant = ButtonVariant.Primary)
            }
        }
    }

    val moveError = app.moveError

    if (app.moveState == "failed" && moveError != null && !dismissedError) {
        ErrorBanner(moveError, onDismiss = { dismissedError = true }, actions = {
            MyButton(::startMove, text = "Try again", variant = ButtonVariant.Outline)
        })
    }

    ArtefactsRows(app, showingProblems) { kind -> showingProblems = if (kind in showingProblems) showingProblems - kind else showingProblems + kind }

    if (confirmingMove) {
        ConfirmDialog(
            "Move to Artefacts?",
            "Agents and the Artefacts tab will use Artefacts from now on. Everything here is imported first, and Mycelium's own copies become read-only.",
            "Move to Artefacts",
            onDismiss = { confirmingMove = false },
            onConfirm = { confirmingMove = false; startMove() },
            variant = ButtonVariant.Primary,
        )
    }

    if (confirmingGoBack) {
        ConfirmDialog(
            "Go back to Mycelium's copies?",
            "Agents and the Artefacts tab will use Mycelium's copies again, and you can change them here. Changes made in Artefacts since the move stay there.",
            "Go back",
            onDismiss = { confirmingGoBack = false },
            onConfirm = {
                confirmingGoBack = false
                store.act {
                    store.changeArtefactsApp({ shown -> shown.copy(inUseSince = null, readOnlySince = null, moveState = "idle", moveError = null, problems = emptyList(), rows = shown.rows.map { it.copy(state = "none") }) }) {
                        store.api.goBackToMyceliumCopies()
                    }
                }
            },
        )
    }
}

private fun rowStatus(app: ArtefactsApp, row: ArtefactsRow): String {
    val state = if (app.inUse && row.state == "none") "imported" else row.state

    return when {
        state == "waiting" -> "Waiting"
        state == "importing" -> "Importing"
        row.failed > 0 -> {
            val reasons = app.problems.filter { it.row == row.kind }.map { it.reason }.distinct()

            listOfNotNull("${row.failed} not imported", reasons.singleOrNull()).joinToString(": ")
        }
        state == "imported" && row.kind == "public_links" && app.inUse -> "Open in Artefacts"
        state == "imported" -> "Imported"
        else -> "Ready to move"
    }
}

@Composable
private fun ArtefactsRows(app: ArtefactsApp, showingProblems: Set<String>, onToggleProblems: (String) -> Unit) {
    val colors = MyTheme.colors
    val moved = app.inUse || app.rows.any { it.state != "none" }
    val columns = listOf(
        Col("", 72.dp, weight = 1f, overflow = Overflow.Wrap),
        Col("In Mycelium", 64.dp, preferred = 110.dp, numeric = true, priority = if (moved) 1 else 0),
        Col("In Artefacts", 64.dp, preferred = 110.dp, numeric = true, priority = if (moved) 0 else 1),
        Col("Status", 96.dp, preferred = 230.dp, overflow = Overflow.Wrap),
    )

    Table(
        columns,
        app.rows.size,
        { index, column ->
            val row = app.rows[index]
            val name = RowNames[row.kind] ?: row.kind

            when (column) {
                0 -> TableCell.Text(name)
                1 -> TableCell.Text(row.here.toString(), color = colors.textMuted)
                2 -> TableCell.Text((row.there - row.failed).coerceAtLeast(0).toString(), color = colors.textMuted)
                else -> TableCell.Slot {
                    val status = rowStatus(app, row)

                    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                        if (app.problems.any { it.row == row.kind }) {
                            val shown = row.kind in showingProblems

                            Row(
                                Modifier.pressable({ onToggleProblems(row.kind) }, shape = BlockShape, stateDescription = if (shown) "Expanded" else "Collapsed"),
                                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
                            ) {
                                Label(status, Modifier.weight(1f, fill = false), color = colors.textMuted)
                                Icon(if (shown) MyIcon.ChevronDown else MyIcon.ChevronRight, colors.textMuted, Tokens.Size.IconSm)
                            }
                        } else {
                            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                                if (row.state == "importing") {
                                    Icon(MyIcon.Working, colors.statusWorking, Tokens.Size.IconSm)
                                }

                                Label(status, color = colors.textMuted)
                            }
                        }

                        if (row.state == "importing") {
                            DeterminateProgress("Importing $name", if (row.here == 0L) 0f else (row.there.toFloat() / row.here).coerceAtMost(1f))
                        }
                    }
                }
            }
        },
        detail = { index ->
            val kind = app.rows[index].kind

            if (kind in showingProblems) {
                Column(Modifier.padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                    for (problem in app.problems.filter { it.row == kind }) {
                        Label("${problem.title}: ${problem.reason}", color = colors.textMuted)
                    }
                }
            }
        },
    )
}
