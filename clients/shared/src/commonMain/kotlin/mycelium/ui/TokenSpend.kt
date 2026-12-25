package mycelium.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.time.Clock
import kotlinx.coroutines.delay
import mycelium.state.Store
import mycelium.state.formatCount
import mycelium.state.formatTokens

private val SparklineHeight = 48.dp
private val TodayWidth = 320.dp
private val GaugeWidth = 120.dp
private val GaugeStroke = 8.dp
private const val PollMillis = 15_000L

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun TokenSpend(store: Store, modifier: Modifier = Modifier) {
    val colors = MyTheme.colors
    var rate by remember { mutableStateOf<TokenRate?>(null) }

    LaunchedEffect(store) {
        var earlier: TokenSample? = null

        while (true) {
            attempt {
                val activity = store.api.activity("today")
                val sample = tokenSample(activity, Clock.System.now())

                rate = tokenRate(earlier, sample, activity, rate?.peak ?: 0)
                earlier = sample
            }

            delay(PollMillis)
        }
    }

    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
        Label("Token spend", Modifier.semantics { heading() }, Tokens.Type.UiStrong)

        FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S8), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                Gauge(rate?.perSecond ?: 0, rate?.peak ?: 0)
                Label("Peak today ${formatCount(rate?.peak ?: 0)}", style = Tokens.Type.Meta, color = colors.textMuted)
            }

            Column(Modifier.widthIn(max = TodayWidth), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.Bottom) {
                    Label(formatTokens(rate?.today ?: 0), style = Tokens.Type.Display)
                    Label("today", style = Tokens.Type.Meta, color = colors.textMuted)
                }

                rate?.hourly?.takeIf { it.isNotEmpty() }?.let { BarChart(it, "Tokens per hour today", Modifier.height(SparklineHeight)) }

                Row(Modifier.fillMaxWidth()) {
                    Label("Last hour", Modifier.weight(1f), Tokens.Type.Meta)
                    Label("${formatTokens(rate?.lastHour ?: 0)} tokens", style = Tokens.Type.Meta, color = colors.textMuted)
                }
            }
        }
    }
}

@Composable
private fun Gauge(perSecond: Long, peak: Long, width: Dp = GaugeWidth) {
    val colors = MyTheme.colors
    val fraction = if (peak <= 0) 0f else (perSecond.toFloat() / peak).coerceIn(0f, 1f)

    Box(Modifier.width(width).heightIn(min = width / 2 + Tokens.Space.S4), contentAlignment = Alignment.BottomCenter) {
        Canvas(Modifier.width(width).height(width / 2 + GaugeStroke).align(Alignment.TopCenter).clearAndSetSemantics { }) {
            val stroke = GaugeStroke.toPx()
            val diameter = size.width - stroke
            val corner = Offset(stroke / 2f, stroke / 2f)
            val arc = Size(diameter, diameter)

            drawArc(colors.border, 180f, 180f, false, corner, arc, style = Stroke(stroke, cap = StrokeCap.Round))
            drawArc(colors.accent, 180f, 180f * fraction, false, corner, arc, style = Stroke(stroke, cap = StrokeCap.Round))
        }

        Column(Modifier.semantics(mergeDescendants = true) { contentDescription = "${formatCount(perSecond)} tokens per second now" }, horizontalAlignment = Alignment.CenterHorizontally) {
            Label(formatCount(perSecond), style = Tokens.Type.Display, maxLines = 1)
            Label("tok/s now", style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
        }
    }
}
