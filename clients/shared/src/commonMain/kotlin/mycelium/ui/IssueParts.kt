package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.width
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
import mycelium.api.IssueType
import mycelium.state.AppState
import mycelium.state.blockers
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

val IssueTypeColours = listOf(Accent.Blue, Accent.Violet, Accent.Amber, Accent.Rose, Accent.Green)

@Composable
fun issueTypeHue(colour: String): Color = namedColour(colour) ?: MyTheme.colors.textMuted

@Composable
fun IssueTypePill(type: IssueType, modifier: Modifier = Modifier) {
    val colors = MyTheme.colors
    val hue = issueTypeHue(type.colour)

    Box(modifier.height(PillHeight).background(lerp(colors.bgContent, hue, 0.2f), PillShape).padding(horizontal = Tokens.Space.S2).semantics { contentDescription = "Type: ${type.name}" }, contentAlignment = Alignment.Center) {
        Label(type.name, style = Tokens.Type.MetaStrong, color = lerp(colors.text, hue, 0.6f), maxLines = 1)
    }
}

@Composable
fun IssueStateIcon(issue: GroupIssue) {
    val colors = MyTheme.colors
    val blocked = issue.open && issue.blockers().isNotEmpty()

    when {
        blocked -> Icon(MyIcon.IssueBlocked, colors.statusAttention, modifier = Modifier.semantics { contentDescription = "Blocked" })
        issue.open -> Icon(MyIcon.Issue, colors.statusDone, modifier = Modifier.semantics { contentDescription = "Open" })
        else -> Icon(MyIcon.CircleCheck, colors.textMuted, modifier = Modifier.semantics { contentDescription = "Closed" })
    }
}

@Composable
fun SubIssueProgress(issue: GroupIssue, modifier: Modifier = Modifier) {
    val text = "${issue.subIssuesDone} of ${issue.subIssues}"

    Row(modifier, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
        Label(text, style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
        DeterminateProgress("$text sub-issues done", issue.subIssuesDone.toFloat() / issue.subIssues, Modifier.width(SubIssueBar))
    }
}

private val SubIssueBar = 48.dp

fun issueTypeOf(state: AppState, issue: GroupIssue): IssueType? = state.issueTypes[issue.groupId]?.firstOrNull { it.id == issue.typeId }
