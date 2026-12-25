package mycelium.state

import kotlin.time.Instant
import mycelium.api.Swarm
import mycelium.api.SwarmAgent
import mycelium.api.SwarmGroup
import mycelium.api.SwarmPost

const val OverseerKind = "overseer"
const val MessengerKind = "messenger"

fun swarmAgentsIn(swarm: Swarm, filter: String): List<SwarmAgent> = swarm.agents.filter { agent ->
    when {
        agent.kind == OverseerKind -> true
        agent.connection != null -> inGroup(agent.connection.aGroup, filter) || inGroup(agent.connection.bGroup, filter)
        else -> inGroup(agent.groupId, filter)
    }
}

fun swarmIn(swarm: Swarm, filter: String): Swarm {
    val agents = swarmAgentsIn(swarm, filter)
    val ids = agents.map { it.id }.toSet()

    return swarm.copy(
        agents = agents,
        edges = swarm.edges.filter { it.a in ids && it.b in ids },
        subagents = swarm.subagents.filter { it.parentId in ids },
    )
}

fun swarmPostsIn(posts: List<SwarmPost>, filter: String): List<SwarmPost> = posts.filter { it.authorKind == "person" || it.groupId == null || inGroup(it.groupId, filter) }

fun swarmSummary(shown: Swarm): String {
    val agents = shown.agents.size
    val groups = shown.agents.filter { it.kind != OverseerKind }.mapNotNull { it.groupId }.toSet().size

    return "${plural(agents, "agent")} · ${plural(groups, "group")} · ${plural(shown.messagesToday.toInt(), "message")} today"
}

fun swarmEnabledGroups(swarm: Swarm): List<SwarmGroup> = swarm.groups.filter { swarm.enabledGroups?.contains(it.id) != false }

fun newAgentGroup(swarm: Swarm, filter: String): String? {
    val enabled = swarmEnabledGroups(swarm)
    val picked = chosenGroups(filter)

    return (enabled.firstOrNull { it.id in picked } ?: enabled.firstOrNull())?.id
}

fun swarmGroupOrder(swarm: Swarm): List<String> = swarm.groups.map { it.id }

fun utcClock(iso: String): String = runCatching { Instant.parse(iso).toString().substring(11, 16) }.getOrElse { iso.take(16).takeLast(5) }

fun swarmAgentPlace(agent: SwarmAgent, groupNames: Map<String, String>): String = when {
    agent.kind == OverseerKind -> "Swarm"
    agent.connection != null -> "${groupNames[agent.connection.aGroup] ?: "No group"} to ${groupNames[agent.connection.bGroup] ?: "No group"}"
    else -> listOfNotNull(agent.groupId?.let { groupNames[it] } ?: "No group", agent.projectName).joinToString(" · ")
}

fun swarmPostPlace(post: SwarmPost): String = listOfNotNull(post.groupName ?: if (post.authorKind == "person") null else "Swarm", post.projectName).joinToString(" · ")

fun stoppable(agent: SwarmAgent): Boolean = agent.status in setOf("working", "sleeping", "waiting")
