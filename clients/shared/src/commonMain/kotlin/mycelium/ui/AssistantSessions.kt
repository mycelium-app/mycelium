package mycelium.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import kotlin.time.Clock
import kotlin.time.Instant
import mycelium.api.Assistant
import mycelium.api.AssistantSession
import mycelium.state.Store
import mycelium.state.instantOrNull
import mycelium.state.utcStamp

@Composable
internal fun SessionsMenu(store: Store, assistant: Assistant, shown: String?, onPick: (String) -> Unit) {
    var open by remember(assistant.id) { mutableStateOf(false) }
    var query by remember(assistant.id) { mutableStateOf("") }
    var sessions by remember(assistant.id) { mutableStateOf<List<AssistantSession>?>(null) }
    val runner = rememberAction(assistant.id)
    val touch = LocalTouch.current

    LaunchedEffect(open) {
        if (open) {
            query = ""
            runner { sessions = store.api.assistantSessions(assistant.id) }
        }
    }

    Box {
        MyButton(
            { open = true },
            text = "Sessions".takeUnless { touch },
            icon = MyIcon.Restore,
            description = "Sessions",
            muted = true,
            size = ButtonSize.Sm,
            selected = open,
            trailingIcon = MyIcon.ChevronDown.takeUnless { touch },
        )

        if (open) {
            MenuPopup(onDismiss = { open = false }, width = Tokens.Size.SessionsMenu, loading = sessions == null && runner.failure == null) {
                TextInput(query, { query = it }, label = "Search sessions", showLabel = false, placeholder = "Search sessions", leadingIcon = MyIcon.Search, modifier = Modifier.padding(Tokens.Space.S1))
                runner.failure?.let { ErrorBanner(it, onDismiss = { runner.failure = null }) }

                val now = Clock.System.now()
                val matching = sessions.orEmpty().filter { query.isBlank() || it.title.contains(query.trim(), ignoreCase = true) }

                if (sessions != null && matching.isEmpty()) {
                    MenuLabel(if (sessions.orEmpty().isEmpty()) "No sessions yet" else "No sessions match")
                }

                for ((group, members) in matching.groupBy { sessionGroup(it.startedAt, now) }) {
                    MenuLabel(group)

                    for (session in members) {
                        MenuItem(
                            session.title,
                            onClick = { open = false; onPick(session.id) },
                            checked = session.id == shown,
                            hint = "Current".takeIf { session.current },
                            detail = "${sessionStarted(session.startedAt, now)} · ${if (session.turns == 1L) "1 turn" else "${session.turns} turns"}",
                        )
                    }
                }
            }
        }
    }
}

private fun daysBefore(iso: String, now: Instant): Long? = instantOrNull(iso)?.let { now.epochSeconds.floorDiv(86_400L) - it.epochSeconds.floorDiv(86_400L) }

private fun sessionGroup(iso: String, now: Instant): String = when (daysBefore(iso, now)) {
    0L -> "Today"
    in 1L..6L -> "This week"
    else -> "Earlier"
}

private fun sessionStarted(iso: String, now: Instant): String {
    val clock = instantOrNull(iso)?.let { utcStamp(iso, now = it) } ?: return iso

    return when (daysBefore(iso, now)) {
        0L -> "Today, $clock"
        1L -> "Yesterday, $clock"
        else -> "${utcStamp(iso, now, dateOnEarlierDays = true)}, $clock"
    }
}
