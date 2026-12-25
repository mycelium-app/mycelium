package mycelium.api

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

const val WayOutgoing = "outgoing"

const val WayIncoming = "incoming"

const val ActionBlock = "block"

const val ActionRedact = "redact"

const val ActionLog = "log"

const val CustomRule = "custom"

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
    val action: String,
    val pattern: String? = null,
    val scope: RuleScope = EveryAgent,
    val enabled: Boolean = true,
)

@Serializable
data class FirewallRules(val rules: List<FirewallRule>)

@Serializable
data class CreateFirewallRuleRequest(
    val name: String,
    val way: String,
    val action: String,
    val pattern: String,
    val scope: RuleScope,
)

@Serializable
data class PatchFirewallRuleRequest(
    val action: String? = null,
    val scope: RuleScope? = null,
    val enabled: Boolean? = null,
    val name: String? = null,
    val pattern: String? = null,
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
    val action: String,
    val request: String,
    val excerpt: String,
)

@Serializable
data class FirewallEvents(val events: List<FirewallEvent>, val today: Int = 0)

@Serializable
data class AllowFirewallEventRequest(val once: Boolean)
