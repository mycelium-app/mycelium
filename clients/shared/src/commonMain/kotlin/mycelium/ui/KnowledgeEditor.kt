package mycelium.ui

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerIcon
import androidx.compose.ui.input.pointer.pointerHoverIcon
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.TransformedText
import mycelium.Platform

@Stable
class TypedText(text: String) {
    var value by mutableStateOf(TextFieldValue(text))
        private set
    private val unseen = ArrayDeque<String>()

    fun type(next: TextFieldValue, onText: (String) -> Unit) {
        val changed = next.text != value.text

        value = next

        if (changed) {
            unseen += next.text
            onText(next.text)
        }
    }

    fun follow(text: String) {
        val seen = unseen.indexOf(text)

        if (seen >= 0) {
            repeat(seen + 1) { unseen.removeFirst() }
        } else if (text != value.text) {
            unseen.clear()
            value = TextFieldValue(text, TextRange(value.selection.end.coerceAtMost(text.length)))
        }
    }
}

@Composable
fun rememberTypedText(text: String): TypedText {
    val typed = remember { TypedText(text) }

    LaunchedEffect(text) { typed.follow(text) }

    return typed
}

@Composable
internal fun markdownInk(): MarkdownInk {
    val colors = MyTheme.colors

    return MarkdownInk(colors.textMuted, colors.textFaint, colors.text, LocalFonts.current.mono)
}

private fun linkAt(layout: TextLayoutResult?, live: LiveMarkdown, position: Offset): LiveLink? {
    val held = layout?.takeIf { it.layoutInput.text.length == live.shown.length } ?: return null

    return live.links.firstOrNull { link -> !link.editing && link.shown.any { held.getBoundingBox(it).contains(position) } }
}

internal fun openWebLink(platform: Platform?, url: String) {
    if (url.startsWith("https://") || url.startsWith("http://")) {
        platform?.openUrl(url)
    }
}

@Composable
fun KnowledgeEditor(
    text: String,
    onTextChange: (String) -> Unit,
    label: String,
    onOpenLink: ((String) -> Unit)? = null,
    modifier: Modifier = Modifier,
    placeholder: String = "",
    focus: FocusRequester = remember { FocusRequester() },
    textStyle: TextStyle = Tokens.Type.Prose,
) {
    val colors = MyTheme.colors
    val ink = markdownInk()
    val typed = rememberTypedText(text)
    val value = typed.value
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val editedLine = if (focused) value.text.substring(0, value.selection.end).count { it == '\n' } else null
    val live = remember(value.text, editedLine, ink) { liveMarkdown(value.text, editedLine, ink) }
    val shownLive by rememberUpdatedState(live)
    val platform = LocalPlatform.current
    val openLink by rememberUpdatedState(onOpenLink ?: { url -> openWebLink(platform, url) })
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    var overLink by remember { mutableStateOf(false) }

    BasicTextField(
        value,
        { typed.type(it, onTextChange) },
        modifier
            .fillMaxWidth()
            .focusRequester(focus)
            .semantics { contentDescription = label }
            .pointerHoverIcon(if (overLink) PointerIcon.Hand else PointerIcon.Text, overrideDescendants = true)
            .pointerInput(Unit) {
                awaitPointerEventScope {
                    while (true) {
                        val position = awaitPointerEvent(PointerEventPass.Initial).changes.first().position

                        overLink = linkAt(layout, shownLive, position) != null
                    }
                }
            }
            .pointerInput(Unit) {
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                    val link = linkAt(layout, shownLive, down.position) ?: return@awaitEachGesture

                    down.consume()

                    val up = waitForUpOrCancellation(PointerEventPass.Initial) ?: return@awaitEachGesture

                    up.consume()
                    openLink(link.url)
                }
            }
            .onPreviewKeyEvent { event ->
                val opens = event.type == KeyEventType.KeyDown && event.key == Key.Enter && (event.isCtrlPressed || event.isMetaPressed)
                val link = if (opens) shownLive.links.firstOrNull { typed.value.selection.end in it.source } else null

                link?.let { openLink(it.url) }
                link != null
            },
        textStyle = textStyle.themed().copy(color = colors.text),
        cursorBrush = SolidColor(colors.text),
        interactionSource = source,
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
        visualTransformation = { TransformedText(live.shown, live) },
        onTextLayout = { layout = it },
        decorationBox = { field ->
            Box {
                if (value.text.isEmpty() && placeholder.isNotEmpty()) {
                    Label(placeholder, style = textStyle, color = colors.textFaint)
                }

                field()
            }
        },
    )
}
