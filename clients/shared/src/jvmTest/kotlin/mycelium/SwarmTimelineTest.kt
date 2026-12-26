package mycelium

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import kotlin.time.Instant
import mycelium.api.SwarmEvent
import mycelium.api.SwarmGroup
import mycelium.api.SwarmHistory
import mycelium.api.SwarmMessage
import mycelium.api.SwarmPastAgent
import mycelium.api.SwarmPastSubagent
import mycelium.api.SwarmPost
import mycelium.api.SwarmTurn
import mycelium.state.HalfHour
import mycelium.state.SwarmTimeline
import mycelium.state.SwarmTrack
import mycelium.state.swarmHistoryIn
import mycelium.state.swarmTrack
import mycelium.state.swarmTrackLabels

class SwarmTimelineTest {
    private fun iso(time: String) = "2026-12-${if (time.length > 5) time else "24T$time"}:00Z"

    private fun at(time: String) = Instant.parse(iso(time)).toEpochMilliseconds()

    private fun agent(id: String, group: String? = "slop", assistant: Boolean = false, kind: String = "agent") = SwarmPastAgent(id, kind, id, group, conversationId = id, assistantId = id.takeIf { assistant }, createdAt = iso("01T00:00"))

    private fun event(time: String, agent: String, kind: String, manager: String? = null) = SwarmEvent(agent, kind, manager, iso(time))

    private fun post(time: String, group: String? = "slop") = SwarmPost(time, "agent", "Sam", groupId = group, text = "Done", createdAt = iso(time))

    private fun history(vararg agents: SwarmPastAgent, events: List<SwarmEvent> = emptyList(), messages: List<SwarmMessage> = emptyList(), turns: List<SwarmTurn> = emptyList(), posts: List<SwarmPost> = emptyList(), subagents: List<SwarmPastSubagent> = emptyList(), until: String = "18:00") =
        SwarmHistory(iso("06:00"), iso(until), agents.toList(), subagents, listOf(SwarmGroup("slop", "Slop"), SwarmGroup("infra", "Infrastructure")), events, posts, messages, turns)

    private fun SwarmTimeline.agentsAt(time: String) = swarmAt(at(time)).agents.map { it.id }

    private fun SwarmTimeline.statusAt(time: String) = swarmAt(at(time)).agents.single().status

    @Test
    fun anAgentIsInTheGraphFromItsStartUntilItIsArchivedFlaggedOrTakenOver() {
        for ((hides, shows) in listOf("archive" to "restore", "flag" to "unflag", "leave" to "manage")) {
            val timeline = SwarmTimeline(history(agent("lead", assistant = true), agent("atlas"), events = listOf(event("08:00", "atlas", "start", "lead"), event("10:00", "atlas", hides), event("12:00", "atlas", shows, "lead".takeIf { shows == "manage" }))))

            assertEquals(listOf("lead"), timeline.agentsAt("07:59"), hides)
            assertEquals(listOf("lead", "atlas"), timeline.agentsAt("08:00"), hides)
            assertEquals(listOf("lead"), timeline.agentsAt("10:00"), hides)
            assertEquals(listOf("lead", "atlas"), timeline.agentsAt("12:00"), hides)
        }
    }

    @Test
    fun anAgentHangsFromTheManagerItHadAtThatMoment() {
        val timeline = SwarmTimeline(history(agent("lead", assistant = true), agent("orion", assistant = true), agent("atlas"), events = listOf(event("08:00", "atlas", "start", "lead"), event("10:00", "atlas", "manage", "orion"))))

        assertEquals(listOf("atlas" to "lead"), timeline.swarmAt(at("09:00")).edges.map { it.a to it.b })
        assertEquals(listOf("atlas" to "orion"), timeline.swarmAt(at("10:00")).edges.map { it.a to it.b })
    }

    @Test
    fun aChatIsNotInTheGraphBeforeItIsManagedThoughItWorksAndMessagesAnAgent() {
        val timeline = SwarmTimeline(history(agent("lead", assistant = true), agent("atlas"), events = listOf(event("14:00", "atlas", "manage", "lead"), event("16:00", "atlas", "leave")), turns = listOf(SwarmTurn("atlas", iso("08:00"), iso("17:00"))), messages = listOf(SwarmMessage("m1", "atlas", "lead", iso("12:00")))))

        assertEquals(listOf(false, false, true, false), listOf("08:30", "12:30", "14:00", "16:00").map { "atlas" in timeline.agentsAt(it) })
        assertEquals(emptyList(), timeline.swarmAt(at("12:30")).edges)
    }

    @Test
    fun anAgentWithADutyOrTheMessengersRoleStaysInTheGraphAfterThePersonTakesItOver() {
        val timeline = SwarmTimeline(history(agent("lead", assistant = true), agent("atlas").copy(roleSince = iso("10:00")), events = listOf(event("08:00", "atlas", "manage", "lead"), event("09:00", "atlas", "leave"), event("12:00", "atlas", "flag"), event("14:00", "atlas", "archive"))))

        assertEquals(listOf(true, false, true, true, false), listOf("08:00", "09:00", "10:00", "12:00", "14:00").map { "atlas" in timeline.agentsAt(it) })
    }

    @Test
    fun anAgentWorksDuringItsTurnsAtTheTurnsTokenRateAndPausesInBetween() {
        val timeline = SwarmTimeline(history(agent("lead", assistant = true), events = listOf(event("10:00", "lead", "pause"), event("11:00", "lead", "resume")), turns = listOf(SwarmTurn("lead", iso("08:00"), iso("08:10"), 5_000), SwarmTurn("lead", iso("17:00")))))

        assertEquals(listOf("idle", "working", "idle", "paused", "idle", "working"), listOf("07:00", "08:05", "08:10", "10:30", "11:00", "18:00").map { timeline.statusAt(it) })
        assertEquals(mapOf("lead" to 500L), timeline.tokensAMinuteAt(at("08:05")))
        assertEquals(emptyMap(), timeline.tokensAMinuteAt(at("08:10")))
    }

    @Test
    fun anEdgeCountsTheMessagesOfTheDayBeforeAndNamesTheThreeNewest() {
        val messages = listOf("08:00", "09:00", "10:00", "23:00", "25T01:00").mapIndexed { index, time -> SwarmMessage("m$index", if (index % 2 == 0) "lead" else "orion", if (index % 2 == 0) "orion" else "lead", iso(time)) }
        val timeline = SwarmTimeline(history(agent("lead", assistant = true), agent("orion", assistant = true), messages = messages, until = "25T18:00"))
        val edge = timeline.swarmAt(at("25T08:30")).edges.single()

        assertEquals(4L to 1L, edge.messages to edge.today)
        assertEquals(listOf("m4" to "lead", "m3" to "orion", "m2" to "lead"), edge.latest.map { it.id to it.from })
        assertEquals(1L, timeline.swarmAt(at("25T08:30")).messagesToday)
    }

    @Test
    fun aWorkflowStepOrbitsItsAgentUntilADayAfterTheWorkflowEnds() {
        val timeline = SwarmTimeline(history(agent("lead", assistant = true), subagents = listOf(SwarmPastSubagent("step", "lead", "Read", iso("08:00"), iso("09:00"))), until = "25T18:00"))

        assertEquals(listOf(0, 1, 1, 0), listOf("07:00", "08:00", "25T08:59", "25T09:00").map { timeline.swarmAt(at(it)).subagents.size })
    }

    @Test
    fun theArrowsStepBetweenEventsMessagesAndPostsAndStopAtEachEnd() {
        val timeline = SwarmTimeline(history(agent("lead", assistant = true), agent("orion", assistant = true), events = listOf(event("08:00", "lead", "pause")), messages = listOf(SwarmMessage("m1", "lead", "orion", iso("09:00"))), posts = listOf(post("10:00"))))

        assertEquals(listOf("06:00", "08:00", "09:00", "10:00", "18:00", "18:00").map(::at), generateSequence(timeline.from) { timeline.momentAfter(it) }.take(6).toList())
        assertEquals(listOf("18:00", "10:00", "09:00", "08:00", "06:00", "06:00").map(::at), generateSequence(timeline.until) { timeline.momentBefore(it) }.take(6).toList())
    }

    @Test
    fun aHalfHourCountsItsTurnsMessagesPostsAndEventsByGroup() {
        val timeline = SwarmTimeline(history(agent("lead", assistant = true), agent("rollout", "infra", assistant = true), agent("overseer", null, assistant = true, kind = "overseer"), turns = listOf(SwarmTurn("lead", iso("06:10"), iso("06:40"))), messages = listOf(SwarmMessage("m1", "rollout", "lead", iso("06:35"))), posts = listOf(post("06:05", null))))

        assertEquals(listOf(mapOf(null to 1, "slop" to 1), mapOf("slop" to 1, "infra" to 1)), timeline.spans(HalfHour).take(2).map { it.activity })
    }

    @Test
    fun twoQuietHoursFoldIntoOneGapThatPlaybackSkipsAndAShorterLullStaysABar() {
        val timeline = SwarmTimeline(history(agent("lead", assistant = true), posts = listOf("06:00", "07:30", "10:00", "17:45").map { post(it) }))
        val spans = timeline.spans(HalfHour)

        assertEquals(listOf(at("08:00") to at("10:00"), at("10:30") to at("17:30")), spans.filter { it.quiet }.map { it.start to it.end })
        assertEquals(at("06:40"), timeline.played(at("06:30"), 600_000))
        assertEquals(at("10:00"), timeline.played(at("07:59"), 120_000))
        assertEquals(at("10:00"), timeline.played(at("09:00"), 1))
        assertEquals(at("18:00"), timeline.played(at("17:59"), 120_000))
        assertEquals(30 * 60_000L, timeline.playingTime(at("07:30"), at("10:00")))
    }

    private val busy = SwarmTimeline(history(agent("lead", assistant = true), turns = listOf(SwarmTurn("lead", iso("06:00"), iso("08:00")), SwarmTurn("lead", iso("14:00")))))

    @Test
    fun everyPlaceOnTheTrackIsTheMomentDrawnThere() {
        val track = swarmTrack(busy, 800f)

        for (time in listOf("06:00", "07:15", "10:00", "14:00", "17:59")) {
            assertEquals(at(time).toDouble(), track.timeAt(track.positionOf(at(time))).toDouble(), 2_000.0, time)
        }

        assertEquals(at("06:00"), track.timeAt(-20f))
        assertEquals(at("18:00"), track.timeAt(900f))
    }

    @Test
    fun aLongHistoryTakesWiderStepsSoItsBarsStayVisible() {
        val year = SwarmTimeline(history(agent("lead", assistant = true), turns = listOf(SwarmTurn("lead", iso("06:00"))), until = "31T18:00"))

        assertEquals(HalfHour, swarmTrack(busy, 328f).spans.first().let { it.end - it.start })
        assertTrue(swarmTrack(year, 328f).barWidth >= 3f)
        assertEquals(at("31T18:00").toDouble(), swarmTrack(year, 328f).let { it.timeAt(it.positionOf(at("31T18:00"))) }.toDouble(), 60_000.0)
    }

    @Test
    fun theTrackIsLabelledWithItsEndsItsQuietStretchesDaysAndHours() {
        val timeline = SwarmTimeline(history(agent("lead", assistant = true), turns = listOf(SwarmTurn("lead", iso("06:00"), iso("08:00")), SwarmTurn("lead", iso("14:30"))), until = "25T20:00"))

        assertEquals(listOf("24 Dec", "20:00 UTC", "6.5 h quiet", "25 Dec", "25T12:00".takeLast(5), "18:00", "06:00", "18:00"), swarmTrackLabels(timeline, SwarmTrack(timeline.spans(HalfHour), 800f)).map { it.text })
    }

    @Test
    fun aGroupFilterLeavesOnlyThatGroupsHistoryAndTheOverseer() {
        val all = history(agent("lead", assistant = true), agent("rollout", "infra", assistant = true), agent("overseer", null, assistant = true, kind = "overseer"), messages = listOf(SwarmMessage("m1", "rollout", "lead", iso("08:00")), SwarmMessage("m2", "lead", "overseer", iso("09:00"))), posts = listOf(post("08:00"), post("09:00", "infra")))
        val slop = swarmHistoryIn(all, "slop")

        assertEquals(listOf("lead", "overseer"), slop.agents.map { it.id })
        assertEquals(listOf("m2"), slop.messages.map { it.id })
        assertEquals(listOf("slop"), slop.posts.map { it.groupId })
    }
}
