package mycelium.api

import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.longOrNull

sealed interface StreamMessage {
    data class ConversationChanged(val conversation: Conversation) : StreamMessage

    data class EventAppended(val event: Event) : StreamMessage

    data class ConversationRemoved(val conversationId: String) : StreamMessage

    data class QueueChanged(val conversationId: String, val queue: List<QueuedPrompt>) : StreamMessage

    data class MoveChanged(val progress: MoveProgress) : StreamMessage

    data class GoalChanged(val goal: Goal) : StreamMessage

    data class GoalCleared(val conversationId: String) : StreamMessage

    data class WalkthroughChanged(val walkthrough: Walkthrough) : StreamMessage

    data class WalkthroughNotesChanged(val conversationId: String, val notes: List<WalkthroughNote>) : StreamMessage

    data class WorkflowChanged(val workflow: Workflow) : StreamMessage

    data class ScheduleChanged(val schedule: Schedule) : StreamMessage

    data class AssistantChanged(val assistant: Assistant) : StreamMessage

    data class AssistantActionsChanged(val assistantId: String) : StreamMessage

    data class DutyChanged(val assistantId: String) : StreamMessage

    data class SwarmPosted(val post: SwarmPost) : StreamMessage

    data object SwarmChanged : StreamMessage

    data object SwarmUsageChanged : StreamMessage

    data class ActionProposalChanged(val proposal: ActionProposal) : StreamMessage

    data class AssistantChangeChanged(val change: AssistantChange) : StreamMessage
    data class FeedPosted(val post: InboxPost) : StreamMessage

    data class GroupIssueChanged(val issue: GroupIssue) : StreamMessage

    data class GroupIssueRemoved(val issueId: String) : StreamMessage

    data class IssueEntryChanged(val entry: IssueEntry) : StreamMessage
    data class IssueReplying(val issueId: String, val replying: List<IssueReplier>) : StreamMessage

    data class IssueTypesChanged(val groupId: String, val types: List<IssueType>) : StreamMessage
    data class IssueViewsChanged(val views: List<IssueView>) : StreamMessage

    data class ScheduleRemoved(val scheduleId: String) : StreamMessage




    data class ArtifactChanged(val artifact: Artifact, val deleted: Boolean = false) : StreamMessage

    data class ArtifactCommentAdded(val artifactId: String) : StreamMessage
    data class ArtifactAccessRequestChanged(val request: ArtifactAccessRequest) : StreamMessage

    data class KnowledgeChanged(val collectionId: String, val pageId: String? = null) : StreamMessage

    data class FirewallEventAdded(val event: FirewallEvent) : StreamMessage

    data object FirewallRulesChanged : StreamMessage

    data class InstructionProposalChanged(val proposal: InstructionProposal) : StreamMessage

    data class MessageProposalChanged(val proposal: MessageProposal) : StreamMessage

    data class StartProposalChanged(val proposal: StartProposal) : StreamMessage

    data class ConversationConnectionChanged(val connection: ConversationConnection) : StreamMessage

    data class GroupConnectionChanged(val connection: GroupConnection) : StreamMessage

    data class ApiAccessRequestChanged(val request: ApiAccessRequest) : StreamMessage

    data class SshAccessRequestChanged(val request: SshAccessRequest) : StreamMessage
    data class MemoryApprovalChanged(val approval: MemoryApproval) : StreamMessage

    data class DeviceJoinChanged(val device: PendingDevice) : StreamMessage

    data class DeviceJoinEnded(val userCode: String) : StreamMessage

    data class MemoryChanged(val memory: Memory) : StreamMessage

    data class MemoryRemoved(val memoryId: String) : StreamMessage

    data class MemoryBankChanged(val bank: MemoryBank) : StreamMessage

    data class MemoryBankRemoved(val bankId: String) : StreamMessage

    data class NodeChanged(val node: NodeSummary) : StreamMessage

    data class NodeRemoved(val nodeId: String) : StreamMessage

    data object IntegrationsChanged : StreamMessage

    data object ArtefactsAppChanged : StreamMessage
    data object MemoriesAppChanged : StreamMessage

    data class WatchesChanged(val conversationId: String) : StreamMessage

    data object ForgeChanged : StreamMessage

    data object ErrorReportingChanged : StreamMessage

    data object WellnessChanged : StreamMessage

    data object AppsChanged : StreamMessage

    data class ScreenOpened(val route: String) : StreamMessage

    data class NodeResourcesSampled(val nodeId: String, val sample: ResourceSample) : StreamMessage

    data class LoginOutput(val loginId: String, val data: String) : StreamMessage

    data class LoginFinished(val loginId: String, val ok: Boolean) : StreamMessage

    data class AgentUpdateOutput(val updateId: String, val data: String) : StreamMessage

    data class AgentUpdateFinished(val updateId: String, val ok: Boolean) : StreamMessage

    data class TerminalOutput(val terminalId: String, val data: String, val offset: Long? = null) : StreamMessage

    data class TerminalExited(val terminalId: String, val exitCode: Int? = null) : StreamMessage

    data class ProjectChanged(val project: Project) : StreamMessage
    data class ProjectRemoved(val projectId: String) : StreamMessage

    data class EnvironmentChanged(val environment: Environment) : StreamMessage

    data class EnvironmentActed(val conversationId: String, val action: EnvironmentAction) : StreamMessage
}

fun parseStreamMessage(text: String): StreamMessage? {
    val element = MyceliumJson.parseToJsonElement(text).jsonObject
    val type = (element["type"] as? JsonPrimitive)?.contentOrNull

    return when (type) {
        "conversation" -> StreamMessage.ConversationChanged(MyceliumJson.decodeFromJsonElement(Conversation.serializer(), element))
        "conversation_removed" -> StreamMessage.ConversationRemoved(element.requireString("conversation_id"))
        "event" -> StreamMessage.EventAppended(MyceliumJson.decodeFromJsonElement(Event.serializer(), element))
        "queue" -> StreamMessage.QueueChanged(
            conversationId = element.requireString("conversation_id"),
            queue = MyceliumJson.decodeFromJsonElement(
                kotlinx.serialization.builtins.ListSerializer(QueuedPrompt.serializer()),
                element.getValue("queue"),
            ),
        )
        "move" -> StreamMessage.MoveChanged(MyceliumJson.decodeFromJsonElement(MoveProgress.serializer(), element))
        "goal" -> StreamMessage.GoalChanged(MyceliumJson.decodeFromJsonElement(Goal.serializer(), element))
        "goal_cleared" -> StreamMessage.GoalCleared(element.requireString("conversation_id"))
        "walkthrough" -> StreamMessage.WalkthroughChanged(MyceliumJson.decodeFromJsonElement(Walkthrough.serializer(), element))
        "walkthrough_notes" -> StreamMessage.WalkthroughNotesChanged(
            conversationId = element.requireString("conversation_id"),
            notes = MyceliumJson.decodeFromJsonElement(
                kotlinx.serialization.builtins.ListSerializer(WalkthroughNote.serializer()),
                element.getValue("notes"),
            ),
        )
        "workflow" -> StreamMessage.WorkflowChanged(MyceliumJson.decodeFromJsonElement(Workflow.serializer(), element["workflow"]!!))
        "assistant" -> StreamMessage.AssistantChanged(MyceliumJson.decodeFromJsonElement(Assistant.serializer(), element))
        "assistant_actions_changed" -> StreamMessage.AssistantActionsChanged(element.requireString("assistant_id"))
        "duty_changed" -> StreamMessage.DutyChanged(element.requireString("assistant_id"))
        "swarm_post" -> StreamMessage.SwarmPosted(MyceliumJson.decodeFromJsonElement(SwarmPost.serializer(), element))
        "swarm_changed" -> StreamMessage.SwarmChanged
        "swarm_usage_changed" -> StreamMessage.SwarmUsageChanged
        "action_proposal" -> StreamMessage.ActionProposalChanged(MyceliumJson.decodeFromJsonElement(ActionProposal.serializer(), element))
        "assistant_change" -> StreamMessage.AssistantChangeChanged(MyceliumJson.decodeFromJsonElement(AssistantChange.serializer(), element))
        "feed_post" -> StreamMessage.FeedPosted(MyceliumJson.decodeFromJsonElement(InboxPost.serializer(), element))
        "group_issue" -> StreamMessage.GroupIssueChanged(MyceliumJson.decodeFromJsonElement(GroupIssue.serializer(), element))
        "group_issue_removed" -> StreamMessage.GroupIssueRemoved(element.requireString("issue_id"))
        "issue_entry" -> StreamMessage.IssueEntryChanged(MyceliumJson.decodeFromJsonElement(IssueEntry.serializer(), element))
        "issue_replying" -> StreamMessage.IssueReplying(element.requireString("issue_id"), MyceliumJson.decodeFromJsonElement(kotlinx.serialization.builtins.ListSerializer(IssueReplier.serializer()), element.getValue("replying")))
        "issue_types" -> StreamMessage.IssueTypesChanged(element.requireString("group_id"), MyceliumJson.decodeFromJsonElement(kotlinx.serialization.builtins.ListSerializer(IssueType.serializer()), element.getValue("types")))
        "issue_views" -> StreamMessage.IssueViewsChanged(MyceliumJson.decodeFromJsonElement(kotlinx.serialization.builtins.ListSerializer(IssueView.serializer()), element.getValue("views")))
        "schedule" -> StreamMessage.ScheduleChanged(MyceliumJson.decodeFromJsonElement(Schedule.serializer(), element))
        "schedule_removed" -> StreamMessage.ScheduleRemoved(element.requireString("schedule_id"))
        "artifact" -> StreamMessage.ArtifactChanged(
            MyceliumJson.decodeFromJsonElement(Artifact.serializer(), element),
            deleted = (element["deleted"] as? JsonPrimitive)?.contentOrNull == "true",
        )
        "artifact_access_request" -> StreamMessage.ArtifactAccessRequestChanged(MyceliumJson.decodeFromJsonElement(ArtifactAccessRequest.serializer(), element))
        "artifact_comment" -> StreamMessage.ArtifactCommentAdded(element.requireString("artifact_id"))
        "knowledge_changed" -> StreamMessage.KnowledgeChanged(element.requireString("collection_id"), (element["page_id"] as? JsonPrimitive)?.contentOrNull)
        "firewall_event" -> StreamMessage.FirewallEventAdded(MyceliumJson.decodeFromJsonElement(FirewallEvent.serializer(), element))
        "firewall_rules_changed" -> StreamMessage.FirewallRulesChanged
        "instruction_proposal" -> StreamMessage.InstructionProposalChanged(MyceliumJson.decodeFromJsonElement(InstructionProposal.serializer(), element))
        "conversation_connection" -> StreamMessage.ConversationConnectionChanged(MyceliumJson.decodeFromJsonElement(ConversationConnection.serializer(), element))
        "group_connection" -> StreamMessage.GroupConnectionChanged(MyceliumJson.decodeFromJsonElement(GroupConnection.serializer(), element))
        "message_proposal" -> StreamMessage.MessageProposalChanged(MyceliumJson.decodeFromJsonElement(MessageProposal.serializer(), element))
        "start_proposal" -> StreamMessage.StartProposalChanged(MyceliumJson.decodeFromJsonElement(StartProposal.serializer(), element))
        "api_access_request" -> StreamMessage.ApiAccessRequestChanged(MyceliumJson.decodeFromJsonElement(ApiAccessRequest.serializer(), element))
        "ssh_access_request" -> StreamMessage.SshAccessRequestChanged(MyceliumJson.decodeFromJsonElement(SshAccessRequest.serializer(), element))
        "memory_approval" -> StreamMessage.MemoryApprovalChanged(MyceliumJson.decodeFromJsonElement(MemoryApproval.serializer(), element))
        "device_join" -> StreamMessage.DeviceJoinChanged(MyceliumJson.decodeFromJsonElement(PendingDevice.serializer(), element))
        "device_join_ended" -> StreamMessage.DeviceJoinEnded(element.requireString("user_code"))
        "memory" -> StreamMessage.MemoryChanged(MyceliumJson.decodeFromJsonElement(Memory.serializer(), element))
        "memory_removed" -> StreamMessage.MemoryRemoved(element.requireString("memory_id"))
        "memory_bank" -> StreamMessage.MemoryBankChanged(MyceliumJson.decodeFromJsonElement(MemoryBank.serializer(), element))
        "memory_bank_removed" -> StreamMessage.MemoryBankRemoved(element.requireString("bank_id"))
        "node" -> StreamMessage.NodeChanged(MyceliumJson.decodeFromJsonElement(NodeSummary.serializer(), element))
        "node_removed" -> StreamMessage.NodeRemoved(element.requireString("node_id"))
        "integrations_changed" -> StreamMessage.IntegrationsChanged
        "artefacts_app_changed" -> StreamMessage.ArtefactsAppChanged
        "memories_app_changed" -> StreamMessage.MemoriesAppChanged
        "watches_changed" -> StreamMessage.WatchesChanged(element.requireString("conversation_id"))
        "forge_changed" -> StreamMessage.ForgeChanged
        "error_reporting_changed" -> StreamMessage.ErrorReportingChanged
        "wellness_changed" -> StreamMessage.WellnessChanged
        "apps_changed" -> StreamMessage.AppsChanged
        "open_screen" -> StreamMessage.ScreenOpened(element.requireString("route"))
        "node_resources" -> StreamMessage.NodeResourcesSampled(
            element.requireString("node_id"),
            MyceliumJson.decodeFromJsonElement(ResourceSample.serializer(), element.getValue("sample")),
        )
        "login_output" -> StreamMessage.LoginOutput(element.requireString("login_id"), element.requireString("data"))
        "login_finished" -> StreamMessage.LoginFinished(
            loginId = element.requireString("login_id"),
            ok = (element["ok"] as? JsonPrimitive)?.contentOrNull == "true",
        )
        "agent_update_output" -> StreamMessage.AgentUpdateOutput(element.requireString("update_id"), element.requireString("data"))
        "agent_update_finished" -> StreamMessage.AgentUpdateFinished(
            updateId = element.requireString("update_id"),
            ok = (element["ok"] as? JsonPrimitive)?.contentOrNull == "true",
        )
        "terminal_output" -> StreamMessage.TerminalOutput(element.requireString("terminal_id"), element.requireString("data"), (element["offset"] as? JsonPrimitive)?.longOrNull)
        "terminal_exited" -> StreamMessage.TerminalExited(element.requireString("terminal_id"), (element["exit_code"] as? JsonPrimitive)?.intOrNull)
        "project_removed" -> StreamMessage.ProjectRemoved(element.requireString("project_id"))
        "project" -> StreamMessage.ProjectChanged(MyceliumJson.decodeFromJsonElement(Project.serializer(), element))
        "environment" -> StreamMessage.EnvironmentChanged(MyceliumJson.decodeFromJsonElement(Environment.serializer(), element))
        "environment_action" -> StreamMessage.EnvironmentActed(
            element.requireString("conversation_id"),
            MyceliumJson.decodeFromJsonElement(EnvironmentAction.serializer(), element.getValue("action")),
        )
        else -> null
    }
}

private fun JsonObject.requireString(key: String): String =
    (this[key] as? JsonPrimitive)?.contentOrNull ?: error("Stream message is missing $key")
