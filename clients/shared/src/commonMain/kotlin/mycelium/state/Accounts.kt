package mycelium.state

import mycelium.api.AgentInfo
import mycelium.api.Conversation
import mycelium.api.Event
import mycelium.api.EventKinds
import mycelium.api.LoginInfo
import mycelium.api.LoginState
import mycelium.api.ModelProvider
import mycelium.api.NodeSummary
import mycelium.api.ResetCredits
import mycelium.api.UsageWindow
import kotlinx.serialization.json.JsonObject
import kotlin.math.ceil
import kotlin.math.roundToInt
import kotlin.random.Random
import kotlin.time.Clock
import kotlin.time.Duration
import kotlin.time.Duration.Companion.days
import kotlin.time.Duration.Companion.hours
import kotlin.time.Duration.Companion.minutes
import kotlin.time.Duration.Companion.seconds
import kotlin.time.Instant

const val UnnamedAccount = "Account name not reported"

fun accountShortName(account: String): String = account.substringAfter('@')

data class AccountOnNode(val nodeName: String, val state: LoginState, val nodeId: String = "", val method: String = "", val managed: Boolean = false)

data class AgentAccount(val agent: String, val label: String, val method: String, val nodes: List<AccountOnNode>, val windows: List<UsageWindow> = emptyList(), val usageReadAt: String? = null, val resetCredits: ResetCredits? = null, val plan: String? = null, val usageNote: String? = null, val outOfCredits: Boolean = false)

val AgentAccount.displayName: String get() = if (label == UnnamedAccount || label == DefaultVibeLogin && agent == "vibe" && nodes.none { it.managed }) agentName(agent) else label

private const val DefaultVibeLogin = "default"

fun NodeSummary.canStart(agent: String): Boolean = when (agent) {
    "opencode" -> logins.any { it.agent == agent && it.state == LoginState.SignedIn }
    else -> agents.any { it.agent == agent && it.available }
}

val NodeSummary.startableAgents: List<AgentInfo> get() = agents.filter { canStart(it.agent) }

fun agentAccounts(nodes: Collection<NodeSummary>): List<AgentAccount> {
    val grouped = linkedMapOf<Triple<String, String?, String?>, MutableList<Pair<NodeSummary, LoginInfo>>>()

    for (node in nodes.sortedBy { it.name }) {
        for (login in node.logins) {
            val account = login.account?.trim()?.ifBlank { null }
            val unused = login.state == LoginState.SignedOut && login.windows.isEmpty() && login.usageReadAt == null && login.usageLeft == null

            if (unused && account?.matches(Regex("account-[0-9]{4}")) == true) {
                continue
            }

            val key = Triple(login.agent, account?.lowercase(), if (account == null) node.id else null)
            grouped.getOrPut(key) { mutableListOf() }.add(node to login)
        }
    }

    return grouped.map { (key, entries) ->
        val freshest = entries.map { it.second }.filter { it.windows.isNotEmpty() }.maxByOrNull { it.usageReadAt.orEmpty() }
        val described = entries.map { it.second }.filter { it.plan != null || it.usageNote != null }.maxByOrNull { it.usageReadAt.orEmpty() }

        AgentAccount(key.first, entries.first().second.account?.trim()?.ifBlank { null } ?: UnnamedAccount, entries.first().second.method, entries.map { (node, login) -> AccountOnNode(node.name, login.state, node.id, login.method, login.managed) }, freshest?.windows.orEmpty(), freshest?.usageReadAt, freshest?.resetCredits, described?.plan, described?.usageNote, freshest?.outOfCredits == true)
    }.sortedWith(compareBy({ AgentOrder.indexOf(it.agent).let { index -> if (index < 0) AgentOrder.size else index } }, { it.label }))
}

data class AgentAccountSplit(val accounts: List<AgentAccount>, val signedOutNodes: List<String>)

fun splitSignedOut(accounts: List<AgentAccount>): AgentAccountSplit {
    val (signedOut, real) = accounts.partition { it.label == UnnamedAccount && it.nodes.all { node -> node.state == LoginState.SignedOut } }

    return AgentAccountSplit(real, signedOut.flatMap { it.nodes.map { node -> node.nodeName } }.distinct().sorted())
}

data class AgentPick(val agent: String, val account: String?, val label: String, val hint: String, val nodeId: String? = null)

fun agentPicks(nodes: Collection<NodeSummary>): List<AgentPick> =
    HarnessAgents.flatMap { agent ->
        val signedIn = nodes.flatMap { node -> node.logins.filter { it.agent == agent && it.state == LoginState.SignedIn && it.account != null }.map { node to it.account.orEmpty() } }
        val accounts = signedIn.map { it.second }.distinct().sorted()

        if (accounts.isEmpty()) {
            emptyList()
        } else {
            listOf(AgentPick(agent, null, "${agentName(agent)}, any account", "most usage left")) + accounts.map { account ->
                val online = signedIn.filter { it.second == account && it.first.online }.map { it.first.name }.distinct().sorted()

                AgentPick(agent, account, "${agentName(agent)} · $account", if (online.isEmpty()) "no node online" else "online on ${online.joinToString(", ")}")
            }
        }
    }

fun chatAccountFirst(accounts: List<AgentAccount>, agent: String?, nodeName: String?, account: String?): List<Pair<AgentAccount, Boolean>> {
    val current = accounts.firstOrNull { candidate ->
        candidate.agent == agent && candidate.nodes.any { it.nodeName == nodeName } && (account == null || candidate.label == account)
    }

    return accounts.sortedBy { if (it == current) 0 else 1 }.map { it to (it == current) }
}

fun bankedResetsSummary(credits: ResetCredits, localDateTime: (Long) -> String?, brief: Boolean = false): String {
    val count = when {
        brief -> "${credits.availableCount} banked"
        credits.availableCount == 1 -> "1 reset banked"
        else -> "${credits.availableCount} resets banked"
    }
    val next = credits.credits.orEmpty().mapNotNull { credit -> credit.expiresAt?.let { instantOrNull(it) } }.minOrNull() ?: return count

    return "$count, ${if (brief) "expires" else "next expires"} ${expiryDay(next, localDateTime)}"
}

fun expiryDay(at: Instant, localDateTime: (Long) -> String?): String {
    val date = (localDateTime(at.toEpochMilliseconds()) ?: at.toString()).substringBefore('T')
    val (_, month, day) = date.split('-')

    return "${day.toInt()} ${MonthNames[month.toInt() - 1]}"
}

fun runsOutBeforeReset(window: UsageWindow): Boolean {
    val runsOut = window.runsOutAt?.let { instantOrNull(it) } ?: return false
    val resets = window.resetsAt?.let { instantOrNull(it) } ?: return false

    return runsOut < resets
}

fun accountsOn(node: NodeSummary, agent: String): List<LoginInfo> = node.logins.filter { it.agent == agent }

fun switchableAccounts(node: NodeSummary?, agent: String): List<LoginInfo> = node?.let { accountsOn(it, agent) }.orEmpty().filter { it.state == LoginState.SignedIn }.takeIf { it.size >= 2 }.orEmpty()

const val DefaultAccountId = "(default)"

const val SignInPrefix = "sign in:"

fun accountChoiceId(login: LoginInfo): String = login.account ?: DefaultAccountId

fun accountsElsewhere(nodes: Collection<NodeSummary>, node: NodeSummary, agent: String): List<String> {
    if (agent == "opencode" || !node.canStart(agent)) {
        return emptyList()
    }

    val here = accountsOn(node, agent).filter { it.state == LoginState.SignedIn }.mapNotNull { it.account }.toSet()

    return nodes.filter { it.id != node.id }.flatMap { accountsOn(it, agent) }.filter { it.state == LoginState.SignedIn }.mapNotNull { it.account }.distinct().filter { it !in here }.sorted()
}

fun accountChoices(logins: List<LoginInfo>, elsewhere: List<String>, nodeName: String): List<Choice> =
    logins.filter { it.state == LoginState.SignedIn }.map { login ->
        val nearest = login.windows.maxByOrNull { it.usedPercent }
        val left = nearest?.let { 100 - it.usedPercent.roundToInt().coerceIn(0, 100) } ?: login.usageLeft

        Choice(accountChoiceId(login), login.account ?: "Default account", when (login.state) {
            LoginState.SignedIn -> if (left == null) "Usage unknown" else if (nearest == null) "$left% left" else "$left% left, ${windowName(nearest.name)}"
            LoginState.Expired -> "Expired"
            LoginState.SignedOut -> "Signed out"
            LoginState.Unknown -> "Unknown"
        }, usedPercent = left?.let { 100 - it }.takeIf { login.state == LoginState.SignedIn })
    } + elsewhere.map { Choice(SignInPrefix + it, it, "Sign in on $nodeName") }

const val ContinueAccountPrefix = "account:"

const val ContinueAgentPrefix = "agent:"

const val ContinueChatPrefix = "chat:"

const val ContinueModelPrefix = "model:"

const val ContinueNodePrefix = "on:"

fun currentContinueId(conversation: Conversation): String? = when {
    conversation.routing != null -> "$RoutingPrefix${conversation.routing}"
    conversation.runsOnModel -> conversation.providerId?.let { provider -> conversation.model?.let { "$ContinueChatPrefix$provider:$it" } }
    else -> "$ContinueAccountPrefix${conversation.account ?: DefaultAccountId}"
}

fun currentContinueLabel(conversation: Conversation, providers: List<ModelProvider>): String = when {
    conversation.runsOnModel -> "${providers.firstOrNull { it.id == conversation.providerId }?.name ?: "Chat"}${conversation.model?.let { " · $it" }.orEmpty()}"
    else -> "${agentName(conversation.agent)} · ${conversation.account ?: "Default account"}"
}

fun reachableLogins(nodes: Collection<NodeSummary>, firstNodeId: String? = null, shown: (LoginInfo) -> Boolean = { it.state == LoginState.SignedIn }): List<Pair<NodeSummary, LoginInfo>> =
    nodes.filter { it.online }.sortedWith(compareBy({ if (it.id == firstNodeId) 0 else 1 }, { it.name })).flatMap { node ->
        node.logins.filter { login -> shown(login) && node.canStart(login.agent) }.map { node to it }
    }.distinctBy { (node, login) -> Triple(node.id, login.agent, login.account) }

fun continueAccountId(conversation: Conversation, node: NodeSummary, login: LoginInfo): String = when {
    node.id == conversation.nodeId && login.agent == conversation.agent -> "$ContinueAccountPrefix${accountChoiceId(login)}"
    node.id == conversation.nodeId -> "$ContinueAgentPrefix${login.agent}:${accountChoiceId(login)}"
    else -> "$ContinueNodePrefix${node.id}:${login.agent}:${accountChoiceId(login)}"
}

data class PickerAccount(val id: String, val agent: String, val account: String?, val node: NodeSummary?, val here: Boolean, val usage: String, val signIn: Boolean = false, val state: LoginState = LoginState.SignedIn) {
    val label: String = "${agentName(agent)} · ${account ?: "Default account"}${node?.let { " on ${it.name}" }.orEmpty()}"
}

const val UsageUnknown = "Usage unknown"

fun loginUsage(login: LoginInfo): String {
    val nearest = login.windows.maxByOrNull { it.usedPercent }
    val left = nearest?.let { 100 - it.usedPercent.roundToInt().coerceIn(0, 100) } ?: login.usageLeft

    return if (left == null) UsageUnknown else "$left% left"
}

fun pickerAccounts(nodes: Collection<NodeSummary>, hereNodeId: String?, idOf: (NodeSummary, LoginInfo) -> String): List<PickerAccount> =
    reachableLogins(nodes, hereNodeId).map { (node, login) -> PickerAccount(idOf(node, login), login.agent, login.account, node, node.id == hereNodeId, loginUsage(login)) }

fun conversationAccounts(nodes: Collection<NodeSummary>, conversation: Conversation, node: NodeSummary?): List<PickerAccount> {
    val needsSignIn = { login: LoginInfo -> login.state == LoginState.Expired || login.state == LoginState.SignedOut && login.account != null }
    val listed = reachableLogins(nodes, conversation.nodeId) { it.state == LoginState.SignedIn || needsSignIn(it) }.map { (on, login) ->
        when (login.state) {
            LoginState.SignedIn -> PickerAccount(continueAccountId(conversation, on, login), login.agent, login.account, on, on.id == conversation.nodeId, loginUsage(login))
            else -> PickerAccount("$SignInPrefix${on.id}:${login.agent}:${accountChoiceId(login)}", login.agent, login.account, on, on.id == conversation.nodeId, if (login.state == LoginState.Expired) "Expired" else "Signed out", signIn = true, state = login.state)
        }
    }
    val offered = node?.let { signInAccounts(nodes, it, conversation.agent) }.orEmpty().filter { offer -> listed.none { it.agent == offer.agent && it.account == offer.account && it.node?.id == offer.node?.id } }

    return listed + offered
}

fun signInAccounts(nodes: Collection<NodeSummary>, node: NodeSummary, agent: String): List<PickerAccount> =
    accountsElsewhere(nodes, node, agent).map { PickerAccount(SignInPrefix + it, agent, it, node, true, "Sign in on ${node.name}", signIn = true) }

fun newChatAccounts(nodes: Collection<NodeSummary>): List<PickerAccount> {
    val online = pickerAccounts(nodes, null) { node, login -> "$ContinueNodePrefix${node.id}:${login.agent}:${accountChoiceId(login)}" }.filter { it.account != null }
    val offline = nodes.flatMap { it.logins }
        .filter { login -> login.state == LoginState.SignedIn && login.account != null && online.none { it.agent == login.agent && it.account == login.account } }
        .distinctBy { it.agent to it.account }
        .map { login -> PickerAccount("$ContinueNodePrefix:${login.agent}:${accountChoiceId(login)}", login.agent, login.account, null, false, "") }

    return online + offline
}

fun windowName(name: String): String = when (name) {
    "five_hour" -> "5-hour window"
    "seven_day" -> "weekly window"
    "monthly" -> "monthly allowance"
    else -> name.removePrefix("seven_day_").replace('_', ' ').let { "weekly $it window" }
}

fun usageClockTime(iso: String, localDateTime: (Long) -> String?, now: Instant = Clock.System.now()): String {
    val moment = instantOrNull(iso) ?: return ""
    val local = localDateTime(moment.toEpochMilliseconds())
    val today = localDateTime(now.toEpochMilliseconds())

    if (local == null || today == null) {
        return until(iso, now)
    }

    val time = local.substringAfter('T')

    val date = local.substringBefore('T')

    if (date == today.substringBefore('T')) {
        return time
    }

    val (_, month, day) = date.split('-')

    return "${day.toInt()} ${MonthNames[month.toInt() - 1]} $time"
}

private val MonthNames = listOf("Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec")

private val MonthFullNames = listOf("January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December")

fun monthAbbreviation(month: Int): String = MonthNames[month - 1]

fun usageProjection(window: UsageWindow, localDateTime: (Long) -> String?, now: Instant = Clock.System.now()): String {
    val resets = window.resetsAt?.let { "resets ${usageClockTime(it, localDateTime, now)}" }
    val about = if (localDateTime(now.toEpochMilliseconds()) == null) "" else "about "
    val runsOut = window.runsOutAt?.let { "at this rate, runs out $about${usageClockTime(it, localDateTime, now)}" }
    val steady = if (window.runsOutAt == null && window.ratePerHour != null) "at this rate, lasts until it resets" else null

    return listOfNotNull(runsOut ?: steady, resets).joinToString(", ").replaceFirstChar { it.uppercase() }
}

data class CompactWindowUsage(val percent: Int, val forecast: String?, val summary: String, val attention: Boolean, val reset: String = "", val resetDescription: String = "")

fun windowShortName(name: String): String = when {
    name == "five_hour" -> "5h"
    name.startsWith("seven_day") -> "7d"
    name == "monthly" -> "mo"
    else -> name
}

fun usageUpdated(readAts: List<String>, now: Instant = Clock.System.now()): String? {
    val oldest = readAts.mapNotNull { read -> instantOrNull(read)?.let { read to it } }.minByOrNull { it.second }?.first ?: return null

    return "Updated ${ago(oldest, now)}"
}

fun compactWindowUsage(window: UsageWindow, localDateTime: (Long) -> String?, now: Instant = Clock.System.now()): CompactWindowUsage {
    val resetsAt = window.resetsAt
    val resets = resetsAt?.let { instantOrNull(it) }

    if (resetsAt != null && resets != null && resets <= now) {
        val clock = usageClockTime(resetsAt, localDateTime, now)

        return CompactWindowUsage(0, null, "0% used, reset $clock", false, clock, "reset $clock")
    }

    val percent = window.usedPercent.roundToInt().coerceIn(0, 100)
    val attention = percent < 100 && runsOutBeforeReset(window)
    val forecast = window.runsOutAt?.takeIf { attention }?.let { "runs out ${until(it, now)}" }
    val localReset = resets?.let { localDateTime(it.toEpochMilliseconds()) ?: it.toString() }
    val remaining = resets?.let { it - now }
    val reset = when {
        remaining == null || localReset == null -> ""
        remaining > SevenDays -> "${ceil(remaining.inWholeSeconds / 86_400.0).toInt()}d"
        remaining >= 1.days -> weekdayAbbreviation(localReset)
        remaining.inWholeMinutes < 60 -> "${remaining.inWholeMinutes}m"
        else -> "${remaining.inWholeHours}h ${(remaining.inWholeMinutes % 60).toString().padStart(2, '0')}m"
    }
    val resetDescription = localReset?.takeIf { remaining != null }?.let { local ->
        val (_, month, day) = local.substringBefore('T').split('-')
        val date = "${WeekdayNames[weekdayOf(local.substringBefore('T'))]} ${day.toInt()} ${MonthFullNames[month.toInt() - 1]}"

        if (remaining != null && remaining < 1.days) "resets $date at ${local.substringAfter('T').take(5)}" else "resets $date"
    }
    val left = when {
        remaining == null || reset.isEmpty() -> ""
        remaining < 1.days -> ", ${until(resetsAt.orEmpty(), now).removePrefix("in ")} left"
        remaining > SevenDays -> ", resets in $reset"
        else -> ", resets $reset"
    }
    val description = listOfNotNull(forecast?.let { "at this rate $it" }, resetDescription).joinToString(", ")

    return CompactWindowUsage(percent, forecast, "$percent% used$left", attention, reset, description)
}

private fun weekdayAbbreviation(localDateTime: String): String = WeekdayNames[weekdayOf(localDateTime.substringBefore('T'))].take(3)

private val FiveHours = 5.hours
private val SevenDays = 7.days
private val UsageTickCeiling = 1.minutes
private val UsageTickFloor = 1.seconds

fun evenPacePercent(window: UsageWindow, now: Instant = Clock.System.now()): Int? {
    val length = when {
        window.name == "five_hour" -> FiveHours
        window.name.startsWith("seven_day") -> SevenDays
        else -> return null
    }
    val resets = window.resetsAt?.let { instantOrNull(it) } ?: return null
    val remaining = resets - now

    if (remaining <= Duration.ZERO || remaining > length) {
        return null
    }

    return ((length - remaining) / length * 100).roundToInt().coerceIn(0, 100)
}

fun nextUsageTick(windows: List<UsageWindow>, now: Instant = Clock.System.now()): Duration {
    val untilReset = windows
        .mapNotNull { window -> window.resetsAt?.let { instantOrNull(it) } }
        .map { it - now }
        .filter { it > Duration.ZERO }
        .minOrNull() ?: UsageTickCeiling

    return minOf(untilReset, UsageTickCeiling).coerceAtLeast(UsageTickFloor)
}

fun newAccountName(): String = "account-${Random.nextInt(1000, 10000)}"

private val AgentOrder = HarnessAgents

data class FiveHourBar(val account: String, val percent: Int, val attention: Boolean)

fun fiveHourBars(accounts: List<AgentAccount>, now: Instant = Clock.System.now()): List<FiveHourBar> =
    accounts.mapNotNull { account ->
        val window = account.windows.firstOrNull { it.name == "five_hour" }

        when {
            account.outOfCredits -> FiveHourBar(accountShortName(account.displayName), 100, true)
            window == null -> null
            else -> compactWindowUsage(window, { null }, now).let { FiveHourBar(accountShortName(account.displayName), it.percent, it.attention) }
        }
    }
