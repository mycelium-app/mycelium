package mycelium.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Matrix
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.max
import kotlin.math.min

private const val DrawnWidth = 1000f
private const val DrawnHeight = 600f
private const val DrawnTop = 120f
private const val SmallestMark = 0.6f
private const val EdgeFaintness = 0.5f
private val SkeletonNodes = listOf(
    Triple(520f, 390f, 22f), Triple(340f, 330f, 18f), Triple(230f, 430f, 14f), Triple(380f, 470f, 14f), Triple(270f, 280f, 14f), Triple(180f, 330f, 11f),
    Triple(300f, 540f, 9f), Triple(420f, 230f, 9f), Triple(740f, 330f, 18f), Triple(820f, 420f, 12f), Triple(700f, 450f, 10f), Triple(830f, 250f, 10f),
    Triple(600f, 610f, 14f), Triple(700f, 600f, 9f), Triple(180f, 454f, 5.3f), Triple(189f, 489f, 5.1f), Triple(233f, 325f, 6.3f), Triple(412f, 400f, 5.2f),
    Triple(200f, 464f, 4.9f), Triple(288f, 233f, 4.5f), Triple(314f, 345f, 5.9f), Triple(448f, 415f, 5.2f), Triple(262f, 390f, 6.2f), Triple(384f, 310f, 4.1f),
    Triple(321f, 471f, 6.5f), Triple(269f, 359f, 4.8f), Triple(276f, 355f, 5.3f), Triple(221f, 341f, 5.7f), Triple(664f, 403f, 6.2f), Triple(695f, 283f, 6.9f),
    Triple(673f, 366f, 4.5f), Triple(720f, 412f, 5.3f), Triple(691f, 392f, 6.6f), Triple(814f, 348f, 6f), Triple(614f, 656f, 4f), Triple(615f, 656f, 4f),
    Triple(702f, 629f, 4f),
)
private const val SkeletonEdges = "M189 489 Q201 453 230 430 M233 325 Q244 297 270 280 M412 400 Q406 440 380 470 M200 464 Q210 442 230 430 M288 233 Q286 259 270 280 M314 345 Q282 319 270 280 " +
    "M448 415 Q422 453 380 470 M262 390 Q252 414 230 430 M384 310 Q364 326 340 330 M321 471 Q350 461 380 470 M269 359 Q300 333 340 330 M276 355 Q261 318 270 280 " +
    "M221 341 Q239 384 230 430 M664 403 Q691 355 740 330 M695 283 Q724 300 740 330 M673 366 Q701 338 740 330 M720 412 Q717 368 740 330 M691 392 Q706 354 740 330 " +
    "M814 348 Q774 350 740 330 M614 656 Q600 635 600 610 M615 656 Q600 635 600 610 M702 629 Q648 635 600 610 M340 330 Q300 396 230 430 M340 330 Q381 394 380 470 " +
    "M340 330 Q297 315 270 280 M340 330 Q260 354 180 330 M230 430 Q190 387 180 330 M380 470 Q350 517 300 540 M270 280 Q337 232 420 230 M230 430 Q311 427 380 470 " +
    "M270 280 Q232 318 180 330 M740 330 Q793 363 820 420 M740 330 Q738 396 700 450 M740 330 Q773 276 830 250 M820 420 Q764 453 700 450 M600 610 Q648 590 700 600 " +
    "M520 390 Q421 387 340 330 M520 390 Q621 327 740 330 M520 390 Q593 488 600 610 M520 390 Q381 453 230 430 M520 390 Q674 360 820 420 M340 330 Q445 282 560 300 " +
    "M560 300 Q654 288 740 330 M380 470 Q444 358 560 300 M560 300 Q708 321 820 420"

@Composable
fun SwarmGraphSkeleton(modifier: Modifier) {
    val colour = MyTheme.colors.bgSelected
    val pulse = skeletonPulse()
    val edges = remember { PathParser().parsePathString(SkeletonEdges).toPath() }

    Canvas(modifier.loading("Loading the swarm")) {
        val across = size.width / DrawnWidth
        val down = size.height / DrawnHeight
        val mark = max(min(across, down), SmallestMark * density)
        val placed = Path().apply {
            addPath(edges)
            transform(
                Matrix().apply {
                    scale(across, down)
                    translate(0f, -DrawnTop)
                },
            )
        }

        drawPath(placed, colour, alpha = pulse.value * EdgeFaintness, style = Stroke(1.5.dp.toPx()))

        for ((x, y, radius) in SkeletonNodes) {
            drawCircle(colour, radius * mark, Offset(x * across, (y - DrawnTop) * down), alpha = pulse.value)
        }
    }
}

private const val SkeletonGroups = 3

@Composable
private fun metaLine(): Dp = with(LocalDensity.current) { Tokens.Type.Meta.lineHeight.toDp() }

@Composable
private fun Modifier.pulsing(): Modifier {
    val pulse = skeletonPulse()

    return graphicsLayer { alpha = pulse.value }
}

@Composable
fun SwarmLegendSkeleton() {
    Row(Modifier.pulsing(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3), verticalAlignment = Alignment.CenterVertically) {
        repeat(SkeletonGroups) {
            Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
                Dot(MyTheme.colors.bgSelected)
                SkeletonBlock(Modifier.width(56.dp).height(Tokens.Space.S3))
            }
        }
    }
}

@Composable
fun OverseerReplySkeleton() {
    Row(Modifier.fillMaxWidth().height(metaLine()).pulsing(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
        Dot(MyTheme.colors.bgSelected)
        SkeletonBlock(Modifier.fillMaxWidth(0.6f).height(Tokens.Space.S3))
    }
}

@Composable
fun OverseerDockSkeleton() {
    Column(Modifier.fillMaxWidth().background(MyTheme.colors.bgContent)) {
        Hairline()
        DockReply { OverseerReplySkeleton() }
        OverseerComposerSkeleton()
    }
}

@Composable
fun ColumnScope.DockReply(content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxWidth().widthIn(max = Tokens.Size.Measure).align(Alignment.CenterHorizontally).padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S3), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2), content = content)
}

@Composable
fun ColumnScope.OverseerComposerSkeleton() {
    val touch = LocalTouch.current
    val control = touchMin(Tokens.Size.ControlMd)
    val place = if (touch) {
        Modifier.padding(start = Tokens.Space.S2, end = Tokens.Space.S2, bottom = Tokens.Space.S2).padding(horizontal = Tokens.Space.S1_5, vertical = Tokens.Space.S1)
    } else {
        Modifier.widthIn(max = readingMeasure()).padding(start = Tokens.Space.S2, top = Tokens.Space.S2, end = Tokens.Space.S2, bottom = Tokens.Space.S2)
    }

    Column(Modifier.align(Alignment.CenterHorizontally).then(place).fillMaxWidth().pulsing(), verticalArrangement = Arrangement.spacedBy(if (touch) 0.dp else Tokens.Space.S1)) {
        Box(Modifier.fillMaxWidth().height(maxOf(Tokens.Size.ComposerInput, if (touch) control else 0.dp)).padding(horizontal = Tokens.Space.S2), contentAlignment = Alignment.CenterStart) {
            SkeletonBlock(Modifier.fillMaxWidth(0.4f).height(Tokens.Space.S4))
        }

        Row(Modifier.fillMaxWidth().height(control), verticalAlignment = Alignment.CenterVertically) {
            SkeletonBlock(Modifier.size(Tokens.Size.ControlSm))
            Spacer(Modifier.weight(1f))
            SkeletonBlock(Modifier.size(Tokens.Size.ControlSm))
        }
    }
}
