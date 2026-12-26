package mycelium.state

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import mycelium.api.ApiException
import mycelium.api.ControlPlaneUnreachable

enum class RowVerb(val running: String, val infinitive: String) {
    Create("Creating", "create"),
    Archive("Archiving", "archive"),
    Restore("Restoring", "restore"),
    Delete("Deleting", "delete"),
    Open("Opening", "open"),
    Close("Closing", "close"),
    Reopen("Reopening", "reopen"),
    Update("Saving", "save"),
    Comment("Commenting", "comment on"),
    Pin("Pinning", "pin"),
    Unpin("Unpinning", "unpin"),
    Allow("Allowing", "allow"),
    StopAllowing("Stopping", "stop allowing"),
    Dismiss("Dismissing", "dismiss"),
}

data class RowAction(val verb: RowVerb, val ids: Set<String>)

data class RowFailure(val verb: RowVerb, val titles: Map<String, String>, val message: String, val noun: String = "conversation")

data class RowUndo(val message: String, val undo: () -> Unit)

class RowActions(private val scope: CoroutineScope) {
    private val mutablePending = MutableStateFlow<List<RowAction>>(emptyList())
    val pending: StateFlow<List<RowAction>> = mutablePending.asStateFlow()
    private val mutableFailure = MutableStateFlow<RowFailure?>(null)
    val failure: StateFlow<RowFailure?> = mutableFailure.asStateFlow()
    private val mutableUndoable = MutableStateFlow<RowUndo?>(null)
    val undoable: StateFlow<RowUndo?> = mutableUndoable.asStateFlow()
    private var retry: (() -> Unit)? = null

    fun run(verb: RowVerb, titles: Map<String, String>, noun: String = "conversation", action: suspend (String) -> Unit) {
        val running = RowAction(verb, titles.keys.toSet())

        if (running.ids.isEmpty()) {
            return
        }

        dismiss()
        mutablePending.update { it + running }
        scope.launch {
            val refused = mutableSetOf<String>()
            var message: String? = null

            try {
                for (id in running.ids) {
                    try {
                        action(id)
                    } catch (cancelled: CancellationException) {
                        throw cancelled
                    } catch (failure: Exception) {
                        refused += id
                        message = message ?: (failure as? ApiException)?.message ?: ControlPlaneUnreachable
                    }
                }
            } finally {
                mutablePending.update { it - running }
            }

            if (refused.isNotEmpty()) {
                val refusedTitles = titles.filterKeys { it in refused }
                retry = { run(verb, refusedTitles, noun, action) }
                mutableUndoable.value = null
                mutableFailure.value = RowFailure(verb, refusedTitles, message.orEmpty(), noun)
            }
        }
    }

    fun tryAgain() {
        retry?.invoke()
    }

    fun dismiss() {
        mutableFailure.value = null
        retry = null
    }

    fun offerUndo(message: String, undo: () -> Unit) {
        mutableUndoable.value = RowUndo(message, undo)
    }

    fun undo() {
        val offered = mutableUndoable.value ?: return

        mutableUndoable.value = null
        offered.undo()
    }

    fun dismissUndo() {
        mutableUndoable.value = null
    }
}

fun dismissKey(conversationId: String): String = "dismiss:$conversationId"

fun hiddenRows(pending: List<RowAction>): Set<String> = pending.flatMapTo(mutableSetOf()) { it.ids }

fun AppState.withoutConversations(ids: Set<String>): AppState = if (ids.isEmpty()) this else copy(conversations = conversations - ids)

fun rowFailureMessage(failure: RowFailure): String {
    val title = failure.titles.values.singleOrNull()?.ifBlank { null }
    val refused = when {
        title != null -> title
        failure.titles.size == 1 -> "a ${failure.noun}"
        else -> "${failure.titles.size} ${failure.noun}s"
    }

    return "Could not ${failure.verb.infinitive} $refused. ${failure.message}"
}
