package mycelium.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.ktor.http.encodeURLParameter
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import mycelium.state.Store
import mycelium.api.Attachment
import mycelium.api.RemoteImageResult
import mycelium.state.RemoteImages
import mycelium.state.DraftAttachment
import mycelium.state.PickedFile
import mycelium.state.ThreadImage
import mycelium.state.attachmentProblem
import mycelium.state.mediaTypeOf
import mycelium.state.decodeBase64
import mycelium.state.formatSize
import mycelium.state.isImage
import mycelium.state.isPlayableVideo
import mycelium.state.FileRef
import mycelium.state.AttachmentImagePrefix
import org.jetbrains.compose.resources.decodeToImageBitmap

class AttachmentControls(
    val drafts: List<DraftAttachment>,
    val problem: String?,
    val onAdd: (List<PickedFile>) -> Unit,
    val onRemove: (DraftAttachment) -> Unit,
)

class AttachmentDrafts(initial: List<DraftAttachment> = emptyList()) {
    var drafts by mutableStateOf(initial)
        private set
    var problem by mutableStateOf<String?>(null)
        private set
    private var nextId = (initial.maxOfOrNull { it.id } ?: -1) + 1

    fun add(picked: List<PickedFile>) {
        var held = drafts
        problem = null

        for (file in picked) {
            val named = PickedFile(file.name, mediaTypeOf(file.name, file.bytes, file.mediaType), file.bytes)
            val refused = attachmentProblem(named, held.size)

            if (refused != null) {
                problem = refused
            } else {
                held = held + DraftAttachment(nextId++, named)
            }
        }

        drafts = held
    }

    fun replace(held: List<DraftAttachment>) {
        drafts = held
        problem = null
        nextId = maxOf(nextId, (held.maxOfOrNull { it.id } ?: -1) + 1)
    }

    fun remove(draft: DraftAttachment) {
        drafts = drafts - draft
        problem = null
    }

    fun clear() {
        drafts = emptyList()
        problem = null
    }

    fun controls() = AttachmentControls(drafts, problem, ::add, ::remove)
}

@Composable
fun rememberAttachmentDrafts(key: Any? = null, initial: List<DraftAttachment> = emptyList()): AttachmentDrafts = remember(key) { AttachmentDrafts(initial) }

@Composable
fun rememberKeptAttachments(store: Store, conversationId: String): AttachmentDrafts {
    val attached = rememberAttachmentDrafts(conversationId, store.composerDrafts[conversationId].attachments)

    LaunchedEffect(conversationId) {
        snapshotFlow { attached.drafts }.collect { files ->
            store.composerDrafts.update(conversationId) { copy(attachments = files) }
        }
    }

    return attached
}

val LocalAttachmentBytes = staticCompositionLocalOf<suspend (String) -> ByteArray?> { { null } }

val LocalImageJump = staticCompositionLocalOf<(String) -> Unit> { {} }

val LocalImageGallery = staticCompositionLocalOf<List<ThreadImage>> { emptyList() }

val LocalRemoteImages = staticCompositionLocalOf<RemoteImages?> { null }

val LocalShownImages = staticCompositionLocalOf<MutableSet<String>?> { null }

fun bitmapOf(bytes: ByteArray): ImageBitmap? = runCatching { bytes.decodeToImageBitmap() }.getOrNull()

sealed interface ImageState {
    data object Loading : ImageState

    class Shown(val bitmap: ImageBitmap) : ImageState

    data class NeedsClick(val host: String) : ImageState

    data class NotShown(val reason: String, val privateAddress: Boolean = false) : ImageState
}

@Composable
fun rememberLoadedImage(image: ThreadImage, pressed: Boolean = false): State<ImageState> {
    val loadBytes = LocalAttachmentBytes.current
    val remote = LocalRemoteImages.current
    val shown = LocalShownImages.current

    val state = produceState<ImageState>(ImageState.Loading, image.key, pressed, remote) {
        value = ImageState.Loading

        val url = image.url
        val couldNotShow = ImageState.NotShown("${image.name} could not be shown")

        value = when {
            url == null -> {
                val bytes = image.data?.let(::decodeBase64) ?: loadBytes(image.sha256)

                bytes?.let(::bitmapOf)?.let { ImageState.Shown(it) } ?: couldNotShow
            }
            remote == null -> ImageState.NotShown("Images are not available here.")
            else -> when (val result = if (pressed) remote.load(url) else remote.fetch(url)) {
                is RemoteImageResult.Bytes -> bitmapOf(result.bytes)?.let { ImageState.Shown(it) } ?: couldNotShow
                is RemoteImageResult.NeedsClick -> ImageState.NeedsClick(result.host)
                is RemoteImageResult.Refused -> ImageState.NotShown(result.message, result.privateAddress)
            }
        }
    }

    LaunchedEffect(state.value) {
        if (image.url != null && state.value is ImageState.Shown) {
            shown?.add(image.key)
        }
    }

    return state
}

@Composable
fun AttachmentChips(controls: AttachmentControls) {
    val colors = MyTheme.colors

    if (controls.drafts.isEmpty() && controls.problem == null) {
        return
    }

    Column(Modifier.fillMaxWidth().padding(vertical = Tokens.Space.S1), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        Row(
            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            for (draft in controls.drafts) {
                val file = draft.file
                val size = formatSize(file.bytes.size.toLong())
                val thumbnail = remember(draft.id) { if (isImage(file.mediaType)) bitmapOf(file.bytes) else null }

                Row(
                    Modifier
                        .height(Tokens.Size.ControlMd + Tokens.Size.Hairline * 2)
                        .background(colors.bgHover, ControlShape)
                        .padding(start = if (thumbnail != null) Tokens.Size.Hairline else Tokens.Space.S1_5, top = Tokens.Size.Hairline, end = Tokens.Size.Hairline, bottom = Tokens.Size.Hairline)
                        .semantics { contentDescription = "Attached: ${file.name}, $size" },
                    horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (thumbnail != null) {
                        val tileWidth = (Tokens.Size.ControlMd * (thumbnail.width.toFloat() / thumbnail.height)).coerceIn(Tokens.Size.TileMin, Tokens.Size.TileMax)
                        val tileShape = RoundedCornerShape(topStart = Tokens.Radius.Tile, bottomStart = Tokens.Radius.Tile)

                        Image(
                            thumbnail,
                            contentDescription = null,
                            Modifier
                                .testTag("attachment-tile")
                                .size(tileWidth, Tokens.Size.ControlMd)
                                .clip(tileShape)
                                .background(colors.bgContent, tileShape)
                                .drawWithContent {
                                    drawContent()

                                    val line = Tokens.Size.Hairline.toPx()

                                    drawRect(colors.border, Offset(this.size.width - line, 0f), Size(line, this.size.height))
                                },
                            contentScale = ContentScale.Fit,
                        )
                    } else {
                        Icon(if (isImage(file.mediaType)) MyIcon.Image else MyIcon.File, colors.textMuted, Tokens.Size.IconSm)
                    }

                    Label(file.name, Modifier.padding(start = Tokens.Space.S0_5), Tokens.Type.Meta, maxLines = 1)

                    if (thumbnail == null) {
                        Label(size, style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                    }

                    MyButton({ controls.onRemove(draft) }, icon = MyIcon.Close, description = "Remove attachment: ${file.name}", size = ButtonSize.Sm, muted = true)
                }
            }
        }

        controls.problem?.let { problem ->
            Row(Modifier.semantics { liveRegion = LiveRegionMode.Assertive }, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                Icon(MyIcon.Failed, colors.statusFailed, Tokens.Size.IconSm)
                Label(problem, style = Tokens.Type.Meta, color = colors.statusFailed)
            }
        }
    }
}

@Composable
fun MessageAttachments(files: List<Attachment>, images: List<ThreadImage>) {
    val colors = MyTheme.colors

    Column(Modifier.fillMaxWidth().padding(top = Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        if (images.isNotEmpty()) {
            Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                for (image in images) {
                    ThreadImageView(image, image.name)
                }
            }
        }

        for (video in files.filter { isPlayableVideo(it.mediaType) }) {
            VideoAttachment(video.sha256, video.name, video.size)
        }

        for (file in files.filterNot { isPlayableVideo(it.mediaType) }) {
            Row(
                Modifier
                    .background(colors.bgHover, ControlShape)
                    .padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1)
                    .semantics { contentDescription = "Attachment: ${file.name}, ${formatSize(file.size)}" },
                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(MyIcon.File, colors.textMuted, Tokens.Size.IconSm)
                Label(file.name, style = Tokens.Type.Meta, maxLines = 1)
                Label(formatSize(file.size), style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
            }
        }
    }
}

private const val ImageFrameAspect = 1.5f
private val OpeningKeys = setOf(Key.Enter, Key.NumPadEnter, Key.Spacebar)

@Composable
fun ThreadImageView(image: ThreadImage, alt: String, tileHeight: Dp? = null) {
    val colors = MyTheme.colors
    val jump = LocalImageJump.current
    val sameAs = image.sameAs

    if (sameAs != null) {
        MyButton({ jump(sameAs) }, text = "Same image as above", icon = MyIcon.Image, size = ButtonSize.Sm, muted = true)

        return
    }

    val loaded by rememberLoadedImage(image)
    val bitmap = (loaded as? ImageState.Shown)?.bitmap
    var enlarged by remember { mutableStateOf(false) }
    val focused = remember { mutableStateOf(false) }
    val height = tileHeight ?: (Tokens.Size.Measure / 3)
    val frame = Modifier
        .size(height * ImageFrameAspect, height)
        .clip(ControlShape)
        .background(colors.bgPanel)
    val opens = frame
        .then(if (tileHeight == null) Modifier else Modifier.testTag("queued-thumbnail"))
        .onFocusChanged { focused.value = it.isFocused }
        .onKeyEvent { event ->
            val opening = event.type == KeyEventType.KeyDown && event.key in OpeningKeys

            if (opening) {
                enlarged = true
            }

            opening
        }
        .focusable()
        .focusRing(focused, ControlShape, inside = true)
        .focusProperties { canFocus = false }
        .clickable(onClickLabel = "Open larger", role = Role.Button) { enlarged = true }

    Box(
        if (bitmap == null) frame else opens,
        contentAlignment = Alignment.Center,
    ) {
        when {
            bitmap != null -> Image(bitmap, contentDescription = alt, Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
            loaded is ImageState.NotShown -> Label("$alt could not be shown", Modifier.padding(Tokens.Space.S1), style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 2, overflow = TextOverflow.Ellipsis)
            else -> Label("Loading $alt", Modifier.padding(Tokens.Space.S1), style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
    }

    if (enlarged && bitmap != null) {
        EnlargedImage(image, onClose = { enlarged = false })
    }
}

@Composable
fun EnlargedImage(image: ThreadImage, onClose: () -> Unit) {
    val shown = LocalShownImages.current
    val gallery = LocalImageGallery.current.filter { it.url == null || shown == null || it.key in shown }.takeIf { list -> list.any { it.key == image.key } } ?: listOf(image)

    Dialog(onDismissRequest = onClose, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        DisableSelection {
            ImageViewer(gallery, gallery.indexOfFirst { it.key == image.key }, onClose = onClose)
        }
    }
}

private val VideoMaxWidth = 560.dp
private val PlayerBarHeight = 36.dp
private const val VideoAspect = 16f / 9f

fun attachmentDownloadUrl(baseUrl: String, sha256: String, name: String): String = "${baseUrl.trimEnd('/')}$AttachmentImagePrefix$sha256?download=${name.encodeURLParameter()}"

@Composable
fun FileChip(name: String, detail: String, action: MyIcon, actionDescription: String, onAction: () -> Unit, uploading: Boolean = false) {
    val colors = MyTheme.colors

    Row(
        Modifier.background(colors.bgRaised, ControlShape).padding(start = Tokens.Space.S2_5, top = Tokens.Space.S1_5, end = Tokens.Space.S1_5, bottom = Tokens.Space.S1_5),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(MyIcon.File, colors.textMuted, Tokens.Size.IconSm)
        Label(name, Modifier.weight(1f, fill = false), Tokens.Type.Ui, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Label(detail, style = Tokens.Type.Meta, color = if (uploading) colors.statusWorking else colors.textMuted, maxLines = 1)
        MyButton(onAction, icon = action, description = actionDescription, size = ButtonSize.Sm, muted = true)
    }
}

@Composable
fun VideoAttachment(sha256: String, name: String, size: Long) {
    val colors = MyTheme.colors
    val platform = LocalPlatform.current ?: return
    val connection = platform.loadConnection() ?: return
    val theme = if (LocalAppearance.current.dark) "dark" else "light"
    val url = "${connection.baseUrl.trimEnd('/')}$AttachmentImagePrefix$sha256/player?name=${name.encodeURLParameter()}&theme=$theme"

    Column(Modifier.widthIn(max = VideoMaxWidth).fillMaxWidth().clip(BlockShape).background(colors.bgRaised).semantics(mergeDescendants = false) { contentDescription = "Video: $name, ${formatSize(size)}" }) {
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            platform.WebContent(url, connection.token, Modifier.fillMaxWidth().height(maxWidth / VideoAspect + PlayerBarHeight))
        }

        Row(Modifier.fillMaxWidth().padding(start = Tokens.Space.S2, end = Tokens.Space.S2, bottom = Tokens.Space.S1), horizontalArrangement = Arrangement.SpaceBetween) {
            Label(name, Modifier.weight(1f, fill = false), Tokens.Type.Meta, colors.textMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Label(formatSize(size), style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
        }
    }
}

@Composable
fun DownloadableFile(sha256: String, name: String, size: Long) {
    val platform = LocalPlatform.current

    FileChip(name, formatSize(size), MyIcon.Download, "Download $name", {
        val connection = platform?.loadConnection()

        if (connection != null) {
            platform.download(attachmentDownloadUrl(connection.baseUrl, sha256, name), name)
        }
    })
}

@Composable
fun FilesBlock(files: List<FileRef>) {
    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        for (video in files.filter { isPlayableVideo(it.mediaType) }) {
            VideoAttachment(video.sha256, video.name, video.size)
        }

        val others = files.filterNot { isPlayableVideo(it.mediaType) }

        if (others.isNotEmpty()) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                for (file in others) {
                    DownloadableFile(file.sha256, file.name, file.size)
                }
            }
        }
    }
}

data class FoundText(val query: String, val strong: Boolean)

val LocalFoundText = staticCompositionLocalOf<FoundText?> { null }
