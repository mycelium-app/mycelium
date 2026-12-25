package mycelium.ui

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier

enum class ActivitySection(val label: String, val icon: MyIcon) {
    Overview("Overview", MyIcon.ChartBars),
    Projects("Projects", MyIcon.List),
    Nodes("Nodes", MyIcon.Desktop),
    Conversations("Conversations", MyIcon.Chat),
}

@Composable
internal fun ActivitySidebar(route: Route, onRoute: (Route) -> Unit, modifier: Modifier) {
    TabSidebar(modifier) {
        for (section in ActivitySection.entries) {
            SidebarItem(section.label, section.icon, route == Route.Activity(section), { onRoute(Route.Activity(section)) })
        }
    }
}
