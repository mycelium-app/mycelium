package mycelium.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Modifier
import mycelium.state.AppState
import mycelium.state.Store
import mycelium.state.planName
import mycelium.state.usageAccountKey
import mycelium.state.usageAccountName

@Composable
internal fun UsageSidebar(store: Store, state: AppState, route: Route, onRoute: (Route) -> Unit, modifier: Modifier) {
    LaunchedEffect(Unit) {
        store.load { store.refreshUsageAccounts() }
    }

    TabSidebar(modifier) {
        SidebarItem("All accounts", MyIcon.ChartBars, route == Route.UsageHistory(), { onRoute(Route.UsageHistory()) })

        if (state.usageAccounts.isNotEmpty()) {
            SidebarHeading("Accounts")
        }

        for (account in state.usageAccounts) {
            val page = Route.UsageHistory(usageAccountKey(account))

            SidebarItem(usageAccountName(account), route == page, { onRoute(page) }, detail = account.plan?.let(::planName)) {
                Icon(agentIcon(account.agent), MyTheme.colors.textMuted, Tokens.Size.IconMd)
            }
        }
    }
}
