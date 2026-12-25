package mycelium.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRowScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.Spacer
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import mycelium.state.ColumnAlign

data class TableColumn(val title: String, val weight: Float = 1f, val numeric: Boolean = false, val rigid: Boolean = false)

private val ChartHeight = 96.dp
private val MeterHeight = 6.dp
private const val FailedPercent = 90

private val KpiWidth = 220.dp

@OptIn(ExperimentalLayoutApi::class)
fun FlowRowScope.kpiSlot(): Modifier = Modifier.weight(1f).widthIn(min = KpiWidth).fillMaxRowHeight()

@Composable
fun Kpi(title: String, value: String, modifier: Modifier = Modifier, caption: String? = null, meterPercent: Int? = null) {
    val colors = MyTheme.colors

    Column(
        modifier.background(colors.bgPanel, BlockShape).padding(Tokens.Space.S3),
        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
    ) {
        Label(title, style = Tokens.Type.Meta, color = colors.textMuted)
        Label(value, style = Tokens.Type.Display)

        if (meterPercent != null) {
            Meter(meterPercent, "$title ${meterPercent}%")
        }

        if (caption != null) {
            Label(caption, style = Tokens.Type.Meta, color = colors.textMuted)
        }
    }
}

private val MarkerWidth = 2.dp

@Composable
internal fun meterColour(percent: Int, attention: Boolean, failedFrom: Int = FailedPercent): Color {
    val colors = MyTheme.colors

    return when {
        percent >= failedFrom -> colors.statusFailed
        attention -> colors.statusAttention
        else -> colors.accent
    }
}

@Composable
fun Meter(percent: Int, description: String, modifier: Modifier = Modifier, attention: Boolean = false, markerPercent: Int? = null, height: Dp = MeterHeight, failedFrom: Int = FailedPercent) {
    val colors = MyTheme.colors
    val fill = meterColour(percent, attention, failedFrom)

    Canvas(
        modifier
            .fillMaxWidth()
            .height(height)
            .semantics {
                contentDescription = description
                progressBarRangeInfo = ProgressBarRangeInfo(percent.toFloat(), 0f..100f)
            },
    ) {
        val radius = CornerRadius(size.height / 2f)

        drawRoundRect(colors.border, cornerRadius = radius)
        drawRoundRect(fill, Offset.Zero, Size(size.width * percent.coerceIn(0, 100) / 100f, size.height), radius)

        if (markerPercent != null) {
            val x = size.width * markerPercent.coerceIn(0, 100) / 100f

            drawLine(colors.text, Offset(x, 0f), Offset(x, size.height), strokeWidth = MarkerWidth.toPx())
        }
    }
}

@Composable
fun BarChart(values: List<Long>, description: String, modifier: Modifier = Modifier, ceiling: Long? = null) {
    val colors = MyTheme.colors

    Canvas(modifier.fillMaxWidth().height(ChartHeight).clearAndSetSemantics { contentDescription = description }) {
        drawLine(colors.border, Offset(0f, size.height), Offset(size.width, size.height), strokeWidth = 1f)

        val peak = ceiling ?: values.maxOrNull()?.coerceAtLeast(1L) ?: return@Canvas
        val slot = size.width / values.size
        val gap = if (slot > 6f) 2f else 0f

        values.forEachIndexed { index, value ->
            val height = size.height * value / peak

            drawRoundRect(colors.statusWorking, Offset(index * slot + gap / 2f, size.height - height), Size((slot - gap).coerceAtLeast(1f), height), CornerRadius(1f))
        }
    }
}

@Composable
fun DataTable(
    title: String,
    columns: List<TableColumn>,
    rows: List<List<String>>,
    empty: String,
    modifier: Modifier = Modifier,
    onRow: ((Int) -> Unit)? = null,
    rowDescription: (Int) -> String = { rows[it].joinToString(", ") },
    trailing: (@Composable (Int) -> Unit)? = null,
    cells: Map<Int, @Composable (Int) -> Unit> = emptyMap(),
    monospaceColumns: Set<Int> = emptySet(),
    status: String? = null,
    header: (@Composable () -> Unit)? = null,
    footer: String? = null,
    action: (@Composable () -> Unit)? = null,
) {
    val colors = MyTheme.colors

    Column(modifier.background(colors.bgPanel, BlockShape)) {
        Row(Modifier.padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            Label(title, Modifier.semantics { heading() }, Tokens.Type.UiStrong)

            status?.let { Label(it, style = Tokens.Type.Meta, color = colors.textMuted) }

            if (action != null) {
                Spacer(Modifier.weight(1f))
                action()
            }
        }

        Hairline()

        if (header != null) {
            header()
            Hairline()
        }

        if (rows.isEmpty()) {
            Label(empty, Modifier.padding(Tokens.Space.S3), color = colors.textMuted)

            return@Column
        }

        val tableColumns = columns.mapIndexed { position, column ->
            Col(column.title, if (position == 0) 100.dp else if (column.numeric) 56.dp else 64.dp, weight = if (column.numeric) 0f else column.weight, numeric = column.numeric, rigid = column.rigid)
        } + listOfNotNull(trailing?.let { Col("", TrailingWidth, preferred = TrailingWidth, align = ColumnAlign.End) })

        Table(
            tableColumns,
            rows.size,
            { row, position ->
                if (position >= columns.size) {
                    TableCell.Slot { trailing?.invoke(row) }
                } else if (position in cells) {
                    TableCell.Slot(rows[row][position], Tokens.Size.IconSm + Tokens.Space.S1) { cells.getValue(position)(row) }
                } else {
                    TableCell.Text(rows[row].getOrElse(position) { "" }, if (position in monospaceColumns) Tokens.Type.Code else Tokens.Type.Ui, if (position == 0) colors.text else colors.textMuted)
                }
            },
            card = false,
            lazy = false,
            onRow = onRow,
            rowDescription = rowDescription,
        )

        if (footer != null) {
            Hairline()
            Label(footer, Modifier.padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2), Tokens.Type.Meta, colors.textMuted)
        }
    }
}

private val TrailingWidth = 72.dp
