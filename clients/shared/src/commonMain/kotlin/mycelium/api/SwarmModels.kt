package mycelium.api

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class Swarm(
    val agents: List<SwarmAgent> = emptyList(),
    val subagents: List<SwarmSubagent> = emptyList(),
    val edges: List<SwarmEdge> = emptyList(),
    val groups: List<SwarmGroup> = emptyList(),
    @SerialName("messages_today") val messagesToday: Long = 0,
    @SerialName("overseer_id") val overseerId: String? = null,
    val cap: SwarmCap? = null,
)

@Serializable
data class SwarmAgent(
    val id: String,
    val kind: String,
    val name: String,
    @SerialName("group_id") val groupId: String? = null,
    @SerialName("project_id") val projectId: String? = null,
    @SerialName("project_name") val projectName: String? = null,
    @SerialName("conversation_id") val conversationId: String? = null,
    val status: String = "idle",
    val doing: String? = null,
    @SerialName("assistant_id") val assistantId: String? = null,
    val connection: SwarmConnection? = null,
)

@Serializable
data class SwarmConnection(
    @SerialName("a_group") val aGroup: String,
    @SerialName("b_group") val bGroup: String,
)

@Serializable
data class SwarmSubagent(
    val id: String,
    @SerialName("parent_id") val parentId: String,
    val title: String = "",
    val status: String = "idle",
)

@Serializable
data class SwarmEdge(val a: String, val b: String, val messages: Long)

@Serializable
data class SwarmGroup(val id: String, val name: String, val colour: String? = null)

@Serializable
data class SwarmCap(
    @SerialName("daily_tokens") val dailyTokens: Long,
    @SerialName("used_today") val usedToday: Long,
)

@Serializable
data class SwarmPost(
    val id: String,
    @SerialName("author_kind") val authorKind: String,
    @SerialName("author_name") val authorName: String,
    @SerialName("assistant_id") val assistantId: String? = null,
    @SerialName("conversation_id") val conversationId: String? = null,
    @SerialName("group_id") val groupId: String? = null,
    @SerialName("group_name") val groupName: String? = null,
    @SerialName("project_id") val projectId: String? = null,
    @SerialName("project_name") val projectName: String? = null,
    val text: String,
    @SerialName("created_at") val createdAt: String,
)

@Serializable
data class NewSwarmPost(
    val text: String,
    @SerialName("group_id") val groupId: String? = null,
)

@Serializable
data class SwarmSettings(@SerialName("daily_token_cap") val dailyTokenCap: Long)
