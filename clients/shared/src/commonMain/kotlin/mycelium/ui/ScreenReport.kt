package mycelium.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Canvas as BitmapCanvas
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.CanvasDrawScope
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import mycelium.Platform
import mycelium.api.ApiException
import mycelium.api.ControlPlaneUnreachable
import mycelium.api.IssueType
import mycelium.state.AppState
import mycelium.state.deliverScreenReport
import mycelium.state.Area
import mycelium.state.AreaHandle
import mycelium.state.Choice
import mycelium.state.Mark
import mycelium.state.MarkColour
import mycelium.state.MarkTool
import mycelium.state.PickedFile
import mycelium.state.ReportDelivered
import mycelium.state.ReportDestination
import mycelium.state.ReportGroupPreference
import mycelium.state.ReportProjectPreference
import mycelium.state.ReportTarget
import mycelium.state.ScreenReport
import mycelium.state.Spot
import mycelium.state.Store
import mycelium.state.chosenGroups
import mycelium.state.markFor
import mycelium.state.relativeTime
import mycelium.state.reportTargets

class ScreenCapture(val image: ImageBitmap, val encodePng: (ImageBitmap) -> ByteArray)

sealed interface ReportProgress {
    val report: ScreenReport

    data class Sending(override val report: ScreenReport) : ReportProgress

    data class Delivered(override val report: ScreenReport, val delivered: ReportDelivered) : ReportProgress

    data class Failed(override val report: ScreenReport, val message: String) : ReportProgress
}

private val ReportFormWidth = 440.dp
private val ScreenEdge = 8.dp
private val FormGap = 10.dp
private val ToolbarGap = 12.dp
private val HandleSize = 8.dp
private val HandleReach = 12.dp
private val SelectionOutline = 1.5.dp
private val MarkStroke = 3.dp
private val MosaicCell = 12.dp
private val SwatchSize = 16.dp
private val SwatchRing = 1.5.dp
private val SizeLabelGap = 22.dp
private val HintTop = 24.dp
private val ToastWidth = 360.dp
private val Shade = Color(0x8C000000)
private val SizeLabelBackground = Color(0xFF111111)
private val SizeLabelText = Color(0xFFE6E6E6)
private val MarkTextStyle = TextStyle(fontSize = 14.sp, lineHeight = 18.sp, fontWeight = FontWeight.SemiBold)
private const val ScreenshotName = "screenshot.png"
private const val ArrowHeadStrokes = 4f
private const val ArrowTipReach = 0.3f

private val MarkTool.icon: MyIcon
    get() = when (this) {
        MarkTool.Arrow -> MyIcon.MarkArrow
        MarkTool.Box -> MyIcon.MarkBox
        MarkTool.Pen -> MyIcon.MarkPen
        MarkTool.Text -> MyIcon.MarkText
        MarkTool.Hide -> MyIcon.MarkHide
    }

private class Stroking(val tool: MarkTool, val from: Spot, val spots: List<Spot>)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ScreenReportOverlay(store: Store, state: AppState, capture: ScreenCapture, onCancel: () -> Unit, onSend: (ScreenReport) -> Unit) {
    val density = LocalDensity.current
    val measurer = rememberTextMeasurer()
    val rootFocus = remember { FocusRequester() }
    var size by remember { mutableStateOf(IntSize.Zero) }
    var selection by remember { mutableStateOf<Area?>(null) }
    var choosing by remember { mutableStateOf(true) }
    var anchor by remember { mutableStateOf<Spot?>(null) }
    var resizing by remember { mutableStateOf<AreaHandle?>(null) }
    var stroking by remember { mutableStateOf<Stroking?>(null) }
    var tool by remember { mutableStateOf(MarkTool.Arrow) }
    var colour by remember { mutableStateOf(MarkColour.Red) }
    val marks = remember { mutableStateListOf<Mark>() }
    var typingAt by remember { mutableStateOf<Spot?>(null) }
    var typed by remember { mutableStateOf("") }
    val stroke = with(density) { MarkStroke.toPx() }
    val cell = with(density) { MosaicCell.toPx() }
    val reach = with(density) { HandleReach.toPx() }
    val scale = if (size.width == 0) 1f else capture.image.width.toFloat() / size.width
    val mosaics = remember(capture, size) { mutableMapOf<Area, List<MosaicTile>>() }
    val backdrop = remember(capture, size) {
        if (size.width == 0 || size.height == 0) {
            return@remember null
        }

        val whole = Size(size.width.toFloat(), size.height.toFloat())
        val clear = ImageBitmap(size.width, size.height)
        val shaded = ImageBitmap(size.width, size.height)

        CanvasDrawScope().draw(density, LayoutDirection.Ltr, BitmapCanvas(clear), whole) { drawImage(capture.image, dstSize = size) }
        CanvasDrawScope().draw(density, LayoutDirection.Ltr, BitmapCanvas(shaded), whole) {
            drawImage(clear)
            drawRect(Shade)
        }

        Backdrop(clear, shaded)
    }

    fun commitTyping() {
        val at = typingAt ?: return

        if (typed.isNotBlank()) {
            marks += Mark.Text(at, typed.trim(), colour)
        }

        typingAt = null
        typed = ""
    }

    fun screen(): Area = Area(0f, 0f, size.width.toFloat(), size.height.toFloat())

    fun chooseWholeScreen() {
        selection = screen()
        choosing = false
    }

    fun tap(spot: Spot) {
        if (!choosing && tool == MarkTool.Text && selection?.contains(spot) == true) {
            commitTyping()
            typingAt = spot
        }
    }

    fun startDrag(spot: Spot) {
        val current = selection
        val handle = current?.let { area -> AreaHandle.entries.firstOrNull { hypot(it.spotOn(area).x - spot.x, it.spotOn(area).y - spot.y) <= reach } }

        when {
            current == null || choosing -> {
                anchor = spot
                choosing = true
                selection = Area.between(spot, spot)
            }

            handle != null -> resizing = handle
            current.contains(spot) && tool != MarkTool.Text -> {
                commitTyping()
                stroking = Stroking(tool, spot, listOf(spot))
            }
        }
    }

    fun dragTo(spot: Spot, moved: Offset) {
        val from = anchor
        val handle = resizing
        val drawing = stroking

        when {
            choosing && from != null -> selection = Area.between(from, spot).clampedTo(screen())
            handle != null -> selection = selection?.let { handle.moved(it, moved.x, moved.y).clampedTo(screen()) }
            drawing != null -> stroking = Stroking(drawing.tool, drawing.from, drawing.spots + spot)
        }
    }

    fun endDrag() {
        val drawing = stroking

        if (choosing) {
            choosing = selection?.usable != true

            if (choosing) {
                selection = null
            }
        }

        if (drawing != null) {
            markFor(drawing.tool, colour, drawing.from, drawing.spots.last(), drawing.spots)?.let { marks += it }
        }

        anchor = null
        resizing = null
        stroking = null
    }

    fun send(build: (PickedFile) -> ScreenReport) {
        commitTyping()
        val area = selection ?: return
        val shot = annotatedShot(capture, area, marks.toList(), scale, density, measurer, stroke, cell)

        onSend(build(PickedFile(ScreenshotName, "image/png", capture.encodePng(shot))))
    }

    LaunchedEffect(Unit) {
        runCatching { rootFocus.requestFocus() }
    }

    Box(
        Modifier
            .fillMaxSize()
            .onSizeChanged { size = it }
            .semantics { paneTitle = "Report from anywhere" }
            .onPreviewKeyEvent { event ->
                if (event.type != KeyEventType.KeyDown || event.key != Key.Escape) {
                    return@onPreviewKeyEvent false
                }

                if (typingAt != null) {
                    typingAt = null
                    typed = ""
                } else {
                    onCancel()
                }

                true
            }
            .onKeyEvent { event ->
                when {
                    event.type != KeyEventType.KeyDown -> false
                    choosing && event.key == Key.Enter -> {
                        chooseWholeScreen()

                        true
                    }

                    !choosing && event.key == Key.Z && (event.isCtrlPressed || event.isMetaPressed) && marks.isNotEmpty() -> {
                        marks.removeAt(marks.lastIndex)

                        true
                    }

                    else -> false
                }
            }
            .focusRequester(rootFocus)
            .focusable()
            .pointerInput(Unit) {
                awaitEachGesture {
                    val down = awaitFirstDown()
                    var last = down.position
                    var dragging = false

                    while (true) {
                        val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break

                        if (!change.pressed) {
                            if (dragging) {
                                endDrag()
                            } else {
                                tap(Spot(down.position.x, down.position.y))
                            }

                            break
                        }

                        if (!dragging && (change.position - down.position).getDistance() > viewConfiguration.touchSlop) {
                            dragging = true
                            startDrag(Spot(down.position.x, down.position.y))
                        }

                        if (dragging) {
                            change.consume()
                            dragTo(Spot(change.position.x, change.position.y), change.position - last)
                        }

                        last = change.position
                    }
                }
            },
    ) {
        Canvas(Modifier.fillMaxSize()) {
            val shown = backdrop ?: return@Canvas
            val area = selection

            drawImage(shown.shaded)

            if (area == null) {
                return@Canvas
            }

            val corner = IntOffset(area.left.roundToInt().coerceIn(0, shown.clear.width), area.top.roundToInt().coerceIn(0, shown.clear.height))
            val within = IntSize(area.right.roundToInt().coerceAtMost(shown.clear.width) - corner.x, area.bottom.roundToInt().coerceAtMost(shown.clear.height) - corner.y)

            if (within.width > 0 && within.height > 0) {
                drawImage(shown.clear, corner, within, corner, within)
            }

            clipRect(area.left, area.top, area.right, area.bottom) {
                val inProgress = stroking?.let { markFor(it.tool, colour, it.from, it.spots.last(), it.spots) }

                drawMarks(marks.toList(), { hidden -> mosaics.getOrPut(hidden) { mosaicCells(capture.image, hidden, scale, cell) } }, measurer, stroke)
                drawMarks(listOfNotNull(inProgress), { hidden -> mosaicCells(capture.image, hidden, scale, cell) }, measurer, stroke)
            }

            drawRect(Color.White, Offset(area.left, area.top), Size(area.width, area.height), style = Stroke(SelectionOutline.toPx()))

            val handle = HandleSize.toPx()

            for (corner in AreaHandle.entries) {
                val spot = corner.spotOn(area)

                drawRect(Color.White, Offset(spot.x - handle / 2, spot.y - handle / 2), Size(handle, handle))
            }
        }

        val area = selection

        if (choosing) {
            SelectionHint(Modifier.align(Alignment.TopCenter).padding(top = HintTop))
        }

        if (choosing && area != null) {
            with(density) {
                Label(
                    "${(area.width * scale).roundToInt()} × ${(area.height * scale).roundToInt()}",
                    Modifier
                        .offset { IntOffset(area.left.roundToInt(), (area.top - SizeLabelGap.toPx()).roundToInt().coerceAtLeast(0)) }
                        .background(SizeLabelBackground, SegmentShape)
                        .padding(horizontal = Tokens.Space.S1_5, vertical = Tokens.Space.S0_5),
                    Tokens.Type.CodeSm,
                    SizeLabelText,
                    maxLines = 1,
                )
            }
        }

        typingAt?.let { at ->
            val typingFocus = remember(at) { FocusRequester() }

            LaunchedEffect(at) {
                runCatching { typingFocus.requestFocus() }
            }

            BasicTextField(
                typed,
                { typed = it },
                Modifier
                    .offset { IntOffset(at.x.roundToInt(), at.y.roundToInt()) }
                    .widthIn(min = 40.dp)
                    .focusRequester(typingFocus)
                    .semantics { contentDescription = "Note on the screenshot" }
                    .onPreviewKeyEvent { event ->
                        if (event.type == KeyEventType.KeyDown && event.key == Key.Enter) {
                            commitTyping()
                            runCatching { rootFocus.requestFocus() }

                            true
                        } else {
                            false
                        }
                    },
                textStyle = MarkTextStyle.copy(color = Color(colour.argb)),
                cursorBrush = SolidColor(Color(colour.argb)),
                singleLine = true,
            )
        }

        if (!choosing && area != null) {
            ReportChrome(area) {
                MarkToolbar(tool, { commitTyping(); tool = it }, colour, { colour = it }, canUndo = marks.isNotEmpty(), onUndo = { marks.removeAt(marks.lastIndex) })
                ReportForm(store, state, onCancel, ::send)
            }
        }
    }
}

@Composable
private fun SelectionHint(modifier: Modifier) {
    val colors = MyTheme.colors

    Row(
        modifier
            .shadow(Tokens.Space.S2, FloatShape, ambientColor = colors.shadowFloat, spotColor = colors.shadowFloat)
            .background(colors.bgRaised, FloatShape)
            .padding(horizontal = 14.dp, vertical = Tokens.Space.S2),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S4),
    ) {
        HintPart("Drag", "to choose an area")
        HintPart("Enter", "whole screen")
        HintPart("Esc", "cancel")
    }
}

@Composable
private fun HintPart(key: String, does: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        Label(key, style = Tokens.Type.MetaStrong, maxLines = 1)
        Label(does, style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
    }
}

@Composable
private fun ReportChrome(area: Area, content: @Composable () -> Unit) {
    Layout(content, Modifier.fillMaxSize()) { measurables, constraints ->
        val edge = ScreenEdge.roundToPx()
        val room = max(0, constraints.maxWidth - 2 * edge)
        val toolbar = measurables[0].measure(Constraints(maxWidth = room))
        val formWidth = min(ReportFormWidth.roundToPx(), room)
        val form = measurables[1].measure(Constraints(minWidth = formWidth, maxWidth = formWidth, maxHeight = max(0, constraints.maxHeight - 2 * edge)))
        val bottom = constraints.maxHeight - edge
        val formBelow = area.bottom.roundToInt() + FormGap.roundToPx()
        val formAbove = area.top.roundToInt() - FormGap.roundToPx() - form.height
        val formY = when {
            formBelow + form.height <= bottom -> formBelow
            formAbove >= edge -> formAbove
            else -> max(edge, bottom - form.height)
        }
        val toolbarAbove = area.top.roundToInt() - ToolbarGap.roundToPx() - toolbar.height
        val toolbarY = when {
            formY < area.top && area.bottom.roundToInt() + ToolbarGap.roundToPx() + toolbar.height <= bottom -> area.bottom.roundToInt() + ToolbarGap.roundToPx()
            formY >= area.top && toolbarAbove >= edge -> toolbarAbove
            else -> area.top.roundToInt() + edge
        }
        val x = { width: Int -> area.left.roundToInt().coerceIn(edge, max(edge, constraints.maxWidth - width - edge)) }

        layout(constraints.maxWidth, constraints.maxHeight) {
            toolbar.place(x(toolbar.width), toolbarY)
            form.place(x(form.width), formY)
        }
    }
}

@Composable
private fun MarkToolbar(tool: MarkTool, onTool: (MarkTool) -> Unit, colour: MarkColour, onColour: (MarkColour) -> Unit, canUndo: Boolean, onUndo: () -> Unit) {
    val colors = MyTheme.colors

    Row(
        Modifier
            .shadow(Tokens.Space.S2, FloatShape, ambientColor = colors.shadowFloat, spotColor = colors.shadowFloat)
            .background(colors.bgRaised, FloatShape)
            .padding(Tokens.Space.S1)
            .semantics { contentDescription = "Annotation tools" },
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        for (each in MarkTool.entries) {
            MyButton({ onTool(each) }, icon = each.icon, description = each.label, size = ButtonSize.Lg, selected = each == tool, muted = each != tool, stateDescription = if (each == tool) "Selected" else null)
        }

        ToolbarDivider()

        for (each in MarkColour.entries) {
            Swatch(each, each == colour) { onColour(each) }
        }

        ToolbarDivider()

        MyButton({ if (canUndo) onUndo() }, icon = MyIcon.Undo, description = "Undo", size = ButtonSize.Lg, muted = true)
    }
}

@Composable
private fun ToolbarDivider() {
    Box(Modifier.padding(horizontal = Tokens.Space.S1).width(Tokens.Size.Hairline).height(20.dp).background(MyTheme.colors.border))
}

@Composable
private fun Swatch(colour: MarkColour, chosen: Boolean, onClick: () -> Unit) {
    val colors = MyTheme.colors

    Box(Modifier.size(Tokens.Size.ControlLg).pressable(onClick, role = Role.RadioButton, description = colour.label, shape = ControlShape, stateDescription = if (chosen) "Selected" else null).semantics { selected = chosen }, contentAlignment = Alignment.Center) {
        Canvas(Modifier.size(SwatchSize)) {
            val radius = this.size.minDimension / 2

            if (chosen) {
                drawCircle(colors.text, radius + 2.dp.toPx() + SwatchRing.toPx())
                drawCircle(colors.bgRaised, radius + 2.dp.toPx())
            }

            drawCircle(Color(colour.argb), radius)
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ReportForm(store: Store, state: AppState, onCancel: () -> Unit, onSend: ((PickedFile) -> ScreenReport) -> Unit) {
    val colors = MyTheme.colors
    val platform = LocalPlatform.current
    val savedGroup = remember { platform?.loadPreference(ReportGroupPreference) }
    val savedProject = remember { platform?.loadPreference(ReportProjectPreference) }
    val filtered = chosenGroups(LocalGroupFilter.current).singleOrNull()
    var destination by remember { mutableStateOf(ReportDestination.Issue) }
    var title by remember { mutableStateOf("") }
    var description by remember { mutableStateOf("") }
    var labels by remember { mutableStateOf(emptyList<String>()) }
    var details by remember { mutableStateOf(false) }
    var pickedGroup by remember { mutableStateOf(savedGroup) }
    var pickedProject by remember { mutableStateOf(savedProject) }
    var pickedType by remember { mutableStateOf<IssueType?>(null) }
    var target by remember { mutableStateOf<ReportTarget?>(null) }
    var message by remember { mutableStateOf("") }
    var titleError by remember { mutableStateOf<String?>(null) }
    var typeError by remember { mutableStateOf<String?>(null) }
    var groupError by remember { mutableStateOf<String?>(null) }
    var targetError by remember { mutableStateOf<String?>(null) }
    val groups = state.groups.values.sortedBy { it.name.lowercase() }
    val groupId = listOfNotNull(pickedGroup, filtered).firstOrNull { it in state.groups } ?: groups.firstOrNull()?.id
    val projects = state.projects.values.sortedWith(compareBy({ it.groupId?.let(state.groups::get)?.name?.lowercase() }, { it.name.lowercase() }))
    val projectId = pickedProject?.takeIf { picked -> state.projects[picked]?.let { it.groupId == null || it.groupId == groupId } == true }
    val types = groupId?.let { state.issueTypes[it] }.orEmpty().sortedBy { it.position }
    val keptType = pickedType?.let { picked -> types.firstOrNull { it.id == picked.id } ?: types.firstOrNull { it.name.equals(picked.name, ignoreCase = true) } }
    val typeId = (keptType ?: types.firstOrNull())?.id
    val knownLabels = state.groupIssues.values.filter { it.groupId == groupId }.flatMap { it.labels }.distinct().sortedBy { it.lowercase() }

    LaunchedEffect(Unit) {
        store.load { store.refreshGroups() }
        store.load { store.refreshProjects() }
        store.load { store.refreshIssueTypes() }
        store.load { store.refreshAssistants() }
    }

    fun keepPlace(group: String?, project: String?) {
        group?.let { platform?.savePreference(ReportGroupPreference, it) }
        platform?.savePreference(ReportProjectPreference, project.orEmpty())
    }

    fun submit() {
        if (destination == ReportDestination.Issue) {
            titleError = if (title.isBlank()) "Enter a title for the issue." else null
            groupError = if (groupId == null) "Create a group in Settings, under Groups, before filing an issue." else null
            typeError = if (groupId != null && typeId == null) "Choose a type for the issue." else null
            val group = groupId

            if (titleError == null && group != null && typeId != null) {
                keepPlace(group, projectId)
                onSend { shot -> ScreenReport.AsIssue(group, title, description, labels, projectId, typeId, shot) }
            }

            return
        }

        val chosen = target
        targetError = if (chosen == null) "Choose a chat or assistant to send the screenshot to." else null

        if (chosen != null) {
            if (chosen is ReportTarget.ToNewChat) {
                keepPlace(state.projects[chosen.projectId]?.groupId, chosen.projectId)
            }

            onSend { shot -> ScreenReport.ToTarget(chosen, message, shot) }
        }
    }

    Column(
        Modifier
            .fillMaxWidth()
            .shadow(Tokens.Space.S6, FloatShape, ambientColor = colors.shadowFloat, spotColor = colors.shadowFloat)
            .background(colors.bgPanel, FloatShape)
            .semantics { paneTitle = "Report" },
    ) {
        Column(Modifier.weight(1f, fill = false).verticalScrollWithBar().padding(14.dp), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
            FormField("Send to") {
                Segmented(ReportDestination.entries.map { it.label }, destination.label, { picked -> destination = ReportDestination.entries.first { it.label == picked } }, groupLabel = "Send to")
            }

            if (destination == ReportDestination.Issue) {
                TextInput(title, { title = it; titleError = null }, label = "Title", modifier = Modifier.fillMaxWidth(), error = titleError, errorAbove = true, large = true)

                Row(horizontalArrangement = Arrangement.spacedBy(FormGap)) {
                    FormField("Type", typeError, Modifier.weight(1f)) {
                        OptionMenu("Type", types.map { Choice(it.id, it.name) }, typeId, { picked -> pickedType = types.firstOrNull { it.id == picked }; typeError = null }, fill = true, variant = ButtonVariant.Outline, buttonText = types.firstOrNull { it.id == typeId }?.name ?: "Choose")
                    }

                    FormField("Project", modifier = Modifier.weight(1f)) {
                        val choices = listOf(Choice("", "None")) + projects.map { Choice(it.id, it.name, group = it.groupId?.let(state.groups::get)?.name) }

                        OptionMenu("Project", choices, projectId.orEmpty(), { picked ->
                            pickedProject = picked.ifEmpty { null }
                            state.projects[picked]?.groupId?.let { pickedGroup = it; groupError = null }
                        }, fill = true, variant = ButtonVariant.Outline, buttonText = projectId?.let { state.projects[it]?.name } ?: "None")
                    }
                }

                MyButton({ details = !details }, text = "Description and labels", icon = if (details) MyIcon.ChevronDown else MyIcon.ChevronRight, muted = true, flush = true, stateDescription = if (details) "Expanded" else "Collapsed")

                if (details) {
                    TextArea(description, { description = it }, label = "Description", minLines = 3)

                    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                        Label("Labels", style = Tokens.Type.MetaStrong, color = colors.textMuted)
                        var picking by remember { mutableStateOf(false) }

                        Box {
                            if (labels.isEmpty()) {
                                MyButton({ picking = true }, text = "Add labels", icon = MyIcon.Tag, size = ButtonSize.Sm, muted = true)
                            } else {
                                FlowRow(Modifier.pressable({ picking = true }, description = "Labels: ${labels.joinToString()}. Change", shape = ControlShape), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                                    labels.forEach { IssueLabel(it) }
                                }
                            }

                            if (picking) {
                                MenuPopup(onDismiss = { picking = false }) {
                                    LabelPicker(knownLabels, labels) { picked -> labels = picked; picking = false }
                                }
                            }
                        }
                    }
                }
            } else {
                FormField("Chat", targetError) {
                    TargetPicker(state, target, savedProject) { target = it; targetError = null }
                }

                TextArea(message, { message = it }, label = "Message", minLines = 3)
            }
        }

        Row(
            Modifier.fillMaxWidth().background(colors.bgChrome).padding(horizontal = 14.dp, vertical = FormGap),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.weight(1f)) {
                when {
                    destination == ReportDestination.Chat -> Label("Sent with the screenshot", style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                    groups.size > 1 -> OptionMenu("Group", groups.map { Choice(it.id, it.name) }, groupId, { pickedGroup = it; pickedProject = null; groupError = null }, size = ButtonSize.Sm)
                    else -> Label(groupId?.let { state.groups[it]?.name }.orEmpty(), style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                }
            }

            MyButton(onCancel, text = "Cancel")
            MyButton(::submit, text = if (destination == ReportDestination.Issue) "Create issue" else "Send", variant = ButtonVariant.Primary, size = ButtonSize.Lg)
        }

        groupError?.let { problem ->
            Label(problem, Modifier.padding(horizontal = 14.dp, vertical = Tokens.Space.S2).semantics { liveRegion = LiveRegionMode.Assertive }, Tokens.Type.MetaStrong, colors.statusFailed)
        }
    }
}

@Composable
private fun FormField(title: String, error: String? = null, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    Column(modifier, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        Label(title, style = Tokens.Type.MetaStrong, color = MyTheme.colors.textMuted)
        error?.let { Label(it, Modifier.semantics { liveRegion = LiveRegionMode.Assertive }, Tokens.Type.MetaStrong, MyTheme.colors.statusFailed) }
        content()
    }
}

@Composable
private fun TargetPicker(state: AppState, chosen: ReportTarget?, lastProjectId: String?, onPick: (ReportTarget) -> Unit) {
    val colors = MyTheme.colors
    var open by remember { mutableStateOf(false) }
    var query by remember(open) { mutableStateOf("") }
    val searchFocus = remember { FocusRequester() }
    val targets = reportTargets(state.assistants.values, state.conversations.values, state.projects.values, query, lastProjectId)
    val working = { target: ReportTarget -> target is ReportTarget.ToAssistant && state.assistants[target.assistantId]?.state == "working" }

    Box(Modifier.fillMaxWidth()) {
        Row(
            Modifier
                .fillMaxWidth()
                .heightIn(min = touchMin(Tokens.Size.ControlLg))
                .pressable({ open = true }, description = "Chat: ${chosen?.name ?: "none chosen"}. Change", shape = ControlShape, base = colors.bgContent, selected = open)
                .controlEdge(Tokens.Size.Hairline, colors.borderControl, ControlShape)
                .padding(start = Tokens.Space.S2_5, end = Tokens.Space.S2),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (chosen != null && working(chosen)) {
                Icon(MyIcon.Working, colors.statusWorking, Tokens.Size.IconSm)
            }

            Label(chosen?.name ?: "Choose a chat or assistant", Modifier.weight(1f), color = if (chosen == null) colors.textMuted else colors.text, maxLines = 1)
            chosen?.let { Label(targetKind(it), style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1) }
            Icon(MyIcon.ChevronDown, colors.textMuted, Tokens.Size.IconSm)
        }

        if (open) {
            MenuPopup(onDismiss = { open = false }, width = ReportFormWidth, sheetOnTouch = false) {
                LaunchedEffect(Unit) {
                    runCatching { searchFocus.requestFocus() }
                }

                TextInput(query, { query = it }, label = "Search chats and assistants", placeholder = "Search chats and assistants", showLabel = false, leadingIcon = MyIcon.Search, modifier = Modifier.padding(Tokens.Space.S1), focusRequester = searchFocus)

                val pick = { target: ReportTarget -> onPick(target); open = false }

                TargetSection("Assistants", targets.assistants, chosen, pick)
                TargetSection("Recent chats", targets.chats, chosen, pick)
                TargetSection("New", targets.newChats, chosen, pick)

                if (targets.all.isEmpty()) {
                    Label("No chats or assistants match \"$query\".", Modifier.padding(Tokens.Space.S2), color = colors.textMuted)
                }
            }
        }
    }
}

@Composable
private fun TargetSection(title: String, targets: List<ReportTarget>, chosen: ReportTarget?, onPick: (ReportTarget) -> Unit) {
    if (targets.isEmpty()) {
        return
    }

    MenuLabel(title)

    for (target in targets) {
        MenuItem(if (target is ReportTarget.ToChat && target.project != null) "${target.project} ${target.name}" else target.name, { onPick(target) }, checked = target == chosen, hint = targetKind(target))
    }
}

private fun targetKind(target: ReportTarget): String = when (target) {
    is ReportTarget.ToAssistant -> "Assistant"
    is ReportTarget.ToChat -> relativeTime(target.updatedAt)
    is ReportTarget.ToNewChat -> "Project"
}

@Composable
fun ReportToast(progress: ReportProgress, onOpen: () -> Unit, onRetry: () -> Unit, onDismiss: () -> Unit) {
    val colors = MyTheme.colors
    val pending = shownAfterDelay(progress is ReportProgress.Sending)

    when (progress) {
        is ReportProgress.Failed -> ErrorToast(progress.message, onDismiss, Modifier.widthIn(max = ToastWidth), onRetry = onRetry)
        is ReportProgress.Sending -> if (pending) {
            Toast(MyIcon.Working, colors.textMuted, null, Modifier.widthIn(max = ToastWidth).semantics { liveRegion = LiveRegionMode.Polite }) {
                Label("Sending the screenshot", color = colors.textMuted, maxLines = 1)
            }
        }

        is ReportProgress.Delivered -> {
            val delivered = progress.delivered

            Row(
                Modifier
                    .widthIn(max = ToastWidth)
                    .shadow(Tokens.Space.S6, FloatShape, ambientColor = colors.shadowFloat, spotColor = colors.shadowFloat)
                    .background(colors.bgPanel, FloatShape)
                    .padding(horizontal = Tokens.Space.S3, vertical = FormGap)
                    .semantics(mergeDescendants = false) { liveRegion = LiveRegionMode.Polite },
                horizontalArrangement = Arrangement.spacedBy(FormGap),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(MyIcon.Check, colors.statusDone)
                Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                    Label(delivered.lead, maxLines = 1)
                    Label(delivered.name, Modifier.weight(1f, fill = false), Tokens.Type.UiStrong, maxLines = 1)
                }
                MyButton(onOpen, text = "Open", description = "Open ${delivered.name}")
                MyButton(onDismiss, icon = MyIcon.Close, description = "Dismiss", muted = true)
            }
        }
    }
}

private fun DrawScope.drawMarks(marks: List<Mark>, mosaic: (Area) -> List<MosaicTile>, measurer: TextMeasurer, stroke: Float) {
    for (mark in marks) {
        when (mark) {
            is Mark.Arrow -> drawArrow(mark, stroke)
            is Mark.Box -> drawRect(Color(mark.colour.argb), Offset(mark.area.left, mark.area.top), Size(mark.area.width, mark.area.height), style = Stroke(stroke, join = StrokeJoin.Round))
            is Mark.Pen -> {
                val path = Path()
                path.moveTo(mark.spots.first().x, mark.spots.first().y)
                mark.spots.drop(1).forEach { path.lineTo(it.x, it.y) }

                drawPath(path, Color(mark.colour.argb), style = Stroke(stroke, cap = StrokeCap.Round, join = StrokeJoin.Round))
            }

            is Mark.Text -> drawText(measurer, mark.text, Offset(mark.at.x, mark.at.y), MarkTextStyle.copy(color = Color(mark.colour.argb)))
            is Mark.Hide -> mosaic(mark.area).forEach { drawRect(it.colour, it.at, it.size) }
        }
    }
}

private fun DrawScope.drawArrow(arrow: Mark.Arrow, stroke: Float) {
    val colour = Color(arrow.colour.argb)
    val length = hypot(arrow.to.x - arrow.from.x, arrow.to.y - arrow.from.y)
    val unitX = (arrow.to.x - arrow.from.x) / length
    val unitY = (arrow.to.y - arrow.from.y) / length
    val head = stroke * ArrowHeadStrokes
    val tip = Offset(arrow.to.x + unitX * head * ArrowTipReach, arrow.to.y + unitY * head * ArrowTipReach)
    val base = Offset(tip.x - unitX * head, tip.y - unitY * head)
    val wing = Offset(-unitY * head / 2, unitX * head / 2)
    val point = Path()

    drawLine(colour, Offset(arrow.from.x, arrow.from.y), base, stroke, StrokeCap.Round)
    point.moveTo(tip.x, tip.y)
    point.lineTo(base.x + wing.x, base.y + wing.y)
    point.lineTo(base.x - wing.x, base.y - wing.y)
    point.close()
    drawPath(point, colour)
}

private class Backdrop(val clear: ImageBitmap, val shaded: ImageBitmap)

private class MosaicTile(val colour: Color, val at: Offset, val size: Size)

private fun mosaicCells(image: ImageBitmap, area: Area, scale: Float, cell: Float): List<MosaicTile> {
    val left = (area.left * scale).toInt().coerceIn(0, image.width - 1)
    val top = (area.top * scale).toInt().coerceIn(0, image.height - 1)
    val width = ((area.right * scale).toInt() - left).coerceIn(1, image.width - left)
    val height = ((area.bottom * scale).toInt() - top).coerceIn(1, image.height - top)
    val pixels = IntArray(width * height)

    image.readPixels(pixels, left, top, width, height)

    val cells = mutableListOf<MosaicTile>()
    var y = area.top

    while (y < area.bottom) {
        val cellHeight = min(cell, area.bottom - y)
        var x = area.left

        while (x < area.right) {
            val cellWidth = min(cell, area.right - x)
            val sampleX = (((x + cellWidth / 2) * scale).toInt() - left).coerceIn(0, width - 1)
            val sampleY = (((y + cellHeight / 2) * scale).toInt() - top).coerceIn(0, height - 1)

            cells += MosaicTile(Color(pixels[sampleY * width + sampleX]), Offset(x, y), Size(cellWidth, cellHeight))
            x += cell
        }

        y += cell
    }

    return cells
}

private fun annotatedShot(capture: ScreenCapture, area: Area, marks: List<Mark>, scale: Float, density: Density, measurer: TextMeasurer, stroke: Float, cell: Float): ImageBitmap {
    val left = (area.left * scale).roundToInt().coerceIn(0, capture.image.width - 1)
    val top = (area.top * scale).roundToInt().coerceIn(0, capture.image.height - 1)
    val width = (area.width * scale).roundToInt().coerceIn(1, capture.image.width - left)
    val height = (area.height * scale).roundToInt().coerceIn(1, capture.image.height - top)
    val shot = ImageBitmap(width, height)

    CanvasDrawScope().draw(density, LayoutDirection.Ltr, BitmapCanvas(shot), Size(width.toFloat(), height.toFloat())) {
        drawImage(capture.image, IntOffset(left, top), IntSize(width, height), dstSize = IntSize(width, height))
        withTransform({ scale(scale, scale, Offset.Zero); translate(-area.left, -area.top) }) {
            drawMarks(marks, { hidden -> mosaicCells(capture.image, hidden, scale, cell) }, measurer, stroke)
        }
    }

    return shot
}

@Composable
fun ScreenReports(store: Store, state: AppState, platform: Platform, onOpen: (Route) -> Unit) {
    if (!platform.reportsScreen) {
        return
    }

    val scope = rememberCoroutineScope()
    var progress by remember { mutableStateOf<ReportProgress?>(null) }

    fun deliver(report: ScreenReport) {
        progress = ReportProgress.Sending(report)
        scope.launch {
            progress = try {
                ReportProgress.Delivered(report, store.deliverScreenReport(report))
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                ReportProgress.Failed(report, (failure as? ApiException)?.message ?: ControlPlaneUnreachable)
            }
        }
    }

    platform.ScreenReportWindows(
        toastShown = progress != null,
        overlay = { capture, close ->
            ScreenReportOverlay(store, state, capture, onCancel = close, onSend = { report -> close(); deliver(report) })
        },
        toast = {
            progress?.let { shown ->
                ReportToast(
                    shown,
                    onOpen = {
                        val delivered = (shown as? ReportProgress.Delivered)?.delivered
                        val route = delivered?.issueId?.let { Route.Issue(it) } ?: delivered?.conversationId?.let { Route.Chat(it) }

                        progress = null
                        route?.let(onOpen)
                        platform.bringToFront()
                    },
                    onRetry = { deliver(shown.report) },
                    onDismiss = { progress = null },
                )
            }
        },
    )
}
