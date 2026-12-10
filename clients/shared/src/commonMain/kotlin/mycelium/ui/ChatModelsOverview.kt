package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import mycelium.api.LoginState
import mycelium.api.ModelProvider
import mycelium.api.NodeSummary
import mycelium.state.ModelStatus
import mycelium.state.Store
import mycelium.state.agentAccounts
import mycelium.state.agentName
import mycelium.state.agentStatus
import mycelium.state.modelOptions
import mycelium.state.spent

sealed interface SetupNeed {
    data class SignIn(val pending: PendingSignIn) : SetupNeed
    data class NodeOffline(val node: NodeSummary) : SetupNeed
    data class AtLimit(val agent: String, val account: String) : SetupNeed
    data class NoModels(val provider: ModelProvider) : SetupNeed
    data object NothingReady : SetupNeed
}

fun setupNeeds(nodes: Collection<NodeSummary>, providers: List<ModelProvider>): List<SetupNeed> {
    val sorted = nodes.sortedBy { it.name }
    val online = sorted.filter { it.online }
    val accountSignIns = signInsNeeded(nodes)
    val agents = online.flatMap { node -> node.agents.filter { it.available }.map { it.agent } }.distinct()
    val firstSignIns = agents.filter { agent -> accountSignIns.none { it.agent == agent } && agentStatus(agent, online).first == ModelStatus.SignIn }
        .mapNotNull { agent -> online.firstOrNull { node -> node.agents.any { it.agent == agent && it.available } }?.let { PendingSignIn(it, agent, null) } }
    val offline = sorted.filter { node -> !node.online && node.agents.any { it.available } }
    val atLimit = agentAccounts(online).filter { account ->
        val logins = online.flatMap { node -> node.logins.filter { it.agent == account.agent && it.account?.trim().equals(account.label, ignoreCase = true) && it.state == LoginState.SignedIn } }

        logins.isNotEmpty() && logins.all { it.spent() }
    }
    val nothingReady = modelOptions(nodes, null, providers).none { it.status == ModelStatus.Ready }

    return listOfNotNull(SetupNeed.NothingReady.takeIf { nothingReady }) +
        (accountSignIns + firstSignIns).map(SetupNeed::SignIn) +
        offline.map(SetupNeed::NodeOffline) +
        atLimit.map { SetupNeed.AtLimit(it.agent, it.label) } +
        providers.filter { it.models.isEmpty() }.map(SetupNeed::NoModels)
}

fun providerIcon(kind: String): MyIcon = if (kind == "anthropic") MyIcon.ClaudeMark else MyIcon.Cloud

@Composable
fun ChatModelsOverview(store: Store, providers: List<ModelProvider>, loaded: Boolean, onAddProvider: () -> Unit, onRefresh: (ModelProvider) -> Unit) {
    val colors = MyTheme.colors
    val state by store.state.collectAsState()
    val nodes = state.nodes.values
    val needs = setupNeeds(nodes, providers).filter { loaded || it != SetupNeed.NothingReady }
    val signIn = rememberSignIn(store)
    val online = nodes.filter { it.online }
    val agents = online.flatMap { node -> node.agents.filter { it.available }.map { it.agent } }.distinct()
    val connected = agents.filter { agent -> online.any { node -> node.logins.any { it.agent == agent && it.state == LoginState.SignedIn } } }

    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S6)) {
        if (needs.isNotEmpty()) {
            Section("Needs attention") {
                for (need in needs) {
                    when (need) {
                        SetupNeed.NothingReady -> OverviewRow(MyIcon.Plus, "No model is ready", "Add a provider with an API key and endpoint, or sign in to an agent on a node.") {
                            MyButton(onAddProvider, text = "Add a provider", variant = ButtonVariant.Primary, size = ButtonSize.Sm)
                        }

                        is SetupNeed.SignIn -> {
                            val pending = need.pending
                            val who = listOfNotNull(agentName(pending.agent), pending.account).joinToString(" · ")

                            OverviewRow(agentIcon(pending.agent), who, "Sign-in needed on ${pending.node.name}") {
                                MyButton({ signIn(pending) }, text = "Sign in", variant = ButtonVariant.Outline, size = ButtonSize.Sm, description = "Sign in $who on ${pending.node.name}")
                            }
                        }

                        is SetupNeed.NodeOffline -> OverviewRow(nodeIcon(need.node), need.node.name, "Its agents are unavailable until it reconnects.") {
                            StatusMark("Offline", Tone.Failed, MyIcon.Failed)
                        }

                        is SetupNeed.AtLimit -> OverviewRow(agentIcon(need.agent), "${agentName(need.agent)} · ${need.account}", "Automatic uses another model until the limit resets.") {
                            StatusMark("Usage limit reached", Tone.Attention, MyIcon.Clock)
                        }

                        is SetupNeed.NoModels -> OverviewRow(providerIcon(need.provider.kind), need.provider.name, "No models found") {
                            MyButton({ onRefresh(need.provider) }, text = "Refresh models", variant = ButtonVariant.Outline, size = ButtonSize.Sm, description = "Refresh models from ${need.provider.name}")
                        }
                    }
                }
            }
        }

        if (connected.isNotEmpty()) {
            Section("Connected") {
                for (agent in connected) {
                    val signedIn = online.filter { node -> node.logins.any { it.agent == agent && it.state == LoginState.SignedIn } }

                    OverviewRow(agentIcon(agent), agentName(agent), "Signed in on ${signedIn.sortedBy { it.name }.joinToString(", ") { it.name }}") {
                        if (agentStatus(agent, online).first == ModelStatus.Ready) {
                            StatusMark("Ready", Tone.Done, MyIcon.Check)
                        } else {
                            StatusMark("Usage limit reached", Tone.Attention, MyIcon.Clock)
                        }
                    }
                }
            }
        }

        Section("Advanced") {
            Row(
                Modifier
                    .fillMaxWidth()
                    .heightIn(min = rowHeight())
                    .pressable({ store.openScreen("settings/accounts-and-nodes") }, role = Role.Button, shape = BlockShape, description = "Accounts and nodes"),
                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S3),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(MyIcon.Server, colors.textMuted)

                Column(Modifier.weight(1f)) {
                    Label("Accounts and nodes")
                    Label("Where agents run, and the accounts signed in on each node", style = Tokens.Type.Meta, color = colors.textMuted)
                }

                Icon(MyIcon.ChevronRight, colors.textFaint, Tokens.Size.IconSm)
            }
        }
    }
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
