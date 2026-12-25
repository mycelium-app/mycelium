package mycelium.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import mycelium.api.WayIncoming
import mycelium.api.WayOutgoing
import mycelium.state.AppState
import mycelium.state.FirewallState
import mycelium.state.Store
import mycelium.state.rulesOf

internal const val FirewallSections = "Firewall sections"

enum class FirewallSection(val label: String) {
    Activity("Activity"),
    OutgoingRules("Outgoing rules"),
    IncomingRules("Incoming rules"),
    IntegrationsAudit("Integrations audit"),
}

private fun ruleCount(firewall: FirewallState, way: String): String? = firewall.rules?.let { firewall.rulesOf(way).size.toString() }

@Composable
internal fun FirewallSidebar(store: Store, state: AppState, route: Route, onRoute: (Route) -> Unit, modifier: Modifier) {
    val firewall by store.firewall.state.collectAsState()

    LaunchedEffect(state.streamOpenings) {
        attempt { store.firewall.refreshRules() }
        attempt { store.firewall.refreshEvents() }
    }

    TabSidebar(modifier) {
        SidebarHeading("Firewall")

        for (section in FirewallSection.entries) {
            val detail = when (section) {
                FirewallSection.Activity -> "${firewall.today} today"
                FirewallSection.OutgoingRules -> ruleCount(firewall, WayOutgoing)
                FirewallSection.IncomingRules -> ruleCount(firewall, WayIncoming)
                FirewallSection.IntegrationsAudit -> null
            }

            SidebarItem(section.label, (route as? Route.Firewall)?.section == section, { onRoute(Route.Firewall(section)) }, detail = detail)
        }
    }
}
