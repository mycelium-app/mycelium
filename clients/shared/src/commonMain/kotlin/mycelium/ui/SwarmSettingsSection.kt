package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import mycelium.state.Store
import mycelium.state.joinableGroups

@Composable
fun SwarmSettingsSection(store: Store) {
    val state by store.state.collectAsState()
    val settings = state.swarmSettings
    val colours = groupColours(state.swarm)

    LaunchedEffect(Unit) {
        store.load { store.refreshSwarmSettings() }
        store.load { store.refreshSwarm() }
        store.load { store.refreshGroups() }
    }

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
        SectionTitle("Swarm", style = Tokens.Type.Title)

        if (settings == null) {
            Label("Loading the Swarm's settings", color = MyTheme.colors.textMuted)

            return@Column
        }

        LimitField(settings.dailyTokenCap.coerceAtMost(Int.MAX_VALUE.toLong()).toInt(), "Daily token cap") { cap ->
            store.updateSwarmSettings { it.copy(dailyTokenCap = cap.toLong()) }
        }

        if (settings.fiveHourLimit != null && settings.weeklyLimit != null) {
            Column {
                FieldHeading("Spend")
                WindowLimits(
                    settings.fiveHourLimit,
                    { limit -> store.updateSwarmSettings { it.copy(fiveHourLimit = limit) } },
                    settings.weeklyLimit,
                    { limit -> store.updateSwarmSettings { it.copy(weeklyLimit = limit) } },
                )
            }
        }

        Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            SectionTitle("Groups")

            for (group in state.joinableGroups) {
                val on = group.id in settings.enabledGroups

                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                    Checkbox(on, group.name, { store.updateSwarmSettings { it.copy(enabledGroups = if (on) it.enabledGroups - group.id else it.enabledGroups + group.id) } }, checkedState = "On", uncheckedState = "Off")
                    Dot(colours[group.id] ?: MyTheme.colors.textMuted)
                    Label(group.name)
                }
            }
        }

        TeamSettings(store)
    }
}
