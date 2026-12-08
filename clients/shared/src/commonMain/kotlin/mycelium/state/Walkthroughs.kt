package mycelium.state

import mycelium.api.Walkthrough
import mycelium.api.WalkthroughFile
import mycelium.api.WalkthroughNote
import mycelium.api.WalkthroughStep

fun walkthroughDiff(file: WalkthroughFile): FileDiff {
    if (file.diff.lines().any { it.startsWith("@@") }) {
        return parseUnifiedDiff(file.path, file.diff)
    }

    val parsed = parseUnifiedDiff(file.path, "@@ -1 +1 @@\n${file.diff}")

    return parsed.copy(lines = parsed.lines.drop(1).map { it.copy(oldNumber = null, newNumber = null) })
}

fun reviewProgress(reviewed: Int, total: Int): String = "$reviewed of $total reviewed"

fun nextUnreviewed(after: Int, reviewed: Set<Int>, total: Int): Int? =
    ((after + 1 until total) + (0 until after)).firstOrNull { it !in reviewed }

enum class WalkthroughScope(val label: String, val subject: String, val key: String) {
    Branch("This branch", "this branch against its base branch", "branch"),
    Uncommitted("Uncommitted changes", "the uncommitted changes in the working tree", "uncommitted"),
    Staged("Staged changes", "the staged changes", "staged"),
    LastCommit("Last commit", "the last commit", "last_commit"),
}

data class WalkthroughTarget(val label: String, val subject: String, val key: String, val revision: String? = null)

fun WalkthroughScope.target() = WalkthroughTarget(label, subject, key)

fun walkthroughTarget(scope: String, revision: String?): WalkthroughTarget {
    val named = WalkthroughScope.entries.firstOrNull { it.key == scope }

    return when {
        revision == null && named != null -> named.target()
        scope == "commit" && revision != null -> WalkthroughTarget("Commit ${revision.take(ShortRevision)}", "commit $revision", scope, revision)
        scope == "commit" -> WalkthroughScope.LastCommit.target().copy(key = scope)
        scope == "branch" && revision != null && ".." in revision -> WalkthroughTarget(revision, "the commits in $revision", scope, revision)
        scope == "branch" && revision != null -> WalkthroughTarget("This branch against $revision", "this branch against $revision", scope, revision)
        else -> WalkthroughTarget(scope, scope, scope, revision)
    }
}

private const val ShortRevision = 12

fun iterateWalkthroughPrompt(target: WalkthroughTarget, revising: Boolean): String {
    val passing = "passing scope \"${target.key}\"" + (target.revision?.let { " and revision \"$it\"" } ?: "")

    return if (revising) {
        "Revise the current walkthrough of ${target.subject} using the notes and the comment, with the walkthrough tool, $passing. Keep the steps the notes do not touch, group the steps into named sections in reading order, and mark exactly one step as the key change."
    } else {
        "Write a new walkthrough of ${target.subject} with the walkthrough tool, $passing. Group the steps into named sections in reading order, and mark exactly one step as the key change."
    }
}

data class WalkthroughSection(val name: String?, val icon: String?, val steps: List<IndexedValue<WalkthroughStep>>)

fun walkthroughSections(steps: List<WalkthroughStep>): List<WalkthroughSection> =
    steps.withIndex()
        .groupBy { it.value.section }
        .entries
        .sortedBy { it.key != null }
        .map { (name, grouped) -> WalkthroughSection(name, grouped.firstNotNullOfOrNull { it.value.icon }, grouped) }

fun walkthroughLines(diff: FileDiff, quote: String): Pair<Int, Int>? {
    val quoted = quote.lines().map { it.trim() }.filter { it.isNotEmpty() }.toSet()
    val numbers = diff.lines.filter { line -> line.text.isNotBlank() && quoted.any { it.contains(line.text.trim()) || line.text.contains(it) } }.mapNotNull { it.newNumber ?: it.oldNumber }

    return if (numbers.isEmpty()) null else numbers.min() to numbers.max()
}

fun walkthroughNoteLabel(walkthrough: Walkthrough, note: WalkthroughNote): String {
    val title = walkthrough.steps.getOrNull(note.step)?.title.orEmpty()
    val lines = when {
        note.lineStart == null -> ""
        note.lineEnd == null || note.lineEnd == note.lineStart -> " line ${note.lineStart}"
        else -> " lines ${note.lineStart}-${note.lineEnd}"
    }
    val place = note.file?.let { ", $it$lines" }.orEmpty()
    val comment = note.comment.ifBlank { "(no comment)" }

    return "Step ${note.step + 1} '$title'$place: $comment"
}

fun walkthroughNotesBlock(walkthrough: Walkthrough, notes: List<WalkthroughNote>): String? {
    val unsent = notes.filter { !it.sent }

    if (unsent.isEmpty()) {
        return null
    }

    val lines = unsent.map { note ->
        val quote = note.quote.lines().filter { it.isNotBlank() }.joinToString("") { "\n  > $it" }

        "- ${walkthroughNoteLabel(walkthrough, note)}$quote"
    }

    return "Notes on the walkthrough:\n" + lines.joinToString("\n")
}
