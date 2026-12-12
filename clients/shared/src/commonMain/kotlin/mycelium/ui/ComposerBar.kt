package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import mycelium.api.Conversation
import mycelium.state.hasSession
import mycelium.state.hasWorkspace

enum class BarGroup { Tools, Status, Pickers, Usage, Turn }

enum class BarControl(val group: BarGroup) {
    Attach(BarGroup.Tools),
    Actions(BarGroup.Tools),
    Dictate(BarGroup.Tools),
    TeachMe(BarGroup.Tools),
    Goal(BarGroup.Tools),
    Model(BarGroup.Pickers),
    Mode(BarGroup.Pickers),
    Settings(BarGroup.Pickers),
    Usage(BarGroup.Usage),
    Stop(BarGroup.Status),
    Send(BarGroup.Turn),
}

data class HarnessReport(
    val dictation: Boolean = false,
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
        BarControl.Dictate.takeIf { harness.dictation && !starting },
        BarControl.TeachMe.takeIf { harness.teachMe && !starting },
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
    FlowRow(
        modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
            controls.inGroups(BarGroup.Tools).forEach { render(it) }
        }

        FlowRow(
            Modifier.weight(1f),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1, Alignment.End),
            verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            for (control in controls.inGroups(BarGroup.Pickers)) {
                if (control == BarControl.Model) {
                    Box(Modifier.weight(1f, fill = false)) { render(control) }
                } else {
                    render(control)
                }
            }

            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                controls.inGroups(BarGroup.Status, BarGroup.Usage, BarGroup.Turn).forEach { render(it) }
            }
        }
    }
}
