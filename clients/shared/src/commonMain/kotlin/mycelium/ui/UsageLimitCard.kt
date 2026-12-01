package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import mycelium.state.UsageLimitNote
import mycelium.state.agentName
import mycelium.state.clockTime
import mycelium.state.limitName
import mycelium.state.resumeTimeAfter

data class LimitActions(
    val resumeAt: String?,
    val onResume: () -> Unit,
    val onRetryNow: () -> Unit,
    val onCancelResume: () -> Unit,
    val continueOn: ModelPickerControls? = null,
)

internal class PausedWorkflow(val agent: String, val actions: LimitActions)

internal val LocalPausedWorkflow = compositionLocalOf<PausedWorkflow?> { null }

@Composable
fun UsageLimitCard(limit: UsageLimitNote, agent: String, actions: LimitActions?, said: String? = null) {
    val colors = MyTheme.colors

    Column(
        Modifier
            .fillMaxWidth()
            .background(colors.bgRaised, FloatShape)
            .border(Tokens.Size.Hairline, colors.border, FloatShape)
            .padding(Tokens.Space.S3)
            .semantics { contentDescription = "Paused at a usage limit" },
    ) {
        LimitNote(limit, agent, actions, said)
    }
}

@Composable
internal fun LimitNote(limit: UsageLimitNote, agent: String, actions: LimitActions?, said: String? = null) {
    val colors = MyTheme.colors
    val platform = LocalPlatform.current
    val time: (String) -> String = { iso -> clockTime(iso) { millis -> platform?.localDateTime(millis) } }
    val reset = limit.resetsAt?.let(time)
    val name = "${agentName(agent).ifEmpty { "The agent" }}'s ${limitName(limit.window)}"
    val headline = when {
        limit.window == "credits" -> "${agentName(agent).ifEmpty { "The agent" }} is out of credits."
        reset != null -> "Paused until $name resets at $reset."
        else -> "Paused at $name. Mycelium does not know when it resets."
    }

    val resumeTime = limit.resetsAt?.let(::resumeTimeAfter)?.let(time)

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.Top) {
            Icon(MyIcon.Clock, colors.statusAttention, Tokens.Size.IconSm)
            Label(headline)
        }

        if (said != null) {
            Label("${agentName(agent).ifEmpty { "The agent" }} said: $said", style = Tokens.Type.Meta, color = colors.textMuted)
        }

        if (actions != null) {
            val pending = actions.resumeAt?.let(time)

            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Size.Hairline), verticalAlignment = Alignment.CenterVertically) {
                    MyButton(actions.onRetryNow, text = "Retry now", description = "Retry this conversation now", size = ButtonSize.Sm, variant = ButtonVariant.Outline)

                    actions.continueOn?.let { choices ->
                        ModelPicker(choices) { open, expanded ->
                            MyButton(
                                open,
                                icon = MyIcon.ChevronDown,
                                description = "Continue on another model",
                                size = ButtonSize.Sm,
                                variant = ButtonVariant.Outline,
                                selected = expanded,
                                stateDescription = if (expanded) "Expanded" else "Collapsed",
                            )
                        }
                    }
                }

                val resumeLabel = resumeTime?.let { "Resume at $it" }

                if (pending != null) {
                    MyButton(actions.onCancelResume, text = "Cancel", description = "Cancel the automatic resume", size = ButtonSize.Sm, muted = true, reserve = listOfNotNull(resumeLabel))
                } else if (resumeLabel != null) {
                    MyButton(actions.onResume, text = resumeLabel, description = "Resume this conversation at $resumeTime", size = ButtonSize.Sm, variant = ButtonVariant.Outline, reserve = listOf("Cancel"))
                }
            }

            if (pending != null) {
                Label("Resumes automatically at $pending.", color = colors.textMuted)
            } else if (resumeTime != null) {
                Label("Resumes automatically at $resumeTime.", Modifier.alpha(0f).clearAndSetSemantics {}, color = colors.textMuted)
            }
        }
    }
}
