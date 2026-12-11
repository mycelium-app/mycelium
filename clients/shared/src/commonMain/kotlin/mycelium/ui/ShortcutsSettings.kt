package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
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
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import mycelium.Platform
import mycelium.state.KeyCombo
import mycelium.state.ReportShortcutPreference
import mycelium.state.ShortcutReach
import mycelium.state.reportShortcut

private val ShortcutKeys: Map<Key, String> = listOf(
    Key.A, Key.B, Key.C, Key.D, Key.E, Key.F, Key.G, Key.H, Key.I, Key.J, Key.K, Key.L, Key.M,
    Key.N, Key.O, Key.P, Key.Q, Key.R, Key.S, Key.T, Key.U, Key.V, Key.W, Key.X, Key.Y, Key.Z,
).mapIndexed { index, key -> key to ('A' + index).toString() }.toMap() +
    listOf(Key.Zero, Key.One, Key.Two, Key.Three, Key.Four, Key.Five, Key.Six, Key.Seven, Key.Eight, Key.Nine).mapIndexed { index, key -> key to index.toString() } +
    listOf(Key.F1, Key.F2, Key.F3, Key.F4, Key.F5, Key.F6, Key.F7, Key.F8, Key.F9, Key.F10, Key.F11, Key.F12).mapIndexed { index, key -> key to "F${index + 1}" }

private val ModifierKeys = setOf(Key.CtrlLeft, Key.CtrlRight, Key.AltLeft, Key.AltRight, Key.ShiftLeft, Key.ShiftRight, Key.MetaLeft, Key.MetaRight)

private sealed interface Recorded {
    data class Combo(val combo: KeyCombo) : Recorded

    data class Problem(val message: String) : Recorded

    data object Waiting : Recorded
}

private fun recorded(event: KeyEvent): Recorded {
    if (event.key in ModifierKeys) {
        return Recorded.Waiting
    }

    val name = ShortcutKeys[event.key] ?: return Recorded.Problem("Use a letter, a number or F1 to F12 for the shortcut.")
    val combo = KeyCombo(name, event.isCtrlPressed, event.isAltPressed, event.isShiftPressed, event.isMetaPressed)

    return if (combo.hasModifier) Recorded.Combo(combo) else Recorded.Problem("Hold Ctrl, Alt or Meta with ${combo.key}, so the shortcut does not fire while you type.")
}

@Composable
fun ShortcutsSettings(platform: Platform) {
    val colors = MyTheme.colors
    var shortcut by remember { mutableStateOf(reportShortcut(platform.loadPreference(ReportShortcutPreference))) }
    var recording by remember { mutableStateOf(false) }
    var problem by remember { mutableStateOf<String?>(null) }
    val reach by platform.reportShortcutReach.collectAsState()
    val recorder = remember { FocusRequester() }

    fun use(combo: KeyCombo) {
        shortcut = combo
        recording = false
        problem = null
        platform.savePreference(ReportShortcutPreference, combo.label)
        platform.bindReportShortcut(combo)
    }

    Column(Modifier.widthIn(max = Tokens.Size.Page), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
        Label("Shortcuts", Modifier.semantics { heading() }, Tokens.Type.Title)

        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5)) {
                Label("Report from anywhere", style = Tokens.Type.UiStrong)
                Label(
                    when (reach) {
                        ShortcutReach.Everywhere -> "Freezes the screen so you can mark up a screenshot and send it as an issue or to a chat. Works over any app."
                        ShortcutReach.Asking -> "Freezes the screen so you can mark up a screenshot and send it as an issue or to a chat. Asking the desktop to let it work over any app."
                        ShortcutReach.Refused -> "Freezes the screen so you can mark up a screenshot and send it as an issue or to a chat. Works only while Mycelium has focus: the desktop's prompt to let it work over any app was dismissed or turned down."
                        ShortcutReach.FocusOnly -> "Freezes the screen so you can mark up a screenshot and send it as an issue or to a chat. Works only while Mycelium has focus: this desktop does not let apps set shortcuts that work everywhere."
                    },
                    style = Tokens.Type.Meta,
                    color = colors.textMuted,
                )

                if (reach == ShortcutReach.Refused) {
                    MyButton({ platform.bindReportShortcut(shortcut) }, text = "Ask again", description = "Ask the desktop again to let the shortcut work over any app", variant = ButtonVariant.Outline)
                }
            }

            if (recording) {
                LaunchedEffect(Unit) {
                    runCatching { recorder.requestFocus() }
                }

                Label(
                    "Press the new shortcut",
                    Modifier
                        .focusRequester(recorder)
                        .focusable()
                        .onPreviewKeyEvent { event ->
                            if (event.type != KeyEventType.KeyDown) {
                                return@onPreviewKeyEvent true
                            }

                            if (event.key == Key.Escape) {
                                recording = false
                                problem = null

                                return@onPreviewKeyEvent true
                            }

                            when (val result = recorded(event)) {
                                is Recorded.Combo -> use(result.combo)
                                is Recorded.Problem -> problem = result.message
                                Recorded.Waiting -> Unit
                            }

                            true
                        }
                        .semantics { liveRegion = LiveRegionMode.Polite }
                        .background(colors.bgSelected, ControlShape)
                        .padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1),
                    Tokens.Type.Meta,
                    maxLines = 1,
                )
                MyButton({ recording = false; problem = null }, text = "Cancel")
            } else {
                Label(shortcut.label, Modifier.background(colors.bgSelected, ControlShape).padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1), Tokens.Type.Code, maxLines = 1)
                MyButton({ recording = true }, text = "Change", description = "Change the Report from anywhere shortcut", variant = ButtonVariant.Outline)

                if (shortcut != KeyCombo.Default) {
                    MyButton({ use(KeyCombo.Default) }, text = "Reset", description = "Reset the shortcut to ${KeyCombo.Default.label}", muted = true)
                }
            }
        }

        problem?.let { Label(it, Modifier.semantics { liveRegion = LiveRegionMode.Assertive }, Tokens.Type.MetaStrong, colors.statusFailed) }
    }
}
