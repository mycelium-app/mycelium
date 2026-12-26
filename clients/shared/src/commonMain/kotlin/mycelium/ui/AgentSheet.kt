package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlin.time.Instant
import kotlinx.coroutines.delay
import mycelium.api.Duty
import mycelium.api.PutDutyRequest
import mycelium.api.Schedule
import mycelium.api.SwarmAgent
import mycelium.state.AppState
import mycelium.state.MessengerKind
import mycelium.state.QueueFailure
import mycelium.state.Store
import mycelium.state.describeCron
import mycelium.state.stoppable
import mycelium.state.swarmAgentPlace
import mycelium.state.swarmBusiestLine
import mycelium.state.swarmLastMessageLine
import mycelium.state.swarmWritingLine
import mycelium.state.utcStamp

internal val AgentSheetWidth = 340.dp
private const val SheetTickMillis = 10_000L

@Composable
internal fun AgentSheet(store: Store, state: AppState, replay: SwarmReplay?, agent: SwarmAgent, colours: Map<String?, Color>, tokensAMinute: Long?, onRoute: (Route) -> Unit, onClose: () -> Unit, modifier: Modifier) {
    val colors = MyTheme.colors
    val clock = LocalClock.current
    var now by remember { mutableStateOf(clock.now()) }
    val schedules = state.schedules.values.filter { replay == null && !it.proposed && (it.agentConversationId == agent.id || it.assistantId == agent.id) }.sortedBy { it.createdAt }
    val duty = state.duties[agent.id].takeIf { replay == null }
    var editing by remember(agent.id) { mutableStateOf(false) }

    LaunchedEffect(agent.id) {
        store.load { store.refreshDuty(agent.id) }
        store.load { store.refreshSchedules() }

        while (true) {
            now = clock.now()
            delay(SheetTickMillis)
        }
    }

    Column(
        modifier
            .background(colors.bgPanel)
            .semantics { contentDescription = "Selected agent" }
            .verticalScrollWithBar()
            .padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S4),
        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3),
    ) {
        AgentSummary(store, state, replay, agent, colours, tokensAMinute, replay?.now ?: now, onRoute, onClose)

        if (duty != null || (replay == null && agent.kind != MessengerKind && agent.id in state.dutyResults)) {
            DutySection(store, agent, duty, now, editing) { editing = it }
        }

        if (schedules.isNotEmpty()) {
            Column {
                FieldHeading("Schedules")

                for (schedule in schedules) {
                    ScheduleLine(store, state, schedule, now)
                }
            }
        }

        if (duty != null && !editing) {
            DutyActions(store, agent, duty, state.dutyFailures[agent.id])
        }
    }
}

@Composable
private fun AgentSummary(store: Store, state: AppState, replay: SwarmReplay?, agent: SwarmAgent, colours: Map<String?, Color>, tokensAMinute: Long?, now: Instant, onRoute: (Route) -> Unit, onClose: () -> Unit) {
    val colors = MyTheme.colors
    val swarm = replay?.swarm ?: state.swarm
    val edges = swarm?.edges.orEmpty()
    val names = swarm?.agents.orEmpty().associate { it.id to it.name }
    val groupNames = state.swarm?.groups.orEmpty().associate { it.id to it.name } + state.groups.mapValues { it.value.name }
    val opens = agent.assistantId?.let { Route.Assistant(it) } ?: agent.conversationId?.let { Route.Chat(it) }

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                Dot(if (agent.kind == MessengerKind) messengerColour() else colours[agent.groupId] ?: colors.textMuted)
                Label(agent.name, Modifier.semantics { heading() }, Tokens.Type.Title, maxLines = 2)
            }

            MyButton(onClose, icon = MyIcon.Close, description = "Close", size = ButtonSize.Sm, muted = true)
        }

        Label("${swarmAgentPlace(agent, groupNames)} · ${agentStatusText(agent.status)}", style = Tokens.Type.Meta, color = colors.textMuted)
        agent.doing?.takeIf { it != state.duties[agent.id]?.lastFailure }?.let { Label(it) }

        for (line in listOfNotNull(swarmWritingLine(agent.status, tokensAMinute).takeIf { agent.status == "working" }, swarmLastMessageLine(agent.id, edges, names, now), swarmBusiestLine(agent.id, edges, names))) {
            Label(line, style = Tokens.Type.Meta, color = colors.textMuted)
        }

        state.swarmStopFailures[agent.id]?.let { RefusalLine(it) }

        FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            if (opens != null) {
                MyButton({ onRoute(opens) }, text = "Open", description = "Open ${agent.name}", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
            }

            if (replay == null && stoppable(agent)) {
                MyButton({ store.stopSwarmAgent(agent.id) }, text = "Stop", description = "Stop ${agent.name}", size = ButtonSize.Sm)
            }
        }
    }
}

private fun agentStatusText(status: String): String = when (status) {
    "working" -> "Working"
    "sleeping" -> "Sleeping"
    "waiting" -> "Waiting for spare quota"
    "paused" -> "Paused"
    "failed" -> "Stopped with an error"
    else -> "Idle"
}

@Composable
private fun DutySection(store: Store, agent: SwarmAgent, duty: Duty?, now: Instant, editing: Boolean, onEditing: (Boolean) -> Unit) {
    val colors = MyTheme.colors

    if (editing) {
        DutyEditor(store, agent, duty, onDone = { onEditing(false) })
    } else if (duty == null) {
        Row { MyButton({ onEditing(true) }, text = "Add a duty", icon = MyIcon.Plus, variant = ButtonVariant.Outline, size = ButtonSize.Sm) }
    } else {
        Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Label("Duty", Modifier.weight(1f).semantics { heading() }, Tokens.Type.MetaStrong, colors.textMuted)
                MyButton({ onEditing(true) }, icon = MyIcon.Pencil, description = "Edit duty", size = ButtonSize.Sm, muted = true)
            }

            Label(duty.text, Modifier.fillMaxWidth().background(colors.bgRaised, BlockShape).padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2))
        }

        Column {
            FieldHeading("Wake on")
            Label("Every ${hours(duty.wakeEverySeconds)}")

            for ((kind, label) in WakeKinds) {
                if (kind in duty.wakeOn) {
                    Label(label)
                }
            }
        }

        Column {
            FieldHeading("Runs")
            Label(nextRound(duty, now))
            duty.lastFailedAt?.let { Label("Last run failed at ${utcStamp(it, now)}${duty.lastFailure?.let { failure -> ": $failure" }.orEmpty()}", color = colors.statusFailed) }
        }

        if (duty.docker) {
            Column {
                FieldHeading("Docker")

                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                    Label("Allowed for this duty", Modifier.weight(1f))
                    MyButton({ store.changeDuty(agent.id, "Not withdrawn.", duty.copy(docker = false)) { store.api.withdrawDutyDocker(agent.id) } }, text = "Withdraw", description = "Withdraw Docker", size = ButtonSize.Sm)
                }
            }
        }
    }
}

@Composable
private fun DutyActions(store: Store, agent: SwarmAgent, duty: Duty, failure: QueueFailure?) {
    var removing by remember(agent.id) { mutableStateOf(false) }

    failure?.let { RefusalLine(it) }

    FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        if (duty.state != "working") {
            MyButton({ store.changeDuty(agent.id, "Not started.", duty.copy(state = "working", reason = null)) { store.api.runDuty(agent.id) } }, text = "Run now", size = ButtonSize.Sm, variant = ButtonVariant.Outline)
        }

        if (duty.paused) {
            MyButton({ store.changeDuty(agent.id, "Not resumed.", duty.copy(paused = false)) { store.api.resumeDuty(agent.id) } }, text = "Resume", size = ButtonSize.Sm, muted = true)
        } else {
            MyButton({ store.changeDuty(agent.id, "Not paused.", duty.copy(paused = true)) { store.api.pauseDuty(agent.id) } }, text = "Pause", size = ButtonSize.Sm, muted = true)
        }

        MyButton({ removing = true }, text = "Remove duty", size = ButtonSize.Sm, muted = true)
    }

    if (removing) {
        ConfirmDialog("Remove this duty?", "${agent.name} starts no more rounds. The agent and its conversation are kept.", "Remove duty", onDismiss = { removing = false }, onConfirm = {
            removing = false
            store.changeDuty(agent.id, "Not removed.", null) {
                store.api.deleteDuty(agent.id)

                null
            }
        })
    }
}

private fun nextRound(duty: Duty, now: Instant): String = when {
    duty.state == "working" -> "Working on a round"
    duty.paused -> "Paused"
    duty.state == "waiting_for_quota" -> "Waiting for spare quota"
    duty.sleepUntil != null -> "Next ${utcStamp(duty.sleepUntil, now)}"
    else -> "Not planned"
}

@Composable
private fun DutyEditor(store: Store, agent: SwarmAgent, saved: Duty?, onDone: () -> Unit) {
    var text by remember(agent.id) { mutableStateOf(saved?.text.orEmpty()) }
    var every by remember(agent.id) { mutableStateOf(saved?.wakeEverySeconds ?: DefaultWakeSeconds) }
    var wakeOn by remember(agent.id) { mutableStateOf(saved?.wakeOn.orEmpty().toSet()) }
    var textError by remember(agent.id) { mutableStateOf<String?>(null) }
    val runner = rememberAction(agent.id)

    fun save() {
        if (text.isBlank()) {
            textError = "Enter the duty this agent works on."

            return
        }

        val request = PutDutyRequest(text.trim(), saved?.role, saved?.rolePageId, every, wakeOn = WakeKinds.map { it.first }.filter { it in wakeOn }, projectIds = saved?.projectIds ?: listOfNotNull(agent.projectId))

        if (saved == null) {
            runner {
                store.setDuty(agent.id) { store.api.putDuty(agent.id, request) }
                onDone()
            }
        } else {
            store.changeDuty(agent.id, "Not saved.", saved.copy(text = request.text, wakeEverySeconds = every, wakeOn = request.wakeOn.orEmpty())) { store.api.putDuty(agent.id, request) }
            onDone()
        }
    }

    TextArea(text, { text = it; textError = null }, label = "Duty", error = textError, minLines = 3)

    Column {
        FieldHeading("Wake on")

        FlowRow(Modifier.heightIn(min = rowHeight()), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), itemVerticalAlignment = Alignment.CenterVertically) {
            Label("Every")
            OptionMenu("Wake every", WakeIntervals, every.toString(), { every = it.toInt() }, size = ButtonSize.Sm, variant = ButtonVariant.Outline, buttonText = hours(every))
        }

        for ((kind, label) in WakeKinds) {
            CheckLine(kind in wakeOn, label) { wakeOn = if (kind in wakeOn) wakeOn - kind else wakeOn + kind }
        }
    }

    runner.failure?.let { ErrorBanner(it, onDismiss = { runner.failure = null }) }

    FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        MyButton(::save, text = if (runner.running) "Saving" else "Save", reserve = listOf("Saving", "Save"), size = ButtonSize.Sm, variant = ButtonVariant.Outline)
        MyButton(onDone, text = "Cancel", size = ButtonSize.Sm, muted = true)
    }
}

private const val DefaultWakeSeconds = 7200

@Composable
private fun ScheduleLine(store: Store, state: AppState, schedule: Schedule, now: Instant) {
    val colors = MyTheme.colors
    val lastRun = state.scheduleRuns.filter { it.scheduleId == schedule.id }.maxByOrNull { it.ranAt }

    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        Column(Modifier.weight(1f)) {
            Label("${schedule.prompt.lineSequence().first()}, ${describeCron(schedule.cron)} ${schedule.timeZone}", maxLines = 3)
            Label(if (schedule.paused) "Paused" else "Next ${utcStamp(schedule.nextRunAt, now)}", color = colors.textMuted)
            lastRun?.takeIf { it.outcome == SkippedOutcome }?.let { Label("Last run failed at ${utcStamp(it.ranAt, now)}${it.reason?.let { reason -> ": $reason" }.orEmpty()}", color = colors.statusFailed) }
        }

        ScheduleActions(schedule, store, state)
    }
}
