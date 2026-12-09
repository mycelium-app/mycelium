package mycelium.state

import mycelium.api.AccessScope
import mycelium.api.ChatToolServer
import mycelium.api.CloudModels
import mycelium.api.LocalModels

fun ChatToolServer.allows(scope: AccessScope): Boolean = when (scope.kind) {
    CloudModels -> !blocked.cloud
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
        scope.kind == LocalModels -> copy(blocked = blocked.copy(local = !allowed))
        chosen != null -> copy(blocked = blocked.copy(chosenGroups = if (allowed) (chosen + group).distinct() else chosen - group))
        else -> copy(blocked = blocked.copy(groups = if (allowed) blocked.groups - group else (blocked.groups + group).distinct()))
    }
}
