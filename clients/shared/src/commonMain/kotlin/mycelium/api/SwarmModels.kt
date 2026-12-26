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
    @SerialName("enabled_groups") val enabledGroups: List<String>? = null,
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
    @SerialName("on_duty") val onDuty: Boolean = false,
    @SerialName("last_run_failed") val lastRunFailed: Boolean = false,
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
data class SwarmEdge(val a: String, val b: String, val messages: Long, val today: Long = 0, val latest: List<SwarmEdgeMessage> = emptyList())

@Serializable
data class SwarmEdgeMessage(val id: String, val from: String, val at: String)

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
data class SwarmSettings(
    @SerialName("daily_token_cap") val dailyTokenCap: Long,
    @SerialName("five_hour_limit") val fiveHourLimit: Double? = null,
    @SerialName("weekly_limit") val weeklyLimit: Double? = null,
    @SerialName("enabled_groups") val enabledGroups: List<String> = emptyList(),
    @SerialName("group_budgets") val groupBudgets: List<SwarmGroupBudget> = emptyList(),
)

@Serializable
data class SwarmUsage(
    val budget: SwarmUsageBudget = SwarmUsageBudget(),
    val windows: List<SwarmUsageWindow> = emptyList(),
    val rows: List<SwarmUsageRow> = emptyList(),
)

@Serializable
data class SwarmUsageBudget(
    @SerialName("daily_tokens") val dailyTokens: Long = 0,
    @SerialName("used_today") val usedToday: Long = 0,
    val groups: List<SwarmGroupBudget> = emptyList(),
)

@Serializable
data class SwarmGroupBudget(
    @SerialName("group_id") val groupId: String,
    @SerialName("daily_tokens") val dailyTokens: Long,
    @SerialName("used_today") val usedToday: Long = 0,
)

@Serializable
data class SwarmUsageWindow(
    val label: String,
    val agent: String,
    val account: String? = null,
    @SerialName("five_hour_percent") val fiveHourPercent: Double? = null,
    @SerialName("weekly_percent") val weeklyPercent: Double? = null,
)

@Serializable
data class SwarmUsageRow(
    @SerialName("agent_id") val agentId: String,
    @SerialName("conversation_id") val conversationId: String,
    val name: String,
    val kind: String,
    @SerialName("group_id") val groupId: String? = null,
    val runner: SwarmRunner,
    val state: String = "idle",
    @SerialName("tokens_5m") val tokensFiveMinutes: Long = 0,
    @SerialName("tokens_1h") val tokensHour: Long = 0,
    @SerialName("tokens_24h") val tokensDay: Long = 0,
    @SerialName("tokens_per_minute") val tokensPerMinute: Long = 0,
    @SerialName("cost_24h") val costDay: Double? = null,
    @SerialName("turn_seconds") val turnSeconds: Long? = null,
    @SerialName("commits_1h") val commitsHour: Int? = null,
    val queued: Int = 0,
    val flags: List<SwarmFlag> = emptyList(),
)

@Serializable
data class SwarmRunner(
    val agent: String,
    val account: String? = null,
    val model: String? = null,
    val label: String,
)

@Serializable
data class SwarmFlag(val kind: String, val text: String)

@Serializable
data class SwarmHistory(
    val from: String? = null,
    val until: String,
    val agents: List<SwarmPastAgent> = emptyList(),
    val subagents: List<SwarmPastSubagent> = emptyList(),
    val groups: List<SwarmGroup> = emptyList(),
    val events: List<SwarmEvent> = emptyList(),
    val posts: List<SwarmPost> = emptyList(),
    val messages: List<SwarmMessage> = emptyList(),
    val turns: List<SwarmTurn> = emptyList(),
)

@Serializable
data class SwarmPastAgent(
    val id: String,
    val kind: String,
    val name: String,
    @SerialName("group_id") val groupId: String? = null,
    @SerialName("project_id") val projectId: String? = null,
    @SerialName("project_name") val projectName: String? = null,
    @SerialName("conversation_id") val conversationId: String? = null,
    @SerialName("assistant_id") val assistantId: String? = null,
    val connection: SwarmConnection? = null,
    @SerialName("created_at") val createdAt: String,
    @SerialName("role_since") val roleSince: String? = null,
)

@Serializable
data class SwarmPastSubagent(
    val id: String,
    @SerialName("parent_id") val parentId: String,
    val title: String = "",
    @SerialName("started_at") val startedAt: String,
    @SerialName("ended_at") val endedAt: String? = null,
)

@Serializable
data class SwarmEvent(
    @SerialName("agent_id") val agentId: String,
    val kind: String,
    @SerialName("manager_id") val managerId: String? = null,
    val at: String,
)

@Serializable
data class SwarmMessage(val id: String, val from: String, val to: String, val at: String)

@Serializable
data class SwarmTurn(
    @SerialName("agent_id") val agentId: String,
    @SerialName("started_at") val startedAt: String,
    @SerialName("ended_at") val endedAt: String? = null,
    @SerialName("output_tokens") val outputTokens: Long = 0,
)
