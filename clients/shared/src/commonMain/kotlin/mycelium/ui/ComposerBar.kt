package mycelium.ui

import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.clearAndSetSemantics
import mycelium.api.Conversation
import mycelium.state.hasSession
import mycelium.state.hasWorkspace

enum class BarGroup { Tools, Pickers, Usage, Turn }

enum class BarControl(val group: BarGroup) {
    Attach(BarGroup.Tools),
    Actions(BarGroup.Tools),
    Dictate(BarGroup.Tools),
    TeachMe(BarGroup.Tools),
    VoiceMode(BarGroup.Tools),
    Goal(BarGroup.Tools),
    Model(BarGroup.Pickers),
    Mode(BarGroup.Pickers),
    Settings(BarGroup.Pickers),
    Usage(BarGroup.Usage),
    Stop(BarGroup.Turn),
    Send(BarGroup.Turn),
}

data class HarnessReport(
    val voice: Boolean = false,
    val voiceMode: Boolean = false,
    val teachMe: Boolean = false,
    val models: Boolean = false,
    val modes: Boolean = false,
    val settings: Boolean = false,
)

data class BarSubject(
    val starting: Boolean = false,
    val choosesMode: Boolean = false,
    val assistant: Boolean = false,
    val goal: Boolean = false,
    val configurable: Boolean = false,
) {
    companion object {
        val NewConversation = BarSubject(starting = true, choosesMode = true)
        val NewChat = BarSubject(starting = true)
        val NewAssistantSession = BarSubject(assistant = true)

        fun of(conversation: Conversation): BarSubject {
            val assistant = conversation.assistantId != null

            return BarSubject(
                assistant = assistant,
                goal = conversation.hasWorkspace && !assistant,
                configurable = conversation.hasSession && (conversation.hasWorkspace || !assistant),
            )
        }
    }
}

fun barControls(subject: BarSubject, harness: HarnessReport): List<BarControl> {
    val starting = subject.starting

    return listOfNotNull(
        BarControl.Attach,
        BarControl.Actions.takeIf { subject.assistant },
        BarControl.Dictate.takeIf { harness.voice && !starting },
        BarControl.TeachMe.takeIf { harness.teachMe && !starting },
        BarControl.VoiceMode.takeIf { harness.voiceMode && !starting },
        BarControl.Goal.takeIf { subject.goal },
        BarControl.Mode.takeIf { harness.modes && subject.choosesMode },
        BarControl.Model,
        BarControl.Mode.takeIf { harness.modes && subject.configurable },
        BarControl.Settings.takeIf { harness.settings && subject.configurable },
        BarControl.Usage.takeIf { !starting },
        BarControl.Stop.takeIf { !starting },
        BarControl.Send,
    )
}

fun List<BarControl>.inGroups(vararg groups: BarGroup): List<BarControl> = filter { it.group in groups }

@Composable
fun ComposerBar(controls: List<BarControl>, modifier: Modifier = Modifier, render: @Composable (BarControl) -> Unit) {
    Row(modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
        controls.inGroups(BarGroup.Tools).forEach { render(it) }

        Row(
            Modifier.weight(1f).horizontalScrollFaded(),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1, Alignment.End),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            controls.inGroups(BarGroup.Pickers).forEach { render(it) }
        }

        controls.inGroups(BarGroup.Usage, BarGroup.Turn).forEach { render(it) }
    }
}

fun Modifier.keptHidden(hidden: Boolean): Modifier = if (!hidden) this else this
    .alpha(0f)
    .clearAndSetSemantics {}
    .focusProperties { onEnter = { cancelFocusChange() } }
    .focusGroup()
    .pointerInput(Unit) {
        awaitPointerEventScope {
            while (true) {
                awaitPointerEvent(PointerEventPass.Initial).changes.forEach { it.consume() }
            }
        }
    }

@Composable
fun Modifier.heldHeight(max: Dp): Modifier {
    val density = LocalDensity.current
    var held by remember { mutableStateOf<Dp?>(null) }
    val sized = held

    return this
        .then(if (sized == null) Modifier.heightIn(max = max) else Modifier.height(sized))
        .onSizeChanged {
            if (held == null) {
                held = with(density) { it.height.toDp() }
            }
        }
}
