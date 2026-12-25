package mycelium.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Modifier
import kotlinx.coroutines.delay
import mycelium.state.AppState
import mycelium.state.Store
import mycelium.state.appStatusWord

@Composable
internal fun AppsSidebar(store: Store, state: AppState, route: Route, onRoute: (Route) -> Unit, modifier: Modifier) {
    val colors = MyTheme.colors
    val apps = state.apps.orEmpty()
    val deploying = apps.any { it.status == "deploying" }

    LaunchedEffect(Unit) {
        store.load(AppsList) { store.refreshApps() }
    }

    LaunchedEffect(deploying) {
        while (deploying) {
            delay(AppPollMillis)
            attempt { store.refreshApps() }
        }
    }

    TabSidebar(modifier) {
        SidebarHeading("Apps") {
            MyButton({ onRoute(Route.New) }, text = "Deploy an app", size = ButtonSize.Sm, muted = true)
        }

        for (app in apps) {
            val health = when (app.status) {
                "running" -> colors.statusDone
                "deploying" -> colors.statusAttention
                "failed" -> colors.statusFailed
                else -> colors.textMuted
            }

            SidebarItem(app.name, (route as? Route.App)?.uuid == app.uuid, { onRoute(Route.App(app.uuid, viewing = true)) }, description = "${app.name}, ${appStatusWord(app.status)}") {
                Dot(health, size = Tokens.Space.S2)
            }
        }
    }
}
