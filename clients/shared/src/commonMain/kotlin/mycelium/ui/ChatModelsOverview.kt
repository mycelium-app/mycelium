package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import mycelium.api.LoginState
import mycelium.api.ModelProvider
import mycelium.api.NodeSummary
import mycelium.api.ModelChoice
import mycelium.api.SaveAgentSettingsRequest
import kotlinx.coroutines.launch
import kotlinx.coroutines.CancellationException
import mycelium.state.canStart
import mycelium.state.startableAgents
import mycelium.state.Automatic
import mycelium.state.defaultChoice
import mycelium.state.displayName
import mycelium.state.ModelOption
import mycelium.state.ModelStatus
import mycelium.state.Store
import mycelium.state.agentAccounts
import mycelium.state.agentName
import mycelium.state.agentStatus
import mycelium.state.modelOptions
import mycelium.state.needsKey
import mycelium.state.spent

sealed interface SetupNeed {
    data class SignIn(val pending: PendingSignIn) : SetupNeed
    data class NodeOffline(val node: NodeSummary) : SetupNeed
    data class AtLimit(val agent: String, val account: String) : SetupNeed
    data class NeedsKey(val provider: ModelProvider) : SetupNeed
    data class NoModels(val provider: ModelProvider) : SetupNeed
    data object NothingReady : SetupNeed
}

fun setupNeeds(nodes: Collection<NodeSummary>, providers: List<ModelProvider>): List<SetupNeed> {
    val sorted = nodes.sortedBy { it.name }
    val online = sorted.filter { it.online }
    val accountSignIns = signInsNeeded(nodes)
    val agents = online.flatMap { node -> node.startableAgents.map { it.agent } }.distinct()
    val firstSignIns = agents.filter { agent -> accountSignIns.none { it.agent == agent } && agentStatus(agent, online).first == ModelStatus.SignIn }
        .mapNotNull { agent -> online.firstOrNull { node -> node.canStart(agent) }?.let { PendingSignIn(it, agent, null) } }
    val offline = sorted.filter { node -> !node.online && node.startableAgents.isNotEmpty() }
    val atLimit = agentAccounts(online).filter { account ->
        val logins = online.flatMap { node -> node.logins.filter { it.agent == account.agent && it.account?.trim().equals(account.label, ignoreCase = true) && it.state == LoginState.SignedIn } }

        logins.isNotEmpty() && logins.all { it.spent() }
    }
    val nothingReady = modelOptions(nodes, null, providers).none { it.status == ModelStatus.Ready }

    return listOfNotNull(SetupNeed.NothingReady.takeIf { nothingReady }) +
        (accountSignIns + firstSignIns).map(SetupNeed::SignIn) +
        offline.map(SetupNeed::NodeOffline) +
        atLimit.map { SetupNeed.AtLimit(it.agent, it.label) } +
        providers.filter { it.needsKey() }.map(SetupNeed::NeedsKey) +
        providers.filter { it.models.isEmpty() && !it.needsKey() }.map(SetupNeed::NoModels)
}

fun providerIcon(kind: String): MyIcon = if (kind == "anthropic") MyIcon.ClaudeMark else MyIcon.Cloud

fun modelCount(count: Int): String = if (count == 1) "1 model" else "$count models"

fun SetupNeed.agent(): String? = when (this) {
    is SetupNeed.SignIn -> pending.agent
    is SetupNeed.AtLimit -> agent
    else -> null
}

@Composable
fun ChatModelsOverview(store: Store, providers: List<ModelProvider>, loaded: Boolean, onAddProvider: () -> Unit, onRefresh: (ModelProvider) -> Unit, onManage: () -> Unit, keys: ProviderKeys) {
    val state by store.state.collectAsState()
    val nodes = state.nodes.values
    val needs = setupNeeds(nodes, providers).filter { loaded || it != SetupNeed.NothingReady }
    val signIn = rememberSignIn(store)
    val online = nodes.filter { it.online }
    val needing = needs.mapNotNull { it.agent() }.toSet()
    val agents = connectedAgents(online).filter { it !in needing }
    val ready = providers.filter { it.models.isNotEmpty() }

    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S6)) {
        DefaultModelRow(store, modelOptions(nodes, null, providers), providers, keys)

        if (needs.isNotEmpty()) {
            Section("Needs attention") {
                for (need in needs) {
                    when (need) {
                        SetupNeed.NothingReady -> OverviewRow(MyIcon.Plus, "No model is ready", "Add a provider with an API key and endpoint, or sign in to an agent on a node.") {
                            MyButton(onAddProvider, text = "Add provider", icon = MyIcon.Plus, variant = ButtonVariant.Outline, size = ButtonSize.Sm, description = "Add a provider so a model is ready")
                        }

                        is SetupNeed.SignIn -> {
                            val pending = need.pending
                            val who = listOfNotNull(agentName(pending.agent), pending.account).joinToString(" · ")

                            OverviewRow(agentIcon(pending.agent), who, "Sign-in needed on ${pending.node.name}") {
                                MyButton({ signIn(pending) }, text = "Sign in", icon = MyIcon.Key, variant = ButtonVariant.Outline, size = ButtonSize.Sm, description = "Sign in $who on ${pending.node.name}")
                            }
                        }

                        is SetupNeed.NodeOffline -> OverviewRow(nodeIcon(need.node), need.node.name, "Its agents are unavailable until it reconnects.") {
                            StatusMark("Offline", Tone.Failed, MyIcon.Failed)
                        }

                        is SetupNeed.AtLimit -> OverviewRow(agentIcon(need.agent), "${agentName(need.agent)} · ${need.account}", "Automatic uses another model until the limit resets.") {
                            StatusMark("Usage limit reached", Tone.Attention, MyIcon.Clock)
                        }

                        is SetupNeed.NeedsKey -> OverviewRow(providerIcon(need.provider.kind), need.provider.name, "Needs an API key") {
                            MyButton({ keys.open(need.provider) }, text = "Add key", icon = MyIcon.Key, variant = ButtonVariant.Outline, size = ButtonSize.Sm, description = "Add an API key for ${need.provider.name}")
                        }

                        is SetupNeed.NoModels -> OverviewRow(providerIcon(need.provider.kind), need.provider.name, "No models found") {
                            if (shownAfterDelay(keys.saving == need.provider.id)) {
                                SavingLabel()
                            } else {
                                MyButton({ onRefresh(need.provider) }, text = "Refresh models", icon = MyIcon.Refresh, variant = ButtonVariant.Outline, size = ButtonSize.Sm, description = "Refresh models from ${need.provider.name}")
                            }
                        }
                    }
                }
            }
        }

        val attended = needs.filterIsInstance<SetupNeed.NoModels>().map { it.provider.id }.toSet() + needs.filterIsInstance<SetupNeed.NeedsKey>().map { it.provider.id }
        val listed = ready.filter { it.id !in attended }

        Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Label("Connected providers", Modifier.weight(1f).semantics { heading() }, Tokens.Type.MetaStrong, MyTheme.colors.textMuted)
                MyButton(onManage, text = "Manage", muted = true, size = ButtonSize.Sm, description = "Manage connected providers")
            }

            for (agent in agents) {
                OverviewRow(agentIcon(agent), agentName(agent), "Signed in on ${signedInNodes(online, agent)}") {
                    StatusMark("Ready", Tone.Done, MyIcon.Check)
                }
            }

            for (provider in listed) {
                OverviewRow(providerIcon(provider.kind), provider.name, modelCount(provider.models.size)) {
                    if (shownAfterDelay(keys.saving == provider.id)) {
                        SavingLabel()
                    } else {
                        StatusMark("Ready", Tone.Done, MyIcon.Check)
                    }
                }
            }

            if (agents.isEmpty() && listed.isEmpty()) {
                Label("None connected yet.", color = MyTheme.colors.textMuted)
            }
        }
    }
}

@Composable
fun ConnectedAgents(store: Store) {
    val state by store.state.collectAsState()
    val online = state.nodes.values.filter { it.online }
    val signIn = rememberSignIn(store)
    val needs = signInsNeeded(state.nodes.values)

    Section("Agents") {
        val agents = online.flatMap { node -> node.startableAgents.map { it.agent } }.distinct()

        if (agents.isEmpty()) {
            Label("No agent is installed on an online node.", color = MyTheme.colors.textMuted)
        }

        for (agent in agents) {
            val status = agentStatus(agent, online)
            val pending = needs.firstOrNull { it.agent == agent } ?: status.second?.let { PendingSignIn(it, agent, null) }
            val detail = when {
                agent == "opencode" -> "Uses ${agentAccounts(online).filter { it.agent == agent }.joinToString(", ") { it.label }}"
                agent in connectedAgents(online) -> "Signed in on ${signedInNodes(online, agent)}"
                else -> "Not signed in"
            }

            OverviewRow(agentIcon(agent), agentName(agent), detail) {
                when {
                    pending != null -> MyButton({ signIn(pending) }, text = "Sign in", icon = MyIcon.Key, variant = ButtonVariant.Outline, size = ButtonSize.Sm, description = "Sign in ${agentName(agent)} on ${pending.node.name}")
                    status.first == ModelStatus.AtLimit -> StatusMark("Usage limit reached", Tone.Attention, MyIcon.Clock)
                    else -> StatusMark("Ready", Tone.Done, MyIcon.Check)
                }

                MyButton({ store.openScreen("settings/accounts-and-nodes") }, text = "Accounts", muted = true, size = ButtonSize.Sm, description = "${agentName(agent)} accounts and usage")
            }
        }
    }
}

private fun connectedAgents(online: List<NodeSummary>): List<String> =
    online.flatMap { node -> node.logins.filter { login -> login.state == LoginState.SignedIn && node.canStart(login.agent) }.map { it.agent } }.distinct()

private fun signedInNodes(online: List<NodeSummary>, agent: String): String =
    online.filter { node -> node.logins.any { it.agent == agent && it.state == LoginState.SignedIn } }.map { it.name }.sorted().joinToString(", ")

@Composable
private fun DefaultModelRow(store: Store, options: List<ModelOption>, providers: List<ModelProvider>, keys: ProviderKeys) {
    val colors = MyTheme.colors
    var saved by remember { mutableStateOf<ModelChoice?>(null) }
    var shown by remember { mutableStateOf<ModelChoice?>(null) }
    var saving by remember { mutableStateOf(false) }
    var failed by remember { mutableStateOf<ModelChoice?>(null) }
    val pending = shownAfterDelay(saving)
    val scope = rememberCoroutineScope()
    val favourites = rememberFavouriteModels(store)
    val current = shown ?: saved ?: Automatic
    val chosen = options.firstOrNull { it.isChosen(current) }

    LaunchedEffect(Unit) {
        store.act { saved = store.api.agentSettings().defaultChoice }
    }

    fun save(choice: ModelChoice) {
        shown = choice
        failed = null
        saving = true

        scope.launch {
            try {
                val fresh = store.api.agentSettings()

                saved = store.api.saveAgentSettings(SaveAgentSettingsRequest(fresh.defaultModes, fresh.anyModel, defaultModel = choice)).defaultChoice
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                failed = choice
            } finally {
                shown = null
                saving = false
            }
        }
    }

    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
        Row(Modifier.fillMaxWidth().heightIn(min = rowHeight()), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3), verticalAlignment = Alignment.CenterVertically) {
            Icon(MyIcon.Target, colors.textMuted)

            Column(Modifier.weight(1f)) {
                Label("Default model", Modifier.semantics { heading() }, Tokens.Type.UiStrong)
                Label("Applies when a chat, assistant or workspace has no preference", style = Tokens.Type.Meta, color = colors.textMuted)
            }

            if (pending) {
                SavingLabel()
            }

            ModelPicker(
                ModelPickerControls(
                    label = chosen?.name ?: current.displayName(options, providers),
                    tooltip = "Default model",
                    options = options,
                    favourites = favourites.list,
                    providers = providers,
                    chosen = current.takeIf { !it.anyModel },
                    anyChosen = current.anyModel,
                    onPickAny = { save(Automatic) },
                    onPickModel = { save(it.choice()) },
                    onFavourite = favourites.toggle,
                    onSignIn = rememberModelSignIn(store),
                    onAddKey = keys.open,
                ),
            )
        }

        failed?.let { retry ->
            ErrorBanner(
                "The default model was not saved. Check your connection, then try again.",
                onDismiss = { failed = null },
                actions = { MyButton({ save(retry) }, text = "Try again", variant = ButtonVariant.Outline, size = ButtonSize.Sm) },
            )
        }
    }
}


@Composable
private fun SavingLabel() {
    Label("Saving", style = Tokens.Type.Meta, color = MyTheme.colors.textFaint, maxLines = 1)
}

@Composable
private fun OverviewRow(icon: MyIcon, title: String, detail: String, action: @Composable () -> Unit) {
    val colors = MyTheme.colors

    Row(
        Modifier.fillMaxWidth().heightIn(min = rowHeight()),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, colors.textMuted)

        Column(Modifier.weight(1f)) {
            Label(title)
            Label(detail, style = Tokens.Type.Meta, color = colors.textMuted)
        }

        action()
    }
}
