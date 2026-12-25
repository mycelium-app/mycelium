package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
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
import mycelium.api.EveryAgent
import mycelium.api.FirewallRule
import mycelium.api.RuleScope
import mycelium.api.ScopeOnly
import mycelium.api.WayOutgoing
import mycelium.state.AppState
import mycelium.state.Store
import mycelium.state.builtIn
import mycelium.state.rulesOf
import mycelium.state.saved

private const val FirewallRulesList = "firewall-rules"
private const val ScopeLabel = "Applies to"
private val RuleActions = listOf("Block" to ActionBlock, "Redact" to ActionRedact, "Log" to ActionLog)

private sealed interface RuleDialogOf {
    data object New : RuleDialogOf

    data class Existing(val rule: FirewallRule) : RuleDialogOf
}

private fun actionName(action: String): String = RuleActions.first { it.second == action }.first

private fun actionText(rule: FirewallRule): String =
    if (rule.networkAction == rule.mcpAction) actionName(rule.networkAction) else "${actionDone(rule.networkAction)} on network · ${actionDone(rule.mcpAction)} on MCP"

private fun scopeText(scope: RuleScope, state: AppState): String {
    if (scope.type != ScopeOnly) {
        return "All agents"
    }

    val names = scope.groups.mapNotNull { state.groups[it]?.name } + scope.assistants.mapNotNull { state.assistants[it]?.name }

    return names.joinToString(", ").ifEmpty { "No agents" }
}

@Composable
internal fun FirewallRulesScreen(store: Store, state: AppState, way: String) {
    val colors = MyTheme.colors
    val firewall by store.firewall.state.collectAsState()
    val loadFailures by store.loadFailures.collectAsState()
    val colours = collectionGroupColours(store, state)
    var dialog by remember(way) { mutableStateOf<RuleDialogOf?>(null) }
    val title = if (way == WayOutgoing) "Outgoing rules" else "Incoming rules"
    val rules = firewall.rulesOf(way)
    val load = { store.load(FirewallRulesList) { store.firewall.refreshRules() } }

    LaunchedEffect(state.streamOpenings) { load() }

    Column(Modifier.fillMaxSize()) {
        Bar {
            OpenListButton(FirewallSections)
            BarTitle(title)
            Spacer(Modifier.weight(1f))
            MyButton({ dialog = RuleDialogOf.New }, text = "New rule", icon = MyIcon.Plus, variant = ButtonVariant.Primary, size = ButtonSize.Sm)
        }

        if (firewall.rules == null && FirewallRulesList in loadFailures) {
            LoadFailedState("the rules", load, Modifier.weight(1f).fillMaxWidth())
        } else if (rules.isEmpty()) {
            Label(if (firewall.rules == null) "Loading rules." else "No rules yet.", Modifier.padding(Tokens.Space.S4), color = colors.textMuted)
        } else {
            Column(Modifier.weight(1f).fillMaxWidth().verticalScrollWithBar().padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S2)) {
                Table(
                    listOf(
                        Col("Rule", 120.dp, weight = 1f),
                        Col("Text to match", 96.dp, max = 260.dp, priority = 1),
                        Col("Action", 56.dp, max = 260.dp, overflow = Overflow.Wrap),
                        Col(ScopeLabel, 72.dp, max = 260.dp, priority = 1),
                        Col("State", 32.dp, rigid = true),
                    ),
                    rules.size,
                    { row, column ->
                        val rule = rules[row]

                        when (column) {
                            0 -> TableCell.Text(rule.name)
                            1 -> TableCell.Text(rule.pattern.orEmpty(), Tokens.Type.Code)
                            2 -> if (rule.networkAction == rule.mcpAction) {
                                TableCell.Slot(actionText(rule), Tokens.Space.S3) { Tag(actionText(rule), colour = actionColour(rule.networkAction)) }
                            } else {
                                TableCell.Text(actionText(rule), Tokens.Type.Meta)
                            }
                            3 -> TableCell.Text(scopeText(rule.scope, state), color = colors.textMuted)
                            else -> TableCell.Text(if (rule.enabled) "On" else "Off", color = colors.textMuted)
                        }
                    },
                    lazy = false,
                    card = false,
                    centred = true,
                    rowKey = { rules[it].id },
                    onRow = { index -> rules[index].takeIf { it.saved }?.let { dialog = RuleDialogOf.Existing(it) } },
                    rowDescription = { "${rules[it].name}, ${actionText(rules[it])}, ${scopeText(rules[it].scope, state)}, ${if (rules[it].enabled) "on" else "off"}" },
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
        Segmented(RuleActions.map { it.first }, actionName(action), { label -> onChoose(RuleActions.first { it.first == label }.second) }, groupLabel = name)
    }
}

@Composable
private fun RuleDialog(store: Store, state: AppState, way: String, rule: FirewallRule?, colours: Map<String?, Color>, onDismiss: () -> Unit) {
    val colors = MyTheme.colors
    val custom = rule?.builtIn != true
    var name by remember { mutableStateOf(rule?.name.orEmpty()) }
    var pattern by remember { mutableStateOf(rule?.pattern.orEmpty()) }
    var networkAction by remember { mutableStateOf(rule?.networkAction ?: ActionBlock) }
    var mcpAction by remember { mutableStateOf(rule?.mcpAction ?: ActionBlock) }
    var limited by remember { mutableStateOf(rule?.scope?.type == ScopeOnly) }
    var groups by remember { mutableStateOf(rule?.scope?.groups.orEmpty().toSet()) }
    var assistants by remember { mutableStateOf(rule?.scope?.assistants.orEmpty().toSet()) }
    var enabled by remember { mutableStateOf(rule?.enabled != false) }
    var checked by remember { mutableStateOf(false) }
    val nameMissing = custom && name.isBlank()
    val patternMissing = custom && pattern.isEmpty()
    val scopeMissing = limited && groups.isEmpty() && assistants.isEmpty()

    fun save() {
        checked = true

        if (nameMissing || patternMissing || scopeMissing) {
            return
        }

        val scope = if (limited) RuleScope(ScopeOnly, assistants.toList(), groups.toList()) else EveryAgent

        if (rule == null) {
            store.firewall.createRule(name.trim(), way, networkAction, mcpAction, pattern, scope, enabled)
        } else {
            val unchanged = scope.type == rule.scope.type && scope.groups.toSet() == rule.scope.groups.toSet() && scope.assistants.toSet() == rule.scope.assistants.toSet()

            store.firewall.updateRule(
                rule,
                rule.copy(name = if (custom) name.trim() else rule.name, pattern = if (custom) pattern else rule.pattern, networkAction = networkAction, mcpAction = mcpAction, scope = if (unchanged) rule.scope else scope, enabled = enabled),
            )
        }

        onDismiss()
    }

    Dialog(onDismiss, width = Tokens.Size.Popover) {
        Label(rule?.name ?: "New rule", Modifier.semantics { heading() }, Tokens.Type.Title)

        if (custom) {
            TextInput(name, { name = it }, label = "Name", error = if (checked && nameMissing) "Enter a name for the rule" else null, onSubmit = ::save)
            TextInput(pattern, { pattern = it }, label = "Text to match", mono = true, error = if (checked && patternMissing) "Enter the text to match" else null, onSubmit = ::save)
        }

        ActionChoice("On network requests", networkAction) { networkAction = it }
        ActionChoice("On MCP calls", mcpAction) { mcpAction = it }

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
