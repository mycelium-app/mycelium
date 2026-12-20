package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import mycelium.api.AnyNodePick
import mycelium.api.Assistant
import mycelium.api.ModelChoice
import mycelium.api.ModelProvider
import mycelium.state.modelOptions
import mycelium.api.Conversation
import mycelium.api.PutAssistantSecretRequest
import mycelium.state.AppState
import mycelium.state.Delivery
import mycelium.state.runsOnModel
import mycelium.state.Store
import mycelium.state.ThreadBuilder
import mycelium.state.ThreadItem

@Composable
fun AssistantScreen(store: Store, state: AppState, id: String, onOpenSettings: () -> Unit, onManageActions: () -> Unit = onOpenSettings, onBack: () -> Unit = {}, onOpenConversation: (String) -> Unit = {}, onOpenArtefact: (String) -> Unit = {}, onOpenIssue: (String) -> Unit = {}) {
    val assistant = state.assistants[id]

    LaunchedEffect(id) {
        store.load { store.refreshAssistants() }
    }

    if (assistant == null) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Label("Loading the assistant", color = MyTheme.colors.textMuted)
        }

        return
    }

    LaunchedEffect(id) {
        store.loadConversationsWhere(assistant = id)
    }

    val earlier = state.conversations.values.filter { it.assistantId == id && it.id != assistant.conversationId && it.parentId == null }.sortedByDescending { it.createdAt }
    val conversationId = assistant.conversationId
    val title: @Composable RowScope.() -> Unit = { AssistantTitle(state, assistant, onBack) }
    val menu: @Composable (() -> Unit) -> Unit = { close -> AssistantMenuItems(store, state, assistant, close, onOpenSettings) }
    val notices: @Composable () -> Unit = {
        if (assistant.duty != null) {
            DutyPanel(store, state, assistant, onOpenConversation, onOpenIssue)
        }

        AssistantNotices(store, state, assistant, earlier)
    }

    if (conversationId != null) {
        CompositionLocalProvider(LocalComposerPlaceholder provides if (assistant.duty != null) "Message ${assistant.name} to steer its duty" else LocalComposerPlaceholder.current) {
            ConversationScreen(store, state, conversationId, onArchived = {}, onOpenConversation = onOpenConversation, onOpenArtefact = onOpenArtefact, header = HeaderSlots(title, menu, notices), onManageActions = onManageActions)
        }
    } else {
        val place = remember(id) { FirstMessagePlace() }

        Column(Modifier.fillMaxSize()) {
            Bar {
                OpenListButton()

                title()
                RunOnMenu(store, state, place)

                val menuState = rememberRowMenuState()

                RowMenu(assistant.name, menuState) { close -> menu(close) }
            }

            notices()
            StartSession(store, state, assistant, place, onManageActions)
        }
    }
}

@Composable
private fun RowScope.AssistantTitle(state: AppState, assistant: Assistant, onBack: () -> Unit) {
    val groupName = assistant.groupId?.let { state.groups[it]?.name }
    val subtitle = (if (assistant.duty != null) teamSubtitle(state, state.duties[assistant.id]) ?: "Team" else groupName).takeUnless { LocalTouch.current }

    Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
        if (LocalOpenList.current != null) {
            BackButton("Assistants", onBack)
        }

        AssistantAvatar(assistant)
        Label(assistant.name, Modifier.semantics { heading() }, Tokens.Type.Title, maxLines = 1)
        subtitle?.let { Label(it, Modifier.weight(1f, fill = false), style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1) }
    }
}

@Composable
private fun AssistantNotices(store: Store, state: AppState, assistant: Assistant, earlier: List<Conversation>) {
    var showingEarlier by remember(assistant.id) { mutableStateOf(false) }

    for (secret in assistant.secrets.filter { it.state == "waiting" }) {
        WaitingSecret(store, assistant, secret.name, secret.description)
    }

    if (earlier.isNotEmpty()) {
        val label = if (earlier.size == 1) "1 earlier session" else "${earlier.size} earlier sessions"

        Row(
            Modifier
                .fillMaxWidth()
                .heightIn(min = rowHeight())
                .pressable({ showingEarlier = !showingEarlier }, description = "$label, ${if (showingEarlier) "expanded" else "collapsed"}", shape = BlockShape)
                .padding(horizontal = Tokens.Space.S4),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Label(label, Modifier.weight(1f), Tokens.Type.Meta, MyTheme.colors.textMuted)
            Icon(if (showingEarlier) MyIcon.ChevronDown else MyIcon.ChevronRight, MyTheme.colors.textMuted, Tokens.Size.IconSm)
        }

        if (showingEarlier) {
            Column(Modifier.fillMaxWidth().heightIn(max = Tokens.Size.EarlierSessions).verticalScrollWithBar().padding(horizontal = Tokens.Space.S4), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
                for (session in earlier) {
                    EarlierSession(store, state, session)
                }
            }
        }

        Hairline()
    }
}

@Composable
private fun WaitingSecret(store: Store, assistant: Assistant, name: String, description: String?) {
    var setting by remember(name) { mutableStateOf(false) }
    val runner = rememberAction(name)

    Column(Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            Label("${assistant.name} needs $name${description?.let { ": $it" }.orEmpty()}", Modifier.weight(1f))

            MyButton({ setting = true }, text = "Set secret", description = "Set secret $name", variant = ButtonVariant.Outline)
        }

        runner.failure?.let { ErrorBanner(it, onDismiss = { runner.failure = null }) }

        if (setting) {
            SecretDialog(name, description, valueRequired = true, onSave = { _, _, value -> runner { store.api.putAssistantSecret(assistant.id, name, PutAssistantSecretRequest(value = value)); setting = false } }, onCancel = { setting = false })
        }
    }

    Hairline()
}

@Composable
internal fun SecretDialog(name: String?, description: String?, valueRequired: Boolean, onSave: (name: String, description: String, value: String) -> Unit, onCancel: () -> Unit) {
    var newName by remember(name) { mutableStateOf(name.orEmpty()) }
    var newDescription by remember(name) { mutableStateOf(description.orEmpty()) }
    var value by remember(name) { mutableStateOf("") }
    var nameMissing by remember(name) { mutableStateOf<String?>(null) }
    var valueMissing by remember(name) { mutableStateOf<String?>(null) }

    fun save() {
        if (newName.isBlank()) {
            nameMissing = "Enter the name of the secret, for example GITHUB_TOKEN."
        } else if (valueRequired && value.isEmpty()) {
            valueMissing = "Enter the value of ${newName.trim()}."
        } else {
            onSave(newName.trim(), newDescription.trim(), value)
        }
    }

    Dialog(onCancel) {
        Label(if (name == null) "Add secret" else if (valueRequired) "Set ${name}" else "Edit ${name}", Modifier.semantics { heading() }, Tokens.Type.Title)

        if (name == null) {
            TextInput(newName, { newName = it; nameMissing = null }, label = "Name", placeholder = "GITHUB_TOKEN", mono = true, error = nameMissing)
        }

        TextInput(newDescription, { newDescription = it }, label = "What it is for", placeholder = "Pushes to the repository")
        TextInput(value, { value = it; valueMissing = null }, label = if (name != null && !valueRequired) "New value, leave empty to keep the current one" else "Value", masked = true, error = valueMissing, onSubmit = ::save)

        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            MyButton(onCancel, text = "Cancel", muted = true)
            MyButton(::save, text = "Save secret", variant = ButtonVariant.Outline)
        }
    }
}

@Composable
private fun EarlierSession(store: Store, state: AppState, session: Conversation) {
    val builder = remember(session.id) { ThreadBuilder() }
    val thread = remember(state.events[session.id]) { builder.build(state.events[session.id].orEmpty()) }

    LaunchedEffect(session.id) {
        store.act { store.open(session.id) }
    }

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        Label("${session.title}, ${timestamp(session.createdAt, true)}", style = Tokens.Type.MetaStrong, color = MyTheme.colors.textMuted, maxLines = 1)
        ThreadView(items = thread, onAnswer = { _, _ -> }, onStopWorkflow = {}, modifier = Modifier.height(Tokens.Size.EarlierThread), agent = session.agent, runsOnModel = session.runsOnModel)
    }
}

internal class FirstMessagePlace {
    var nodeId by mutableStateOf<String?>(null)
    var model by mutableStateOf<ModelChoice?>(null)
}

@Composable
private fun RunOnMenu(store: Store, state: AppState, place: FirstMessagePlace) {
    var open by remember { mutableStateOf(false) }
    var pick by remember { mutableStateOf<AnyNodePick?>(null) }
    val chosen = place.nodeId?.let { state.nodes[it] }
    val online = state.nodes.values.filter { it.online }.sortedBy { it.name }

    LaunchedEffect(open) {
        if (open) {
            pick = runCatching { store.api.anyNodePick() }.getOrNull()
        }
    }

    Box {
        MyButton(
            { open = true },
            text = chosen?.name ?: "Any node",
            icon = chosen?.let(::nodeIcon) ?: MyIcon.Server,
            iconColour = chosen?.let { nodeColour(it) },
            description = "Node: ${chosen?.name ?: "Any node"}",
            muted = true,
            size = ButtonSize.Sm,
            selected = open,
            trailingIcon = MyIcon.ChevronDown,
            maxWidth = Tokens.Size.AccountControl,
            reserve = listOf("Any node") + online.map { it.name },
        )

        if (open) {
            MenuPopup(onDismiss = { open = false }, width = PlaceMenuWidth) {
                MenuLabel("Run on")
                MenuItem("Any node", onClick = { place.nodeId = null; open = false }, checked = chosen == null, hint = pick?.let { "${it.name} now, most free" }, leading = MyIcon.Server)
                Hairline(Modifier.padding(vertical = Tokens.Space.S1))

                for (node in online) {
                    MenuItem(node.name, onClick = { place.nodeId = node.id; open = false }, checked = node.id == place.nodeId, leading = nodeIcon(node), leadingColour = nodeColour(node))
                }
            }
        }
    }
}

@Composable
private fun ColumnScope.StartSession(store: Store, state: AppState, assistant: Assistant, place: FirstMessagePlace, onManageActions: () -> Unit) {
    var message by remember(assistant.id) { mutableStateOf(TextFieldValue("")) }
    var problem by remember(assistant.id) { mutableStateOf<String?>(null) }
    var missing by remember(assistant.id) { mutableStateOf<String?>(null) }
    val waiting = state.outbox[assistant.id].orEmpty()
    val actions = rememberAssistantActionControls(assistant, state.assistantActions[assistant.id].orEmpty(), onManageActions) { action, inputs ->
        store.act {
            store.api.runAssistantAction(assistant.id, action.id, inputs)
            store.refreshAssistants()
        }
    }

    var providers by remember { mutableStateOf(emptyList<ModelProvider>()) }
    val favourites = rememberFavouriteModels(store)
    val node = place.nodeId?.let { state.nodes[it] }
    val options = remember(state.nodes, providers, node) { modelOptions(state.nodes.values, node, providers) }
    val chosenOption = place.model?.let { choice -> options.firstOrNull { it.isChosen(choice) } }
    val keys = rememberProviderKeys(store) { changed -> providers = providers.replacing(changed) }

    LaunchedEffect(assistant.id) {
        store.act { store.refreshAssistantActions(assistant.id) }
        store.act { providers = store.api.modelProviders() }
    }

    fun send() {
        val text = message.text.trim()

        if (text.isEmpty()) {
            missing = "Enter a message for ${assistant.name}."
            return
        }

        missing = null
        store.promptAssistant(assistant, text, model = place.model, nodeId = place.nodeId)
        message = TextFieldValue("", TextRange.Zero)
    }

    ThreadView(items = waiting.map { ThreadItem.UserMessage("outgoing:${it.clientId}", it.text, delivery = Delivery(it.clientId, it.failure)) }, outbox = OutboxControls(retry = { store.retry(assistant.id, it) }, discard = { store.discard(assistant.id, it) }), onAnswer = { _, _ -> }, onStopWorkflow = {}, modifier = Modifier.weight(1f), runsOnModel = false)

    Box(Modifier.fillMaxWidth().padding(Tokens.Space.S4), contentAlignment = Alignment.Center) {
        ComposerCard(
            value = message,
            onValueChange = { message = it; missing = null },
            placeholder = "Message ${assistant.name}",
            onSubmit = ::send,
            attachments = AttachmentControls(emptyList(), problem, { problem = "Send your first message, then attach files to the next one." }, {}),
            subject = BarSubject.NewAssistantSession,
            modifier = Modifier.widthIn(max = readingMeasure()),
            error = missing,
            assistantActions = actions,
            model = {
                ModelPicker(
                    ModelPickerControls(
                        label = chosenOption?.name ?: "Automatic",
                        options = options,
                        favourites = favourites.list,
                        providers = providers,
                        chosen = place.model,
                        anyChosen = place.model == null,
                        onFavourite = favourites.toggle,
                        onPickAny = { place.model = null },
                        onPickModel = { place.model = it.choice() },
                        onSignIn = rememberModelSignIn(store),
                        onSetUp = { store.openScreen("settings/chat-models/$AddProviderAnchor") },
                        onAddKey = keys.open,
                    ),
                )
            },
        )
    }
}
