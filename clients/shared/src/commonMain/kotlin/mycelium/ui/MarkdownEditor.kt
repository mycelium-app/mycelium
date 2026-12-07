package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import mycelium.api.ApiException
import mycelium.api.ControlPlaneUnreachable
import mycelium.state.PickedFile
import mycelium.state.isImage
import mycelium.api.newClientId
import mycelium.state.parsedMarkdown
import mycelium.state.uploadingMarkdown

private const val WriteTab = "Write"
private const val PreviewTab = "Preview"
private val EditorMinHeight = 96.dp

fun wrappedSelection(value: TextFieldValue, mark: String): TextFieldValue {
    val start = value.selection.min
    val end = value.selection.max
    val text = value.text.substring(0, start) + mark + value.text.substring(start, end) + mark + value.text.substring(end)

    return TextFieldValue(text, if (start == end) TextRange(start + mark.length) else TextRange(start + mark.length, end + mark.length))
}

fun insertedAtCursor(value: TextFieldValue, inserted: String): TextFieldValue {
    val start = value.selection.min
    val end = value.selection.max
    val before = value.text.substring(0, start)
    val spaced = (if (before.isEmpty() || before.endsWith("\n")) "" else "\n") + inserted + "\n"
    val text = before + spaced + value.text.substring(end)

    return TextFieldValue(text, TextRange(start + spaced.length))
}

fun replacedOnce(value: TextFieldValue, from: String, to: String): TextFieldValue {
    val at = value.text.indexOf(from)

    if (at < 0) {
        return value
    }

    val text = value.text.replaceRange(at, at + from.length, to)
    val shift = to.length - from.length
    val moved = { position: Int -> if (position > at) (position + shift).coerceAtLeast(at) else position }

    return TextFieldValue(text, TextRange(moved(value.selection.start), moved(value.selection.end)))
}

@Composable
fun MarkdownEditor(
    value: TextFieldValue,
    onValueChange: (TextFieldValue) -> Unit,
    label: String,
    upload: suspend (PickedFile) -> String,
    modifier: Modifier = Modifier,
    placeholder: String = "",
    focus: FocusRequester = remember { FocusRequester() },
    minHeight: Dp = EditorMinHeight,
) {
    val colors = MyTheme.colors
    val platform = LocalPlatform.current
    val scope = rememberCoroutineScope()
    var tab by remember { mutableStateOf(WriteTab) }
    var problem by remember { mutableStateOf<String?>(null) }
    val current by rememberUpdatedState(value)
    val change by rememberUpdatedState(onValueChange)
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()

    val addFiles: (List<PickedFile>) -> Unit = { files ->
        problem = null

        for (file in files) {
            if (!isImage(file.mediaType)) {
                problem = "${file.name} is not an image. Choose a PNG, JPEG, GIF or WebP image."
                continue
            }

            val placeholderText = uploadingMarkdown(file.name, newClientId())

            change(insertedAtCursor(current, placeholderText))
            tab = WriteTab
            scope.launch {
                val outcome = try {
                    Result.success(upload(file))
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (failure: Exception) {
                    Result.failure(failure)
                }

                outcome.onSuccess { markdown -> change(replacedOnce(current, placeholderText, markdown)) }
                outcome.onFailure { failure ->
                    change(replacedOnce(current, placeholderText, ""))
                    problem = "${file.name} could not be uploaded. ${(failure as? ApiException)?.message ?: ControlPlaneUnreachable}"
                }
            }
        }
    }

    DisposableEffect(focused, platform) {
        if (focused) {
            platform?.listenForFiles(addFiles)
        }

        onDispose {
            if (focused) {
                platform?.listenForFiles(null)
            }
        }
    }

    Column(modifier, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        Column(Modifier.fillMaxWidth().border(Tokens.Size.Hairline, colors.borderControl, BlockShape)) {
            Row(Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                TabRow(listOf(WriteTab, PreviewTab), tab, { tab = it }, groupLabel = "$label editor", modifier = Modifier.weight(1f))

                if (tab == WriteTab && !LocalTouch.current) {
                    MyButton({ change(wrappedSelection(current, "**")); focus.requestFocus() }, icon = MyIcon.Bold, description = "Bold", muted = true, size = ButtonSize.Sm)
                    MyButton({ change(wrappedSelection(current, "_")); focus.requestFocus() }, icon = MyIcon.Italic, description = "Italic", muted = true, size = ButtonSize.Sm)
                    MyButton({ change(wrappedSelection(current, "`")); focus.requestFocus() }, icon = MyIcon.Code, description = "Code", muted = true, size = ButtonSize.Sm)
                }

                if (tab == WriteTab) {
                    MyButton({ platform?.pickFiles(addFiles) }, icon = MyIcon.Image, description = "Add images", muted = true, size = ButtonSize.Sm)
                }
            }

            Hairline()

            if (tab == WriteTab) {
                Box(Modifier.fillMaxWidth().heightIn(min = minHeight).padding(Tokens.Space.S3)) {
                    if (value.text.isEmpty() && placeholder.isNotEmpty()) {
                        Label(placeholder, style = Tokens.Type.Code, color = colors.textFaint)
                    }

                    BasicTextField(
                        value = value,
                        onValueChange = onValueChange,
                        textStyle = Tokens.Type.Code.themed().copy(color = colors.text),
                        cursorBrush = SolidColor(colors.text),
                        interactionSource = source,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = minHeight - Tokens.Space.S3 * 2)
                            .focusRequester(focus)
                            .onPreviewKeyEvent { event ->
                                val pasting = event.type == KeyEventType.KeyDown && event.key == Key.V && (event.isCtrlPressed || event.isMetaPressed)
                                val files = if (pasting) platform?.clipboardFiles().orEmpty() else emptyList()

                                if (files.isNotEmpty()) {
                                    addFiles(files)
                                }

                                files.isNotEmpty()
                            }
                            .semantics { contentDescription = label },
                    )
                }
            } else {
                Box(Modifier.fillMaxWidth().heightIn(min = minHeight).padding(Tokens.Space.S3)) {
                    if (value.text.isBlank()) {
                        Label("Nothing to preview.", style = Tokens.Type.Ui, color = colors.textMuted)
                    } else {
                        MarkdownBlocks(parsedMarkdown(value.text))
                    }
                }
            }

            Hairline()
            Row(Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S1_5), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                Icon(MyIcon.Image, colors.textMuted, Tokens.Size.IconSm)
                Label("Paste, drop or choose images. They go in where the cursor is.", style = Tokens.Type.Meta, color = colors.textMuted)
            }
        }

        problem?.let { text ->
            Label(text, Modifier.semantics { liveRegion = LiveRegionMode.Assertive }, Tokens.Type.MetaStrong, colors.statusFailed)
        }
    }
}
