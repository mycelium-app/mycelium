package mycelium.api

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class ErrorReportingSettings(
    val address: String,
    @SerialName("has_api_token") val hasApiToken: Boolean,
    @SerialName("users_a_day") val usersADay: Int,
    @SerialName("events_a_day") val eventsADay: Int,
    val parts: List<ErrorReportingPart>,
    val routes: List<ErrorReportRoute>,
)

@Serializable
data class ErrorReportingPart(
    val part: String,
    @SerialName("has_dsn") val hasDsn: Boolean,
    val project: String? = null,
    @SerialName("last_report_at") val lastReportAt: String? = null,
)

@Serializable
data class ErrorReportRoute(
    val id: String,
    @SerialName("glitchtip_project") val glitchtipProject: String,
    @SerialName("project_id") val projectId: String,
    @SerialName("project_name") val projectName: String,
    @SerialName("owner_conversation_id") val ownerConversationId: String? = null,
    @SerialName("owner_conversation_title") val ownerConversationTitle: String? = null,
    @SerialName("webhook_url") val webhookUrl: String,
)

@Serializable
data class UpdateErrorReportingRequest(
    val address: String? = null,
    @SerialName("api_token") val apiToken: String? = null,
    @SerialName("users_a_day") val usersADay: Int? = null,
    @SerialName("events_a_day") val eventsADay: Int? = null,
)

@Serializable
data class SetErrorReportingDsnRequest(val dsn: String)

@Serializable
data class CreateErrorReportRouteRequest(
    @SerialName("glitchtip_project") val glitchtipProject: String,
    @SerialName("project_id") val projectId: String,
    @SerialName("owner_conversation_id") val ownerConversationId: String? = null,
)

@Serializable
data class GlitchtipProject(val slug: String, val name: String)

@Serializable
data class ClientErrorReporting(val dsn: String? = null, val environment: String, val user: String)
