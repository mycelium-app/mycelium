package mycelium.state

import kotlin.math.max
import kotlin.time.Duration.Companion.hours
import kotlin.time.Duration.Companion.minutes
import kotlin.time.Instant
import mycelium.api.Swarm
import mycelium.api.SwarmAgent
import mycelium.api.SwarmEdge
import mycelium.api.SwarmEdgeMessage
import mycelium.api.SwarmEvent
import mycelium.api.SwarmHistory
import mycelium.api.SwarmMessage
import mycelium.api.SwarmPastAgent
import mycelium.api.SwarmSubagent

data class SwarmSpan(val start: Long, val end: Long, val activity: Map<String?, Int> = emptyMap()) {
    val quiet: Boolean get() = activity.isEmpty()
}

val HalfHour = 30.minutes.inWholeMilliseconds
private val ShortestQuiet = 2.hours.inWholeMilliseconds
private val Day = 24.hours.inWholeMilliseconds
private val Minute = 1.minutes.inWholeMilliseconds
private const val EdgeMessages = 3

private data class PastEvent(val at: Long, val event: SwarmEvent)

private data class PastMessage(val at: Long, val message: SwarmMessage)

private data class PastTurn(val agentId: String, val start: Long, val end: Long, val tokensAMinute: Long)

private data class PastSubagent(val shown: SwarmSubagent, val start: Long, val end: Long)

private class PastStanding(var archived: Boolean = false, var flagged: Boolean = false, var left: Boolean = false, var paused: Boolean = false, var manager: String? = null)

private fun millis(iso: String): Long = Instant.parse(iso).toEpochMilliseconds()

fun swarmHistoryIn(history: SwarmHistory, filter: String): SwarmHistory {
    val shown = swarmAgentsIn(Swarm(agents = history.agents.map { it.shown("idle") }), filter).map { it.id }.toSet()

    return history.copy(
        agents = history.agents.filter { it.id in shown },
        subagents = history.subagents.filter { it.parentId in shown },
        events = history.events.filter { it.agentId in shown },
        posts = swarmPostsIn(history.posts, filter),
        messages = history.messages.filter { it.from in shown && it.to in shown },
        turns = history.turns.filter { it.agentId in shown },
    )
}

class SwarmTimeline(private val history: SwarmHistory) {
    val until: Long = millis(history.until)
    val from: Long = history.from?.let(::millis)?.coerceAtMost(until) ?: until
    val began: Boolean = history.from != null
    val posts: List<Long> = history.posts.map { millis(it.createdAt) }.sorted()

    private val created = history.agents.associate { it.id to millis(it.createdAt) }
    private val roles = history.agents.mapNotNull { agent -> agent.roleSince?.let { agent.id to millis(it) } }.toMap()
    private val events = history.events.map { PastEvent(millis(it.at), it) }.sortedBy { it.at }
    private val messages = history.messages.map { PastMessage(millis(it.at), it) }.sortedBy { it.at }
    private val turns = history.turns.map { turn ->
        val start = millis(turn.startedAt)
        val end = turn.endedAt?.let(::millis) ?: Long.MAX_VALUE

        PastTurn(turn.agentId, start, end, if (end == Long.MAX_VALUE) 0 else turn.outputTokens * Minute / max(end - start, Minute))
    }
    private val subagents = history.subagents.map { step -> PastSubagent(SwarmSubagent(step.id, step.parentId, step.title, "working"), millis(step.startedAt), step.endedAt?.let { millis(it) + Day } ?: Long.MAX_VALUE) }
    private val moments = (events.map { it.at } + messages.map { it.at } + posts).filter { it in from..until }.distinct().sorted()
    private val changes = (moments + messages.map { it.at + Day } + turns.flatMap { listOf(it.start, it.end) } + subagents.flatMap { listOf(it.start, it.end) } + created.values + (from / Day..until / Day).map { it * Day }).filter { it in from..until }.distinct().sorted()
    private val quiet = spans(HalfHour).filter { it.quiet }

    fun changesBy(at: Long): Int = countUpTo(changes, at)

    fun momentBefore(at: Long): Long = moments.lastOrNull { it < at } ?: from

    fun momentAfter(at: Long): Long = moments.firstOrNull { it > at } ?: until

    fun swarmAt(at: Long): Swarm {
        val standings = HashMap<String, PastStanding>()

        for ((_, event) in events.subList(0, countUpTo(events.size) { events[it].at <= at })) {
            val standing = standings.getOrPut(event.agentId) { PastStanding() }

            when (event.kind) {
                "archive" -> standing.archived = true
                "restore" -> standing.archived = false
                "flag" -> standing.flagged = true
                "unflag" -> standing.flagged = false
                "pause" -> standing.paused = true
                "resume" -> standing.paused = false
                "leave" -> {
                    standing.left = true
                    standing.manager = null
                }

                "start", "manage" -> {
                    standing.left = standing.left && event.managerId == null
                    standing.manager = event.managerId
                }
            }
        }

        val recent = messages.subList(countUpTo(messages.size) { messages[it].at <= at - Day }, countUpTo(messages.size) { messages[it].at <= at })
        val working = turns.filter { it.start <= at && at < it.end }.map { it.agentId }.toSet()
        val agents = history.agents.filter { agent ->
            val standing = standings[agent.id] ?: PastStanding()

            created.getValue(agent.id) <= at && !standing.archived && (agent.assistantId != null || roles[agent.id]?.let { it <= at } == true || (standing.manager != null && !standing.flagged && !standing.left))
        }
        val ids = agents.map { it.id }.toSet()
        val today = at / Day
        val pairs = recent.filter { it.message.from in ids && it.message.to in ids }.groupBy { linkOf(it.message.from, it.message.to) }
        val managed = agents.mapNotNull { agent -> standings[agent.id]?.manager?.takeIf { it in ids && it != agent.id }?.let { linkOf(agent.id, it) } }

        return Swarm(
            agents = agents.map { it.shown(if (standings[it.id]?.paused == true) "paused" else if (it.id in working) "working" else "idle") },
            subagents = subagents.filter { it.start <= at && at < it.end && it.shown.parentId in ids && it.shown.id !in ids }.map { it.shown },
            edges = (pairs.keys + managed).map { link ->
                val sent = pairs[link].orEmpty()

                SwarmEdge(link.first, link.second, sent.size.toLong(), sent.count { it.at / Day == today }.toLong(), sent.takeLast(EdgeMessages).reversed().map { SwarmEdgeMessage(it.message.id, it.message.from, it.message.at) })
            },
            groups = history.groups,
            messagesToday = recent.count { it.at / Day == today }.toLong(),
            overseerId = agents.firstOrNull { it.kind == OverseerKind }?.id,
        )
    }

    fun tokensAMinuteAt(at: Long): Map<String, Long> =
        turns.filter { it.start <= at && at < it.end && it.tokensAMinute > 0 }.groupingBy { it.agentId }.fold(0L) { sum, turn -> sum + turn.tokensAMinute }

    fun spans(step: Long): List<SwarmSpan> {
        val start = from.floorDiv(step) * step
        val buckets = List(((until - start + step - 1) / step).toInt().coerceAtLeast(1)) { HashMap<String?, Int>() }
        val listed = history.groups.map { it.id }.toSet()
        val groups = history.agents.associate { agent -> agent.id to agent.groupId?.takeIf { it in listed } }

        fun count(at: Long, group: String?) {
            buckets.getOrNull((at - start).floorDiv(step).toInt())?.let { it[group] = (it[group] ?: 0) + 1 }
        }

        events.forEach { count(it.at, groups[it.event.agentId]) }
        messages.forEach { count(it.at, groups[it.message.from]) }
        history.posts.forEach { post -> count(millis(post.createdAt), post.groupId?.takeIf { it in listed }) }

        for (turn in turns) {
            var at = max(turn.start, start)

            while (at < minOf(turn.end, until)) {
                count(at, groups[turn.agentId])
                at = (at.floorDiv(step) + 1) * step
            }
        }

        val spans = ArrayList<SwarmSpan>()
        var index = 0

        while (index < buckets.size) {
            val end = (index until buckets.size).firstOrNull { buckets[it].isNotEmpty() } ?: buckets.size
            val at = start + index * step

            if ((end - index) * step >= ShortestQuiet) {
                spans += SwarmSpan(at, start + end * step)
                index = end
            } else {
                spans += SwarmSpan(at, at + step, buckets[index].ifEmpty { mapOf<String?, Int>(null to 0) })
                index += 1
            }
        }

        return spans
    }

    fun played(at: Long, millis: Long): Long {
        val next = at + millis
        val skipped = quiet.firstOrNull { at < it.end && next > it.start }?.end ?: next

        return max(next, skipped).coerceAtMost(until)
    }

    fun playingTime(at: Long, next: Long): Long = next - at - quiet.sumOf { (minOf(next, it.end) - max(at, it.start)).coerceAtLeast(0) }
}

private val Steps = listOf(HalfHour) + listOf(1, 2, 3, 6, 12, 24).map { it.hours.inWholeMilliseconds }
private const val NarrowestBar = 3f
private const val BarGap = 2f
private const val QuietWidth = 32f

class SwarmTrack(val spans: List<SwarmSpan>, private val width: Float) {
    private val bars = spans.count { !it.quiet }
    val barWidth: Float = (width - (spans.size - bars) * QuietWidth - (spans.size - 1) * BarGap) / max(bars, 1)
    val lefts: List<Float> = spans.runningFold(0f) { left, span -> left + widthOf(span) + BarGap }.dropLast(1)
    val busiest: Int = spans.maxOf { it.activity.values.sum() }.coerceAtLeast(1)

    fun widthOf(span: SwarmSpan): Float = if (span.quiet) QuietWidth else barWidth

    fun positionOf(at: Long): Float {
        val index = spans.indexOfLast { it.start <= at }.coerceAtLeast(0)
        val span = spans[index]

        return lefts[index] + widthOf(span) * ((at - span.start).toFloat() / (span.end - span.start)).coerceIn(0f, 1f)
    }

    fun timeAt(position: Float): Long {
        val index = lefts.indexOfLast { it <= position }.coerceAtLeast(0)
        val span = spans[index]

        return span.start + ((span.end - span.start) * ((position - lefts[index]) / widthOf(span)).coerceIn(0f, 1f).toDouble()).toLong()
    }
}

fun swarmTrack(timeline: SwarmTimeline, width: Float): SwarmTrack {
    val tracks = Steps.asSequence().map { SwarmTrack(timeline.spans(it), width) }

    return tracks.firstOrNull { it.barWidth >= NarrowestBar } ?: SwarmTrack(timeline.spans(Steps.last()), width)
}

data class SwarmTrackLabel(val at: Long, val text: String, val quiet: Boolean = false)

fun swarmTrackLabels(timeline: SwarmTimeline, track: SwarmTrack): List<SwarmTrackLabel> {
    val quiet = track.spans.filter { it.quiet }
    val quarter = 6.hours.inWholeMilliseconds
    val quarters = (timeline.from / quarter + 1..timeline.until / quarter).map { it * quarter }.filter { at -> quiet.none { at > it.start && at < it.end } }
    val clock = { at: Long -> utcClock(Instant.fromEpochMilliseconds(at).toString()) }

    return listOf(
        SwarmTrackLabel(timeline.from, utcDate(Instant.fromEpochMilliseconds(timeline.from))),
        SwarmTrackLabel(timeline.until, "${clock(timeline.until)} UTC"),
    ) + quiet.map { SwarmTrackLabel((it.start + it.end) / 2, quietText(it.end - it.start), quiet = true) } +
        quarters.sortedBy { listOf(0, 2, 1, 2)[(it % Day / quarter).toInt()] }.map { SwarmTrackLabel(it, if (it % Day == 0L) utcDate(Instant.fromEpochMilliseconds(it)) else clock(it)) }
}

private fun quietText(millis: Long): String {
    val halves = millis / HalfHour

    return "${halves / 2}${if (halves % 2 == 1L) ".5" else ""} h quiet"
}

private fun linkOf(a: String, b: String): SwarmLink = if (a < b) a to b else b to a

private fun SwarmPastAgent.shown(status: String): SwarmAgent = SwarmAgent(id, kind, name, groupId, projectId, projectName, conversationId, status, assistantId = assistantId, connection = connection)

private fun countUpTo(times: List<Long>, at: Long): Int = countUpTo(times.size) { times[it] <= at }

private inline fun countUpTo(size: Int, reached: (Int) -> Boolean): Int {
    var low = 0
    var high = size

    while (low < high) {
        val middle = (low + high) / 2

        if (reached(middle)) {
            low = middle + 1
        } else {
            high = middle
        }
    }

    return low
}
