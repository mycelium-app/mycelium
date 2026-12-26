package mycelium.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerIcon
import androidx.compose.ui.input.pointer.pointerHoverIcon
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import kotlin.math.max
import kotlin.math.roundToInt
import kotlin.time.Instant
import kotlinx.coroutines.delay
import mycelium.api.Swarm
import mycelium.state.HalfHour
import mycelium.state.SwarmSpan
import mycelium.state.SwarmTimeline
import mycelium.state.SwarmTrack
import mycelium.state.swarmTrack
import mycelium.state.swarmTrackLabels
import mycelium.state.utcClock
import mycelium.state.utcDate

class SwarmReplay(val swarm: Swarm, val tokensAMinute: Map<String, Long>, val jumps: Int, private val at: State<Long>) {
    val now: Instant get() = Instant.fromEpochMilliseconds(at.value)
}

@Composable
fun rememberSwarmReplay(timeline: SwarmTimeline, at: State<Long>, jumps: Int): SwarmReplay {
    val changes by remember(timeline, at) { derivedStateOf { timeline.changesBy(at.value) } }

    return remember(timeline, at, changes, jumps) { SwarmReplay(timeline.swarmAt(at.value), timeline.tokensAMinuteAt(at.value), jumps, at) }
}

private val SkeletonBars = listOf(14, 29, 32, 21, 8, 26, 35, 28, 11, 2, 2, 9, 11, 8, 5, 12, 26, 35, 32, 16, 2, 2, 4, 14, 15, 12, 15, 25, 30, 21, 2, 2, 2, 12, 22, 22, 16, 18, 22, 23)
private val Speeds = listOf(1, 10, 60, 600)
private const val NanosPerMilli = 1_000_000L

@Composable
fun SwarmHistoryPanel(timeline: SwarmTimeline?, at: State<Long>, current: () -> Long, colours: Map<String?, Color>, labels: Boolean, onLabels: (Boolean) -> Unit, onPlayed: (Long) -> Unit, onJump: (Long) -> Unit, onLive: () -> Unit, phone: Boolean) {
    val reducedMotion = LocalReducedMotion.current
    var playing by remember { mutableStateOf(false) }
    var speed by rememberSaveable { mutableStateOf(Speeds.first()) }
    val minute by remember(at) { derivedStateOf { at.value / MinuteMillis * MinuteMillis } }
    val moment = Instant.fromEpochMilliseconds(minute)
    val clock = "${utcClock(moment.toString())} UTC"
    val date = utcDate(moment)

    LaunchedEffect(playing, speed, timeline, reducedMotion) {
        if (!playing || timeline == null) {
            return@LaunchedEffect
        }

        if (current() >= timeline.until) {
            onJump(timeline.from)
        }

        if (reducedMotion) {
            while (current() < timeline.until) {
                val before = current()
                val next = timeline.momentAfter(before)

                delay(timeline.playingTime(before, next) / speed)

                if (current() == before) {
                    onPlayed(next)
                }
            }
        } else {
            var last = withFrameNanos { it }

            while (current() < timeline.until) {
                val frame = withFrameNanos { it }
                val millis = (frame - last) * speed / NanosPerMilli

                last += millis * NanosPerMilli / speed
                onPlayed(timeline.played(current(), millis))
            }
        }

        playing = false
    }

    val settings: @Composable () -> Unit = {
        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3), verticalAlignment = Alignment.CenterVertically) {
            Segmented(Speeds.map { "$it×" }, "$speed×", { speed = it.removeSuffix("×").toInt() }, "Speed")
            MyButton({ onLabels(!labels) }, text = "Labels", icon = MyIcon.TypeText, muted = !labels, selected = labels, stateDescription = if (labels) "On" else "Off")
        }
    }

    Column(Modifier.fillMaxWidth().background(MyTheme.colors.bgPanel).semantics { contentDescription = "Swarm history" }.padding(horizontal = if (phone) Tokens.Space.S3 else Tokens.Space.S6, vertical = Tokens.Space.S3), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3), verticalAlignment = Alignment.CenterVertically) {
            MyButton({ playing = !playing }, icon = if (playing) MyIcon.Pause else MyIcon.Play, description = if (playing) "Pause" else "Play", variant = ButtonVariant.Outline)
            Label(if (timeline == null) "Now" else "$date, $clock", maxLines = 1)
            Spacer(Modifier.weight(1f))

            if (!phone) {
                settings()
            }

            MyButton(onLive, text = "Back to live")
        }

        if (phone) {
            settings()
        }

        if (timeline == null) {
            ScrubberSkeleton()
        } else {
            Scrubber(timeline, at, current, "$date $clock", minute, colours, onJump)
        }
    }
}

private val BarsHeight = 72.dp
private val KnobRoom = 6.dp
private val PostsHeight = 8.dp
private const val PostsGap = 12f
private const val TallestBar = 0.85f
private const val AfterPlayhead = 0.35f
private const val QuietInset = 3f
private const val HatchStep = 6f
private val TrackHeight = KnobRoom + BarsHeight + PostsGap.dp + PostsHeight
private val SkeletonSpans = List(56) { bar -> SwarmSpan(bar * HalfHour, (bar + 1) * HalfHour, mapOf(null to SkeletonBars[bar % SkeletonBars.size])) }

@Composable
private fun ScrubberSkeleton() {
    val colour = MyTheme.colors.bgSelected
    val pulse = skeletonPulse()

    BoxWithConstraints(Modifier.fillMaxWidth().loading("Loading the history")) {
        val track = remember(maxWidth) { SwarmTrack(SkeletonSpans, maxWidth.value) }

        Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            Canvas(Modifier.fillMaxWidth().height(TrackHeight)) {
                bars(track, listOf(null)) { _, _, at, size -> drawRect(colour, at, size, alpha = pulse.value) }
            }

            Spacer(Modifier.height(with(LocalDensity.current) { Tokens.Type.Meta.lineHeight.toDp() }))
        }
    }
}

private fun DrawScope.bars(track: SwarmTrack, groups: Collection<String?>, draw: (SwarmSpan, String?, Offset, Size) -> Unit) {
    for ((index, span) in track.spans.withIndex()) {
        var top = (KnobRoom + BarsHeight).toPx()

        for (group in groups) {
            val height = BarsHeight.toPx() * TallestBar * (span.activity[group] ?: 0) / track.busiest

            if (height > 0f) {
                top -= height
                draw(span, group, Offset(track.lefts[index].dp.toPx(), top), Size(track.barWidth.dp.toPx(), (height - 1.dp.toPx()).coerceAtLeast(1f)))
            }
        }
    }
}

@Composable
private fun Scrubber(timeline: SwarmTimeline, at: State<Long>, current: () -> Long, spoken: String, minute: Long, colours: Map<String?, Color>, onJump: (Long) -> Unit) {
    val colors = MyTheme.colors
    val source = remember { MutableInteractionSource() }
    val focused = source.collectIsFocusedAsState()
    val focus = remember { FocusRequester() }

    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val width = maxWidth.value
        val track = remember(timeline, width) { swarmTrack(timeline, width) }
        val shownTrack by rememberUpdatedState(track)
        val jump by rememberUpdatedState<(Long) -> Unit> { onJump(it.coerceIn(timeline.from, timeline.until)) }

        Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            Canvas(
                Modifier
                    .fillMaxWidth()
                    .height(TrackHeight)
                    .focusRing(focused, ControlShape)
                    .pointerHoverIcon(PointerIcon.Hand)
                    .focusRequester(focus)
                    .onKeyEvent { event ->
                        val target = when (event.key) {
                            Key.DirectionLeft, Key.DirectionDown -> timeline.momentBefore(current())
                            Key.DirectionRight, Key.DirectionUp -> timeline.momentAfter(current())
                            Key.MoveHome -> timeline.from
                            Key.MoveEnd -> timeline.until
                            else -> return@onKeyEvent false
                        }

                        if (event.type == KeyEventType.KeyDown) {
                            jump(target)
                        }

                        true
                    }
                    .focusable(interactionSource = source)
                    .pointerInput(Unit) {
                        awaitEachGesture {
                            val down = awaitFirstDown()

                            focus.requestFocus()
                            jump(shownTrack.timeAt(down.position.x.toDp().value))
                            down.consume()
                            drag(down.id) { change ->
                                jump(shownTrack.timeAt(change.position.x.toDp().value))
                                change.consume()
                            }
                        }
                    }
                    .semantics {
                        contentDescription = "Time"
                        stateDescription = spoken
                        progressBarRangeInfo = ProgressBarRangeInfo(((minute - timeline.from).toFloat() / (timeline.until - timeline.from).coerceAtLeast(1)).coerceIn(0f, 1f), 0f..1f)
                        setProgress { fraction ->
                            jump(timeline.from + ((timeline.until - timeline.from) * fraction.toDouble()).toLong())
                            true
                        }
                    },
            ) {
                val floor = (KnobRoom + BarsHeight).toPx()

                for ((index, span) in track.spans.withIndex()) {
                    if (span.quiet) {
                        hatch((track.lefts[index] + QuietInset).dp.toPx(), floor, (track.widthOf(span) - QuietInset * 2).dp.toPx(), colors.border)
                    }
                }

                bars(track, colours.keys + null) { span, group, from, size ->
                    drawRect(if (group == null) Gold else colours.getValue(group), from, size, alpha = if (span.start > at.value) AfterPlayhead else 1f)
                }

                for (post in timeline.posts) {
                    drawRoundRect(Gold, Offset(track.positionOf(post).dp.toPx() - 1.dp.toPx(), floor + PostsGap.dp.toPx()), Size(2.dp.toPx(), PostsHeight.toPx()), CornerRadius(1.dp.toPx()))
                }

                val head = track.positionOf(at.value).dp.toPx()

                drawRect(colors.text, Offset(head - 1.dp.toPx(), KnobRoom.toPx()), Size(2.dp.toPx(), BarsHeight.toPx()))
                drawCircle(colors.text, KnobRoom.toPx(), Offset(head, KnobRoom.toPx()))
            }

            TrackLabels(timeline, track)
        }
    }
}

private fun DrawScope.hatch(left: Float, floor: Float, width: Float, colour: Color) {
    val height = BarsHeight.toPx()
    val step = HatchStep.dp.toPx()

    clipRect(left, floor - height, left + width, floor) {
        var x = left - height

        while (x < left + width) {
            drawLine(colour, Offset(x, floor), Offset(x + height, floor - height), step / 2)
            x += step * 1.4f
        }
    }
}

@Composable
private fun TrackLabels(timeline: SwarmTimeline, track: SwarmTrack) {
    val labels = remember(timeline, track) { swarmTrackLabels(timeline, track) }

    Layout({
        for (label in labels) {
            Label(label.text, style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
        }
    }, Modifier.fillMaxWidth()) { measurables, constraints ->
        val placeables = measurables.map { it.measure(Constraints()) }
        val gap = Tokens.Space.S2.roundToPx()
        val taken = ArrayList<IntRange>()

        layout(constraints.maxWidth, placeables.maxOf { it.height }) {
            for ((index, placeable) in placeables.withIndex()) {
                val middle = track.positionOf(labels[index].at).dp.toPx()
                val clearOfTheStart = placeables.first().width + gap
                val left = when {
                    index == 0 -> 0
                    index == 1 -> constraints.maxWidth - placeable.width
                    labels[index].quiet && clearOfTheStart <= middle + placeable.width / 2 -> max((middle - placeable.width / 2f).roundToInt(), clearOfTheStart)
                    else -> (middle - placeable.width / 2f).roundToInt().coerceIn(0, (constraints.maxWidth - placeable.width).coerceAtLeast(0))
                }

                if (taken.none { left < it.last + gap && left + placeable.width + gap > it.first }) {
                    taken += left..left + placeable.width
                    placeable.place(left, 0)
                }
            }
        }
    }
}

private val PanelHeight = 164.dp

@Composable
fun SwarmHistoryNotice(content: @Composable () -> Unit) {
    Box(Modifier.fillMaxWidth().background(MyTheme.colors.bgPanel).heightIn(min = PanelHeight), contentAlignment = Alignment.Center) { content() }
}
