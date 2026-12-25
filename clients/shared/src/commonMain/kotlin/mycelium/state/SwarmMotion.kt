package mycelium.state

import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.ln
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin
import kotlin.math.sqrt
import mycelium.api.SwarmEdge

data class SwarmPoint(val x: Float, val y: Float)

data class SwarmBox(val id: String, val group: String?, val halfWidth: Float, val above: Float, val below: Float)

data class SwarmShape(val boxes: List<SwarmBox>, val edges: List<SwarmEdge>, val width: Float, val height: Float) {
    val spread: Float = max(1f, sqrt(boxes.sumOf { ((2 * it.halfWidth + Gap) * (it.above + it.below + Gap)).toDouble() }.toFloat() / (width * height * Fill)))
}

data class SwarmBody(val x: Float, val y: Float, val vx: Float = 0f, val vy: Float = 0f, val presence: Float = 0f)

data class SwarmFit(val scale: Float = 1f, val x: Float = 0f, val y: Float = 0f)

data class SwarmBounds(val left: Float, val top: Float, val right: Float, val bottom: Float)

data class SwarmHold(val id: String, val at: SwarmPoint)

data class SwarmScene(val shape: SwarmShape? = null, val bodies: Map<String, SwarmBody> = emptyMap(), val heat: Float = 0f, val hold: SwarmHold? = null) {
    val moving: Boolean
        get() = shape != null && (heat > RestingHeat || bodies.any { (id, body) -> body.presence < 1f || shape.boxes.none { it.id == id } })
}

private const val Gap = 10f
private const val Fill = 0.36f
private const val Reach = 0.38f
private const val EdgeMargin = 6f
private const val RestingHeat = 0.004f
private const val Cooling = 0.98f
private const val ReshapeHeat = 0.4f
private const val HoldHeat = 0.25f
private const val Damping = 0.62f
private const val Gravity = 0.045f
private const val Repulsion = 2600f
private const val Spring = 0.3f
private const val Kinship = 0.05f
private const val WallPull = 0.12f
private const val SidewaysBias = 1.3f
private const val PresenceStep = 0.06f
private const val CollisionPasses = 6
private const val SeedSpacing = 26f
private const val LongestSettle = 2_000
private const val FitMargin = 32f
private const val ClosestFit = 4f
private const val SmallestFit = 0.1f
private const val FitHalvings = 24

fun reshapeSwarm(scene: SwarmScene, shape: SwarmShape, seed: Int = 0): SwarmScene {
    if (scene.shape == shape) {
        return scene
    }

    val bodies = LinkedHashMap(scene.bodies)

    for ((index, box) in shape.boxes.withIndex()) {
        if (box.id in bodies) {
            continue
        }

        val neighbour = shape.edges.filter { it.a == box.id || it.b == box.id }.maxByOrNull { it.messages }?.let { scene.bodies[if (it.a == box.id) it.b else it.a] }
        val angle = (stableHash(box.id, seed) % 3600) / 1800.0 * PI
        val radius = SeedSpacing * if (neighbour == null) sqrt(index + 1f) else 1f
        val aspect = sqrt(shape.width / shape.height)

        bodies[box.id] = SwarmBody((neighbour?.x ?: 0f) + (radius * aspect * cos(angle)).toFloat(), (neighbour?.y ?: 0f) + (radius / aspect * sin(angle)).toFloat())
    }

    return scene.copy(shape = shape, bodies = bodies, heat = if (scene.shape == null) 1f else max(scene.heat, ReshapeHeat))
}

fun holdSwarm(scene: SwarmScene, id: String, at: SwarmPoint): SwarmScene {
    val body = scene.bodies[id] ?: return scene

    return scene.copy(bodies = scene.bodies + (id to body.copy(x = at.x, y = at.y, vx = 0f, vy = 0f)), heat = max(scene.heat, HoldHeat), hold = SwarmHold(id, at))
}

fun releaseSwarm(scene: SwarmScene): SwarmScene = scene.copy(heat = max(scene.heat, HoldHeat), hold = null)

fun settleSwarm(scene: SwarmScene): SwarmScene {
    var current = scene
    var steps = 0

    while (current.moving && steps < LongestSettle) {
        current = stepSwarm(current)
        steps += 1
    }

    return current
}

fun swarmBounds(scene: SwarmScene, scale: Float): SwarmBounds? {
    val mark = min(scale, 1f)
    val placed = scene.shape?.boxes.orEmpty().mapNotNull { box -> scene.bodies[box.id]?.let { box to it } }

    if (placed.isEmpty()) {
        return null
    }

    return SwarmBounds(
        placed.minOf { (box, body) -> body.x * scale - box.halfWidth * mark },
        placed.minOf { (box, body) -> body.y * scale - box.above * mark },
        placed.maxOf { (box, body) -> body.x * scale + box.halfWidth * mark },
        placed.maxOf { (box, body) -> body.y * scale + box.below * mark },
    )
}

fun fitSwarm(scene: SwarmScene): SwarmFit {
    val shape = scene.shape ?: return SwarmFit()
    var fits = 0f
    var tooLarge = ClosestFit

    repeat(FitHalvings) {
        val scale = (fits + tooLarge) / 2
        val bounds = swarmBounds(scene, scale) ?: return SwarmFit()

        if (bounds.right - bounds.left <= shape.width - 2 * FitMargin && bounds.bottom - bounds.top <= shape.height - 2 * FitMargin) {
            fits = scale
        } else {
            tooLarge = scale
        }
    }

    val scale = max(fits, SmallestFit)
    val bounds = swarmBounds(scene, scale) ?: return SwarmFit()

    return SwarmFit(scale, -(bounds.left + bounds.right) / 2, -(bounds.top + bounds.bottom) / 2)
}

fun stepSwarm(scene: SwarmScene): SwarmScene {
    val shape = scene.shape

    if (shape == null || !scene.moving) {
        return scene
    }

    val boxes = shape.boxes
    val count = boxes.size
    val index = boxes.withIndex().associate { (position, box) -> box.id to position }
    val started = boxes.map { scene.bodies.getValue(it.id) }
    val held = scene.hold?.let { index[it.id] } ?: -1
    val x = FloatArray(count) { started[it].x }
    val y = FloatArray(count) { started[it].y }
    val vx = FloatArray(count) { started[it].vx }
    val vy = FloatArray(count) { started[it].vy }
    val heat = scene.heat
    val aspect = sqrt(shape.width / shape.height)

    for (i in 0 until count) {
        vx[i] -= x[i] * Gravity / aspect * heat
        vy[i] -= y[i] * Gravity * aspect * heat

        for (j in i + 1 until count) {
            val dx = x[i] - x[j]
            val dy = y[i] - y[j]
            val distance = max(sqrt(dx * dx + dy * dy), 12f)
            val size = (boxes[i].halfWidth + boxes[j].halfWidth) / 80f
            val push = Repulsion * size * heat / (distance * distance * distance)

            vx[i] += dx * push
            vy[i] += dy * push
            vx[j] -= dx * push
            vy[j] -= dy * push
        }
    }

    val links = shape.edges.mapNotNull { edge ->
        val a = index[edge.a]
        val b = index[edge.b]

        if (a == null || b == null || a == b) null else Triple(a, b, edge.messages)
    }
    val degree = IntArray(count)

    for ((a, b) in links) {
        degree[a] += 1
        degree[b] += 1
    }

    for ((a, b, messages) in links) {
        val dx = x[b] - x[a]
        val dy = y[b] - y[a]
        val distance = max(sqrt(dx * dx + dy * dy), 1f)
        val rest = 40f + (boxes[a].halfWidth + boxes[b].halfWidth) / 2 + (boxes[a].below + boxes[b].above) / 2
        val strength = Spring * (1f + ln(1f + messages.toFloat()) / 4) / min(degree[a], degree[b])
        val pull = (distance - rest) / distance * strength * heat / 2

        vx[a] += dx * pull
        vy[a] += dy * pull
        vx[b] -= dx * pull
        vy[b] -= dy * pull
    }

    for (members in (0 until count).filter { boxes[it].group != null }.groupBy { boxes[it].group }.values) {
        val centreX = members.sumOf { x[it].toDouble() }.toFloat() / members.size
        val centreY = members.sumOf { y[it].toDouble() }.toFloat() / members.size

        for (i in members) {
            vx[i] += (centreX - x[i]) * Kinship * heat
            vy[i] += (centreY - y[i]) * Kinship * heat
        }
    }

    for (i in 0 until count) {
        if (i == held) {
            continue
        }

        vx[i] *= Damping
        vy[i] *= Damping
        x[i] += vx[i]
        y[i] += vy[i]
    }

    repeat(CollisionPasses) {
        pullInside(shape, x, y, held)
        separate(shape, x, y, held)
    }

    val bodies = LinkedHashMap<String, SwarmBody>()

    for ((id, body) in scene.bodies) {
        val i = index[id]

        if (i != null) {
            bodies[id] = SwarmBody(x[i], y[i], vx[i], vy[i], min(body.presence + PresenceStep, 1f))
        } else if (body.presence > PresenceStep) {
            bodies[id] = body.copy(presence = body.presence - PresenceStep)
        }
    }

    return scene.copy(bodies = bodies, heat = heat * Cooling, hold = scene.hold.takeIf { held >= 0 })
}

private fun pullInside(shape: SwarmShape, x: FloatArray, y: FloatArray, held: Int) {
    fun reach(length: Float, extent: Float): Float = max(min(length * Reach, length / 2 - EdgeMargin - extent / shape.spread), 0f) * shape.spread

    for ((i, box) in shape.boxes.withIndex()) {
        if (i == held) {
            continue
        }

        val across = reach(shape.width, box.halfWidth)

        x[i] += (x[i].coerceIn(-across, across) - x[i]) * WallPull
        y[i] += (y[i].coerceIn(-reach(shape.height, box.above), reach(shape.height, box.below)) - y[i]) * WallPull
    }
}

private fun separate(shape: SwarmShape, x: FloatArray, y: FloatArray, held: Int) {
    val boxes = shape.boxes
    val balance = ((spreadOf(y) / shape.height) / max(spreadOf(x) / shape.width, 1e-6f)).coerceIn(0.2f, 5f)
    val sideways = balance * balance * SidewaysBias

    for (i in boxes.indices) {
        for (j in i + 1 until boxes.size) {
            val a = boxes[i]
            val b = boxes[j]
            val overlapX = a.halfWidth + b.halfWidth + Gap - abs(x[i] - x[j])
            val overlapY = min(y[i] + a.below, y[j] + b.below) - max(y[i] - a.above, y[j] - b.above) + Gap

            if (overlapX <= 0f || overlapY <= 0f) {
                continue
            }

            val shareI = if (i == held) 0f else if (j == held) 1f else 0.5f
            val target = if (overlapX < overlapY * sideways) x else y
            val overlap = if (target === x) overlapX else overlapY
            val direction = if (target[i] < target[j]) -1f else 1f

            target[i] += direction * overlap * shareI
            target[j] -= direction * overlap * (1f - shareI)
        }
    }
}

private fun spreadOf(positions: FloatArray): Float = sqrt(positions.sumOf { (it * it).toDouble() }).toFloat()

fun swarmSubagentPoint(parent: SwarmPoint, index: Int, count: Int): SwarmPoint {
    val angle = 2 * PI * index / max(count, 1) + PI / 4

    return SwarmPoint(parent.x + (SubagentOrbit * cos(angle)).toFloat(), parent.y + (SubagentOrbit * sin(angle)).toFloat())
}

const val SubagentOrbit = 26f

private fun stableHash(value: String, seed: Int): Int = value.fold(7 + seed) { hash, char -> (hash * 31 + char.code) and 0x7fffffff }
