package mycelium.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import mycelium.api.ConversationUsage
import mycelium.api.MyceliumApi
import mycelium.state.formatCost
import mycelium.state.formatTokens
import mycelium.state.percentOf

fun contextLabel(usage: ConversationUsage): String? {
    val used = usage.contextUsed ?: return null
    val size = usage.contextSize ?: return "Context ${formatTokens(used)}, limit unknown"

    return "Context ${formatTokens(used)} of ${formatTokens(size)} (${percentOf(used, size)}%)"
}

fun spendLabel(usage: ConversationUsage): String? = when {
    usage.costUsd != null -> "Spent ${formatCost(usage.costUsd)}"
    usage.tokens > 0 -> "Billed ${formatTokens(usage.tokens)} tokens, cost not reported"
    else -> null
}

@Composable
fun ConversationUsageBar(api: MyceliumApi, id: String, refreshOn: Any?) {
    val usage by produceState<ConversationUsage?>(null, id, refreshOn) {
        attempt { value = api.usageOf(id) }
    }
    val current = usage
    val context = current?.let(::contextLabel)
    val spend = current?.let(::spendLabel)
    val hidden = context == null && spend == null
    var open by remember(id) { mutableStateOf(false) }
    val size = current?.contextSize?.takeIf { it > 0 }
    val compactContext = current?.contextUsed?.let { used -> if (size != null) "${percentOf(used, size)}%" else formatTokens(used) }
    val cost = current?.costUsd?.let { formatCost(it) }
    val named = listOfNotNull(compactContext?.let { if (size != null) "$it of the context" else "$it used" }, cost).joinToString(", ")

    Box {
        MyButton(
            { if (!hidden) open = !open },
            Modifier.keptHidden(hidden),
            text = compactContext ?: cost ?: "Usage",
            icon = MyIcon.Gauge,
            description = if (named.isEmpty()) "Conversation usage" else "Conversation usage: $named",
            size = ButtonSize.Sm,
            muted = true,
            selected = open,
            tooltip = listOfNotNull(context, spend).joinToString("; ").takeIf { !hidden },
            reserve = UsageLabelReserve,
        )

        if (open && !hidden) {
            MenuPopup(onDismiss = { open = false }) {
                context?.let { MenuLabel(it) }
                spend?.let { MenuLabel(it) }
            }
        }
    }
}

private val UsageLabelReserve = listOf("100%", "888.8M", "~$88.88", "Usage")
