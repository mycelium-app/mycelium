package mycelium

import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue
import mycelium.api.Swarm
import mycelium.api.SwarmAgent
import mycelium.api.SwarmConnection
import mycelium.api.SwarmEdge
import mycelium.state.SwarmBox
import mycelium.state.SwarmPoint
import mycelium.state.SwarmScene
import mycelium.state.SwarmShape
import mycelium.state.fitSwarm
import mycelium.state.holdSwarm
import mycelium.state.releaseSwarm
import mycelium.state.reshapeSwarm
import mycelium.state.settleSwarm
import mycelium.state.stepSwarm
import mycelium.state.swarmBounds
import mycelium.state.swarmIn

class SwarmMotionTest {
    private val names = mapOf(
        "Overseer" to null, "Slop to Infrastructure messenger" to null,
        "Patch scout" to "slop", "Harbour owner" to "slop", "Ledger owner" to "slop", "Manager" to "slop", "Kestrel owner" to "slop", "Gardener" to "slop", "Flake hunter" to "slop",
        "Rollout agent" to "infra", "DNS agent" to "infra", "Backup checker" to "infra", "Infrastructure" to "infra", "Certificate watcher" to "infra",
        "Wellness" to "home", "Archivist" to "home", "Travel planner" to "home",
        "Paper reader" to "research", "Benchmark runner" to "research",
    )
    private val edges = listOf(
        SwarmEdge("Overseer", "Manager", 9), SwarmEdge("Overseer", "Infrastructure", 6), SwarmEdge("Overseer", "Wellness", 1), SwarmEdge("Overseer", "Paper reader", 2),
        SwarmEdge("Manager", "Patch scout", 8), SwarmEdge("Manager", "Kestrel owner", 11), SwarmEdge("Manager", "Harbour owner", 7), SwarmEdge("Manager", "Gardener", 2),
        SwarmEdge("Harbour owner", "Ledger owner", 3), SwarmEdge("Ledger owner", "Flake hunter", 5), SwarmEdge("Infrastructure", "Rollout agent", 12), SwarmEdge("Infrastructure", "DNS agent", 4),
        SwarmEdge("Infrastructure", "Backup checker", 3), SwarmEdge("Slop to Infrastructure messenger", "Harbour owner", 4), SwarmEdge("Slop to Infrastructure messenger", "Rollout agent", 4),
        SwarmEdge("Wellness", "Archivist", 3), SwarmEdge("Paper reader", "Benchmark runner", 6),
    )

    private fun box(name: String): SwarmBox {
        val radius = if (name == "Overseer") 22f else 13f
        val lines = ceil(name.length * 7f / 132f)

        return SwarmBox(name, names[name], max(min(name.length * 7f, 132f) / 2 + 4, radius), radius, radius + 4 + 17 * lines)
    }

    private fun shape(width: Float, height: Float, shown: Collection<String> = names.keys) = SwarmShape(shown.map(::box), edges.filter { it.a in shown && it.b in shown }, width, height)

    private fun settled(shape: SwarmShape, seed: Int = 7) = settleSwarm(reshapeSwarm(SwarmScene(), shape, seed))

    private fun distance(scene: SwarmScene, a: String, b: String) = hypot(scene.bodies.getValue(a).x - scene.bodies.getValue(b).x, scene.bodies.getValue(a).y - scene.bodies.getValue(b).y)

    private fun assertNoOverlap(scene: SwarmScene) {
        val boxes = scene.shape!!.boxes

        for ((index, a) in boxes.withIndex()) {
            for (b in boxes.drop(index + 1)) {
                val one = scene.bodies.getValue(a.id)
                val other = scene.bodies.getValue(b.id)
                val apart = abs(one.x - other.x) >= a.halfWidth + b.halfWidth || one.y + a.below <= other.y - b.above || other.y + b.below <= one.y - a.above

                assertTrue(apart, "${a.id} overlaps ${b.id} at ${scene.shape!!.width}: $one $other")
            }
        }
    }

    private fun onEveryViewport(check: (SwarmShape) -> Unit) = listOf(980f to 775f, 360f to 660f, 360f to 480f, 980f to 500f).forEach { (width, height) -> check(shape(width, height)) }

    @Test
    fun aSettledSwarmHasNoLabelOverAnotherLabelOrNode() = onEveryViewport { assertNoOverlap(settled(it)) }

    @Test
    fun everyAgentSettlesWithinFortyPercentOfTheViewportFromTheCentre() = onEveryViewport { shape ->
        val scene = settled(shape)

        for ((id, body) in scene.bodies) {
            assertTrue(abs(body.x) / shape.spread <= shape.width * 0.4f && abs(body.y) / shape.spread <= shape.height * 0.4f, "$id is at $body in ${shape.width} by ${shape.height}")
        }
    }

    @Test
    fun theFittedSwarmIsCentredAndFillsTheViewportUpToItsMargin() = onEveryViewport { shape ->
        val scene = settled(shape)
        val fit = fitSwarm(scene)
        val bounds = swarmBounds(scene, fit.scale)!!
        val width = bounds.right - bounds.left
        val height = bounds.bottom - bounds.top

        assertTrue(width <= shape.width - 64f && height <= shape.height - 64f, "$bounds in ${shape.width} by ${shape.height}")
        assertTrue(width > shape.width - 65f || height > shape.height - 65f, "$bounds in ${shape.width} by ${shape.height}")
        assertEquals(0f, bounds.left + bounds.right + 2 * fit.x, 0.01f)
        assertEquals(0f, bounds.top + bounds.bottom + 2 * fit.y, 0.01f)
    }

    @Test
    fun theSameSeedSettlesTheSameWay() {
        assertEquals(settled(shape(980f, 775f)), settled(shape(980f, 775f)))
    }

    @Test
    fun aSettledSwarmStaysStill() {
        val scene = settled(shape(980f, 775f))

        assertFalse(scene.moving)
        assertEquals(scene, stepSwarm(scene))
        assertEquals(scene, reshapeSwarm(scene, shape(980f, 775f)))
    }

    @Test
    fun agentsThatMessageSettleNearerOnAverageThanAgentsOfOtherGroupsThatNeverDo() = onEveryViewport { shape ->
        val scene = settled(shape)
        val messaging = edges.map { setOf(it.a, it.b) }.toSet()
        val grouped = names.filterValues { it != null }.keys.toList()
        val strangers = grouped.flatMapIndexed { index, a -> grouped.drop(index + 1).map { b -> a to b } }.filter { (a, b) -> names[a] != names[b] && setOf(a, b) !in messaging }
        val near = edges.map { distance(scene, it.a, it.b) }.average()
        val far = strangers.map { (a, b) -> distance(scene, a, b) }.average()

        assertTrue(near < far, "$near is not nearer than $far in ${shape.width} by ${shape.height}")
    }

    @Test
    fun aNewAgentEasesInBesideTheAgentItTalksToAndAStoppedOneEasesOut() {
        val without = settled(shape(980f, 775f, names.keys - "Benchmark runner"))
        val joining = stepSwarm(reshapeSwarm(without, shape(980f, 775f)))

        assertTrue(joining.bodies.getValue("Benchmark runner").presence in 0.01f..0.5f)
        assertTrue(distance(joining, "Benchmark runner", "Paper reader") < 160f)

        val joined = settleSwarm(joining)

        assertEquals(1f, joined.bodies.getValue("Benchmark runner").presence)
        assertNoOverlap(joined)

        val leaving = stepSwarm(reshapeSwarm(joined, shape(980f, 775f, names.keys - "Benchmark runner")))

        assertTrue(leaving.bodies.getValue("Benchmark runner").presence in 0.5f..0.99f)
        assertFalse("Benchmark runner" in settleSwarm(leaving).bodies)
    }

    @Test
    fun aHeldAgentStaysUnderThePointerWhileOthersReactAndSettlesBackOnRelease() {
        val scene = settled(shape(980f, 775f))
        val corner = SwarmPoint(-700f, -500f)
        val dragged = settleSwarm(holdSwarm(scene, "Manager", corner))

        assertEquals(corner, dragged.bodies.getValue("Manager").let { SwarmPoint(it.x, it.y) })
        assertTrue(dragged.bodies.getValue("Kestrel owner") != scene.bodies.getValue("Kestrel owner"))

        val released = settleSwarm(releaseSwarm(dragged))
        val back = released.bodies.getValue("Manager")

        assertTrue(abs(back.x) <= 980f * 0.4f && abs(back.y) <= 775f * 0.4f, "$back")
        assertNoOverlap(released)
    }

    private fun agent(id: String, group: String? = "g-slop") = SwarmAgent(id, "agent", id, groupId = group)

    private val swarm = Swarm(
        agents = listOf(agent("atlas"), agent("orion"), agent("willow"), agent("juniper", "g-infra"), agent("cedar", "g-infra")),
        edges = listOf(SwarmEdge("atlas", "orion", 40), SwarmEdge("juniper", "cedar", 30), SwarmEdge("orion", "willow", 1)),
    )

    @Test
    fun theGroupFilterKeepsTheOverseerAndMessengersOfTheChosenGroup() {
        val withSpecial = swarm.copy(
            agents = swarm.agents + SwarmAgent("ov", "overseer", "Overseer") + SwarmAgent("courier", "messenger", "Courier", connection = SwarmConnection("g-slop", "g-infra")) + SwarmAgent("bridge", "messenger", "Bridge", connection = SwarmConnection("g-slop", "g-home")),
            edges = swarm.edges + SwarmEdge("courier", "juniper", 2),
        )
        val shown = swarmIn(withSpecial, "g-infra")

        assertEquals(setOf("juniper", "cedar", "ov", "courier"), shown.agents.map { it.id }.toSet())
        assertEquals(setOf("juniper" to "cedar", "courier" to "juniper"), shown.edges.map { it.a to it.b }.toSet())
    }
}
