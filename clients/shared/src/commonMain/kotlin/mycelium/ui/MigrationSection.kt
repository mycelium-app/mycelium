package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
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
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import mycelium.state.Store
import mycelium.state.dateWords
import mycelium.state.utcClock

internal data class MigrationRow(
    val key: String,
    val name: String,
    val here: Long,
    val there: Long?,
    val status: String,
    val handled: Long = there ?: 0,
    val importing: Boolean = false,
    val problems: List<String> = emptyList(),
    val control: (@Composable () -> Unit)? = null,
)

internal fun utcMoment(iso: String): String = "${utcClock(iso)} UTC, ${dateWords(iso.take(10))} ${iso.take(4)}"

internal fun notImported(count: Long, reasons: List<String>): String = listOfNotNull("$count not imported", reasons.distinct().singleOrNull()).joinToString(": ")

@Composable
internal fun <App : Any> MigrationSection(store: Store, title: String, list: String, things: String, app: App?, refresh: suspend () -> Unit, content: @Composable (App) -> Unit) {
    val loadFailures by store.loadFailures.collectAsState()
    val load = { store.load(list) { refresh() } }

    LaunchedEffect(Unit) {
        load()
    }

    Column(Modifier.widthIn(max = Tokens.Size.Page), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4)) {
        Label(title, Modifier.semantics { heading() }, Tokens.Type.UiStrong)

        if (app != null) {
            content(app)
        } else if (list in loadFailures) {
            LoadFailedState(things, load, Modifier.fillMaxWidth())
        }
    }
}

@Composable
internal fun MigrationHeader(
    title: String,
    name: String,
    note: String?,
    onCancel: (() -> Unit)?,
    menu: @Composable (close: () -> Unit) -> Unit = {},
    action: @Composable () -> Unit = {},
) {
    Row(Modifier.fillMaxWidth().heightIn(min = rowHeight()), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S4), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Label(name)

            note?.let { Label(it, color = MyTheme.colors.textMuted) }
        }

        if (onCancel != null) {
            MyButton(onCancel, text = "Cancel", variant = ButtonVariant.Outline)
        } else {
            RowMenu(title) { close -> menu(close) }

            action()
        }
    }
}

@Composable
internal fun MoveErrorBanner(moveState: String, moveError: String?, onRetry: () -> Unit) {
    var dismissed by remember(moveState) { mutableStateOf(false) }

    if (moveState == "failed" && moveError != null && !dismissed) {
        ErrorBanner(moveError, onDismiss = { dismissed = true }, actions = {
            MyButton(onRetry, text = "Try again", variant = ButtonVariant.Outline)
        })
    }
}

@Composable
internal fun MigrationTable(destination: String, last: String, lastMin: Dp, moved: Boolean, rows: List<MigrationRow>) {
    val colors = MyTheme.colors
    var showingProblems by remember { mutableStateOf<Set<String>>(emptySet()) }
    val columns = listOf(
        Col("", 72.dp, weight = 1f, overflow = Overflow.Wrap),
        Col("In Mycelium", 64.dp, preferred = 110.dp, numeric = true, priority = if (moved) 1 else 0),
        Col(destination, 64.dp, preferred = 110.dp, numeric = true, priority = if (moved) 0 else 1),
        Col(last, lastMin, preferred = 230.dp, overflow = Overflow.Wrap),
    )

    Table(
        columns,
        rows.size,
        { index, column ->
            val row = rows[index]

            when (column) {
                0 -> TableCell.Text(row.name)
                1 -> TableCell.Text(row.here.toString(), color = colors.textMuted)
                2 -> TableCell.Text(row.there?.toString().orEmpty(), color = colors.textMuted)
                else -> TableCell.Slot {
                    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                        row.control?.invoke()

                        if (row.problems.isNotEmpty()) {
                            val shown = row.key in showingProblems

                            Row(
                                Modifier.pressable({ showingProblems = if (shown) showingProblems - row.key else showingProblems + row.key }, shape = BlockShape, stateDescription = if (shown) "Expanded" else "Collapsed"),
                                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
                            ) {
                                Label(row.status, Modifier.weight(1f, fill = false), color = colors.textMuted)
                                Icon(if (shown) MyIcon.ChevronDown else MyIcon.ChevronRight, colors.textMuted, Tokens.Size.IconSm)
                            }
                        } else if (row.status.isNotEmpty()) {
                            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                                if (row.importing) {
                                    Icon(MyIcon.Working, colors.statusWorking, Tokens.Size.IconSm)
                                }

                                Label(row.status, color = colors.textMuted)
                            }
                        }

                        if (row.importing) {
                            DeterminateProgress("Importing ${row.name}", if (row.here == 0L) 0f else (row.handled.toFloat() / row.here).coerceAtMost(1f))
                        }
                    }
                }
            }
        },
        detail = { index ->
            val row = rows[index]

            if (row.key in showingProblems) {
                Column(Modifier.padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                    for (problem in row.problems) {
                        Label(problem, color = colors.textMuted)
                    }
                }
            }
        },
    )
}
