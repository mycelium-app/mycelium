package mycelium.state

import mycelium.api.FoundMessage

private const val SnippetLead = 40

fun findRanges(text: String, query: String): List<IntRange> {
    val lower = text.lowercase()
    val terms = query.trim().lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }

    return terms.flatMap { term ->
        generateSequence(lower.indexOf(term).takeIf { it >= 0 }) { start -> lower.indexOf(term, start + term.length).takeIf { it >= 0 } }
            .map { start -> start until start + term.length }
            .toList()
    }.sortedBy { it.first }
}

fun findSnippet(text: String, query: String): String {
    val line = text.replace(Regex("\\s+"), " ").trim()
    val first = findRanges(line, query).firstOrNull()?.first ?: return line
    val start = (first - SnippetLead).coerceAtLeast(0)

    return if (start == 0) line else "…" + line.substring(start).trimStart()
}

fun FoundMessage.author(): String = if (kind == "user_message") "You" else "Agent"

fun foundWhen(at: String, today: String): String {
    val date = at.take(10)
    val clock = at.drop(11).take(5)

    return when (date) {
        today -> "Today $clock"
        addDays(today, -1) -> "Yesterday $clock"
        else -> "${dayLabel(date)} $clock"
    }
}

fun foundItems(items: List<ThreadItem>, seq: Long): List<Int> {
    val at = items.indexOfFirst { it.key == "e$seq" }

    if (at < 0) {
        return emptyList()
    }

    if (items[at] !is ThreadItem.TurnEnd) {
        return listOf(at)
    }

    val asked = items.subList(0, at).indexOfLast { it is ThreadItem.UserMessage }
    val reply = (asked + 1 until at).filter { items[it] is ThreadItem.AgentMessage }

    return reply.ifEmpty { listOf(at) }
}
