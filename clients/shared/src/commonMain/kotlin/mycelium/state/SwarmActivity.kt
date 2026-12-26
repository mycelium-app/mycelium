package mycelium.state

import kotlin.time.Duration.Companion.minutes
import kotlin.time.Instant
import mycelium.api.SwarmEdge
import mycelium.api.SwarmEdgeMessage
import mycelium.api.SwarmUsage

typealias SwarmLink = Pair<String, String>

data class SwarmDot(val link: SwarmLink, val forwards: Boolean, val progress: Float) {
    val along: Float get() = if (forwards) progress else 1f - progress
}

data class SwarmTraffic(
    val newest: Instant? = null,
    val waiting: Map<SwarmLink, List<SwarmEdgeMessage>> = emptyMap(),
    val progress: Map<SwarmLink, Float> = emptyMap(),
) {
    val moving: Boolean get() = waiting.isNotEmpty()

    val dots: List<SwarmDot> get() = waiting.map { (link, messages) -> SwarmDot(link, messages.first().from == link.first, progress[link] ?: 0f) }
}

const val EdgeLitMillis = 1_000L
const val TokensAMinuteCeiling = 2_000f
private const val DotMillis = 800f
private const val DotsPerEdge = 3
private const val RestingEdgeOpacity = 0.25f
private val EdgeFade = 5.minutes

fun receiveSwarmMessages(traffic: SwarmTraffic, edges: List<SwarmEdge>): SwarmTraffic {
    val known = traffic.newest
    val newest = (edges.flatMap { it.latest }.map { Instant.parse(it.at) } + (known ?: Instant.DISTANT_PAST)).max()

    if (known == null) {
        return traffic.copy(newest = newest)
    }

    val waiting = traffic.waiting.toMutableMap()

    for (edge in edges) {
        val fresh = edge.latest.filter { Instant.parse(it.at) > known }.sortedBy { Instant.parse(it.at) }

        if (fresh.isNotEmpty()) {
            val link = edge.a to edge.b

            waiting[link] = (waiting[link].orEmpty() + fresh).take(DotsPerEdge)
        }
    }

    return traffic.copy(newest = newest, waiting = waiting)
}

fun advanceSwarmTraffic(traffic: SwarmTraffic, millis: Float): SwarmTraffic {
    val progress = traffic.waiting.mapValues { (link, _) -> (traffic.progress[link] ?: 0f) + millis / DotMillis }
    val arrived = progress.filterValues { it >= 1f }.keys

    return traffic.copy(
        waiting = traffic.waiting.mapValues { (link, messages) -> if (link in arrived) messages.drop(1) else messages }.filterValues { it.isNotEmpty() },
        progress = progress - arrived,
    )
}

fun swarmEdgeOpacity(edge: SwarmEdge, now: Instant): Float {
    val last = edge.latest.maxOfOrNull { Instant.parse(it.at) } ?: return RestingEdgeOpacity
    val left = 1f - ((now - last) / EdgeFade).toFloat().coerceIn(0f, 1f)

    return RestingEdgeOpacity + (1f - RestingEdgeOpacity) * left
}

fun swarmTokensAMinute(usage: SwarmUsage?): Map<String, Long> = usage?.rows.orEmpty().filter { it.tokensPerMinute > 0 }.associate { it.agentId to it.tokensPerMinute }

fun swarmEdgesFade(edges: List<SwarmEdge>, now: Instant): Boolean = edges.any { edge -> edge.latest.any { now - Instant.parse(it.at) < EdgeFade } }

fun swarmWritingLine(status: String, tokensAMinute: Long?): String = when {
    status != "working" -> "Idle"
    tokensAMinute == null -> "Writing"
    else -> "Writing, ${formatCount(tokensAMinute)} tokens a minute"
}

fun swarmLastMessageLine(agentId: String, edges: List<SwarmEdge>, names: Map<String, String>, now: Instant): String? {
    val (edge, message) = edges.filter { it.a == agentId || it.b == agentId }.flatMap { edge -> edge.latest.map { edge to it } }.maxByOrNull { (_, message) -> Instant.parse(message.at) } ?: return null
    val other = names[edge.other(agentId)] ?: return null

    return "Last message ${agoToTheSecond(message.at, now)}, ${if (message.from == agentId) "to" else "from"} $other"
}

fun swarmBusiestLine(agentId: String, edges: List<SwarmEdge>, names: Map<String, String>): String? {
    val busiest = edges.filter { (it.a == agentId || it.b == agentId) && it.today > 0 }.maxByOrNull { it.today } ?: return null
    val other = names[busiest.other(agentId)] ?: return null

    return "Busiest link: $other, ${formatCount(busiest.today)} today"
}

internal fun SwarmEdge.other(agentId: String): String = if (a == agentId) b else a
