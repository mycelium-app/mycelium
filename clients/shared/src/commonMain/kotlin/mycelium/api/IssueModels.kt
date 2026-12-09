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
    @SerialName("type") Type,
    @SerialName("parent") Parent,
    @SerialName("sub_issues") SubIssues,
    @SerialName("blocked_by") BlockedBy,
    @SerialName("blocks") Blocks,
}

@Serializable
enum class IssueRelation(val wire: String, val label: String) {
    @SerialName("parent") Parent("parent", "Parent"),
    @SerialName("sub_issue") SubIssue("sub_issue", "Sub-issue"),
    @SerialName("blocked_by") BlockedBy("blocked_by", "Blocked by"),
    @SerialName("blocks") Blocks("blocks", "Blocks"),
}

@Serializable
data class IssueRef(
    val id: String,
    @SerialName("group_id") val groupId: String,
    val number: Int,
    val title: String,
    val open: Boolean = true,
    val status: IssueStatus = IssueStatus.Reported,
)

@Serializable
data class IssueType(
    val id: String,
    @SerialName("group_id") val groupId: String,
    val name: String,
    val colour: String,
    val position: Int = 0,
)

@Serializable
data class IssueView(
    val id: String,
    val name: String,
    val query: String,
    val position: Int = 0,
)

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
    @SerialName("type_id") val typeId: String? = null,
    val parent: IssueRef? = null,
    @SerialName("blocked_by") val blockedBy: List<IssueRef> = emptyList(),
    val blocks: List<IssueRef> = emptyList(),
    @SerialName("sub_issues") val subIssues: Long = 0,
    @SerialName("sub_issues_done") val subIssuesDone: Long = 0,
    val collapsed: Boolean = false,
    @SerialName("author_conversation_id") val authorConversationId: String? = null,
    val author: String? = null,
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
    val replying: List<IssueReplier> = emptyList(),
)

@Serializable
data class IssueReplier(
    @SerialName("conversation_id") val conversationId: String,
    val name: String,
)

@Serializable
data class GroupIssueDraft(
    @SerialName("group_id") val groupId: String? = null,
    val title: String = "",
    val body: String = "",
    val labels: List<String> = emptyList(),
    @SerialName("project_id") val projectId: String? = null,
    @SerialName("type_id") val typeId: String? = null,
)

@Serializable
data class CreateGroupIssueRequest(
    @SerialName("group_id") val groupId: String,
    val title: String,
    val body: String,
    val labels: List<String>,
    @SerialName("project_id") val projectId: String? = null,
    @SerialName("type_id") val typeId: String? = null,
)

@Serializable
data class UpdateGroupIssueRequest(
    val title: String? = null,
    val body: String? = null,
    val open: Boolean? = null,
    val status: IssueStatus? = null,
    val labels: List<String>? = null,
    val pinned: Boolean? = null,
    @SerialName("type_id") val typeId: String? = null,
    val collapsed: Boolean? = null,
)

@Serializable
data class IssueLinkRequest(
    val relation: IssueRelation,
    @SerialName("issue_id") val issueId: String,
)

@Serializable
data class ReadGroupIssuesRequest(
    val ids: List<String>,
)

@Serializable
data class CreateIssueTypeRequest(
    @SerialName("group_id") val groupId: String,
    val name: String,
    val colour: String,
)

@Serializable
data class UpdateIssueTypeRequest(
    val name: String? = null,
    val colour: String? = null,
)

@Serializable
data class CreateIssueViewRequest(
    val name: String,
    val query: String,
    val position: Int? = null,
)

@Serializable
data class UpdateIssueViewRequest(
    val name: String? = null,
    val query: String? = null,
)

@Serializable
data class IssueTypeOrderRequest(
    @SerialName("group_id") val groupId: String,
    val ids: List<String>,
)

@Serializable
data class IssueCommentRequest(
    val body: String,
)
