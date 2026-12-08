use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::api::{ActionProposal, GroupIssue, IssueEntry, IssueType, AssistantChange, ApiAccessRequest, Assistant, ArtifactAccessRequest, Artifact, ArtifactComment, Goal, ImportJob, InboxPost, InstructionProposal, Memory, MemoryBank, MessageProposal, MoveProgress, StartProposal, NodeSummary, PendingDevice, Project, Schedule, SshAccessRequest, Walkthrough, WalkthroughNote, Workflow};
use crate::link::ResourceSample;
use crate::conversation::{Conversation, DeviceKind, DeviceState, Event, QueuedPrompt};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamMessage {
    Conversation(Conversation),
    Event(Event),
    ConversationRemoved {
        conversation_id: Uuid,
    },
    Queue {
        conversation_id: Uuid,
        queue: Vec<QueuedPrompt>,
    },
    Move(MoveProgress),
    ImportJob(ImportJob),
    Goal(Goal),
    GoalCleared {
        conversation_id: Uuid,
    },
    Walkthrough(Walkthrough),
    WalkthroughNotes {
        conversation_id: Uuid,
        walkthrough_id: Uuid,
        notes: Vec<WalkthroughNote>,
    },
    Workflow { workflow: Workflow },
    Schedule(Schedule),
    VirtualChat(crate::api::VirtualChat),
    VirtualMessage(crate::api::VirtualMessage),
    VirtualMessageRemoved {
        chat_id: Uuid,
        message_id: Uuid,
    },
    Assistant(Assistant),
    AssistantActionsChanged {
        assistant_id: Uuid,
    },
    ActionProposal(ActionProposal),
    AssistantChange(AssistantChange),
    FeedPost(InboxPost),
    GroupIssue(GroupIssue),
    GroupIssueRemoved {
        issue_id: Uuid,
    },
    IssueEntry(IssueEntry),
    IssueTypes {
        group_id: Uuid,
        types: Vec<IssueType>,
    },
    IssueReplying {
        issue_id: Uuid,
        conversation_id: Uuid,
    },
    ScheduleRemoved {
        schedule_id: Uuid,
    },
    InstructionProposal(InstructionProposal),
    MessageProposal(MessageProposal),
    StartProposal(StartProposal),
    ConversationConnection(crate::api::ConversationConnection),
    GroupConnection(crate::api::GroupConnection),
    ApiAccessRequest(ApiAccessRequest),
    SshAccessRequest(SshAccessRequest),
    Memory(Memory),
    MemoryRemoved {
        memory_id: Uuid,
    },
    MemoryBank(MemoryBank),
    MemoryBankRemoved {
        bank_id: Uuid,
    },
    Artifact(Artifact),
    ArtifactAccessRequest(ArtifactAccessRequest),
    ArtifactComment(ArtifactComment),
    Project(Project),
    ProjectRemoved {
        project_id: Uuid,
    },
    Node(NodeSummary),
    NodeRemoved {
        node_id: Uuid,
    },
    NodeResources {
        node_id: Uuid,
        sample: ResourceSample,
    },
    LoginOutput {
        login_id: Uuid,
        data: String,
    },
    LoginFinished {
        login_id: Uuid,
        ok: bool,
    },
    AgentUpdateOutput {
        update_id: Uuid,
        data: String,
    },
    AgentUpdateFinished {
        update_id: Uuid,
        ok: bool,
    },
    TerminalOutput {
        terminal_id: Uuid,
        data: String,
        offset: u64,
    },
    TerminalExited {
        terminal_id: Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
    },
    Environment(crate::api::Environment),
    EnvironmentAction {
        conversation_id: Uuid,
        action: crate::api::EnvironmentAction,
    },
    OpenScreen {
        route: String,
    },
    NeedsYouFocus {
        key: String,
    },
    IntegrationsChanged,
    WatchesChanged {
        conversation_id: Uuid,
    },
    ForgeChanged,
    WellnessChanged,
    AppsChanged,
    Device {
        user_code: String,
        kind: DeviceKind,
        label: String,
        hostname: String,
        state: DeviceState,
        result_id: Option<Uuid>,
    },
    DeviceJoin(PendingDevice),
    DeviceJoinEnded {
        user_code: String,
    },
}
