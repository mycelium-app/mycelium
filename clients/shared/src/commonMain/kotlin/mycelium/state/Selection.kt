package mycelium.state

fun <T> Set<T>.withRange(order: List<T>, from: T, to: T, included: Boolean): Set<T> {
    val end = order.indexOf(to)

    if (end < 0) {
        return this
    }

    val start = order.indexOf(from).takeIf { it >= 0 } ?: end
    val range = order.subList(minOf(start, end), maxOf(start, end) + 1).toSet()

    return if (included) this + range else this - range
}

data class RowSelection(val ids: Set<String> = emptySet(), val anchor: String? = null) {
    fun toggle(id: String): RowSelection = RowSelection(if (id in ids) ids - id else ids + id, id)

    fun toggleRange(order: List<String>, id: String): RowSelection = RowSelection(ids.withRange(order, anchor ?: id, id, id !in ids), id)

    fun state(shown: List<String>): KeepState = when {
        shown.isEmpty() || shown.none { it in ids } -> KeepState.None
        shown.all { it in ids } -> KeepState.All
        else -> KeepState.Some
    }

    fun toggleAll(shown: List<String>): RowSelection = if (state(shown) == KeepState.All) copy(ids = ids - shown.toSet()) else copy(ids = ids + shown)
}
