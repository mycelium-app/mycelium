package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import mycelium.api.GroupIssue
import mycelium.api.IssueStatus
import mycelium.state.Store

const val IssuesList = "issues"

private val PillShape = RoundedCornerShape(9.dp)
private val PillHeight = 18.dp
private val LabelHues = listOf(Accent.Blue, Accent.Violet, Accent.Amber, Accent.Rose, Accent.Green)

private class Tinted(val text: Color, val border: Color, val fill: Color)

@Composable
private fun tinted(hue: Color): Tinted {
    val colors = MyTheme.colors

    return Tinted(hue, lerp(colors.bgContent, hue, 0.35f), lerp(colors.bgContent, hue, 0.12f))
}

@Composable
fun labelHueOf(label: String): Color {
    val accent = LabelHues[label.lowercase().fold(0) { hash, character -> hash * 31 + character.code }.mod(LabelHues.size)]

    return if (MyTheme.colors.bgContent.luminance() < 0.5f) accent.dark else accent.light
}

@Composable
fun IssueLabel(label: String, modifier: Modifier = Modifier) {
    val tint = tinted(labelHueOf(label))

    Box(modifier.height(PillHeight).background(tint.fill, PillShape).border(Tokens.Size.Hairline, tint.border, PillShape).padding(horizontal = Tokens.Space.S2).semantics { contentDescription = "Label: $label" }, contentAlignment = Alignment.Center) {
        Label(label, style = Tokens.Type.MetaStrong, color = tint.text, maxLines = 1)
    }
}

@Composable
fun IssueStatusPill(status: IssueStatus, modifier: Modifier = Modifier) {
    val colors = MyTheme.colors
    val hue = when (status) {
        IssueStatus.Reported -> null
        IssueStatus.Building -> colors.statusWorking
        IssueStatus.Releasing -> colors.statusAttention
        IssueStatus.Live -> colors.statusDone
    }
    val fill = hue?.let { lerp(colors.bgContent, it, 0.2f) } ?: colors.bgSelected
    val text = hue?.let { lerp(colors.text, it, 0.6f) } ?: colors.text

    Box(modifier.height(PillHeight).background(fill, PillShape).padding(horizontal = Tokens.Space.S2).semantics { contentDescription = "Status: ${status.label}" }, contentAlignment = Alignment.Center) {
        Label(status.label, style = Tokens.Type.Meta, color = text, maxLines = 1)
    }
}

@Composable
fun SkeletonBlock(modifier: Modifier) {
    Box(modifier.background(MyTheme.colors.bgSelected, ControlShape))
}


@Composable
fun IssuePinItem(store: Store, issue: GroupIssue, close: () -> Unit) {
    MenuItem(if (issue.pinnedAt == null) "Pin" else "Unpin", onClick = { close(); store.setIssuePinned(issue, issue.pinnedAt == null) }, leading = MyIcon.Pin)
}
