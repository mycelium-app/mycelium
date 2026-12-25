package mycelium.api

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class ModelChoice(
    val agent: String? = null,
    @SerialName("provider_id") val providerId: String? = null,
    val model: String? = null,
    val account: String? = null,
    @SerialName("any_model") val anyModel: Boolean = false,
)

@Serializable
data class Assistant(
    val id: String,
    val name: String,
    val description: String? = null,
    @SerialName("group_id") val groupId: String? = null,
    @SerialName("conversation_id") val conversationId: String? = null,
    val state: String = "idle",
    @SerialName("last_active_at") val lastActiveAt: String? = null,
    @SerialName("session_count") val sessionCount: Long = 0,
    @SerialName("pinned_at") val pinnedAt: String? = null,
    @SerialName("archived_at") val archivedAt: String? = null,
    val instructions: String? = null,
    @SerialName("instructions_layer") val instructionsLayer: String? = null,
    val secrets: List<AssistantSecret> = emptyList(),
    val backup: AssistantBackup? = null,
    val wakes: String? = null,
    @SerialName("builtin_key") val builtinKey: String? = null,
    val icon: String? = null,
    val colour: String? = null,
    @SerialName("enforce_todos") val enforceTodos: Boolean = false,
    @SerialName("avatar_sha256") val avatarSha256: String? = null,
    val duty: AssistantDuty? = null,
    @SerialName("created_at") val createdAt: String,
)

@Serializable
data class ActionInput(
    val name: String,
    val kind: String = "text",
    val options: List<String> = emptyList(),
    val required: Boolean = false,
    val default: String? = null,
)

@Serializable
data class AssistantAction(
    val id: String,
    @SerialName("assistant_id") val assistantId: String,
    val name: String,
    val prompt: String,
    val inputs: List<ActionInput> = emptyList(),
    val model: ModelChoice? = null,
    @SerialName("node_id") val nodeId: String? = null,
    val pinned: Boolean = false,
    val position: Int = 0,
    @SerialName("builtin_key") val builtinKey: String? = null,
)

@Serializable
data class SaveActionRequest(
    val name: String,
    val prompt: String,
    val inputs: List<ActionInput> = emptyList(),
    val model: ModelChoice? = null,
    @SerialName("node_id") val nodeId: String? = null,
    val pinned: Boolean = false,
)

@Serializable
data class RunActionRequest(val inputs: Map<String, String> = emptyMap())

@Serializable
data class ActionProposal(
    val id: String,
    @SerialName("assistant_id") val assistantId: String,
    @SerialName("conversation_id") val conversationId: String? = null,
    val name: String,
    val prompt: String,
    val inputs: List<ActionInput> = emptyList(),
    val reason: String = "",
    val pinned: Boolean = false,
    @SerialName("action_id") val actionId: String? = null,
    val before: SaveActionRequest? = null,
    val state: String,
    @SerialName("created_at") val createdAt: String,
)

@Serializable
data class AssistantChange(
    val id: String,
    @SerialName("conversation_id") val conversationId: String? = null,
    val kind: String,
    @SerialName("assistant_id") val assistantId: String? = null,
    val name: String,
    val description: String? = null,
    @SerialName("group_id") val groupId: String? = null,
    val instructions: String? = null,
    val state: String,
    @SerialName("created_at") val createdAt: String,
)

@Serializable
data class AssistantSession(val id: String, val title: String, @SerialName("started_at") val startedAt: String, val turns: Long = 0, val current: Boolean = false)

@Serializable
data class AssistantSecret(val name: String, val description: String? = null, val state: String, @SerialName("set_by") val setBy: String? = null)

@Serializable
data class PutAssistantSecretRequest(val value: String? = null, val description: String? = null)

@Serializable
data class AssistantFile(val path: String, val size: Long, @SerialName("updated_at") val updatedAt: String, @SerialName("backed_up") val backedUp: Boolean = false)

@Serializable
data class AssistantBackup(
    @SerialName("forge_id") val forgeId: String,
    val repository: String,
    val branch: String? = null,
    @SerialName("last_at") val lastAt: String? = null,
    @SerialName("last_commit") val lastCommit: String? = null,
    val error: String? = null,
)

@Serializable
data class SetAssistantBackupRequest(@SerialName("forge_id") val forgeId: String, val repository: String, val branch: String? = null)

@Serializable
data class CreateAssistantRequest(
    val name: String,
    val description: String? = null,
    @SerialName("group_id") val groupId: String? = null,
    val instructions: String? = null,
)

@Serializable
data class PatchAssistantRequest(
    val name: String? = null,
    val description: String? = null,
    @SerialName("group_id") val groupId: String? = null,
    @SerialName("clear_group") val clearGroup: Boolean = false,
    @SerialName("instructions_layer") val instructionsLayer: String? = null,
    val pinned: Boolean? = null,
    val archived: Boolean? = null,
    val icon: String? = null,
    @SerialName("clear_icon") val clearIcon: Boolean = false,
    val colour: String? = null,
    @SerialName("clear_colour") val clearColour: Boolean = false,
    @SerialName("enforce_todos") val enforceTodos: Boolean? = null,
)

@Serializable
data class MentionTrigger(
    val id: String,
    val integration: String = "discord",
    val position: Int = 0,
    @SerialName("server_id") val serverId: String? = null,
    @SerialName("guild_id") val guildId: String? = null,
    @SerialName("guild_name") val guildName: String? = null,
    @SerialName("assistant_id") val assistantId: String? = null,
    @SerialName("project_id") val projectId: String? = null,
    val agent: String? = null,
    val channels: List<String> = emptyList(),
    val senders: List<String> = emptyList(),
    @SerialName("sender_names") val senderNames: List<String> = emptyList(),
    @SerialName("created_at") val createdAt: String,
)

@Serializable
data class SaveMentionTriggerRequest(
    val integration: String,
    @SerialName("server_id") val serverId: String? = null,
    @SerialName("guild_id") val guildId: String? = null,
    @SerialName("guild_name") val guildName: String? = null,
    @SerialName("assistant_id") val assistantId: String? = null,
    @SerialName("project_id") val projectId: String? = null,
    val agent: String? = null,
    val channels: List<String> = emptyList(),
    val senders: List<String> = emptyList(),
    @SerialName("sender_names") val senderNames: List<String> = emptyList(),
)

@Serializable
data class OrderMentionTriggersRequest(val integration: String, val ids: List<String>)

@Serializable
data class MentionPlace(val id: String, val name: String, @SerialName("server_id") val serverId: String)

@Serializable
data class MentionPerson(val id: String, val name: String)

@Serializable
data class AssistantDuty(
    val state: String,
    val paused: Boolean = false,
    @SerialName("sleep_until") val sleepUntil: String? = null,
    val activity: String? = null,
)

@Serializable
data class Duty(
    val text: String,
    val role: String? = null,
    val state: String,
    val paused: Boolean = false,
    @SerialName("sleep_until") val sleepUntil: String? = null,
    val reason: String? = null,
    @SerialName("wake_every_seconds") val wakeEverySeconds: Int,
    @SerialName("five_hour_limit") val fiveHourLimit: Double,
    @SerialName("weekly_limit") val weeklyLimit: Double,
    @SerialName("daily_token_cap") val dailyTokenCap: Long,
    @SerialName("wake_on") val wakeOn: List<String> = emptyList(),
    @SerialName("project_ids") val projectIds: List<String> = emptyList(),
    @SerialName("branch_prefix") val branchPrefix: String? = null,
    @SerialName("comment_write_up") val commentWriteUp: Boolean = true,
    @SerialName("post_digest") val postDigest: Boolean = true,
    @SerialName("tokens_today") val tokensToday: Long = 0,
)

@Serializable
data class PutDutyRequest(
    val text: String,
    val role: String? = null,
    @SerialName("wake_every_seconds") val wakeEverySeconds: Int? = null,
    @SerialName("five_hour_limit") val fiveHourLimit: Double? = null,
    @SerialName("weekly_limit") val weeklyLimit: Double? = null,
    @SerialName("daily_token_cap") val dailyTokenCap: Long? = null,
    @SerialName("wake_on") val wakeOn: List<String>? = null,
    @SerialName("project_ids") val projectIds: List<String>? = null,
    @SerialName("branch_prefix") val branchPrefix: String? = null,
    @SerialName("comment_write_up") val commentWriteUp: Boolean? = null,
    @SerialName("post_digest") val postDigest: Boolean? = null,
)

@Serializable
data class DutyResult(
    @SerialName("issue_id") val issueId: String,
    val number: Long,
    val title: String,
    val project: String? = null,
    val branch: String? = null,
    val state: String,
    val summary: String,
    @SerialName("write_up") val writeUp: String? = null,
    @SerialName("write_up_entry_id") val writeUpEntryId: String? = null,
    @SerialName("updated_at") val updatedAt: String,
)

@Serializable
data class PickUpRequest(val agent: String)

@Serializable
data class TeamRole(
    val name: String,
    val path: String,
    val description: String? = null,
    val duty: String? = null,
    @SerialName("wake_on") val wakeOn: List<String>? = null,
    @SerialName("wake_every_seconds") val wakeEverySeconds: Int? = null,
    @SerialName("five_hour_limit") val fiveHourLimit: Double? = null,
    @SerialName("weekly_limit") val weeklyLimit: Double? = null,
    @SerialName("daily_token_cap") val dailyTokenCap: Long? = null,
    @SerialName("branch_prefix") val branchPrefix: String? = null,
    @SerialName("comment_write_up") val commentWriteUp: Boolean? = null,
    @SerialName("post_digest") val postDigest: Boolean? = null,
)

@Serializable
data class OutlineAccount(val id: String, val name: String)

@Serializable
data class RolesLocation(
    @SerialName("integration_id") val integrationId: String,
    @SerialName("collection_id") val collectionId: String,
    @SerialName("integration_name") val integrationName: String = "",
    @SerialName("collection_name") val collectionName: String = "",
)

@Serializable
data class PutRolesLocation(@SerialName("integration_id") val integrationId: String, @SerialName("collection_id") val collectionId: String)
