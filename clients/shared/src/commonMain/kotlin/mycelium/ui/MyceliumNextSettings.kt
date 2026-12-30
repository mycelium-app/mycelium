package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import mycelium.api.ApiException
import mycelium.api.ArtefactsApp
import mycelium.api.ArtefactsRow
import mycelium.api.ControlPlaneUnreachable
import mycelium.api.OAuthStart
import mycelium.state.Store

private const val ArtefactsAppList = "artefacts-app"

private const val AddressExample = "https://artefacts.example.com"

private val RowNames = mapOf("artefacts" to "Artefacts", "pages" to "Knowledge pages", "instructions" to "Instructions", "public_links" to "Public links")

@Composable
fun MyceliumNextSettings(store: Store) {
    val state by store.state.collectAsState()

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S6)) {
        MigrationSection(store, "Artefacts", ArtefactsAppList, "the Artefacts connection", state.artefactsApp, store::refreshArtefactsApp) { app ->
            ArtefactsConnection(store, app)
        }

        MemoriesMigration(store)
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

    val cancel = {
        store.act {
            store.changeArtefactsApp({ shown -> shown.copy(moveState = "cancelled", rows = shown.rows.map { it.copy(state = "none") }) }) {
                store.api.cancelArtefactsMove()
            }
        }
    }

    MigrationHeader(
        "Artefacts",
        app.host.orEmpty(),
        app.inUseSince?.let { "In use since ${utcMoment(it)}" },
        onCancel = cancel.takeIf { app.moving },
        menu = { close ->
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
        },
    ) {
        if (app.inUse) {
            MyButton({ app.origin?.let { open("$it/") } }, text = "Open Artefacts", icon = MyIcon.External, variant = ButtonVariant.Outline)
        } else {
            MyButton({ confirmingMove = true }, text = "Move to Artefacts", variant = ButtonVariant.Primary)
        }
    }

    MoveErrorBanner(app.moveState, app.moveError, ::startMove)

    MigrationTable(
        "In Artefacts",
        "Status",
        96.dp,
        moved = app.inUse || app.rows.any { it.state != "none" },
        rows = app.rows.map { row ->
            MigrationRow(
                key = row.kind,
                name = RowNames[row.kind] ?: row.kind,
                here = row.here,
                there = (row.there - row.failed).coerceAtLeast(0),
                status = rowStatus(app, row),
                handled = row.there,
                importing = row.state == "importing",
                problems = app.problems.filter { it.row == row.kind }.map { "${it.title}: ${it.reason}" },
            )
        },
    )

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
        row.failed > 0 -> notImported(row.failed, app.problems.filter { it.row == row.kind }.map { it.reason })
        state == "imported" && row.kind == "public_links" && app.inUse -> "Open in Artefacts"
        state == "imported" -> "Imported"
        else -> "Ready to move"
    }
}
