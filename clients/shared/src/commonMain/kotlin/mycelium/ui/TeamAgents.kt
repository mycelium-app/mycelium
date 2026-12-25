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
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import mycelium.api.Assistant
import mycelium.api.CreateAssistantRequest
import mycelium.api.Duty
import mycelium.api.DutyResult
import mycelium.api.PickUpRequest
import mycelium.api.PutDutyRequest
import mycelium.api.OutlineAccount
import mycelium.api.OutlineCollection
import mycelium.api.PutRolesLocation
import mycelium.api.RolesLocation
import mycelium.api.Swarm
import mycelium.api.TeamRole
import mycelium.state.AppState
import mycelium.state.Choice
import mycelium.state.Store
import mycelium.state.dutyLine
import mycelium.state.newAgentGroup
import mycelium.state.swarmEnabledGroups

private val WakeKinds = listOf(
    "issue" to "A new issue or a comment on an issue",
    "push" to "A push to main",
    "ci_failure" to "A failed CI run on main",
    "dependency_release" to "A new release of a dependency",
)

private val WakeIntervals = listOf(1800, 3600, 7200, 14400, 43200, 86400).map { Choice(it.toString(), hours(it)) }
private val FiveHourLimits = listOf(30, 50, 70, 90).map { Choice(it.toString(), "$it%") }
private val WeeklyLimits = listOf(50, 70, 90).map { Choice(it.toString(), "$it%") }
private val TokenCaps = listOf(1_000_000L, 3_000_000L, 5_000_000L, 10_000_000L).map { Choice(it.toString(), tokens(it)) }

@Composable
internal fun WindowLimits(fiveHour: Double, onFiveHour: (Double) -> Unit, weekly: Double, onWeekly: (Double) -> Unit) {
    FlowRow(Modifier.heightIn(min = rowHeight()), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), itemVerticalAlignment = Alignment.CenterVertically) {
        Label("Only spare quota: pause while the 5-hour window is above")
        OptionMenu("Five-hour limit", FiveHourLimits, fiveHour.toInt().toString(), { onFiveHour(it.toDouble()) }, size = ButtonSize.Sm, variant = ButtonVariant.Outline)
    }

    FlowRow(Modifier.heightIn(min = rowHeight()), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), itemVerticalAlignment = Alignment.CenterVertically) {
        Label("Pause while the weekly window is above")
        OptionMenu("Weekly limit", WeeklyLimits, weekly.toInt().toString(), { onWeekly(it.toDouble()) }, size = ButtonSize.Sm, variant = ButtonVariant.Outline)
    }
}

private fun hours(seconds: Int): String = if (seconds < 3600) "${seconds / 60} min" else "${seconds / 3600} h"

private fun tokens(count: Long): String = "${count / 1_000_000}M"

private fun wakeSummary(duty: Duty): String {
    val kinds = mapOf("issue" to "new issue, comment on an issue", "push" to "push to main", "ci_failure" to "failed CI run on main", "dependency_release" to "dependency release")

    return (duty.wakeOn.mapNotNull { kinds[it] } + "every ${hours(duty.wakeEverySeconds)}").joinToString(", ")
}

private fun projectNames(state: AppState, ids: List<String>): String = ids.mapNotNull { state.projects[it]?.name }.joinToString(", ")

@Composable
private fun CheckLine(checked: Boolean, label: String, onToggle: () -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = rowHeight()), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
        Checkbox(checked, label, onToggle, checkedState = "On", uncheckedState = "Off")
        Label(label, Modifier.weight(1f))
    }
}

@Composable
internal fun FieldHeading(text: String) {
    Label(text, Modifier.semantics { heading() }, Tokens.Type.MetaStrong, MyTheme.colors.textMuted)
}

@Composable
fun NewAgentDialog(store: Store, state: AppState, swarm: Swarm, onDismiss: () -> Unit, onOpenSettings: () -> Unit, onCreated: (Assistant) -> Unit) {
    val colors = MyTheme.colors
    val groups = swarmEnabledGroups(swarm)
    val groupFilter = LocalGroupFilter.current
    var pickedGroup by remember { mutableStateOf<String?>(null) }
    val groupId = pickedGroup?.takeIf { id -> groups.any { it.id == id } } ?: newAgentGroup(swarm, groupFilter)
    var roles by remember { mutableStateOf<List<TeamRole>?>(null) }
    var role by remember { mutableStateOf<TeamRole?>(null) }
    var name by remember { mutableStateOf("") }
    var projects by remember(groupId) { mutableStateOf(state.projects.values.filter { groupId != null && it.groupId == groupId }.map { it.id }.toSet()) }
    var location by remember { mutableStateOf<RolesLocation?>(null) }
    var locationRead by remember { mutableStateOf(false) }
    var changingLocation by remember { mutableStateOf(false) }
    var duty by remember { mutableStateOf("") }
    var nameError by remember { mutableStateOf<String?>(null) }
    var dutyError by remember { mutableStateOf<String?>(null) }
    val loading = rememberAction()
    val runner = rememberAction()
    val projectChoices = state.projects.values.sortedBy { it.name.lowercase() }.map { Choice(it.id, it.name) }

    LaunchedEffect(Unit) {
        loading {
            location = store.api.teamRolesLocation()
            locationRead = true

            if (location != null) {
                roles = store.api.teamRoles()
            }
        }
    }

    fun locate(chosen: RolesLocation) {
        location = chosen
        changingLocation = false
        roles = null
        role = null
        loading { roles = store.api.teamRoles() }
    }

    fun pick(chosen: TeamRole) {
        role = chosen
        name = chosen.name
        duty = chosen.duty.orEmpty()
        nameError = null
        dutyError = null
    }

    fun create() {
        nameError = "Enter a name for the agent.".takeIf { name.isBlank() }
        dutyError = "Enter the duty it works on.".takeIf { duty.isBlank() }

        if (nameError != null || dutyError != null) {
            return
        }

        runner {
            val created = store.createAssistant(CreateAssistantRequest(name.trim(), null, groupId, null))
            val chosen = role
            val request = PutDutyRequest(
                text = duty.trim(),
                role = chosen?.name,
                wakeEverySeconds = chosen?.wakeEverySeconds,
                fiveHourLimit = chosen?.fiveHourLimit,
                weeklyLimit = chosen?.weeklyLimit,
                dailyTokenCap = chosen?.dailyTokenCap,
                wakeOn = chosen?.wakeOn,
                projectIds = projects.toList(),
                branchPrefix = chosen?.branchPrefix,
                commentWriteUp = chosen?.commentWriteUp,
                postDigest = chosen?.postDigest,
            )

            store.setDuty(created.id) { store.api.putDuty(created.id, request) }
            onCreated(created)
        }
    }

    Dialog(onDismiss) {
        Label("New agent", Modifier.semantics { heading() }, Tokens.Type.Title)

        if (groupId == null) {
            Label("The Swarm is off for every group. Turn a group on in Settings, Swarm.")

            FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                MyButton(onDismiss, text = "Cancel", muted = true)
                MyButton(onOpenSettings, text = "Open Settings, Swarm", variant = ButtonVariant.Outline)
            }

            return@Dialog
        }

        Column(dialogBody(), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4)) {
            val shownLocation = location.takeUnless { changingLocation }

            Label(shownLocation?.let { "Roles are documents under Team in ${it.collectionName} on ${it.integrationName}. Add a document there to add a role." } ?: "Roles are documents under Team in an Outline collection. Choose where they live.", style = Tokens.Type.Meta, color = colors.textMuted)

            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                FieldHeading("Role")

                loading.failure?.let { ErrorBanner(it, onDismiss = { loading.failure = null }) }

                if (locationRead && shownLocation == null) {
                    RolesLocationPicker(store, location, ::locate)
                }

                if (shownLocation != null && roles == null && loading.running) {
                    Label("Reading the roles from Outline", style = Tokens.Type.Meta, color = colors.textMuted)
                }

                if (shownLocation != null && roles?.isEmpty() == true) {
                    Label("${shownLocation.collectionName} has no roles yet.", style = Tokens.Type.Meta, color = colors.textMuted)
                    MyButton({ loading { roles = store.api.addBaseTeamRoles() } }, text = "Add the four base roles here", variant = ButtonVariant.Outline)
                }

                for (option in roles.orEmpty()) {
                    RadioRow(role?.name == option.name, { pick(option) }, bordered = true) {
                        Column(Modifier.weight(1f)) {
                            Label(option.name)
                            option.description?.let { Label(it, style = Tokens.Type.Meta, color = colors.textMuted) }
                        }
                    }
                }

                if (shownLocation != null) {
                    MyButton({ changingLocation = true }, text = "Change where roles live", muted = true, size = ButtonSize.Sm, flush = true)
                }
            }

            TextInput(name, { name = it; nameError = null }, label = "Name", placeholder = "Patch scout", error = nameError, modifier = Modifier.fillMaxWidth())

            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                FieldHeading("Group")
                OptionMenu(
                    "Group",
                    groups.map { Choice(it.id, it.name) },
                    groupId,
                    { pickedGroup = it },
                    buttonText = groups.first { it.id == groupId }.name,
                    variant = ButtonVariant.Outline,
                )
            }

            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                FieldHeading("Projects")
                Label("The repositories it watches and prepares branches in.", style = Tokens.Type.Meta, color = colors.textMuted)
                OptionMenu(
                    "Projects",
                    projectChoices,
                    null,
                    { id -> projects = if (id in projects) projects - id else projects + id },
                    chosen = projects,
                    buttonText = projectNames(state, projects.toList()).ifEmpty { "Choose projects" },
                    variant = ButtonVariant.Outline,
                )
            }

            TextArea(duty, { duty = it; dutyError = null }, label = "Duty", error = dutyError, minLines = 3)
        }

        runner.failure?.let { ErrorBanner(it, onDismiss = { runner.failure = null }) }

        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            MyButton(onDismiss, text = "Cancel", muted = true)
            MyButton(::create, text = if (runner.running) "Creating" else "Create", reserve = listOf("Creating", "Create"), variant = ButtonVariant.Outline)
        }
    }
}

@Composable
fun DutySettings(store: Store, state: AppState, assistant: Assistant) {
    val colors = MyTheme.colors
    val saved = state.duties[assistant.id]
    val runner = rememberAction(assistant.id)

    LaunchedEffect(assistant.id) {
        store.load { store.refreshDuty(assistant.id) }
    }

    if (saved == null) {
        Label("Loading the duty", color = colors.textMuted)

        return
    }

    var text by remember(assistant.id, saved.text) { mutableStateOf(saved.text) }
    var wakeOn by remember(assistant.id, saved.wakeOn) { mutableStateOf(saved.wakeOn.toSet()) }
    var every by remember(assistant.id, saved.wakeEverySeconds) { mutableStateOf(saved.wakeEverySeconds) }
    var fiveHour by remember(assistant.id, saved.fiveHourLimit) { mutableStateOf(saved.fiveHourLimit) }
    var weekly by remember(assistant.id, saved.weeklyLimit) { mutableStateOf(saved.weeklyLimit) }
    var cap by remember(assistant.id, saved.dailyTokenCap) { mutableStateOf(saved.dailyTokenCap) }
    var comment by remember(assistant.id, saved.commentWriteUp) { mutableStateOf(saved.commentWriteUp) }
    var digest by remember(assistant.id, saved.postDigest) { mutableStateOf(saved.postDigest) }
    var textError by remember(assistant.id) { mutableStateOf<String?>(null) }

    fun save() {
        if (text.isBlank()) {
            textError = "Enter the duty this agent works on."

            return
        }

        runner {
            val request = PutDutyRequest(text.trim(), saved.role, every, fiveHour, weekly, cap, WakeKinds.map { it.first }.filter { it in wakeOn }, saved.projectIds, saved.branchPrefix, comment, digest)

            store.setDuty(assistant.id) { store.api.putDuty(assistant.id, request) }
        }
    }

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4)) {
        saved.role?.let { role ->
            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                FieldHeading("Role")
                Label(role)
                Label("From Outline, Agents/Team/$role. Changes there apply at the next round.", style = Tokens.Type.Meta, color = colors.textMuted)
            }
        }

        TextArea(text, { text = it; textError = null }, label = "Duty", error = textError, minLines = 3)

        Column {
            FieldHeading("Wake on")

            for ((kind, label) in WakeKinds) {
                CheckLine(kind in wakeOn, label) { wakeOn = if (kind in wakeOn) wakeOn - kind else wakeOn + kind }
            }

            FlowRow(Modifier.heightIn(min = rowHeight()), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), itemVerticalAlignment = Alignment.CenterVertically) {
                Label("Every")
                OptionMenu("Wake every", WakeIntervals, every.toString(), { every = it.toInt() }, size = ButtonSize.Sm, variant = ButtonVariant.Outline)
                Label("when nothing else woke it")
            }
        }

        Column {
            FieldHeading("Spend")

            WindowLimits(fiveHour, { fiveHour = it }, weekly, { weekly = it })

            FlowRow(Modifier.heightIn(min = rowHeight()), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), itemVerticalAlignment = Alignment.CenterVertically) {
                Label("At most")
                OptionMenu("Tokens a day", TokenCaps, cap.toString(), { cap = it.toLong() }, size = ButtonSize.Sm, variant = ButtonVariant.Outline)
                Label("tokens a day")
            }
        }

        Column {
            FieldHeading("Results")
            CheckLine(comment, "Comment the write-up on the Mycelium issue and link the branch") { comment = !comment }
            CheckLine(digest, "Post a daily digest to the feed") { digest = !digest }
        }


        runner.failure?.let { ErrorBanner(it, onDismiss = { runner.failure = null }) }

        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            if (saved.paused) {
                MyButton({ runner { store.setDuty(assistant.id) { store.api.resumeDuty(assistant.id) } } }, text = "Resume duty", muted = true)
            } else {
                MyButton({ runner { store.setDuty(assistant.id) { store.api.pauseDuty(assistant.id) } } }, text = "Pause duty", muted = true)
            }

            MyButton(::save, text = if (runner.running) "Saving" else "Save", reserve = listOf("Saving", "Save"), variant = ButtonVariant.Outline)
        }
    }
}

@Composable
fun DutyPanel(store: Store, state: AppState, assistant: Assistant, onOpenConversation: (String) -> Unit, onOpenIssue: (String) -> Unit) {
    val colors = MyTheme.colors
    val duty = state.duties[assistant.id]
    val results = state.dutyResults[assistant.id].orEmpty()
    val runner = rememberAction(assistant.id)

    LaunchedEffect(assistant.id) {
        store.load { store.refreshDuty(assistant.id) }
        store.load { store.refreshProjects() }
    }

    if (duty == null) {
        return
    }

    Column(Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S3), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
        Column(Modifier.fillMaxWidth().background(colors.bgPanel, BlockShape).padding(Tokens.Space.S3), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), itemVerticalAlignment = Alignment.CenterVertically) {
                Label("Duty", Modifier.semantics { heading() }, Tokens.Type.UiStrong)
                Label(assistant.duty?.let { dutyLine(it) } ?: duty.state, Modifier.weight(1f), Tokens.Type.Meta, colors.textMuted)

                if (duty.state != "working") {
                    MyButton({ runner { store.setDuty(assistant.id) { store.api.runDuty(assistant.id) } } }, text = "Run now", size = ButtonSize.Sm, variant = ButtonVariant.Outline)
                }

                if (duty.paused) {
                    MyButton({ runner { store.setDuty(assistant.id) { store.api.resumeDuty(assistant.id) } } }, text = "Resume", size = ButtonSize.Sm, muted = true)
                } else {
                    MyButton({ runner { store.setDuty(assistant.id) { store.api.pauseDuty(assistant.id) } } }, text = "Pause", size = ButtonSize.Sm, muted = true)
                }
            }

            Label(duty.text)
            Label(
                "Wakes on: ${wakeSummary(duty)}. Spends only spare quota: pauses while the 5-hour window is above ${duty.fiveHourLimit.toInt()}% or the weekly above ${duty.weeklyLimit.toInt()}%, at most ${tokens(duty.dailyTokenCap)} tokens a day. Never pushes, comments on GitHub or opens pull requests.",
                style = Tokens.Type.Meta,
                color = colors.textMuted,
            )

            duty.reason?.takeIf { duty.state != "working" }?.let { Label(it, style = Tokens.Type.Meta, color = colors.statusAttention) }
            runner.failure?.let { ErrorBanner(it, onDismiss = { runner.failure = null }) }
        }

        if (results.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                    Label("Ready for you", Modifier.semantics { heading() }, Tokens.Type.UiStrong)
                    Label(if (results.size == 1) "1 issue" else "${results.size} issues", style = Tokens.Type.Meta, color = colors.textMuted)
                }

                for (result in results) {
                    ResultRow(store, state, assistant, result, onOpenConversation, onOpenIssue)
                }
            }
        }
    }

    Hairline()
}

@Composable
private fun ResultRow(store: Store, state: AppState, assistant: Assistant, result: DutyResult, onOpenConversation: (String) -> Unit, onOpenIssue: (String) -> Unit) {
    val colors = MyTheme.colors
    val runner = rememberAction(result.issueId)
    val agent = state.conversations[assistant.conversationId]?.agent ?: "claude"
    val detail = listOfNotNull(result.project, result.branch, result.summary.takeIf { result.state != "retesting" } ?: "Main moved; retesting").joinToString(" · ")

    Column(Modifier.fillMaxWidth().padding(vertical = Tokens.Space.S1), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), itemVerticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Label("#${result.number} ${result.title}")
                Label(detail, style = Tokens.Type.Meta, color = colors.textMuted)
            }

            when {
                result.state == "retesting" -> Tag("Retesting")
                result.state == "stale" -> Tag("Stale")
                result.branch == null -> MyButton({ onOpenIssue(result.issueId) }, text = "Read write-up", size = ButtonSize.Sm, muted = true, description = "Read the write-up for #${result.number}")
                else -> MyButton({ runner { onOpenConversation(store.api.pickUpResult(assistant.id, result.issueId, PickUpRequest(agent)).id) } }, text = if (runner.running) "Opening" else "Pick up", reserve = listOf("Opening", "Pick up"), size = ButtonSize.Sm, variant = ButtonVariant.Outline, description = "Pick up #${result.number}")
            }
        }

        runner.failure?.let { ErrorBanner(it, onDismiss = { runner.failure = null }) }
    }
}

internal fun teamSubtitle(state: AppState, duty: Duty?): String? = duty?.let { listOf("Team", projectNames(state, it.projectIds)).filter(String::isNotEmpty).joinToString(" · ") }


@Composable
internal fun RolesLocationPicker(store: Store, current: RolesLocation?, onSet: (RolesLocation) -> Unit) {
    val colors = MyTheme.colors
    var outlines by remember { mutableStateOf<List<OutlineAccount>?>(null) }
    var account by remember(current) { mutableStateOf(current?.integrationId) }
    var collections by remember { mutableStateOf<List<OutlineCollection>?>(null) }
    val loading = rememberAction()
    val saving = rememberAction()

    LaunchedEffect(Unit) {
        loading { outlines = store.api.teamRoleOutlines() }
    }

    LaunchedEffect(account) {
        collections = null
        account?.let { chosen -> loading { collections = store.api.teamRoleCollections(chosen) } }
    }

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        loading.failure?.let { ErrorBanner(it, onDismiss = { loading.failure = null }) }
        saving.failure?.let { ErrorBanner(it, onDismiss = { saving.failure = null }) }

        if (outlines?.isEmpty() == true) {
            Label("Add an Outline integration in Settings, Integrations, then choose it here.", style = Tokens.Type.Meta, color = colors.textMuted)

            return@Column
        }

        FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                Label("Outline account", style = Tokens.Type.Meta, color = colors.textMuted)
                OptionMenu(
                    "Outline account",
                    outlines.orEmpty().map { Choice(it.id, it.name) },
                    account,
                    { account = it },
                    buttonText = outlines?.firstOrNull { it.id == account }?.name ?: "Choose an account",
                    variant = ButtonVariant.Outline,
                )
            }

            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                Label("Collection", style = Tokens.Type.Meta, color = colors.textMuted)
                OptionMenu(
                    "Collection",
                    collections.orEmpty().map { Choice(it.id, it.name) },
                    current?.collectionId?.takeIf { current.integrationId == account },
                    { id -> account?.let { chosen -> saving { onSet(store.api.putTeamRolesLocation(PutRolesLocation(chosen, id))) } } },
                    buttonText = collections?.firstOrNull { it.id == current?.collectionId && current.integrationId == account }?.name ?: if (account == null) "Choose an account first" else "Choose a collection",
                    variant = ButtonVariant.Outline,
                )
            }
        }
    }
}

@Composable
fun TeamSettings(store: Store) {
    val colors = MyTheme.colors
    var location by remember { mutableStateOf<RolesLocation?>(null) }
    var read by remember { mutableStateOf(false) }
    val loading = rememberAction()

    LaunchedEffect(Unit) {
        loading {
            location = store.api.teamRolesLocation()
            read = true
        }
    }

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        SectionTitle("Where roles live")
        loading.failure?.let { ErrorBanner(it, onDismiss = { loading.failure = null }) }

        if (read) {
            RolesLocationPicker(store, location) { location = it }
        }
    }
}
