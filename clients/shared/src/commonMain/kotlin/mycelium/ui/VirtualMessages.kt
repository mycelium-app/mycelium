package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import mycelium.api.Assistant
import mycelium.api.TodoItem
import mycelium.state.AppState
import mycelium.state.PasteDisplay
import mycelium.state.serialisedPastes
import mycelium.state.PlanEntry
import mycelium.state.PlanStatus
import mycelium.state.Store
import mycelium.state.ThreadImage
import mycelium.state.isImage
import mycelium.state.parsedMarkdown
import mycelium.state.planEntries
import mycelium.state.runsOnModel

val LocalVirtualSpeaker = compositionLocalOf<Assistant?> { null }

val LocalWorkToggle = compositionLocalOf<(String) -> Unit> { {} }

@Composable
internal fun VirtualBubble(speaker: Assistant?, text: String, modifier: Modifier = Modifier) {
    val colors = MyTheme.colors
    val tint = namedColour(speaker?.colour) ?: colors.accent

    Column(
        modifier
            .widthIn(max = Tokens.Size.Measure)
            .background(tint.copy(alpha = VirtualTintAlpha), BlockShape)
            .border(Tokens.Size.Hairline, tint, BlockShape)
            .padding(horizontal = Tokens.Space.S2_5, vertical = Tokens.Space.S1_5)
            .semantics(mergeDescendants = true) {},
        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
    ) {
        if (speaker != null) {
            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
                AssistantAvatar(speaker, Tokens.Size.IconMd)
                Label(speaker.name, style = Tokens.Type.MetaSmall, color = colors.textMuted, maxLines = 1)
            }
        }

        Annotatable {
            MarkdownBlocks(parsedMarkdown(text.trim()), textStyle = Tokens.Type.ProseSmall)
        }
    }
}

private const val VirtualTintAlpha = 0.14f

@Composable
internal fun WorkedLine(item: mycelium.state.ThreadItem.Worked) {
    val toggle = LocalWorkToggle.current
    val words = if (item.tools == 0) "Worked" else "Worked, ${item.tools} ${if (item.tools == 1) "tool" else "tools"}"

    MyButton({ toggle(item.key) }, text = words, icon = if (item.expanded) MyIcon.ChevronDown else MyIcon.ChevronRight, size = ButtonSize.Sm, muted = true, stateDescription = if (item.expanded) "Expanded" else "Collapsed")
}

