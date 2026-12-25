package mycelium.state

import mycelium.api.NodeSummary

fun shortVersion(id: String): String = id.take(7)

fun heldVersion(node: NodeSummary): String = node.instructionsRevision?.let(::shortVersion) ?: "Nothing yet"

fun olderSessions(node: NodeSummary): String = when {
    !node.online -> "Offline, catches up on reconnect"
    node.sessionsOnOlderInstructions == 0 -> "None"
    node.sessionsOnOlderInstructions == 1 -> "1, updates on its next message"
    else -> "${node.sessionsOnOlderInstructions}, update on their next message"
}
