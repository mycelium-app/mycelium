package mycelium.state

import mycelium.api.Conversation
import mycelium.api.LoginInfo
import mycelium.api.LoginState
import mycelium.api.ModelChoice
import mycelium.api.ModelProvider
import mycelium.api.NodeSummary
import mycelium.api.Routing

enum class ModelStatus(val label: String?) {
    Ready(null),
    SignIn("Sign in"),
    NodeOffline("Node offline"),
    AtLimit("Usage limit reached"),
    NeedsKey("Add key"),
}

data class ModelOption(
    val agent: String?,
    val providerId: String?,
    val model: String,
    val name: String,
    val available: Boolean = true,
    val where: String? = null,
    val section: String? = null,
    val providerName: String? = null,
    val status: ModelStatus = ModelStatus.Ready,
    val signInNode: NodeSummary? = null,
) {
    val key: String = "${agent.orEmpty()}|${providerId.orEmpty()}|$model"

    val harness: String = agent?.let(::agentName) ?: "Chat"

    fun choice(account: String? = null): ModelChoice = ModelChoice(agent = agent, providerId = providerId, model = model.ifEmpty { null }, account = account)

    fun isChosen(choice: ModelChoice): Boolean = !choice.anyModel && choice.agent == agent && choice.providerId == providerId && (choice.model ?: "") == model
}

fun modelOptions(nodes: Collection<NodeSummary>, node: NodeSummary?, providers: List<ModelProvider>): List<ModelOption> {
    val agents = nodes.flatMap { held -> held.agents.filter { it.available }.map { it.agent } }.distinct()
    val harness = agents.flatMap { agent ->
        val reported = nodes.flatMap { held -> held.harnessModels.filter { it.agent == agent }.flatMap { report -> report.models.map { held to it } } }
        val holders = reported.groupBy({ it.second.id }, { it.first })
        val names = reported.associate { it.second.id to it.second.name }

        if (holders.isEmpty()) {
            val installed = nodes.filter { held -> held.agents.any { it.agent == agent && it.available } }
            val (status, signInNode) = agentStatus(agent, node?.let(::listOf) ?: installed)

            listOf(ModelOption(agent, null, DefaultModelId, agentName(agent), node == null || node.agents.any { it.agent == agent && it.available }, status = status, signInNode = signInNode))
        } else {
            holders.map { (id, held) ->
                val here = node == null || held.any { it.id == node.id }
                val (status, signInNode) = if (here) agentStatus(agent, node?.let(::listOf) ?: held) else ModelStatus.Ready to null

                ModelOption(agent, null, id, names.getValue(id), here, if (here) null else "On ${held.minOf { it.name }}", status = status, signInNode = signInNode)
            }
        }
    }
    val chat = providers.flatMap { provider -> provider.models.map { ModelOption(null, provider.id, it, it, section = if ('/' in it) "${provider.name} · ${it.substringBefore('/')}" else provider.name, providerName = provider.name, status = if (provider.needsKey()) ModelStatus.NeedsKey else ModelStatus.Ready) } }

    return harness + chat
}

fun List<ModelChoice>.favouriteOptions(options: List<ModelOption>, providers: List<ModelProvider>): List<ModelOption> =
    filterNot { it.anyModel }.map { favourite ->
        val held = favourite.copy(account = null)

        options.firstOrNull { it.isChosen(held) }
            ?: ModelOption(favourite.agent, favourite.providerId, favourite.model.orEmpty(), favourite.model?.takeIf { favourite.agent == null } ?: modelChoiceName(held, providers), available = favourite.agent != null && favourite.model == null && options.any { it.agent == favourite.agent && it.available })
    }.distinctBy { it.key }

fun List<ModelChoice>.isFavourite(option: ModelOption): Boolean = any { option.isChosen(it.copy(account = null)) }

fun List<ModelChoice>.withFavourite(option: ModelOption, on: Boolean): List<ModelChoice> {
    val without = filterNot { option.isChosen(it.copy(account = null)) }

    return if (on) without + option.choice() else without
}

fun List<ModelOption>.matching(query: String): List<ModelOption> {
    val terms = query.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }

    return filter { option -> terms.all { term -> listOf(option.name, option.harness, option.model, option.providerName.orEmpty()).any { it.contains(term, ignoreCase = true) } } }
}

fun anyModelHint(favourites: List<ModelOption>): String =
    favourites.take(2).joinToString(", then ") { it.name }.ifEmpty { "Add favourites in Settings, Agents" }

fun conversationModelLabel(conversation: Conversation, currentModel: String?, options: List<ModelOption>): String {
    if (conversation.routing == Routing.AnyModel) {
        return "Automatic"
    }

    val held = ModelChoice(agent = conversation.agent.takeIf { conversation.hasSession }, providerId = conversation.providerId, model = (if (conversation.runsOnModel) conversation.model else currentModel)?.ifEmpty { null })
    val name = options.firstOrNull { it.isChosen(held) }?.name ?: held.model ?: if (conversation.runsOnModel) "Choose a model" else agentName(conversation.agent)
    val pinned = conversation.account.takeIf { conversation.routing == null && conversation.hasSession }

    return listOfNotNull(name, pinned?.let(::accountShortName)).joinToString(" · ")
}

fun ModelChoice.displayName(options: List<ModelOption>, providers: List<ModelProvider>): String {
    if (anyModel) {
        return "Automatic"
    }

    val held = copy(account = null)

    return options.firstOrNull { it.isChosen(held) }?.name ?: modelChoiceName(held, providers)
}

fun ModelProvider.needsKey(): Boolean = keyHint == null && !isLocalAddress(baseUrl)

fun isLocalAddress(baseUrl: String?): Boolean {
    val authority = baseUrl?.substringAfter("://")?.substringBefore("/")?.lowercase() ?: return false

    if (authority.startsWith("[")) {
        val host = authority.substringAfter("[").substringBefore("]")

        return host == "::1" || host.startsWith("fc") || host.startsWith("fd") || host.startsWith("fe80")
    }

    val host = authority.substringBefore(":")
    val octets = host.split(".").map { it.toIntOrNull() }
    val first = octets.firstOrNull()
    val second = octets.getOrNull(1)

    if (octets.size == 4 && octets.all { it != null }) {
        return first == 127 || first == 10 || first == 192 && second == 168 || first == 172 && second in 16..31 || first == 100 && second in 64..127 || first == 169 && second == 254
    }

    return '.' !in host || listOf(".local", ".lan", ".internal", ".home.arpa", ".ts.net").any(host::endsWith)
}

fun LoginInfo.spent(): Boolean = outOfCredits == true || windows.any { it.usedPercent >= 100 } || windows.isEmpty() && usageLeft == 0

fun agentStatus(agent: String, targets: List<NodeSummary>): Pair<ModelStatus, NodeSummary?> {
    val online = targets.filter { it.online }.sortedBy { it.name }
    val signedIn = online.flatMap { held -> held.logins.filter { it.agent == agent && it.state == LoginState.SignedIn } }

    return when {
        online.isEmpty() -> ModelStatus.NodeOffline to null
        signedIn.isEmpty() -> ModelStatus.SignIn to online.first()
        signedIn.all { it.spent() } -> ModelStatus.AtLimit to null
        else -> ModelStatus.Ready to null
    }
}
