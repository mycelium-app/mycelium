package mycelium.state

import mycelium.api.AccessScope
import mycelium.api.ChatToolServer
import mycelium.api.CloudModels
import mycelium.api.EuModels
import mycelium.api.GroupLimits
import mycelium.api.LocalModels
import mycelium.api.ZdrModels

fun ChatToolServer.allows(scope: AccessScope): Boolean = when (scope.kind) {
    CloudModels -> !blocked.cloud
    ZdrModels -> !blocked.zdr
    EuModels -> !blocked.eu
    LocalModels -> !blocked.local
    else -> blocked.chosenGroups?.let { scope.groupId in it } ?: (scope.groupId !in blocked.groups)
}

fun ChatToolServer.allowsGroup(groupId: String?): Boolean = when (groupId) {
    null -> blocked.chosenGroups == null
    else -> allows(AccessScope(mycelium.api.GroupScope, groupId))
}

fun ChatToolServer.withAccess(scope: AccessScope, allowed: Boolean): ChatToolServer {
    val group = scope.groupId.orEmpty()
    val chosen = blocked.chosenGroups

    return when {
        scope.kind == CloudModels -> copy(blocked = blocked.copy(cloud = !allowed))
        scope.kind == ZdrModels -> copy(blocked = blocked.copy(zdr = !allowed))
        scope.kind == EuModels -> copy(blocked = blocked.copy(eu = !allowed))
        scope.kind == LocalModels -> copy(blocked = blocked.copy(local = !allowed))
        chosen != null -> copy(blocked = blocked.copy(chosenGroups = if (allowed) (chosen + group).distinct() else chosen - group))
        else -> copy(blocked = blocked.copy(groups = if (allowed) blocked.groups - group else (blocked.groups + group).distinct()))
    }
}

fun ChatToolServer.limitsIn(groupId: String): GroupLimits = blocked.limits.firstOrNull { it.groupId == groupId } ?: GroupLimits(groupId)

fun ChatToolServer.withLimits(limits: GroupLimits): ChatToolServer {
    val kept = blocked.limits.filter { it.groupId != limits.groupId }
    val changed = if (limits.limits.isEmpty() && limits.blockedTools.isEmpty()) kept else kept + limits

    return copy(blocked = blocked.copy(limits = changed))
}
