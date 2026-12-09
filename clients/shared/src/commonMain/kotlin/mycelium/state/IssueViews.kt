package mycelium.state

import mycelium.api.IssueView

data class IssueViewChip(val id: String, val name: String, val query: String, val view: IssueView?)

fun issueViewChips(labels: Collection<String>, saved: List<IssueView>): List<IssueViewChip> {
    val needs = labels.filter { it.startsWith(NeedsLabelPrefix, ignoreCase = true) }.distinctBy { it.lowercase() }.sortedBy { it.lowercase() }
    val builtIn = listOf(IssueViewChip("${BuiltInViewPrefix}all-open", "All open", "is:open", null)) +
        needs.map { label -> IssueViewChip("$NeedsViewPrefix${label.lowercase()}", label.replaceFirstChar { it.uppercaseChar() }, withQualifier("is:open", "label", label), null) }

    return builtIn + saved.sortedBy { it.position }.map { IssueViewChip(it.id, it.name, it.query, it) }
}
