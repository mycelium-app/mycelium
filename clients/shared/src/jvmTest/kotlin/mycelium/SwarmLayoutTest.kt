package mycelium

import kotlin.math.hypot
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import mycelium.api.Swarm
import mycelium.api.SwarmAgent
import mycelium.api.SwarmConnection
import mycelium.api.SwarmEdge
import mycelium.state.SwarmPoint
import mycelium.state.swarmIn
import mycelium.state.swarmLayout

class SwarmLayoutTest {
    private fun agent(id: String, group: String? = "g-slop") = SwarmAgent(id, "agent", id, groupId = group)

    private val swarm = Swarm(
        agents = listOf(agent("atlas"), agent("orion"), agent("willow"), agent("juniper", "g-infra"), agent("cedar", "g-infra")),
        edges = listOf(SwarmEdge("atlas", "orion", 40), SwarmEdge("juniper", "cedar", 30), SwarmEdge("orion", "willow", 1)),
    )

    private fun distance(a: SwarmPoint, b: SwarmPoint) = hypot(a.x - b.x, a.y - b.y)

    @Test
    fun agentsThatMessageMostSettleNearerThanAgentsThatNeverDo() {
        val laid = swarmLayout(swarm, emptyMap())

        assertTrue(distance(laid.getValue("atlas"), laid.getValue("orion")) < distance(laid.getValue("atlas"), laid.getValue("cedar")))
        assertTrue(distance(laid.getValue("juniper"), laid.getValue("cedar")) < distance(laid.getValue("juniper"), laid.getValue("willow")))
    }

    @Test
    fun theSameSwarmLaysOutTheSameWayEveryTime() {
        assertEquals(swarmLayout(swarm, emptyMap()), swarmLayout(swarm, emptyMap()))
    }

    @Test
    fun savedPositionsStayPutWhenTheSwarmUpdates() {
        val first = swarmLayout(swarm, emptyMap())
        val busier = swarm.copy(edges = swarm.edges.map { it.copy(messages = it.messages * 3) })

        assertEquals(first, swarmLayout(busier, first))
    }

    @Test
    fun aNewAgentJoinsWithoutMovingTheOthers() {
        val first = swarmLayout(swarm, emptyMap())
        val grown = swarm.copy(agents = swarm.agents + agent("birch"), edges = swarm.edges + SwarmEdge("birch", "atlas", 5))
        val next = swarmLayout(grown, first)

        for ((id, point) in first) {
            assertEquals(point, next.getValue(id))
        }

        assertTrue(distance(next.getValue("birch"), next.getValue("atlas")) < distance(next.getValue("birch"), next.getValue("cedar")))
    }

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
