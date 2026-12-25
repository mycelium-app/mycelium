package mycelium.api

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

const val SyncMegabyteBytes = 1024L * 1024
const val DefaultSyncLimitBytes = 64 * SyncMegabyteBytes

@Serializable
data class DirectoryEntry(val name: String, val path: String, val repository: Boolean = false)

@Serializable
data class Directories(val root: String, val path: String, val parent: String? = null, val directories: List<DirectoryEntry> = emptyList(), val truncated: Boolean = false)

@Serializable
data class CheckoutProjectRequest(
    @SerialName("node_id") val nodeId: String,
    val path: String? = null,
    @SerialName("new_folder") val newFolder: String? = null,
)

@Serializable
data class ProjectCheckout(
    val id: String = "",
    @SerialName("node_id") val nodeId: String,
    val path: String,
    @SerialName("created_at") val createdAt: String = "",
)

@Serializable
data class Project(
    val id: String,
    @SerialName("node_id") val nodeId: String,
    val name: String,
    val path: String,
    @SerialName("forge_id") val forgeId: String? = null,
    val repository: String? = null,
    @SerialName("created_at") val createdAt: String,
    @SerialName("group_id") val groupId: String? = null,
    val icon: String? = null,
    @SerialName("avatar_sha256") val avatarSha256: String? = null,
    @SerialName("test_command") val testCommand: String? = null,
    @SerialName("sync_limit_bytes") val syncLimitBytes: Long = DefaultSyncLimitBytes,
    @SerialName("sync_left_out") val syncLeftOut: List<String> = emptyList(),
    val checkouts: List<ProjectCheckout> = emptyList(),
    @SerialName("archived_at") val archivedAt: String? = null,
) {
    val places: List<ProjectCheckout> get() = checkouts.ifEmpty { listOf(ProjectCheckout(id, nodeId, path, createdAt)) }
}

@Serializable
data class PatchProjectRequest(
    @SerialName("group_id") val groupId: String? = null,
    val icon: String? = null,
    @SerialName("clear_icon") val clearIcon: Boolean = false,
    @SerialName("test_command") val testCommand: String? = null,
    val archived: Boolean? = null,
    @SerialName("sync_limit_bytes") val syncLimitBytes: Long? = null,
    @SerialName("sync_left_out") val syncLeftOut: List<String>? = null,
)

@Serializable
data class Group(
    val id: String,
    val name: String,
    val folders: List<GroupFolder> = emptyList(),
    @SerialName("created_at") val createdAt: String,
    val hours: Hours = AlwaysOpenHours,
    @SerialName("open_now") val openNow: Boolean = true,
    @SerialName("closes_at") val closesAt: String? = null,
    @SerialName("opens_at") val opensAt: String? = null,
    @SerialName("opened_until") val openedUntil: String? = null,
    val icon: String? = null,
    @SerialName("builtin_key") val builtinKey: String? = null,
)

@Serializable
data class GroupFolder(val id: String, @SerialName("node_id") val nodeId: String? = null, val prefix: String)

@Serializable
data class GroupFolderRequest(val prefix: String, @SerialName("node_id") val nodeId: String? = null)

@Serializable
data class GroupRequest(val name: String, val icon: String? = null)

@Serializable
data class CreateProjectRequest(
    @SerialName("node_id") val nodeId: String,
    @SerialName("forge_id") val forgeId: String? = null,
    val repository: String? = null,
    val path: String? = null,
    @SerialName("new_repository") val newRepository: Boolean = false,
    @SerialName("new_folder") val newFolder: String? = null,
    @SerialName("group_id") val groupId: String? = null,
)

@Serializable
data class CreateDirectoryRequest(val path: String, val name: String)

@Serializable
data class ExistingWorktree(val path: String, val branch: String? = null, val head: String = "")
