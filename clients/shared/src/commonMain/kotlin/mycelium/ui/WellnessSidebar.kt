package mycelium.ui

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier

enum class WellnessSection(val label: String, val icon: MyIcon) {
    Overview("Overview", MyIcon.Leaf),
    Activity("Activity", MyIcon.Clock),
    Skills("Skills", MyIcon.Star),
    Reflections("Reflections", MyIcon.BookOpen),
    Puzzles("Puzzles", MyIcon.Puzzle),
}

@Composable
internal fun WellnessSidebar(route: Route, onRoute: (Route) -> Unit, modifier: Modifier) {
    TabSidebar(modifier) {
        for (section in WellnessSection.entries) {
            SidebarItem(section.label, section.icon, route == Route.Wellness(section), { onRoute(Route.Wellness(section)) })
        }
    }
}
