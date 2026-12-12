package mycelium.state

import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import mycelium.api.ApiException
import mycelium.api.Assistant
import mycelium.api.CreateChatRequest
import mycelium.api.CreateGroupIssueRequest
import mycelium.api.PatchConversationRequest
import mycelium.api.newClientId
import mycelium.api.Conversation
import mycelium.api.Project

const val ReportShortcutPreference = "report-shortcut"

const val ReportGroupPreference = "report-group"

const val ReportProjectPreference = "report-project"

private const val RecentChatsShown = 5

private const val MinimumSelection = 4f

private val FunctionKeys = (1..12).map { "F$it" }

data class KeyCombo(val key: String, val ctrl: Boolean = false, val alt: Boolean = false, val shift: Boolean = false, val meta: Boolean = false) {
    val label: String get() = (modifierNames() + key).joinToString("+")

    val portalTrigger: String get() = (modifierNames().map { if (it == "Meta") "LOGO" else it.uppercase() } + if (key.length == 1) key.lowercase() else key).joinToString("+")

    val hasModifier: Boolean get() = ctrl || alt || meta

    private fun modifierNames(): List<String> = listOfNotNull("Ctrl".takeIf { ctrl }, "Alt".takeIf { alt }, "Shift".takeIf { shift }, "Meta".takeIf { meta })

    companion object {
        val Default = KeyCombo("I", ctrl = true, alt = true)

        fun parse(text: String?): KeyCombo? {
            val parts = text?.split('+')?.map { it.trim() }?.filter { it.isNotEmpty() } ?: return null
            val key = parts.lastOrNull()?.uppercase()?.takeIf { (it.length == 1 && (it[0] in 'A'..'Z' || it[0] in '0'..'9')) || it in FunctionKeys } ?: return null
            val modifiers = parts.dropLast(1).map { it.lowercase() }

            if (modifiers.any { it !in setOf("ctrl", "alt", "shift", "meta") }) {
                return null
            }

            return KeyCombo(key, "ctrl" in modifiers, "alt" in modifiers, "shift" in modifiers, "meta" in modifiers)
        }
    }
}

fun reportShortcut(saved: String?): KeyCombo = KeyCombo.parse(saved) ?: KeyCombo.Default

enum class ShortcutReach { Asking, Everywhere, Refused, Failed, FocusOnly }

data class Spot(val x: Float, val y: Float)

data class Area(val left: Float, val top: Float, val right: Float, val bottom: Float) {
    val width: Float get() = right - left

    val height: Float get() = bottom - top

    val usable: Boolean get() = width >= MinimumSelection && height >= MinimumSelection

    fun contains(spot: Spot): Boolean = spot.x in left..right && spot.y in top..bottom

    fun clampedTo(bounds: Area): Area = Area(max(left, bounds.left), max(top, bounds.top), min(right, bounds.right), min(bottom, bounds.bottom))

    companion object {
        fun between(from: Spot, to: Spot): Area = Area(min(from.x, to.x), min(from.y, to.y), max(from.x, to.x), max(from.y, to.y))
    }
}

enum class AreaHandle(val dx: Int, val dy: Int, val label: String) {
    TopLeft(-1, -1, "top left"),
    Top(0, -1, "top"),
    TopRight(1, -1, "top right"),
    Right(1, 0, "right"),
    BottomRight(1, 1, "bottom right"),
    Bottom(0, 1, "bottom"),
    BottomLeft(-1, 1, "bottom left"),
    Left(-1, 0, "left"),
    ;

    fun spotOn(area: Area): Spot = Spot(
        when (dx) {
            -1 -> area.left
            1 -> area.right
            else -> (area.left + area.right) / 2
        },
        when (dy) {
            -1 -> area.top
            1 -> area.bottom
            else -> (area.top + area.bottom) / 2
        },
    )

    fun moved(area: Area, dragX: Float, dragY: Float): Area {
        val left = if (dx == -1) area.left + dragX else area.left
        val right = if (dx == 1) area.right + dragX else area.right
        val top = if (dy == -1) area.top + dragY else area.top
        val bottom = if (dy == 1) area.bottom + dragY else area.bottom

        return Area(min(left, right), min(top, bottom), max(left, right), max(top, bottom))
    }
}

enum class MarkTool(val label: String) { Arrow("Arrow"), Box("Box"), Pen("Pen"), Text("Text"), Hide("Hide") }

enum class MarkColour(val label: String, val argb: Long) { Red("Red", 0xFFFF5C5C), Yellow("Yellow", 0xFFF5C542), Blue("Blue", 0xFF4FA3FF) }

sealed interface Mark {
    data class Arrow(val from: Spot, val to: Spot, val colour: MarkColour) : Mark

    data class Box(val area: Area, val colour: MarkColour) : Mark

    data class Pen(val spots: List<Spot>, val colour: MarkColour) : Mark

    data class Text(val at: Spot, val text: String, val colour: MarkColour) : Mark

    data class Hide(val area: Area) : Mark
}

fun markFor(tool: MarkTool, colour: MarkColour, from: Spot, to: Spot, path: List<Spot>): Mark? {
    val area = Area.between(from, to)
    val moved = abs(to.x - from.x) + abs(to.y - from.y) >= MinimumSelection

    return when (tool) {
        MarkTool.Arrow -> Mark.Arrow(from, to, colour).takeIf { moved }
        MarkTool.Box -> Mark.Box(area, colour).takeIf { area.usable }
        MarkTool.Pen -> Mark.Pen(path, colour).takeIf { path.size > 1 }
        MarkTool.Hide -> Mark.Hide(area).takeIf { area.usable }
        MarkTool.Text -> null
    }
}

enum class ReportDestination(val label: String) { Issue("New issue"), Chat("Chat or assistant") }

sealed interface ReportTarget {
    val name: String

    data class ToAssistant(val assistantId: String, val conversationId: String, override val name: String) : ReportTarget

    data class ToChat(val conversationId: String, override val name: String, val project: String?, val updatedAt: String) : ReportTarget

    data class ToNewChat(val projectId: String, val projectName: String) : ReportTarget {
        override val name: String get() = "New chat in $projectName"
    }
}

data class ReportTargets(val assistants: List<ReportTarget.ToAssistant>, val chats: List<ReportTarget.ToChat>, val newChats: List<ReportTarget.ToNewChat>) {
    val all: List<ReportTarget> get() = assistants + chats + newChats
}

fun reportTargets(assistants: Collection<Assistant>, conversations: Collection<Conversation>, projects: Collection<Project>, query: String, lastProjectId: String?): ReportTargets {
    val wanted = query.trim()
    val matches = { text: String -> wanted.isEmpty() || text.contains(wanted, ignoreCase = true) }
    val projectNames = projects.associate { it.id to it.name }
    val shownAssistants = assistants
        .filter { it.archivedAt == null && it.conversationId != null && matches(it.name) }
        .sortedByDescending { it.lastActiveAt ?: it.createdAt }
        .map { ReportTarget.ToAssistant(it.id, it.conversationId.orEmpty(), it.name) }
    val chats = conversations
        .filter { it.archivedAt == null && it.assistantId == null && it.parentId == null && !it.readOnly }
        .map { ReportTarget.ToChat(it.id, it.title.ifBlank { "Untitled conversation" }, it.projectId?.let(projectNames::get), it.updatedAt) }
        .filter { matches(it.name) || it.project?.let(matches) == true }
        .sortedByDescending { it.updatedAt }
        .let { if (wanted.isEmpty()) it.take(RecentChatsShown) else it }
    val sortedProjects = projects.sortedBy { it.name.lowercase() }
    val newChats = if (wanted.isEmpty()) {
        listOfNotNull(sortedProjects.firstOrNull { it.id == lastProjectId } ?: sortedProjects.firstOrNull())
    } else {
        sortedProjects.filter { matches(it.name) || matches("New chat in ${it.name}") }
    }

    return ReportTargets(shownAssistants, chats, newChats.map { ReportTarget.ToNewChat(it.id, it.name) })
}

sealed interface ScreenReport {
    val screenshot: PickedFile

    data class AsIssue(val groupId: String, val title: String, val description: String, val labels: List<String>, val projectId: String?, val typeId: String?, override val screenshot: PickedFile) : ScreenReport

    data class ToTarget(val target: ReportTarget, val message: String, override val screenshot: PickedFile) : ScreenReport
}

data class ReportDelivered(val lead: String, val name: String, val issueId: String? = null, val conversationId: String? = null)

suspend fun Store.deliverScreenReport(report: ScreenReport): ReportDelivered = when (report) {
    is ScreenReport.AsIssue -> {
        val image = uploadIssueFile(report.screenshot) {}
        val body = listOf(report.description.trim(), image).filter { it.isNotEmpty() }.joinToString("\n\n")
        val opened = createIssue(CreateGroupIssueRequest(report.groupId, report.title.trim(), body, report.labels, report.projectId, report.typeId))

        ReportDelivered("Created", "#${opened.number} ${opened.title}", issueId = opened.id)
    }

    is ScreenReport.ToTarget -> {
        val conversationId = when (val target = report.target) {
            is ReportTarget.ToAssistant -> target.conversationId
            is ReportTarget.ToChat -> target.conversationId
            is ReportTarget.ToNewChat -> {
                val provider = api.modelProviders().firstOrNull { it.models.isNotEmpty() } ?: throw ApiException(0, "no_chat_model", "No chat model is set up. Add a provider in Settings, under Chat models, then send the screenshot again.")
                val model = provider.defaultModel?.takeIf { it in provider.models } ?: provider.models.first()
                val created = api.createChat(CreateChatRequest(provider.id, model, clientId = newClientId()))

                api.patchConversation(created.id, PatchConversationRequest(projectId = target.projectId))

                created.id
            }
        }

        send(conversationId, report.message, listOf(report.screenshot))

        ReportDelivered("Sent to", report.target.name, conversationId = conversationId)
    }
}
