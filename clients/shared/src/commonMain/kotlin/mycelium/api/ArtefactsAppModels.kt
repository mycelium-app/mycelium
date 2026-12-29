package mycelium.api

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class ArtefactsRow(
    val kind: String,
    val here: Long = 0,
    val there: Long = 0,
    val failed: Long = 0,
    val state: String = "none",
)

@Serializable
data class ArtefactsProblem(val row: String, val title: String, val reason: String)

@Serializable
data class ArtefactsApp(
    val origin: String? = null,
    val host: String? = null,
    val connected: Boolean = false,
    @SerialName("sign_in_needed") val signInNeeded: Boolean = false,
    @SerialName("read_only_since") val readOnlySince: String? = null,
    @SerialName("in_use_since") val inUseSince: String? = null,
    @SerialName("move_state") val moveState: String = "idle",
    @SerialName("move_error") val moveError: String? = null,
    val rows: List<ArtefactsRow> = emptyList(),
    val problems: List<ArtefactsProblem> = emptyList(),
) {
    val inUse: Boolean get() = inUseSince != null

    val homeUrl: String? get() = origin?.takeIf { inUse }?.let { "$it/" }

    val moving: Boolean get() = moveState == "moving"
}

@Serializable
data class ConnectArtefactsRequest(val origin: String)
