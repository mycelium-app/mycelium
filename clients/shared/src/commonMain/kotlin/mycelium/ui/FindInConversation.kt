package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selectableGroup
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import kotlinx.coroutines.delay
import kotlin.time.Clock
import mycelium.api.FoundMessage
import mycelium.api.FoundMessages
import mycelium.state.author
import mycelium.state.findRanges
import mycelium.state.findSnippet
import mycelium.state.foundWhen

private const val FindDelayMillis = 250L

private val OnFound = Color(0xFF111111)

data class FoundInThread(val query: String, val selected: Long?, val jump: Long?)

internal fun foundStyle(attention: Color, strong: Boolean): SpanStyle =
    if (strong) SpanStyle(background = attention, color = OnFound) else SpanStyle(background = attention.copy(alpha = 0.28f))

internal fun AnnotatedString.markFound(query: String, style: SpanStyle): AnnotatedString {
    val ranges = findRanges(text, query)

    if (ranges.isEmpty()) {
        return this
    }

    return buildAnnotatedString {
        append(this@markFound)
        ranges.forEach { addStyle(style, it.first, it.last + 1) }
    }
}

@Composable
fun FindInConversation(
    find: suspend (query: String) -> FoundMessages,
    onQuery: (String) -> Unit,
    onSelect: (FoundMessage?) -> Unit,
    onJump: (FoundMessage) -> Unit,
    onClose: () -> Unit,
    width: Dp,
) {
    val colors = MyTheme.colors
    var query by remember { mutableStateOf("") }
    var found by remember { mutableStateOf<List<FoundMessage>?>(null) }
    var selected by remember { mutableIntStateOf(0) }
    val field = remember { FocusRequester() }
    val list = rememberLazyListState()
    val today = remember { Clock.System.now().toString().take(10) }

    LaunchedEffect(query) {
        onQuery(query)

        if (query.isBlank()) {
            found = null
            onSelect(null)

            return@LaunchedEffect
        }

        delay(FindDelayMillis)
        val answer = runCatching { find(query) }.getOrNull()

        found = answer?.messages.orEmpty()
        selected = 0
        onSelect(found?.firstOrNull())
    }

    LaunchedEffect(Unit) {
        runCatching { field.requestFocus() }
    }

    fun move(by: Int) {
        val messages = found ?: return

        if (messages.isEmpty()) {
            return
        }

        selected = (selected + by).coerceIn(0, messages.lastIndex)
        onSelect(messages[selected])
    }

    LaunchedEffect(selected) {
        if ((found?.size ?: 0) > selected) {
            list.animateScrollToItem(selected)
        }
    }

    MenuPopup(onDismiss = onClose, width = width, sheetOnTouch = false) {
        Column(
            Modifier
                .onPreviewKeyEvent { event ->
                    if (event.type != KeyEventType.KeyDown) {
                        return@onPreviewKeyEvent false
                    }

                    when (event.key) {
                        Key.DirectionDown -> move(1)
                        Key.DirectionUp -> move(-1)
                        Key.Escape -> onClose()
                        else -> return@onPreviewKeyEvent false
                    }

                    true
                },
        ) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                TextInput(
                    query,
                    { query = it },
                    label = "Find in this conversation",
                    modifier = Modifier.weight(1f),
                    showLabel = false,
                    leadingIcon = MyIcon.Search,
                    focusRequester = field,
                    onSubmit = { found?.getOrNull(selected)?.let(onJump) },
                )
                MyButton(onClose, icon = MyIcon.Close, description = "Close find", size = ButtonSize.Sm, muted = true)
            }

            found?.let { messages ->
                Label(
                    if (messages.isEmpty()) "No messages match" else "${messages.size} ${if (messages.size == 1) "message" else "messages"}, newest first (UTC)",
                    Modifier.padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1),
                    Tokens.Type.Meta,
                    colors.textMuted,
                )

                LazyColumn(Modifier.heightIn(max = Tokens.Size.Popover).semantics { contentDescription = "Matching messages"; selectableGroup() }, state = list) {
                    itemsIndexed(messages, key = { _, message -> message.seq }) { index, message ->
                        val chosen = index == selected

                        Column(
                            Modifier
                                .fillMaxWidth()
                                .pressable({ selected = index; onSelect(message); onJump(message) }, selected = chosen, base = if (chosen) colors.bgSelected else Color.Transparent)
                                .semantics { this.selected = chosen }
                                .padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S2),
                            verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5),
                        ) {
                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                                Label(message.author(), style = Tokens.Type.MetaStrong, maxLines = 1)
                                Spacer(Modifier.weight(1f))
                                Label(foundWhen(message.at, today), style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                            }

                            BasicText(AnnotatedString(findSnippet(message.text, query)).markFound(query, foundStyle(colors.statusAttention, false)), style = Tokens.Type.Ui.themed(), maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            }
        }
    }
}

internal fun isFind(event: KeyEvent): Boolean =
    event.type == KeyEventType.KeyDown && event.key == Key.F && (event.isCtrlPressed || event.isMetaPressed) && !event.isShiftPressed && !event.isAltPressed
