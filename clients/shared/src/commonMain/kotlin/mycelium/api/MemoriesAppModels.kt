package mycelium.api

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

@Serializable
data class MemoriesMachine(val id: String, val name: String)

@Serializable
data class MemoriesGroup(val id: String, val name: String)

@Serializable
data class MemoriesRow(
    val key: String,
    val name: String,
    val here: Long = 0,
    val there: Long = 0,
    val to: JsonElement? = null,
    @SerialName("can_choose") val canChoose: Boolean = false,
    val state: String = "none",
) {
    val toGroup: String? get() = ((to as? JsonObject)?.get("group") as? JsonPrimitive)?.content

    val stays: Boolean get() = to == null || to is JsonNull
}

@Serializable
data class RefusedMemory(val id: String, val text: String, val reason: String)

@Serializable
data class MemoriesProblem(val row: String, val text: String, val reason: String)

@Serializable
data class MemoriesApp(
    val state: String,
    val machines: List<MemoriesMachine> = emptyList(),
    val machine: MemoriesMachine? = null,
    val error: String? = null,
    @SerialName("off_since") val offSince: String? = null,
    @SerialName("in_use_since") val inUseSince: String? = null,
    @SerialName("move_state") val moveState: String = "idle",
    @SerialName("move_error") val moveError: String? = null,
    val rows: List<MemoriesRow> = emptyList(),
    val groups: List<MemoriesGroup> = emptyList(),
    val waiting: Long = 0,
    val refused: List<RefusedMemory> = emptyList(),
    val problems: List<MemoriesProblem> = emptyList(),
) {
    val inUse: Boolean get() = inUseSince != null

    val moving: Boolean get() = moveState == "moving"
}

@Serializable
data class ConnectMemoriesRequest(@SerialName("node_id") val nodeId: String)

@Serializable
data class ChooseMemoriesPlaceRequest(val to: String? = null)
