package mycelium.state

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import mycelium.api.CreateFirewallRuleRequest
import mycelium.api.CustomRule
import mycelium.api.FirewallAllowance
import mycelium.api.FirewallEvent
import mycelium.api.FirewallRule
import mycelium.api.MyceliumApi
import mycelium.api.PatchFirewallRuleRequest
import mycelium.api.RuleScope
import mycelium.api.newClientId
import kotlin.time.Instant

const val FirewallMask = "••••••••••••"

const val FirewallEventPage = 100

private val NamedMatches = listOf("Secret ", ".env value ", "Email ")

data class FirewallFilter(val way: String? = null, val action: String? = null)

data class FirewallState(
    val rules: List<FirewallRule>? = null,
    val events: Map<String, FirewallEvent> = emptyMap(),
    val reached: Map<FirewallFilter, Instant> = emptyMap(),
    val complete: Set<FirewallFilter> = emptySet(),
    val today: Int = 0,
    val allowances: List<FirewallAllowance> = emptyList(),
    val todayByRule: Map<String, Int> = emptyMap(),
)

val FirewallRule.builtIn: Boolean get() = kind != CustomRule

val FirewallRule.saved: Boolean get() = !id.startsWith(PendingPrefix)

fun FirewallState.rulesOf(way: String): List<FirewallRule> = rules.orEmpty().filter { it.way == way }

fun FirewallState.eventsFor(filter: FirewallFilter): List<FirewallEvent> {
    val oldest = reached[filter]?.takeIf { filter !in complete }

    return events.values
        .filter { (filter.way == null || it.way == filter.way) && (filter.action == null || it.action == filter.action) }
        .map { it to instantOf(it) }
        .filter { (_, at) -> oldest == null || at >= oldest }
        .sortedByDescending { (_, at) -> at }
        .map { (event, _) -> event }
}

fun FirewallState.allowanceFor(event: FirewallEvent): FirewallAllowance? = allowances
    .filter { it.ruleId == event.ruleId && it.destination == event.destination && (it.variable == null || it.variable == event.variable) }
    .filter { it.everyAgent || if (it.assistantId != null) it.assistantId == event.assistantId else it.conversationId == event.conversationId }
    .minByOrNull { it.once }

val FirewallAllowance.everyAgent: Boolean get() = assistantId == null && conversationId == null

val FirewallAllowance.saved: Boolean get() = !id.startsWith(PendingPrefix)

fun matchParts(label: String): Pair<String, String?> {
    val named = NamedMatches.firstOrNull { label.startsWith(it) && label.length > it.length } ?: return label to null

    return named to label.removePrefix(named)
}

private fun instantOf(event: FirewallEvent): Instant = instantOrNull(event.at) ?: Instant.DISTANT_PAST

class FirewallStore(private val api: MyceliumApi, private val scope: CoroutineScope, private val rowActions: RowActions) {
    private val mutableState = MutableStateFlow(FirewallState())
    val state: StateFlow<FirewallState> = mutableState.asStateFlow()

    suspend fun refreshRules() {
        val listed = api.firewallRules()

        mutableState.update { current -> current.copy(rules = listed.rules + current.rules.orEmpty().filterNot { it.saved }, allowances = listed.allowances + current.allowances.filterNot { it.saved }, todayByRule = listed.today) }
    }

    fun rulesChanged() {
        scope.launch {
            try {
                refreshRules()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                return@launch
            }
        }
    }

    fun createRule(name: String, way: String, networkAction: String, mcpAction: String, patterns: List<String>, ruleScope: RuleScope, enabled: Boolean, neverMasked: List<String>, notAppliedTo: List<String>) {
        val key = PendingPrefix + newClientId()
        val shown = FirewallRule(key, CustomRule, name, way, networkAction, mcpAction, patterns, ruleScope, enabled, neverMasked, notAppliedTo)

        ruleAction(RowVerb.Create, shown, { it + shown }, { rules -> rules.filterNot { it.id == key } }) {
            val created = api.createFirewallRule(CreateFirewallRuleRequest(name, way, networkAction, mcpAction, patterns, ruleScope, neverMasked, notAppliedTo))

            replaceRules { rules -> rules.filterNot { it.id == key || it.id == created.id } + created.copy(enabled = enabled) }

            if (!enabled) {
                updateRule(created, created.copy(enabled = false))
            }
        }
    }

    fun updateRule(rule: FirewallRule, changed: FirewallRule) {
        val request = PatchFirewallRuleRequest(
            networkAction = changed.networkAction.takeIf { it != rule.networkAction },
            mcpAction = changed.mcpAction.takeIf { it != rule.mcpAction },
            scope = changed.scope.takeIf { it != rule.scope },
            enabled = changed.enabled.takeIf { it != rule.enabled },
            name = changed.name.takeIf { it != rule.name },
            patterns = changed.patterns.takeIf { it != rule.patterns },
            neverMasked = changed.neverMasked.takeIf { it != rule.neverMasked },
            notAppliedTo = changed.notAppliedTo.takeIf { it != rule.notAppliedTo },
        )

        if (request == PatchFirewallRuleRequest()) {
            return
        }

        ruleAction(RowVerb.Update, rule, { rules -> rules.map { if (it.id == rule.id) changed else it } }, { rules -> rules.map { if (it.id == rule.id) rule else it } }) {
            api.patchFirewallRule(rule.id, request)
        }
    }

    fun deleteRule(rule: FirewallRule) {
        val position = mutableState.value.rules.orEmpty().indexOfFirst { it.id == rule.id }

        ruleAction(RowVerb.Delete, rule, { rules -> rules.filterNot { it.id == rule.id } }, { rules -> rules.toMutableList().apply { add(position.coerceIn(0, size), rule) } }) {
            api.deleteFirewallRule(rule.id)
        }
        rowActions.offerUndo("Deleted rule ${rule.name}") { createRule(rule.name, rule.way, rule.networkAction, rule.mcpAction, rule.patterns, rule.scope, rule.enabled, rule.neverMasked, rule.notAppliedTo) }
    }

    suspend fun refreshEvents(filter: FirewallFilter = FirewallFilter()) = loadEvents(filter, null)

    suspend fun loadOlderEvents(filter: FirewallFilter) = loadEvents(filter, mutableState.value.eventsFor(filter).lastOrNull()?.at)

    fun eventAdded(event: FirewallEvent) {
        mutableState.update { current ->
            if (event.id in current.events) {
                current.copy(events = current.events + (event.id to event))
            } else {
                current.copy(
                    events = current.events + (event.id to event),
                    today = current.today + 1,
                    todayByRule = current.todayByRule + (event.ruleId to (current.todayByRule[event.ruleId] ?: 0) + 1),
                )
            }
        }
    }

    fun allow(event: FirewallEvent, once: Boolean) {
        val shown = FirewallAllowance(PendingPrefix + newClientId(), event.ruleId, event.assistantId, event.conversationId.takeIf { event.assistantId == null }, event.destination, event.variable, once)

        rowActions.run(RowVerb.Allow, mapOf(event.id to event.label), noun = "event") {
            mutableState.update { it.copy(allowances = it.allowances + shown) }

            try {
                val allowed = api.allowFirewallEvent(event.id, once)

                mutableState.update { state -> state.copy(allowances = state.allowances.filterNot { it.id == shown.id || it.id == allowed.id } + allowed) }
            } catch (failure: Exception) {
                mutableState.update { state -> state.copy(allowances = state.allowances.filterNot { it.id == shown.id }) }

                throw failure
            }
        }
    }

    fun stopAllowing(title: String, allowance: FirewallAllowance) {
        val position = mutableState.value.allowances.indexOfFirst { it.id == allowance.id }

        rowActions.run(RowVerb.StopAllowing, mapOf(allowance.id to title), noun = "allowance") {
            mutableState.update { state -> state.copy(allowances = state.allowances.filterNot { it.id == allowance.id }) }

            try {
                api.deleteFirewallAllowance(allowance.id)
            } catch (failure: Exception) {
                mutableState.update { state -> state.copy(allowances = state.allowances.filterNot { it.id == allowance.id }.toMutableList().apply { add(position.coerceIn(0, size), allowance) }) }

                throw failure
            }
        }
    }

    private suspend fun loadEvents(filter: FirewallFilter, before: String?) {
        val page = api.firewallEvents(filter.way, filter.action, before, FirewallEventPage)

        mutableState.update { current ->
            current.copy(
                events = current.events + page.events.associateBy { it.id },
                reached = page.events.minOfOrNull(::instantOf)?.let { current.reached + (filter to it) } ?: current.reached,
                complete = if (page.events.size < FirewallEventPage) current.complete + filter else current.complete - filter,
                today = page.today,
            )
        }
    }

    private fun ruleAction(verb: RowVerb, rule: FirewallRule, apply: (List<FirewallRule>) -> List<FirewallRule>, undo: (List<FirewallRule>) -> List<FirewallRule>, request: suspend () -> Unit) {
        rowActions.run(verb, mapOf(rule.id to rule.name), noun = "rule") {
            replaceRules(apply)

            try {
                request()
            } catch (failure: Exception) {
                replaceRules(undo)

                throw failure
            }
        }
    }

    private fun replaceRules(change: (List<FirewallRule>) -> List<FirewallRule>) {
        mutableState.update { it.copy(rules = change(it.rules.orEmpty())) }
    }
}
