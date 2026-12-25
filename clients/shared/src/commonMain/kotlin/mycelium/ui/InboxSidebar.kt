package mycelium.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import mycelium.api.InboxPost
import mycelium.state.AppState
import mycelium.state.Store
import mycelium.state.groupChoiceOf
import mycelium.state.inGroup

private const val InboxMemoryOwner = "inbox"

enum class InboxSection(val title: String, val icon: MyIcon, val empty: String) {
    NeedsYou("Needs you", MyIcon.Inbox, "Nothing needs you"),
    ToDo("Things to do", MyIcon.SquareCheck, "Nothing to do"),
    Feed("Feed", MyIcon.List, "No posts yet"),
    Resolved("Resolved", MyIcon.CircleCheck, "Nothing resolved since you opened Mycelium"),
}

class InboxMemory {
    var section by mutableStateOf(InboxSection.NeedsYou)
    var project by mutableStateOf<String?>(null)
    var waiting by mutableStateOf(emptyList<InboxItem>())
        private set
    var resolved by mutableStateOf(emptyList<InboxItem>())
        private set

    fun record(items: List<InboxItem>) {
        val present = items.map { it.key }.toSet()
        val gone = waiting.filter { it.key !in present }.map { it.resolved() ?: it }

        resolved = (gone + resolved).distinctBy { it.key }.filter { it.key !in present }
        waiting = items
    }
}

fun inboxMemory(store: Store): InboxMemory = store.heldState.of(InboxMemoryOwner) { InboxMemory() }

val InboxItem.section: InboxSection get() = if (request is InboxRequest.ActionItem) InboxSection.ToDo else InboxSection.NeedsYou

fun inboxItemsIn(items: List<InboxItem>, scope: String): List<InboxItem> =
    items.filter { it.conversation == null || inGroup(it.conversation.groupId, groupChoiceOf(scope)) }

fun feedPostsIn(state: AppState, scope: String): List<InboxPost> = state.feedPosts.filter { post ->
    val group = state.conversations[post.conversationId]?.groupId ?: state.projects.values.firstOrNull { it.name == post.project }?.groupId

    inGroup(group, groupChoiceOf(scope))
}

@Composable
fun InboxSidebar(store: Store, state: AppState, scope: String, onRoute: (Route) -> Unit, modifier: Modifier = Modifier) {
    val memory = inboxMemory(store)
    val waiting = inboxItemsIn(memory.waiting, scope)
    val places = InboxSection.entries.associateWith { section ->
        when (section) {
            InboxSection.Feed -> feedPostsIn(state, scope).map { it.project }
            InboxSection.Resolved -> inboxItemsIn(memory.resolved, scope).map { it.place }
            else -> waiting.filter { it.section == section }.map { it.place }
        }
    }
    val projects = (places.values.flatten() + memory.project).filterNotNull().distinct().sortedBy { it.lowercase() }

    TabSidebar(modifier) {
        for (section in InboxSection.entries) {
            val count = places.getValue(section).count { memory.project == null || it == memory.project }

            SidebarItem(section.title, section.icon, memory.section == section, { memory.section = section; onRoute(Route.Inbox) }, count = count)
        }

        if (projects.isNotEmpty()) {
            SidebarHeading("Projects")
        }

        for (project in projects) {
            val selected = memory.project == project

            SidebarProject(project, state.projects.values, selected, { memory.project = if (selected) null else project; onRoute(Route.Inbox) }, count = places.getValue(memory.section).count { it == project })
        }
    }
}
