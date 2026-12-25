package mycelium.state

import mycelium.api.IssueView

private const val AllOpenQuery = "is:open"
private val StandingNeeds = listOf("needs you", "needs testing")

data class IssueViewChip(val id: String, val name: String, val query: String, val view: IssueView?)

fun builtInIssueViews(labels: Collection<String>): List<IssueViewChip> {
    val others = labels.filter { it.startsWith(NeedsLabelPrefix, ignoreCase = true) }.sortedBy { it.lowercase() }
    val needs = (StandingNeeds + others).distinctBy { it.lowercase() }

    return listOf(IssueViewChip("${BuiltInViewPrefix}all-open", "All open", AllOpenQuery, null)) +
        needs.map { label -> IssueViewChip("$NeedsViewPrefix${label.lowercase()}", label.replaceFirstChar { it.uppercaseChar() }, withQualifier(AllOpenQuery, "label", label), null) } +
        IssueViewChip("${BuiltInViewPrefix}closed", "Closed", "is:closed", null)
}

fun savedIssueViews(saved: List<IssueView>): List<IssueViewChip> =
    saved.sortedBy { it.position }.map { IssueViewChip(it.id, it.name, it.query, it) }

fun chosenIssueView(views: List<IssueViewChip>, query: String): IssueViewChip? =
    views.lastOrNull { sameIssueQuery(it.query, query) } ?: withQualifier(query, "project", null).let { unscoped -> views.firstOrNull { sameIssueQuery(it.query, unscoped) } }
