package mycelium.state

import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.ln
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin
import kotlin.math.sqrt
import kotlinx.serialization.Serializable
import mycelium.api.Swarm

@Serializable
data class SwarmPoint(val x: Float, val y: Float)

private const val Spacing = 90f
private const val FreshRounds = 320
private const val SettleRounds = 40
private const val GapRounds = 30
private const val MinGap = Spacing * 1.25f

fun swarmLayout(swarm: Swarm, saved: Map<String, SwarmPoint>): Map<String, SwarmPoint> {
    val ids = swarm.agents.map { it.id }

    if (ids.isEmpty()) {
        return emptyMap()
    }

    val known = ids.toSet()
    val edges = swarm.edges.filter { it.a in known && it.b in known && it.a != it.b }
    val weight = edges.associate { (minOf(it.a, it.b) to maxOf(it.a, it.b)) to ln(1f + it.messages.toFloat()) + 1f }
    val positions = HashMap<String, SwarmPoint>()

    for (id in ids) {
        saved[id]?.let { positions[id] = it }
    }

    val fresh = ids.filter { it !in positions }

    for ((index, id) in fresh.withIndex()) {
        val neighbour = edges.filter { it.a == id || it.b == id }.maxByOrNull { it.messages }?.let { if (it.a == id) it.b else it.a }
        val anchor = neighbour?.let { positions[it] }
        val angle = (stableHash(id) % 360) / 180.0 * PI

        positions[id] = if (anchor != null) {
            SwarmPoint(anchor.x + (Spacing * cos(angle)).toFloat(), anchor.y + (Spacing * sin(angle)).toFloat())
        } else {
            val radius = Spacing * sqrt((positions.size + index + 1).toFloat())

            SwarmPoint((radius * cos(angle)).toFloat(), (radius * sin(angle)).toFloat())
        }
    }

    val rounds = if (fresh.size == ids.size) FreshRounds else if (fresh.isEmpty()) 0 else SettleRounds
    val movable = if (fresh.size == ids.size) ids.toSet() else fresh.toSet()
    var temperature = Spacing

    repeat(rounds) {
        val shift = HashMap<String, Pair<Float, Float>>()

        for (a in movable) {
            val pa = positions.getValue(a)
            var dx = 0f
            var dy = 0f

            for (b in ids) {
                if (a == b) {
                    continue
                }

                val pb = positions.getValue(b)
                val ox = pa.x - pb.x
                val oy = pa.y - pb.y
                val distance = max(sqrt(ox * ox + oy * oy), 1f)
                val push = Spacing * Spacing / distance
                val pull = weight[minOf(a, b) to maxOf(a, b)]?.let { distance * distance / Spacing * it * 0.5f } ?: 0f
                val force = push - pull

                dx += ox / distance * force
                dy += oy / distance * force
            }

            dx -= pa.x * 0.02f
            dy -= pa.y * 0.02f
            shift[a] = dx to dy
        }

        for ((id, delta) in shift) {
            val p = positions.getValue(id)
            val length = max(sqrt(delta.first * delta.first + delta.second * delta.second), 0.001f)
            val step = min(length, temperature)

            positions[id] = SwarmPoint(p.x + delta.first / length * step, p.y + delta.second / length * step)
        }

        temperature = max(temperature * 0.985f, 1f)
    }

    repeat(if (movable.isEmpty()) 0 else GapRounds) {
        for (a in ids) {
            for (b in ids) {
                if (a >= b || (a !in movable && b !in movable)) {
                    continue
                }

                val pa = positions.getValue(a)
                val pb = positions.getValue(b)
                val ox = pb.x - pa.x
                val oy = pb.y - pa.y
                val distance = max(sqrt(ox * ox + oy * oy), 0.01f)

                if (distance >= MinGap) {
                    continue
                }

                val share = if (a in movable && b in movable) 0.5f else 1f
                val push = (MinGap - distance) * share

                if (a in movable) {
                    positions[a] = SwarmPoint(pa.x - ox / distance * push, pa.y - oy / distance * push)
                }

                if (b in movable) {
                    positions[b] = SwarmPoint(pb.x + ox / distance * push, pb.y + oy / distance * push)
                }
            }
        }
    }

    return ids.associateWith { positions.getValue(it) }
}

fun swarmSubagentPoint(parent: SwarmPoint, index: Int, count: Int): SwarmPoint {
    val angle = 2 * PI * index / max(count, 1) + PI / 4
    val radius = 26f

    return SwarmPoint(parent.x + (radius * cos(angle)).toFloat(), parent.y + (radius * sin(angle)).toFloat())
}

private fun stableHash(value: String): Int = value.fold(7) { hash, char -> (hash * 31 + char.code) and 0x7fffffff }
