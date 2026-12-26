package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import mycelium.api.ActionBlock
import mycelium.api.ActionLog
import mycelium.api.ActionRedact
import mycelium.api.AgentSecretsRule
import mycelium.api.EmailsRule
import mycelium.api.EnvValuesRule
import mycelium.api.EveryAgent
import mycelium.api.FirewallAllowance
import mycelium.api.FirewallRule
import mycelium.api.MyceliumKeysRule
import mycelium.api.RuleScope
import mycelium.api.ScopeOnly
import mycelium.api.WayOutgoing
import mycelium.state.AppState
import mycelium.state.Store
import mycelium.state.builtIn
import mycelium.state.everyAgent
import mycelium.state.rulesOf
import mycelium.state.saved
import mycelium.state.utcStamp

private const val FirewallRulesList = "firewall-rules"
private const val ScopeLabel = "Applies to"
private val RulesWidth = 1080.dp
private val AllColumnsFrom = 640.dp
private val BuiltInMatches = mapOf(
    MyceliumKeysRule to "Every key Mycelium issued",
    AgentSecretsRule to "Secrets set for that agent",
    EnvValuesRule to "Values in the agent's project .env",
    EmailsRule to "Any email address",
)
private val OwnValueRules = setOf(AgentSecretsRule, EnvValuesRule)
private val RuleActions = listOf("Block" to ActionBlock, "Redact" to ActionRedact, "Log" to ActionLog)

private sealed interface RuleDialogOf {
    data object New : RuleDialogOf

    data class Existing(val rule: FirewallRule) : RuleDialogOf
}

private fun actionText(rule: FirewallRule): String =
    if (rule.networkAction == rule.mcpAction) actionDone(rule.networkAction) else "${actionDone(rule.networkAction)} on network · ${actionDone(rule.mcpAction)} on MCP"

private fun scopeText(rule: FirewallRule, state: AppState): String {
    if (rule.scope.type != ScopeOnly) {
        return if (rule.kind in OwnValueRules) "Each its own" else "All"
    }

    val names = rule.scope.groups.mapNotNull { state.groups[it]?.name } + rule.scope.assistants.mapNotNull { state.assistants[it]?.name }

    return names.joinToString(", ").ifEmpty { "None" }
}

@Composable
private fun AllowanceRow(store: Store, state: AppState, rule: FirewallRule, allowance: FirewallAllowance, colours: Map<String?, Color>) {
    val colors = MyTheme.colors
    val agent = agentOf(allowance.assistantId, allowance.conversationId, state, allowance.agentName.orEmpty())
    val name = if (allowance.everyAgent) "All agents" else agent.name
    val origin = if (allowance.automatic) "automatic" else allowance.createdAt?.let { "since ${utcStamp(it, LocalClock.current.now())}" }

    Row(
        Modifier.fillMaxWidth().heightIn(min = rowHeight()).padding(start = Tokens.Space.S8, end = Tokens.Space.S2, top = Tokens.Space.S1, bottom = Tokens.Space.S1),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2_5),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        FlowRow(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2_5), itemVerticalAlignment = Alignment.CenterVertically) {
            Label("Allowed", style = Tokens.Type.Meta, color = colors.textMuted)

            if (allowance.everyAgent) {
                Label(name)
            } else {
                AgentName(agent, colours)
            }

            allowance.variable?.let { Label(it, style = Tokens.Type.Code) }
            Label(listOfNotNull(allowance.destination, origin).joinToString(" · "), style = Tokens.Type.Meta, color = colors.textMuted)
        }

        if (allowance.saved) {
            MyButton({ store.firewall.stopAllowing(name, allowance) }, text = "Remove", description = listOfNotNull("Remove $name from ${rule.name}", allowance.variable, allowance.destination).joinToString(), size = ButtonSize.Sm, muted = true)
        }
    }
}

@Composable
internal fun FirewallRulesScreen(store: Store, state: AppState, way: String) {
    val colors = MyTheme.colors
    val firewall by store.firewall.state.collectAsState()
    val loadFailures by store.loadFailures.collectAsState()
    val colours = collectionGroupColours(store, state)
    val touch = LocalTouch.current
    var dialog by remember(way) { mutableStateOf<RuleDialogOf?>(null) }
    val title = if (way == WayOutgoing) "Outgoing rules" else "Incoming rules"
    val rows = firewall.rulesOf(way).flatMap { rule -> listOf<Pair<FirewallRule, FirewallAllowance?>>(rule to null) + firewall.allowances.filter { it.ruleId == rule.id && !it.once }.map { rule to it } }
    val load = { store.load(FirewallRulesList) { store.firewall.refreshRules() } }

    LaunchedEffect(state.streamOpenings) { load() }

    Column(Modifier.fillMaxSize()) {
        Bar {
            OpenListButton(FirewallSections)
            BarTitle(title)
            Spacer(Modifier.weight(1f))
            MyButton({ dialog = RuleDialogOf.New }, text = "New rule".takeUnless { touch }, icon = MyIcon.Plus.takeIf { touch }, description = "New rule", variant = if (touch) ButtonVariant.Ghost else ButtonVariant.Outline, size = if (touch) ButtonSize.Md else ButtonSize.Sm)
        }

        if (firewall.rules == null && FirewallRulesList in loadFailures) {
            LoadFailedState("the rules", load, Modifier.weight(1f).fillMaxWidth())
        } else if (rows.isEmpty()) {
            Label(if (firewall.rules == null) "Loading rules." else "No rules yet.", Modifier.padding(Tokens.Space.S4), color = colors.textMuted)
        } else {
            Column(Modifier.weight(1f).fillMaxWidth().verticalScrollWithBar().padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S2)) {
                Table(
                    listOf(
                        Col("Rule", if (touch) 120.dp else 168.dp, max = 260.dp),
                        Col("Matches", 96.dp, max = 260.dp, weight = 1f, priority = 1),
                        Col("Agents", 118.dp, max = 260.dp, priority = 1),
                        Col("Action", 88.dp, max = 320.dp, overflow = Overflow.Wrap),
                        Col("Today", 40.dp, numeric = true, priority = 1),
                    ),
                    rows.size,
                    { row, column ->
                        val (rule, _) = rows[row]

                        when (column) {
                            0 -> TableCell.Text(rule.name)
                            1 -> rule.patterns.singleOrNull()?.let { TableCell.Text(it, Tokens.Type.Code, colors.textMuted) } ?: TableCell.Text(BuiltInMatches[rule.kind] ?: "${rule.patterns.size} custom strings", Tokens.Type.Meta, colors.textMuted)
                            2 -> TableCell.Text(scopeText(rule, state))
                            3 -> if (!rule.enabled) {
                                TableCell.Text("Off", Tokens.Type.Meta, colors.textMuted)
                            } else if (rule.networkAction == rule.mcpAction) {
                                TableCell.Slot(actionText(rule), Tokens.Space.S3) { ActionBadge(rule.networkAction) }
                            } else {
                                TableCell.Slot(actionText(rule), Tokens.Space.S8) {
                                    FlowRow(
                                        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
                                        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
                                        itemVerticalAlignment = Alignment.CenterVertically,
                                    ) {
                                        ActionBadge(rule.networkAction)
                                        Label("on network ·", style = Tokens.Type.Meta)
                                        ActionBadge(rule.mcpAction)
                                        Label("on MCP", style = Tokens.Type.Meta)
                                    }
                                }
                            }
                            else -> TableCell.Text((firewall.todayByRule[rule.id] ?: 0).toString(), Tokens.Type.Meta)
                        }
                    },
                    Modifier.widthIn(max = RulesWidth),
                    lazy = false,
                    card = false,
                    centred = true,
                    rowKey = { index -> rows[index].let { (rule, allowance) -> allowance?.id ?: rule.id } },
                    onRow = { index -> rows[index].first.takeIf { it.saved }?.let { dialog = RuleDialogOf.Existing(it) } },
                    rowDescription = { index -> rows[index].first.let { rule -> "${rule.name}, ${actionText(rule)}, agents: ${scopeText(rule, state)}, ${if (rule.enabled) "on" else "off"}" } },
                    narrowBreakpoint = AllColumnsFrom,
                    rowSpan = { index ->
                        val (rule, allowance) = rows[index]

                        if (allowance == null) {
                            null
                        } else {
                            { AllowanceRow(store, state, rule, allowance, colours) }
                        }
                    },
                )
            }
        }
    }

    dialog?.let { opened ->
        key(opened) {
            RuleDialog(store, state, way, (opened as? RuleDialogOf.Existing)?.rule, colours) { dialog = null }
        }
    }
}

@Composable
private fun ActionChoice(name: String, action: String, onChoose: (String) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        Label(name, style = Tokens.Type.MetaStrong, color = MyTheme.colors.textMuted)
        Segmented(RuleActions.map { it.first }, RuleActions.first { it.second == action }.first, { label -> onChoose(RuleActions.first { it.first == label }.second) }, groupLabel = name)
    }
}

@Composable
private fun RuleDialog(store: Store, state: AppState, way: String, rule: FirewallRule?, colours: Map<String?, Color>, onDismiss: () -> Unit) {
    val colors = MyTheme.colors
    val custom = rule?.builtIn != true
    var name by remember { mutableStateOf(rule?.name.orEmpty()) }
    var patterns by remember { mutableStateOf(rule?.patterns.orEmpty()) }
    var adding by remember { mutableStateOf("") }
    var neverMasked by remember { mutableStateOf(rule?.neverMasked.orEmpty()) }
    var addingValue by remember { mutableStateOf("") }
    var notAppliedTo by remember { mutableStateOf(rule?.notAppliedTo.orEmpty()) }
    var addingHost by remember { mutableStateOf("") }
    var networkAction by remember { mutableStateOf(rule?.networkAction ?: ActionBlock) }
    var mcpAction by remember { mutableStateOf(rule?.mcpAction ?: ActionBlock) }
    var limited by remember { mutableStateOf(rule?.scope?.type == ScopeOnly) }
    var groups by remember { mutableStateOf(rule?.scope?.groups.orEmpty().toSet()) }
    var assistants by remember { mutableStateOf(rule?.scope?.assistants.orEmpty().toSet()) }
    var enabled by remember { mutableStateOf(rule?.enabled != false) }
    var checked by remember { mutableStateOf(false) }
    val nameMissing = custom && name.isBlank()
    val patternMissing = custom && patterns.isEmpty() && adding.isBlank()
    val scopeMissing = limited && groups.isEmpty() && assistants.isEmpty()

    fun save() {
        checked = true

        if (nameMissing || patternMissing || scopeMissing) {
            return
        }

        patterns = withTyped(patterns, adding)
        neverMasked = withTyped(neverMasked, addingValue)
        notAppliedTo = withTyped(notAppliedTo, addingHost)

        val scope = if (limited) RuleScope(ScopeOnly, assistants.toList(), groups.toList()) else EveryAgent

        if (rule == null) {
            store.firewall.createRule(name.trim(), way, networkAction, mcpAction, patterns, scope, enabled, neverMasked, notAppliedTo)
        } else {
            val unchanged = scope.type == rule.scope.type && scope.groups.toSet() == rule.scope.groups.toSet() && scope.assistants.toSet() == rule.scope.assistants.toSet()

            store.firewall.updateRule(
                rule,
                rule.copy(name = if (custom) name.trim() else rule.name, patterns = if (custom) patterns else rule.patterns, networkAction = networkAction, mcpAction = mcpAction, scope = if (unchanged) rule.scope else scope, enabled = enabled, neverMasked = neverMasked, notAppliedTo = notAppliedTo),
            )
        }

        onDismiss()
    }

    Dialog(onDismiss, width = Tokens.Size.Popover) {
        Label(rule?.name ?: "New rule", Modifier.semantics { heading() }, Tokens.Type.Title)

        if (custom) {
            TextInput(name, { name = it }, label = "Name", error = if (checked && nameMissing) "Enter a name for the rule" else null, onSubmit = ::save)

            TextList("Text to match", "Add text to match", patterns, { patterns = it }, adding, { adding = it }, error = if (checked && patternMissing) "Enter the text to match" else null)
        }

        ActionChoice("On network requests", networkAction) { networkAction = it }
        ActionChoice("On MCP calls", mcpAction) { mcpAction = it }
        TextList("Never masked", "Add a value never masked", neverMasked, { neverMasked = it }, addingValue, { addingValue = it })
        TextList("Not applied to", "Add a host not applied to", notAppliedTo, { notAppliedTo = it }, addingHost, { addingHost = it })

        Column(Modifier.selectableGroup().semantics { contentDescription = ScopeLabel }, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            Label(ScopeLabel, style = Tokens.Type.MetaStrong, color = colors.textMuted)
            RadioRow(!limited, { limited = false }) { Label("All agents") }
            RadioRow(limited, { limited = true }) { Label("Only these groups and agents") }

            if (limited) {
                FlowRow(
                    Modifier.fillMaxWidth().padding(start = Tokens.Space.S1 + Tokens.Size.IconMd + Tokens.Space.S2, top = Tokens.Space.S1),
                    horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5),
                    verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5),
                ) {
                    for (group in state.groups.values.sortedBy { it.name.lowercase() }) {
                        NameTick(group.name, colours[group.id] ?: colors.textMuted, group.id in groups) { groups = if (group.id in groups) groups - group.id else groups + group.id }
                    }

                    for (assistant in state.assistants.values.filter { it.archivedAt == null || it.id in assistants }.sortedBy { it.name.lowercase() }) {
                        NameTick(assistant.name, colours[assistant.groupId] ?: colors.textMuted, assistant.id in assistants) { assistants = if (assistant.id in assistants) assistants - assistant.id else assistants + assistant.id }
                    }
                }
            }

            if (checked && scopeMissing) {
                Label("Choose a group or an agent, or choose All agents", Modifier.semantics { liveRegion = LiveRegionMode.Assertive }, Tokens.Type.MetaStrong, colors.statusFailed)
            }
        }

        Row(Modifier.fillMaxWidth().heightIn(min = rowHeight()), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            Checkbox(enabled, "Rule is on", { enabled = !enabled }, checkedState = "On", uncheckedState = "Off")
            Label("Rule is on", Modifier.weight(1f))
        }

        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            if (rule != null && custom) {
                MyButton({
                    store.firewall.deleteRule(rule)
                    onDismiss()
                }, text = "Delete rule", variant = ButtonVariant.Danger)
                Spacer(Modifier.weight(1f))
            }

            MyButton(onDismiss, text = "Cancel", muted = true)
            MyButton(::save, text = "Save", variant = ButtonVariant.Outline)
        }
    }
}

private fun withTyped(values: List<String>, typed: String): List<String> = if (typed.isBlank()) values else (values + typed.trim()).distinct()

@Composable
private fun TextList(label: String, addDescription: String, values: List<String>, onValues: (List<String>) -> Unit, typed: String, onTyped: (String) -> Unit, error: String? = null) {
    val colors = MyTheme.colors

    fun add() {
        onValues(withTyped(values, typed))
        onTyped("")
    }

    TextInput(typed, onTyped, label = label, mono = true, error = error, onSubmit = ::add, trailing = {
        MyButton(::add, text = "Add", description = addDescription, size = ButtonSize.Sm, muted = true)
    })

    if (values.isNotEmpty()) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            for (value in values) {
                Row(Modifier.background(colors.bgSelected, ControlShape).padding(start = Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
                    Label(value, Modifier.weight(1f, fill = false), Tokens.Type.Code)
                    MyButton({ onValues(values - value) }, icon = MyIcon.Close, description = "Remove $value", size = ButtonSize.Sm, muted = true)
                }
            }
        }
    }
}
