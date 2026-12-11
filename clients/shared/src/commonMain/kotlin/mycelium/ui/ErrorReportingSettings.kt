package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import mycelium.api.Conversation
import mycelium.api.CreateErrorReportRouteRequest
import mycelium.api.ErrorReportRoute
import mycelium.api.ErrorReportingPart
import mycelium.api.ErrorReportingSettings
import mycelium.api.GlitchtipProject
import mycelium.api.Project
import mycelium.api.UpdateErrorReportingRequest
import mycelium.state.Store
import mycelium.state.utcStamp

private val PartNames = mapOf("server" to "Server", "web" to "Web app", "desktop" to "Desktop app", "android" to "Android app", "node" to "Nodes")

@Composable
fun ErrorReportingSettings(store: Store) {
    val colors = MyTheme.colors
    val state by store.state.collectAsState()
    val loadFailures by store.loadFailures.collectAsState()
    var settings by remember { mutableStateOf<ErrorReportingSettings?>(null) }
    var settingDsn by remember { mutableStateOf<ErrorReportingPart?>(null) }
    var adding by remember { mutableStateOf(false) }
    var added by remember { mutableStateOf<ErrorReportRoute?>(null) }
    var removingDsn by remember { mutableStateOf<ErrorReportingPart?>(null) }
    var removingRoute by remember { mutableStateOf<ErrorReportRoute?>(null) }
    val platform = LocalPlatform.current
    val runner = rememberAction()
    val load = { store.load("error-reporting") { settings = store.api.errorReporting() } }

    LaunchedEffect(state.errorReportingRevision) {
        load()
    }

    fun save(request: UpdateErrorReportingRequest) {
        runner {
            store.api.updateErrorReporting(request)
            settings = store.api.errorReporting()
        }
    }

    Column(Modifier.widthIn(max = Tokens.Size.Page), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S6)) {
        Label("Error reporting", Modifier.semantics { heading() }, Tokens.Type.UiStrong)

        runner.failure?.let { ErrorBanner(it, onDismiss = { runner.failure = null }) }

        ListFrame("error-reporting", settings != null, "error-reporting" in loadFailures, 1, load, "") {
            val current = settings ?: return@ListFrame

            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S6)) {
                Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                    Label("This Mycelium", Modifier.semantics { heading() }, Tokens.Type.UiStrong)
                    SavedField(current.address, "GlitchTip address", placeholder = "https://glitchtip.example.com", hint = "Message content, tokens and email addresses are removed before a report leaves a device.") { save(UpdateErrorReportingRequest(address = it.trim())) }
                    SavedField("", "API token", placeholder = "", hint = if (current.hasApiToken) "Saved. Enter a new token to replace it." else "Needs the project:read and event:read scopes, to name each part's project and count events.", masked = true) { token -> if (token.isNotBlank()) save(UpdateErrorReportingRequest(apiToken = token.trim())) }
                    Table(
                        listOf(Col("Part", 96.dp, weight = 1f), Col("GlitchTip project", 120.dp, weight = 1.4f), Col("Last report (UTC)", 120.dp, priority = 1), ActionColumn),
                        current.parts.size,
                        { row, column ->
                            val part = current.parts[row]

                            when (column) {
                                0 -> TableCell.Text(PartNames[part.part] ?: part.part)
                                1 -> TableCell.Text(part.project ?: if (part.hasDsn) "DSN set" else "Not sent", color = if (part.project == null) colors.textMuted else null)
                                2 -> TableCell.Text(part.lastReportAt?.let { utcStamp(it).removeSuffix(" UTC") } ?: "None yet", color = if (part.lastReportAt == null) colors.textMuted else null)
                                else -> TableCell.Slot {
                                    RowMenu(PartNames[part.part] ?: part.part) { close ->
                                        MenuItem("Set DSN", { close(); settingDsn = part })

                                        if (part.hasDsn) {
                                            MenuItem("Remove", { close(); removingDsn = part })
                                        }
                                    }
                                }
                            }
                        },
                    )
                }

                Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                        Label("Errors to issues", Modifier.semantics { heading() }, Tokens.Type.UiStrong)
                        MyButton({ adding = true }, text = "Add a GlitchTip project", icon = MyIcon.Plus, variant = ButtonVariant.Outline)
                    }

                    Label("Errors open an issue for the row's owner chat as soon as GlitchTip reports them. Warnings wait until they reach the limits below.", style = Tokens.Type.Meta, color = colors.textMuted)

                    FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S4), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                        LimitField(current.usersADay, "Users a day") { save(UpdateErrorReportingRequest(usersADay = it)) }
                        LimitField(current.eventsADay, "Events a day") { save(UpdateErrorReportingRequest(eventsADay = it)) }
                    }

                    if (current.routes.isNotEmpty()) {
                        Table(
                            listOf(Col("GlitchTip project", 110.dp, weight = 1f), Col("Mycelium project", 100.dp, weight = 1f), Col("Owner chat", 100.dp, weight = 1f, priority = 1), Col("Webhook address", 160.dp, weight = 1.6f, priority = 1), ActionColumn),
                            current.routes.size,
                            { row, column ->
                                val route = current.routes[row]

                                when (column) {
                                    0 -> TableCell.Text(route.glitchtipProject)
                                    1 -> TableCell.Text(route.projectName)
                                    2 -> TableCell.Text(route.ownerConversationTitle ?: "None", color = if (route.ownerConversationTitle == null) colors.textMuted else null)
                                    3 -> TableCell.Slot(route.webhookUrl, 64.dp) {
                                        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                                            Label(route.webhookUrl, Modifier.weight(1f, fill = false), style = Tokens.Type.Code, color = colors.textMuted, maxLines = 1)
                                            MyButton({ platform?.copyToClipboard(route.webhookUrl) }, text = "Copy", description = "Copy the webhook address for ${route.glitchtipProject}", size = ButtonSize.Sm, muted = true)
                                        }
                                    }

                                    else -> TableCell.Slot {
                                        RowMenu("${route.glitchtipProject} to ${route.projectName}") { close ->
                                            MenuItem("Copy webhook address", { close(); platform?.copyToClipboard(route.webhookUrl) })
                                            MenuItem("Remove", { close(); removingRoute = route })
                                        }
                                    }
                                }
                            },
                        )
                    }
                }
            }
        }

        settingDsn?.let { part ->
            DsnDialog(store, part, { settingDsn = null }) { settings = it }
        }

        removingDsn?.let { part ->
            val name = PartNames[part.part] ?: part.part

            ConfirmDialog("Stop sending errors from the $name?", "Mycelium forgets its DSN, and the $name sends nothing until you set one again.", "Remove", { removingDsn = null }) {
                removingDsn = null
                runner {
                    store.api.removeErrorReportingDsn(part.part)
                    settings = store.api.errorReporting()
                }
            }
        }

        removingRoute?.let { route ->
            ConfirmDialog("Stop opening issues for ${route.glitchtipProject}?", "Its webhook address stops working. Issues already opened stay in ${route.projectName}.", "Remove", { removingRoute = null }) {
                removingRoute = null
                runner {
                    store.api.removeErrorReportRoute(route.id)
                    settings = store.api.errorReporting()
                }
            }
        }

        if (adding) {
            AddRouteDialog(store, state.projects, state.conversations.values.filter { it.archivedAt == null }, { adding = false }) { route, refreshed ->
                settings = refreshed
                adding = false
                added = route
            }
        }

        added?.let { route ->
            AddedDialog(route) { added = null }
        }
    }
}

@Composable
private fun SavedField(value: String, label: String, placeholder: String, hint: String, masked: Boolean = false, onSave: (String) -> Unit) {
    var text by remember(value) { mutableStateOf(value) }
    var wasFocused by remember { mutableStateOf(false) }
    val commit = {
        if (text != value) {
            onSave(text)
        }

        if (masked) {
            text = ""
        }
    }

    TextInput(
        text,
        { text = it },
        label = label,
        modifier = Modifier.widthIn(max = 520.dp).onFocusChanged { focus ->
            if (wasFocused && !focus.hasFocus) {
                commit()
            }

            wasFocused = focus.hasFocus
        },
        placeholder = placeholder,
        hint = hint,
        mono = true,
        masked = masked,
        onSubmit = commit,
    )
}

@Composable
private fun LimitField(value: Int, label: String, onSave: (Int) -> Unit) {
    var text by remember(value) { mutableStateOf(value.toString()) }
    var wasFocused by remember { mutableStateOf(false) }
    val number = text.trim().toIntOrNull()
    val error = if (number == null || number < 1) "Enter a whole number of 1 or more" else null
    val commit = {
        if (error == null && number != value) {
            onSave(number!!)
        }
    }

    TextInput(
        text,
        { text = it },
        label = label,
        modifier = Modifier.width(140.dp).onFocusChanged { focus ->
            if (wasFocused && !focus.hasFocus) {
                commit()
            }

            wasFocused = focus.hasFocus
        },
        error = error,
        onSubmit = commit,
    )
}

@Composable
private fun DsnDialog(store: Store, part: ErrorReportingPart, onDismiss: () -> Unit, onSaved: (ErrorReportingSettings) -> Unit) {
    var dsn by remember(part.part) { mutableStateOf("") }
    val runner = rememberAction(part.part)
    val save = {
        runner {
            store.api.setErrorReportingDsn(part.part, dsn.trim())
            onSaved(store.api.errorReporting())
            onDismiss()
        }
    }

    Dialog(onDismiss = onDismiss) {
        Label("Set DSN for ${PartNames[part.part] ?: part.part}", Modifier.semantics { heading() }, Tokens.Type.Title)
        TextInput(dsn, { dsn = it }, label = "DSN", placeholder = "https://key@glitchtip.example.com/1", hint = "Copy it from the project's settings in GlitchTip. It is saved sealed and not shown again.", mono = true, masked = true, onSubmit = save)

        runner.failure?.let { ErrorBanner(it, onDismiss = { runner.failure = null }) }

        DialogActions {
            MyButton(onDismiss, text = "Cancel", muted = true)
            MyButton(save, text = "Save DSN", variant = ButtonVariant.Primary)
        }
    }
}

@Composable
private fun AddRouteDialog(store: Store, projects: Map<String, Project>, conversations: Collection<Conversation>, onDismiss: () -> Unit, onAdded: (ErrorReportRoute, ErrorReportingSettings) -> Unit) {
    var glitchtipProjects by remember { mutableStateOf<List<GlitchtipProject>?>(null) }
    var glitchtip by remember { mutableStateOf<GlitchtipProject?>(null) }
    var project by remember { mutableStateOf<Project?>(null) }
    var owner by remember { mutableStateOf<Conversation?>(null) }
    var missing by remember { mutableStateOf<String?>(null) }
    val runner = rememberAction()
    val grouped = projects.values.filter { it.groupId != null }.sortedBy { it.name.lowercase() }
    val chats = conversations.filter { it.groupId != null && it.groupId == project?.groupId }.sortedByDescending { it.updatedAt }

    LaunchedEffect(Unit) {
        runner { glitchtipProjects = store.api.glitchtipProjects() }
    }

    val add = {
        val chosenGlitchtip = glitchtip
        val chosenProject = project

        missing = when {
            chosenGlitchtip == null -> "Choose the GlitchTip project"
            chosenProject == null -> "Choose the Mycelium project its errors go to"
            else -> null
        }

        if (chosenGlitchtip != null && chosenProject != null) {
            runner {
                val route = store.api.createErrorReportRoute(CreateErrorReportRouteRequest(chosenGlitchtip.slug, chosenProject.id, owner?.id))

                onAdded(route, store.api.errorReporting())
            }
        }
    }

    Dialog(onDismiss = onDismiss) {
        Label("Add a GlitchTip project", Modifier.semantics { heading() }, Tokens.Type.Title)
        Choose("GlitchTip project", glitchtip?.name, glitchtipProjects.orEmpty(), { it.name }) { glitchtip = it }
        Choose("Mycelium project", project?.name, grouped, { it.name }) {
            project = it
            owner = null
        }
        Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            Choose("Owner chat", owner?.title, chats, { it.title }) { owner = it }
            Label("New errors become issues owned by this chat.", style = Tokens.Type.Meta, color = MyTheme.colors.textMuted)
        }

        missing?.let { ErrorBanner(it, onDismiss = { missing = null }) }
        runner.failure?.let { ErrorBanner(it, onDismiss = { runner.failure = null }) }

        DialogActions {
            MyButton(onDismiss, text = "Cancel", muted = true)
            MyButton(add, text = "Add", variant = ButtonVariant.Primary)
        }
    }
}

@Composable
private fun AddedDialog(route: ErrorReportRoute, onDone: () -> Unit) {
    val platform = LocalPlatform.current

    Dialog(onDismiss = onDone) {
        Label("${route.glitchtipProject} added", Modifier.semantics { heading() }, Tokens.Type.Title)
        TextInput(route.webhookUrl, {}, label = "Webhook address", mono = true, readOnly = true, trailing = {
            MyButton({ platform?.copyToClipboard(route.webhookUrl) }, text = "Copy", description = "Copy the webhook address", size = ButtonSize.Sm, muted = true)
        })
        Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            Label("1. In GlitchTip, open ${route.glitchtipProject}, then Alerts, and create an alert.")
            Label("2. Set it to fire on 1 event in 1 minute.")
            Label("3. Add a webhook recipient and paste the address above.")
        }

        DialogActions {
            MyButton(onDone, text = "Done", variant = ButtonVariant.Primary)
        }
    }
}

@Composable
private fun DialogActions(content: @Composable () -> Unit) {
    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        content()
    }
}

@Composable
private fun <T> Choose(label: String, chosen: String?, options: List<T>, name: (T) -> String, onChoose: (T) -> Unit) {
    var open by remember { mutableStateOf(false) }

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        Label(label, style = Tokens.Type.MetaStrong, color = MyTheme.colors.textMuted)

        Box {
            MyButton({ open = true }, text = chosen ?: "Choose", trailingIcon = MyIcon.ChevronDown, variant = ButtonVariant.Outline, description = "$label: ${chosen ?: "none chosen"}", selected = open, fill = true)

            if (open) {
                MenuPopup(onDismiss = { open = false }, width = 320.dp) {
                    if (options.isEmpty()) {
                        MenuLabel("Nothing to choose")
                    }

                    for (option in options) {
                        MenuItem(name(option), { open = false; onChoose(option) }, checked = name(option) == chosen)
                    }
                }
            }
        }
    }
}
