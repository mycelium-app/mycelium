package mycelium.api

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
enum class IssueStatus(val label: String) {
    @SerialName("reported") Reported("Reported"),
    @SerialName("building") Building("Building"),
    @SerialName("releasing") Releasing("Releasing"),
    @SerialName("live") Live("Live"),
}

@Serializable
enum class IssueEntryKind {
    @SerialName("comment") Comment,
    @SerialName("status") Status,
    @SerialName("labels") Labels,
    @SerialName("branch") Branch,
    @SerialName("owner") Owner,
    @SerialName("estimate") Estimate,
    @SerialName("project") Project,
    @SerialName("title") Title,
    @SerialName("closed") Closed,
    @SerialName("reopened") Reopened,
}

@Serializable
data class GroupIssue(
    val id: String,
    @SerialName("group_id") val groupId: String,
    val number: Int,
    val title: String,
    val body: String = "",
    val open: Boolean = true,
    val status: IssueStatus = IssueStatus.Reported,
    val labels: List<String> = emptyList(),
    @SerialName("project_id") val projectId: String? = null,
    @SerialName("owner_conversation_id") val ownerConversationId: String? = null,
    @SerialName("owner_conversation_title") val ownerConversationTitle: String? = null,
    @SerialName("release_estimate") val releaseEstimate: String? = null,
    val comments: Long = 0,
    val participants: List<String> = emptyList(),
    val unread: Boolean = false,
    @SerialName("created_at") val createdAt: String,
    @SerialName("updated_at") val updatedAt: String,
    @SerialName("closed_at") val closedAt: String? = null,
    @SerialName("pinned_at") val pinnedAt: String? = null,
)

@Serializable
data class IssueEntry(
    val id: String,
    @SerialName("issue_id") val issueId: String,
    val kind: IssueEntryKind,
    val author: String? = null,
    @SerialName("author_conversation_id") val authorConversationId: String? = null,
    @SerialName("author_is_assistant") val authorIsAssistant: Boolean = false,
    val body: String = "",
    val from: String? = null,
    val to: String? = null,
    val added: List<String> = emptyList(),
    val removed: List<String> = emptyList(),
    @SerialName("created_at") val createdAt: String,
    @SerialName("edited_at") val editedAt: String? = null,
)

@Serializable
data class GroupIssueDetail(
    val issue: GroupIssue,
    val entries: List<IssueEntry> = emptyList(),
)

@Serializable
data class GroupIssueDraft(
    @SerialName("group_id") val groupId: String? = null,
    val title: String = "",
    val body: String = "",
    val labels: List<String> = emptyList(),
    @SerialName("project_id") val projectId: String? = null,
)

@Serializable
data class CreateGroupIssueRequest(
    @SerialName("group_id") val groupId: String,
    val title: String,
    val body: String,
    val labels: List<String>,
    @SerialName("project_id") val projectId: String? = null,
)

@Serializable
data class UpdateGroupIssueRequest(
    val title: String? = null,
    val body: String? = null,
    val open: Boolean? = null,
    val status: IssueStatus? = null,
    val labels: List<String>? = null,
    val pinned: Boolean? = null,
)

@Serializable
data class IssueCommentRequest(
    val body: String,
)
