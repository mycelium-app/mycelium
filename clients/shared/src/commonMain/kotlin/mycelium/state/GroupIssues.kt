package mycelium.state

import mycelium.api.GroupIssue
import mycelium.api.IssueEntry
import mycelium.api.IssueStatus
import kotlin.time.Clock
import kotlin.time.Instant

data class IssueQuery(
    val open: Boolean? = true,
    val labels: List<String> = emptyList(),
    val projects: List<String> = emptyList(),
    val statuses: List<IssueStatus> = emptyList(),
    val authors: List<String> = emptyList(),
    val groups: List<String> = emptyList(),
    val types: List<String> = emptyList(),
    val words: List<String> = emptyList(),
)

enum class IssueSort(val label: String) {
    Newest("Newest"),
    Oldest("Oldest"),
    Updated("Recently updated"),
    Comments("Most commented"),
}

data class IssueContext(val project: String?, val group: String?, val participants: List<String>, val type: String? = null)

data class IssueTreeRow(val issue: GroupIssue, val depth: Int, val hasChildren: Boolean)

const val IssueAuthorYou = "you"

private val QueryPattern = Regex("(\\w+):\"([^\"]*)\"|(\\w+):(\\S+)|\"([^\"]*)\"|(\\S+)")

private data class QueryPart(val key: String?, val value: String) {
    fun text(): String {
        val quoted = if (value.any { it.isWhitespace() }) "\"$value\"" else value

        return if (key == null) quoted else "$key:$quoted"
    }
}

private fun tokens(text: String): List<QueryPart> = QueryPattern.findAll(text).map { match ->
    val groups = match.groupValues

    when {
        groups[1].isNotEmpty() -> QueryPart(groups[1].lowercase(), groups[2])
        groups[3].isNotEmpty() -> QueryPart(groups[3].lowercase(), groups[4])
        groups[5].isNotEmpty() -> QueryPart(null, groups[5])
        else -> QueryPart(null, groups[6])
    }
}.toList()

fun parseIssueQuery(text: String): IssueQuery {
    var query = IssueQuery(open = null)

    for (token in tokens(text)) {
        query = when (token.key) {
            "is" -> when (token.value.lowercase()) {
                "open" -> query.copy(open = true)
                "closed" -> query.copy(open = false)
                else -> query
            }
            "label" -> query.copy(labels = query.labels + token.value)
            "project" -> query.copy(projects = query.projects + token.value)
            "status" -> IssueStatus.entries.firstOrNull { it.label.equals(token.value, ignoreCase = true) }?.let { query.copy(statuses = query.statuses + it) } ?: query
            "author" -> query.copy(authors = query.authors + token.value)
            "group" -> query.copy(groups = query.groups + token.value)
            "type" -> query.copy(types = query.types + token.value)
            else -> query.copy(words = query.words + token.text())
        }
    }

    return query
}

fun withQualifier(text: String, key: String, value: String?): String {
    val kept = tokens(text).filter { it.key != key }
    val added = value?.let { listOf(QueryPart(key, it)) }.orEmpty()

    return (kept + added).joinToString(" ") { it.text() }
}

fun qualifierValue(text: String, key: String): String? = tokens(text).lastOrNull { it.key == key }?.value

fun sameIssueQuery(first: String, second: String): Boolean {
    val parts = { text: String -> tokens(text).map { it.text().lowercase() }.sorted() }

    return parts(first) == parts(second)
}

fun issueMatches(query: IssueQuery, issue: GroupIssue, context: IssueContext): Boolean {
    val text = "${issue.title}\n${issue.body}".lowercase()
    val everyone = listOf(IssueAuthorYou) + context.participants

    return query.labels.all { wanted -> issue.labels.any { it.equals(wanted, ignoreCase = true) } } &&
        query.projects.all { it.equals(context.project, ignoreCase = true) } &&
        (query.statuses.isEmpty() || issue.status in query.statuses) &&
        query.authors.all { wanted -> everyone.any { it.equals(wanted, ignoreCase = true) } } &&
        query.groups.all { it.equals(context.group, ignoreCase = true) } &&
        query.types.all { it.equals(context.type, ignoreCase = true) } &&
        query.words.all { text.contains(it.trim('"').lowercase()) }
}

fun sortedIssues(issues: List<GroupIssue>, sort: IssueSort): List<GroupIssue> = when (sort) {
    IssueSort.Newest -> issues.sortedWith(compareByDescending<GroupIssue> { it.createdAt }.thenByDescending { it.number })
    IssueSort.Oldest -> issues.sortedWith(compareBy<GroupIssue> { it.createdAt }.thenBy { it.number })
    IssueSort.Updated -> issues.sortedByDescending { it.updatedAt }
    IssueSort.Comments -> issues.sortedWith(compareByDescending<GroupIssue> { it.comments }.thenByDescending { it.createdAt })
}

fun issueTree(shown: List<GroupIssue>): List<IssueTreeRow> {
    val ids = shown.map { it.id }.toSet()
    val children = shown.filter { it.parent?.id in ids }.groupBy { it.parent!!.id }
    val rows = mutableListOf<IssueTreeRow>()
    val placed = mutableSetOf<String>()

    fun place(issue: GroupIssue, depth: Int) {
        if (!placed.add(issue.id)) {
            return
        }

        val below = children[issue.id].orEmpty()

        rows += IssueTreeRow(issue, depth, below.isNotEmpty())

        if (!issue.collapsed) {
            below.forEach { place(it, depth + 1) }
        }
    }

    shown.filter { it.parent?.id !in ids }.forEach { place(it, 0) }

    return rows
}

fun GroupIssue.blockers(): List<mycelium.api.IssueRef> = blockedBy.filter { it.open }

fun AppState.withIssueEntry(entry: IssueEntry): AppState {
    val known = issueEntries[entry.issueId] ?: return this
    val merged = (known.filter { it.id != entry.id } + entry).sortedBy { it.createdAt }

    return copy(issueEntries = issueEntries + (entry.issueId to merged))
}

fun issueParticipants(entries: List<IssueEntry>): List<String> = entries.mapNotNull { it.author }.distinct()

private fun linkText(name: String): String = name.replace(Regex("[\\[\\]\\n]"), " ")

fun imageMarkdown(name: String, sha256: String): String = "![${linkText(name)}]($AttachmentImagePrefix$sha256)"

const val UploadingImage = "uploading…"

fun uploadingMarkdown(name: String, key: String): String = "![${linkText(name)}]($UploadingImage#$key)"

fun fileMarkdown(name: String, sha256: String, mediaType: String, size: Long): String = "[${linkText(name)}]($AttachmentImagePrefix$sha256 \"$mediaType $size\")"

fun uploadingFileMarkdown(name: String, key: String): String = "[${linkText(name)}]($UploadingImage#$key)"

const val PendingPrefix = "pending:"
const val BuiltInViewPrefix = "builtin:"
const val NeedsLabelPrefix = "needs "
const val NeedsViewPrefix = "${BuiltInViewPrefix}label:"

fun AppState.restoringIssue(before: AppState, issueId: String, key: String): AppState {
    val issue = before.groupIssues[issueId]
    val entries = before.issueEntries[issueId]?.let { restored -> restored + issueEntries[issueId].orEmpty().filter { entry -> entry.id != key && restored.none { it.id == entry.id } } }

    return copy(
        groupIssues = if (issue == null) groupIssues - issueId else groupIssues + (issueId to issue),
        issueEntries = if (entries == null) issueEntries else issueEntries + (issueId to entries.sortedBy { it.createdAt }),
    )
}

private val MonthNames = listOf("Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec")

private data class UtcDay(val year: Long, val month: Int, val day: Int)

private fun utcDay(epochDay: Long): UtcDay {
    val shifted = epochDay + 719_468
    val era = shifted.floorDiv(146_097L)
    val dayOfEra = shifted - era * 146_097
    val yearOfEra = (dayOfEra - dayOfEra / 1460 + dayOfEra / 36_524 - dayOfEra / 146_096) / 365
    val dayOfYear = dayOfEra - (365 * yearOfEra + yearOfEra / 4 - yearOfEra / 100)
    val monthIndex = (5 * dayOfYear + 2) / 153
    val day = (dayOfYear - (153 * monthIndex + 2) / 5 + 1).toInt()
    val month = (if (monthIndex < 10) monthIndex + 3 else monthIndex - 9).toInt()

    return UtcDay(yearOfEra + era * 400 + if (month <= 2) 1 else 0, month, day)
}

fun utcDate(at: Instant): String = utcDay(at.epochSeconds.floorDiv(86_400L)).let { "${it.day} ${MonthNames[it.month - 1]}" }

fun utcStamp(iso: String, now: Instant = Clock.System.now(), withSeconds: Boolean = false, dateOnEarlierDays: Boolean = false): String {
    val at = instantOrNull(iso) ?: return iso
    val seconds = at.epochSeconds
    val day = utcDay(seconds.floorDiv(86_400L))
    val today = utcDay(now.epochSeconds.floorDiv(86_400L))
    val secondOfDay = seconds.mod(86_400L)
    val clock = "${(secondOfDay / 3600).toString().padStart(2, '0')}:${(secondOfDay % 3600 / 60).toString().padStart(2, '0')}${if (withSeconds) ":" + (secondOfDay % 60).toString().padStart(2, '0') else ""} UTC"
    val date = utcDate(at)

    return when {
        day == today -> clock
        dateOnEarlierDays && day.year == today.year -> date
        dateOnEarlierDays -> "$date ${day.year}"
        day.year == today.year -> "$date $clock"
        else -> "$date ${day.year} UTC"
    }
}
