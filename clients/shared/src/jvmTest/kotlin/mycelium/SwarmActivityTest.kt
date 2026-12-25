package mycelium

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.time.Duration.Companion.minutes
import kotlin.time.Duration.Companion.seconds
import kotlin.time.Instant
import mycelium.api.SwarmEdge
import mycelium.api.SwarmEdgeMessage
import mycelium.api.SwarmRunner
import mycelium.api.SwarmUsage
import mycelium.api.SwarmUsageRow
import mycelium.state.SwarmTraffic
import mycelium.state.advanceSwarmTraffic
import mycelium.state.receiveSwarmMessages
import mycelium.state.swarmBusiestLine
import mycelium.state.swarmEdgeOpacity
import mycelium.state.swarmLastMessageLine
import mycelium.state.swarmTokensAMinute
import mycelium.state.swarmWritingLine

class SwarmActivityTest {
    private val now = Instant.parse("2026-12-24T20:30:00Z")
    private val names = mapOf("atlas" to "Atlas owner", "orion" to "Orion owner", "willow" to "Willow owner")

    private fun message(id: String, from: String, at: Instant) = SwarmEdgeMessage(id, from, at.toString())

    private fun edge(vararg latest: SwarmEdgeMessage, b: String = "orion", today: Long = 0) = SwarmEdge("atlas", b, 14, today, latest.toList())

    private val quiet = edge(message("m1", "atlas", now - 60.seconds))
    private val opened = receiveSwarmMessages(SwarmTraffic(), listOf(quiet))

    @Test
    fun messagesFromBeforeTheGraphOpenedSendNoDot() {
        assertFalse(opened.moving)
    }

    @Test
    fun aNewMessageSendsOneDotAlongItsEdgeFromTheSenderToTheReceiver() {
        val traffic = receiveSwarmMessages(opened, listOf(edge(message("m2", "orion", now)), edge(b = "willow")))

        assertEquals(listOf("atlas" to "orion"), traffic.dots.map { it.link })
        assertEquals(1f, traffic.dots.single().along)
        assertEquals(0.25f, advanceSwarmTraffic(traffic, 600f).dots.single().along, 0.001f)
        assertFalse(advanceSwarmTraffic(traffic, 800f).moving)
    }

    @Test
    fun theSameMessageReadAgainSendsNoSecondDot() {
        val latest = listOf(edge(message("m2", "atlas", now)))
        val arrived = advanceSwarmTraffic(receiveSwarmMessages(opened, latest), 800f)

        assertFalse(receiveSwarmMessages(arrived, latest).moving)
    }

    @Test
    fun anEdgeHoldsAtMostThreeDotsAndDropsTheRest() {
        val first = receiveSwarmMessages(opened, listOf(edge(message("m2", "atlas", now), message("m3", "atlas", now + 1.seconds))))
        var traffic = receiveSwarmMessages(first, listOf(edge(message("m4", "atlas", now + 2.seconds), message("m5", "atlas", now + 3.seconds))))
        var sent = 0

        while (traffic.moving) {
            traffic = advanceSwarmTraffic(traffic, 800f)
            sent += 1
        }

        assertEquals(3, sent)
    }

    @Test
    fun anEdgeFadesFromFullToRestingOverFiveMinutes() {
        val edge = edge(message("m1", "atlas", now))

        assertEquals(1f, swarmEdgeOpacity(edge, 0.4f, now))
        assertEquals(0.7f, swarmEdgeOpacity(edge, 0.4f, now + 2.5.minutes), 0.001f)
        assertEquals(0.4f, swarmEdgeOpacity(edge, 0.4f, now + 5.minutes), 0.001f)
        assertEquals(0.4f, swarmEdgeOpacity(edge(), 0.4f, now))
    }

    @Test
    fun onlyAnAgentThatWroteInTheLastMinuteHasATokenRate() {
        fun row(id: String, tokens: Long) = SwarmUsageRow(id, "c-$id", id, "agent", runner = SwarmRunner("claude", label = "Claude"), tokensPerMinute = tokens)

        assertEquals(mapOf("atlas" to 1_240L), swarmTokensAMinute(SwarmUsage(rows = listOf(row("atlas", 1_240), row("orion", 0)))))
    }

    @Test
    fun theCardSaysHowFastAnAgentWritesAndWhoItTalksTo() {
        val edges = listOf(edge(message("m1", "atlas", now - 20.seconds), today = 41), edge(message("m2", "willow", now - 90.seconds), b = "willow", today = 3))

        assertEquals("Writing, 1,240 tokens a minute", swarmWritingLine("working", 1_240))
        assertEquals("Writing", swarmWritingLine("working", null))
        assertEquals("Idle", swarmWritingLine("sleeping", null))
        assertEquals("Last message 20 s ago, to Orion owner", swarmLastMessageLine("atlas", edges, names, now))
        assertEquals("Last message 20 s ago, from Atlas owner", swarmLastMessageLine("orion", edges, names, now))
        assertEquals("Busiest link: Orion owner, 41 today", swarmBusiestLine("atlas", edges, names))
        assertNull(swarmLastMessageLine("cedar", edges, names, now))
    }
}
