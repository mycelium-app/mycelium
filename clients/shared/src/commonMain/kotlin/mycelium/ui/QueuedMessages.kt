package mycelium.ui

import mycelium.state.Delivery
import mycelium.state.Outgoing
import mycelium.state.QueueFailure
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import mycelium.api.QueuedPrompt
import mycelium.state.MessageSegment
import mycelium.state.messageSegments
import mycelium.state.pastedSummary

class QueueEdit(val number: Int, val onSave: (String) -> Unit, val onCancel: () -> Unit)

@Composable
fun QueueEditStrip(edit: QueueEdit, onSave: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = rowHeight()).semantics { liveRegion = LiveRegionMode.Polite },
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(MyIcon.Pencil, MyTheme.colors.textMuted, Tokens.Size.IconSm)
        Label("Editing queued message ${edit.number}", Modifier.weight(1f), Tokens.Type.UiStrong, maxLines = 1)
        MyButton(edit.onCancel, text = "Cancel", size = ButtonSize.Sm, muted = true, tooltip = "Cancel (Escape)")
        MyButton(onSave, text = "Save", size = ButtonSize.Sm, variant = ButtonVariant.Primary, tooltip = "Save (Enter)")
    }
}

@Composable
fun QueuedMessages(
    queue: List<QueuedPrompt>,
    failures: Map<String, QueueFailure>,
    onSendNow: (String) -> Unit,
    onEdit: ((QueuedPrompt) -> Unit)?,
    onMove: (String, Int) -> Unit,
    onRemove: (String) -> Unit,
    parked: List<Outgoing> = emptyList(),
    outbox: OutboxControls? = null,
) {
    val colors = MyTheme.colors
    var showingAll by remember { mutableStateOf(false) }
    val shown = if (showingAll) queue else queue.take(ShownQueued)
    val hidden = queue.size - shown.size
    val editable = queue.none { it.editing }

    Column(Modifier.fillMaxWidth().semantics { contentDescription = "Queued messages" }, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        for ((index, item) in shown.withIndex()) {
            QueuedMessage(item, index, queue.lastIndex, editable, failures[item.id], onSendNow, onEdit, onMove, onRemove)
        }

        if (hidden > 0) {
            MyButton({ showingAll = true }, text = "$hidden more queued", description = "Show $hidden more queued ${if (hidden == 1) "message" else "messages"}", size = ButtonSize.Sm, muted = true)
        }

        for (outgoing in parked) {
            Column(Modifier.fillMaxWidth().dashedBlockOutline(colors.borderControl).padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                MarkdownText(outgoing.text, Modifier.fillMaxWidth().alpha(QueuedAlpha), maxLines = 2)
                DeliveryLine(Delivery(outgoing.clientId, outgoing.failure), outbox)
            }
        }
    }
}

@Composable
private fun QueuedMessage(
    item: QueuedPrompt,
    index: Int,
    lastIndex: Int,
    editable: Boolean,
    failure: QueueFailure?,
    onSendNow: (String) -> Unit,
    onEdit: ((QueuedPrompt) -> Unit)?,
    onMove: (String, Int) -> Unit,
    onRemove: (String) -> Unit,
) {
    val colors = MyTheme.colors
    val number = index + 1
    val editing = item.editing
    var menuOpen by remember { mutableStateOf(false) }

    Column(
        Modifier.fillMaxWidth().dashedBlockOutline(colors.borderControl).padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2),
        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5),
    ) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.Top) {
            Column(Modifier.weight(1f).alpha(QueuedAlpha), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5)) {
                for (segment in messageSegments(item.text, item.attachments)) {
                    when (segment) {
                        is MessageSegment.Text -> Box(Modifier.heightIn(min = Tokens.Size.ControlSm), contentAlignment = Alignment.CenterStart) {
                            BasicText(inlineText(pastedSummary(segment.text).replace('\n', ' ').trim(), colors.text), Modifier, Tokens.Type.Ui.themed().copy(color = colors.text), maxLines = 2, overflow = TextOverflow.Ellipsis)
                        }
                        is MessageSegment.Image -> ThreadImageView(segment.image, segment.image.name, tileHeight = Tokens.Size.QueueThumbnail)
                    }
                }
            }

            MyButton({ if (!editing) onSendNow(item.id) }, Modifier.keptHidden(editing), text = "Send now", description = "Send queued message $number now", variant = ButtonVariant.Outline, size = ButtonSize.Sm)

            Box(Modifier.keptHidden(editing)) {
                MyButton({ if (!editing) menuOpen = true }, icon = MyIcon.MoreVertical, description = "Actions for queued message $number", size = ButtonSize.Sm, muted = true, selected = menuOpen, tooltip = "Actions for queued message $number".takeIf { !editing })

                if (menuOpen && !editing) {
                    MenuPopup(onDismiss = { menuOpen = false }) {
                        if (editable && onEdit != null) {
                            MenuItem("Edit", { menuOpen = false; onEdit(item) }, leading = MyIcon.Pencil)
                        }

                        if (index > 0) {
                            MenuItem("Move to front", { menuOpen = false; onMove(item.id, 0) }, leading = MyIcon.ScrollToTop)
                            MenuItem("Move up", { menuOpen = false; onMove(item.id, index - 1) }, leading = MyIcon.ArrowUp)
                        }

                        if (index < lastIndex) {
                            MenuItem("Move down", { menuOpen = false; onMove(item.id, index + 1) }, leading = MyIcon.ArrowDown)
                        }

                        Hairline(Modifier.padding(vertical = Tokens.Space.S1))
                        MenuItem("Remove", { menuOpen = false; onRemove(item.id) }, leading = MyIcon.Close)
                    }
                }
            }
        }

        if (failure != null) {
            RefusalLine(failure)
        }
    }
}

@Composable
fun RefusalLine(failure: QueueFailure) {
    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
        Label(failure.message, Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite }, Tokens.Type.Meta, color = MyTheme.colors.statusFailed)
        MyButton(failure.retry, text = "Try again", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
    }
}

private const val ShownQueued = 3

private const val QueuedAlpha = 0.55f
