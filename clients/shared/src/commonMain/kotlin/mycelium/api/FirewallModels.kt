package mycelium.api

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

const val WayOutgoing = "outgoing"

const val WayIncoming = "incoming"

const val ActionBlock = "block"

const val ActionRedact = "redact"

const val ActionLog = "log"

const val CustomRule = "custom"

const val MyceliumKeysRule = "mycelium_keys"

const val AgentSecretsRule = "agent_secrets"

const val EnvValuesRule = "env_values"

const val EmailsRule = "emails"

const val ScopeAll = "all"

const val ScopeOnly = "only"

@Serializable
data class RuleScope(
    val type: String,
    val assistants: List<String> = emptyList(),
    val groups: List<String> = emptyList(),
)

val EveryAgent = RuleScope(ScopeAll)

@Serializable
data class FirewallRule(
    val id: String,
    val kind: String,
    val name: String,
    val way: String,
    @SerialName("network_action") val networkAction: String,
    @SerialName("mcp_action") val mcpAction: String,
    val patterns: List<String> = emptyList(),
    val scope: RuleScope = EveryAgent,
    val enabled: Boolean = true,
    @SerialName("never_masked") val neverMasked: List<String> = emptyList(),
    @SerialName("not_applied_to") val notAppliedTo: List<String> = emptyList(),
)

@Serializable
data class FirewallAllowance(
    val id: String,
    @SerialName("rule_id") val ruleId: String,
    @SerialName("assistant_id") val assistantId: String? = null,
    @SerialName("conversation_id") val conversationId: String? = null,
    val destination: String? = null,
    val variable: String? = null,
    val once: Boolean,
    @SerialName("agent_name") val agentName: String? = null,
    @SerialName("created_at") val createdAt: String? = null,
    val automatic: Boolean = false,
)

@Serializable
data class FirewallRules(val rules: List<FirewallRule>, val allowances: List<FirewallAllowance> = emptyList(), val today: Map<String, Int> = emptyMap())

@Serializable
data class CreateFirewallRuleRequest(
    val name: String,
    val way: String,
    @SerialName("network_action") val networkAction: String,
    @SerialName("mcp_action") val mcpAction: String,
    val patterns: List<String>,
    val scope: RuleScope,
    @SerialName("never_masked") val neverMasked: List<String> = emptyList(),
    @SerialName("not_applied_to") val notAppliedTo: List<String> = emptyList(),
)

@Serializable
data class PatchFirewallRuleRequest(
    @SerialName("network_action") val networkAction: String? = null,
    @SerialName("mcp_action") val mcpAction: String? = null,
    val scope: RuleScope? = null,
    val enabled: Boolean? = null,
    val name: String? = null,
    val patterns: List<String>? = null,
    @SerialName("never_masked") val neverMasked: List<String>? = null,
    @SerialName("not_applied_to") val notAppliedTo: List<String>? = null,
)

@Serializable
data class FirewallEvent(
    val id: String,
    val at: String,
    val way: String,
    @SerialName("conversation_id") val conversationId: String,
    @SerialName("assistant_id") val assistantId: String? = null,
    val destination: String,
    @SerialName("rule_id") val ruleId: String,
    @SerialName("rule_name") val ruleName: String,
    val label: String,
    val variable: String? = null,
    val action: String,
    val request: String,
    val excerpt: String,
    val exception: String? = null,
)

@Serializable
data class FirewallEvents(val events: List<FirewallEvent>, val today: Int = 0)

@Serializable
data class AllowFirewallEventRequest(val once: Boolean)
