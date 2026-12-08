package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import mycelium.api.GroupIssue
import mycelium.api.IssueRef
import mycelium.api.IssueRelation
import mycelium.state.AppState
import mycelium.state.Choice
import mycelium.state.Store

private const val MostLinkMatches = 8

@Composable
fun IssueRelations(store: Store, state: AppState, issue: GroupIssue, onOpenIssue: (String) -> Unit) {
    var linking by remember(issue.id) { mutableStateOf(false) }
    val subIssues = state.groupIssues.values.filter { it.parent?.id == issue.id }.sortedBy { it.number }.map { IssueRef(it.id, it.groupId, it.number, it.title, it.open, it.status) }

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
        RelationSection(store, state, issue, "Parent", listOfNotNull(issue.parent), IssueRelation.Parent, onOpenIssue)

        if (issue.subIssues > 0) {
            RelationSection(store, state, issue, "Sub-issues", subIssues, IssueRelation.SubIssue, onOpenIssue) {
                SubIssueProgress(issue)
            }
        }

        RelationSection(store, state, issue, "Blocked by", issue.blockedBy, IssueRelation.BlockedBy, onOpenIssue)
        RelationSection(store, state, issue, "Blocks", issue.blocks, IssueRelation.Blocks, onOpenIssue)

        MyButton({ linking = true }, text = "Link issue", icon = MyIcon.Link, variant = ButtonVariant.Outline, selected = linking)

        Hairline()
    }

    if (linking) {
        LinkIssueDialog(store, state, issue) { linking = false }
    }
}

@Composable
private fun RelationSection(store: Store, state: AppState, issue: GroupIssue, title: String, related: List<IssueRef>, relation: IssueRelation, onOpenIssue: (String) -> Unit, extra: (@Composable () -> Unit)? = null) {
    val colors = MyTheme.colors

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        Label(title, Modifier.semantics { heading() }, Tokens.Type.MetaStrong, colors.textMuted)
        extra?.invoke()

        if (related.isEmpty()) {
            Label("None", style = Tokens.Type.Ui, color = colors.textMuted)
        }

        for (other in related) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Row(
                    Modifier.weight(1f).heightIn(min = touchMin(Tokens.Size.ControlMd)).pressable({ onOpenIssue(other.id) }, description = "Open #${other.number} ${other.title}${placeOf(state, issue, other)}", shape = ControlShape).padding(horizontal = Tokens.Space.S1),
                    horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(if (other.open) MyIcon.Issue else MyIcon.CircleCheck, if (other.open) colors.statusDone else colors.textMuted, Tokens.Size.IconSm)
                    Label("#${other.number} ${other.title}", Modifier.weight(1f), Tokens.Type.Ui, maxLines = 2)
                }

                MyButton({ store.unlinkIssue(issue, relation, other.id) }, icon = MyIcon.Close, description = "Remove #${other.number} from ${title.lowercase()}", size = ButtonSize.Sm, muted = true)
            }
        }
    }
}

private fun placeOf(state: AppState, issue: GroupIssue, other: IssueRef): String = if (other.groupId == issue.groupId) "" else " in ${state.groups[other.groupId]?.name ?: "another group"}"

@Composable
private fun LinkIssueDialog(store: Store, state: AppState, issue: GroupIssue, onDismiss: () -> Unit) {
    val colors = MyTheme.colors
    var relation by remember { mutableStateOf(IssueRelation.BlockedBy) }
    var search by remember { mutableStateOf("") }
    val words = search.trim().lowercase().removePrefix("#")
    val candidates = state.groupIssues.values
        .filter { it.id != issue.id && it.number > 0 }
        .filter { words.isEmpty() || it.title.lowercase().contains(words) || it.number.toString() == words }
        .sortedWith(compareByDescending<GroupIssue> { it.groupId == issue.groupId }.thenByDescending { it.open }.thenByDescending { it.number })
        .take(MostLinkMatches)

    Dialog(onDismiss = onDismiss) {
        Label("Link #${issue.number} to another issue", Modifier.semantics { heading() }, Tokens.Type.Title)
        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            Label("This issue's", style = Tokens.Type.Ui, color = colors.textMuted)
            OptionMenu("Relation", IssueRelation.entries.map { Choice(it.wire, it.label) }, relation.wire, { picked -> relation = IssueRelation.entries.first { it.wire == picked } }, size = ButtonSize.Sm, variant = ButtonVariant.Outline, description = "Relation: ${relation.label}")
        }
        TextInput(search, { search = it }, label = "Find an issue", modifier = Modifier.fillMaxWidth(), leadingIcon = MyIcon.Search, placeholder = "Title or number")

        Column {
            if (candidates.isEmpty()) {
                Label("No issue matches.", style = Tokens.Type.Ui, color = colors.textMuted)
            }

            for (other in candidates) {
                val place = state.groups[other.groupId]?.name.orEmpty()

                MenuItem(
                    "#${other.number} ${other.title}",
                    onClick = { onDismiss(); store.linkIssue(issue, relation, other) },
                    hint = place,
                    leadingContent = { Box(Modifier.width(20.dp), contentAlignment = Alignment.Center) { IssueStateIcon(other) } },
                    description = "${relation.label} #${other.number} ${other.title} in $place",
                )
            }
        }

        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            MyButton(onDismiss, text = "Cancel", muted = true)
        }
    }
}
