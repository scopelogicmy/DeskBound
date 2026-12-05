use crate::AgentRole;
use serde::{Deserialize, Serialize};

pub const MAXIMUM_CANDIDATE_PATHS: usize = 200;
pub const MAXIMUM_DIFF_PAGE_BYTES: usize = 64 * 1024;
pub const MAXIMUM_CONTINUATION_MESSAGES: usize = 80;
pub const MAXIMUM_CONTINUATION_BYTES: usize = 64 * 1024;
pub const MAXIMUM_VERIFICATION_ARGUMENTS: usize = 64;
pub const MAXIMUM_VERIFICATION_ARGUMENT_BYTES: usize = 4096;
pub const MAXIMUM_VERIFICATION_OUTPUT_PAGE_BYTES: usize = 64 * 1024;
pub const MAXIMUM_DELIVERY_BUILDERS: usize = 32;
pub const MAXIMUM_DELIVERY_PLAN_BYTES: usize = 64 * 1024;
pub const MAXIMUM_DELIVERY_CORRECTIONS: u8 = 2;
pub const MAXIMUM_DELIVERY_FINDINGS: usize = 64;
pub const MAXIMUM_DELIVERY_VERIFICATIONS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct CandidateRevision(String);

impl CandidateRevision {
    pub fn parse(value: String) -> Result<Self, String> {
        if !matches!(value.len(), 40 | 64) || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("Candidate revision must be a full 40 or 64 character commit SHA".into());
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for CandidateRevision {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceOwnership {
    Owned,
    Attached,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceInstance {
    pub instance_id: String,
    pub endpoint: String,
    pub ownership: ServiceOwnership,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ServiceLifecycle {
    Stopped,
    Starting,
    Ready { instance: ServiceInstance },
    Failed { reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveWorkClose {
    ReturnToApp,
    ContinueInBackground,
    CancelAndQuit,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveWork {
    pub queued: u32,
    pub running: u32,
    pub cancelling: u32,
}

impl ActiveWork {
    pub fn is_active(&self) -> bool {
        self.queued != 0 || self.running != 0 || self.cancelling != 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchRecord {
    pub instance_id: String,
    pub endpoint: String,
    pub service_pid: u32,
    pub data_dir: String,
    pub started_at_unix_seconds: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceStartFailure {
    MissingExecutable,
    IncompatibleService,
    EndpointOccupied,
    ReadinessTimeout,
    StaleLaunchRecord,
    InstanceLocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateIdentity {
    pub task_id: String,
    pub run_id: RunId,
    pub repository: String,
    pub base_revision: String,
    pub candidate_revision: CandidateRevision,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ChangedPathStatus {
    Added,
    Modified,
    Deleted,
    Renamed { from: String },
    Copied { from: String },
    TypeChanged,
    Unmerged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedPath {
    pub path: String,
    pub status: ChangedPathStatus,
    pub binary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateChanges {
    pub identity: CandidateIdentity,
    pub target_branch: String,
    pub target_head: Option<String>,
    pub paths: Vec<ChangedPath>,
    pub has_more: bool,
    pub incomplete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateDiff {
    pub request_id: String,
    pub identity: CandidateIdentity,
    pub offset: u64,
    pub next_offset: Option<u64>,
    pub total_bytes: u64,
    pub text: String,
    pub unavailable: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CandidateApplication {
    Applied {
        revision: CandidateRevision,
        branch: String,
    },
    DirtyTarget {
        paths: Vec<String>,
    },
    StaleTarget {
        expected_head: String,
        actual_head: String,
    },
    StaleCandidate {
        expected_candidate: CandidateRevision,
        actual_candidate: CandidateRevision,
    },
    Conflict {
        reason: String,
    },
    Interrupted {
        intent_id: String,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationRecord {
    pub id: String,
    pub project_path: String,
    pub run_task_ids: Vec<String>,
    pub created_sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum VerificationState {
    Running,
    Completed { exit_code: i32 },
    Failed { reason: String },
    Cancelled,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationRun {
    pub id: String,
    pub task_id: String,
    pub run_id: RunId,
    pub candidate_revision: CandidateRevision,
    pub program: String,
    pub arguments: Vec<String>,
    pub working_directory: String,
    pub state: VerificationState,
    pub total_bytes: u64,
    pub started_sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryRoleBinding {
    pub role: AgentRole,
    pub agent_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryBuildAssignment {
    pub id: String,
    pub title: String,
    pub instructions: String,
    pub dependencies: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryPlan {
    pub role_bindings: Vec<DeliveryRoleBinding>,
    pub builders: Vec<DeliveryBuildAssignment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedDeliveryRoleBinding {
    pub role: AgentRole,
    pub agent_id: String,
    pub configuration_revision: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedDeliveryPlan {
    pub plan: DeliveryPlan,
    pub bindings: Vec<ValidatedDeliveryRoleBinding>,
    pub integration_order: Vec<String>,
    pub hash: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDecision {
    Approve,
    RequestCorrection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewFinding {
    pub file: Option<String>,
    pub line: Option<u32>,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestOutcome {
    Passed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeliveryEvidenceSubmission {
    Review {
        decision: ReviewDecision,
        findings: Vec<ReviewFinding>,
    },
    Test {
        outcome: TestOutcome,
        verification_ids: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryEvidence {
    pub id: String,
    pub role: AgentRole,
    pub task_id: String,
    pub run_id: RunId,
    pub candidate_revision: CandidateRevision,
    pub submission: DeliveryEvidenceSubmission,
    pub recorded_sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum DeliveryState {
    Planning {
        plan: Option<ValidatedDeliveryPlan>,
    },
    AwaitingPlanApproval {
        plan: ValidatedDeliveryPlan,
    },
    Building {
        plan: ValidatedDeliveryPlan,
        prior_candidate: Option<CandidateRevision>,
        attempt: u8,
    },
    Integrating {
        plan: ValidatedDeliveryPlan,
        attempt: u8,
        builder_revisions: Vec<(String, CandidateRevision)>,
    },
    Reviewing {
        plan: ValidatedDeliveryPlan,
        candidate: CandidateRevision,
        attempt: u8,
    },
    AwaitingHumanAcceptance {
        plan: ValidatedDeliveryPlan,
        candidate: CandidateRevision,
        attempt: u8,
    },
    Accepted {
        plan: ValidatedDeliveryPlan,
        candidate: CandidateRevision,
    },
    Failed {
        reason: String,
    },
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HumanAcceptance {
    pub revision: CandidateRevision,
    pub accepted_sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryRecord {
    pub planner_task_id: String,
    pub project_path: String,
    pub base_revision: String,
    pub state: DeliveryState,
    pub approved_plan_hash: Option<String>,
    pub correction_limit: u8,
    pub evidence: Vec<DeliveryEvidence>,
    pub acceptance: Option<HumanAcceptance>,
    #[serde(default)]
    pub integration_worktree: Option<String>,
    pub created_sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryTaskLink {
    pub planner_task_id: String,
    pub assignment_id: Option<String>,
    pub attempt: u8,
    pub role: AgentRole,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum DeliveryConflict {
    StaleCandidate,
    EvidenceMissing { detail: String },
    StateChanged { detail: String },
    InvalidPlan { detail: String },
    CapacityUnavailable { detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinuationContext {
    pub conversation_id: String,
    pub current_request: String,
    pub selected_base: Option<String>,
    pub fresh_native_session: bool,
    pub messages: Vec<ThreadMessage>,
    pub truncated: bool,
    pub older_history: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinuationSummary {
    pub fresh_native_session: bool,
    pub included_messages: u32,
    pub included_bytes: u64,
    pub truncated: bool,
    pub older_history: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct RunId(String);

impl RunId {
    pub fn parse(value: String) -> Result<Self, String> {
        if value.is_empty()
            || value.len() > 160
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err("Invalid run ID".into());
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for RunId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeKind {
    Simulated,
    Codex,
    ClaudeCode,
    QwenCode,
    DirectApi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointProtocol {
    OpenaiResponses,
    OpenaiChat,
    AnthropicMessages,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEndpoint {
    pub id: String,
    pub name: String,
    pub protocol: EndpointProtocol,
    pub base_url: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelSource {
    Discovered,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEntry {
    pub endpoint_id: String,
    pub model_id: String,
    pub display_name: String,
    pub source: ModelSource,
    pub last_seen_unix_seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEndpointStatus {
    pub endpoint: ModelEndpoint,
    pub api_key: Option<SecretStatus>,
    pub models: Vec<ModelEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeStatus {
    pub kind: RuntimeKind,
    pub executable: Option<String>,
    pub version: Option<String>,
    pub protocols: Vec<EndpointProtocol>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingVerification {
    pub agent_id: String,
    pub runtime: RuntimeKind,
    pub runtime_version: String,
    pub endpoint_id: Option<String>,
    pub model: String,
    pub configuration_revision: String,
    pub verified_at_unix_seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentConfiguration {
    pub id: String,
    pub name: String,
    pub role: AgentRole,
    pub runtime: RuntimeKind,
    pub model: String,
    pub instructions: String,
    pub skills: Vec<String>,
    pub allow_edits: bool,
    pub allow_shell: bool,
    pub require_approval: bool,
    #[serde(default)]
    pub model_endpoint_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum TaskState {
    Queued,
    Running { desk: u8 },
    AwaitingApproval { desk: u8, approval_id: String },
    Cancelling { desk: u8 },
    Completed,
    Failed { reason: String },
    Cancelled,
    Interrupted,
}

impl TaskState {
    pub fn desk(&self) -> Option<u8> {
        match self {
            Self::Running { desk }
            | Self::AwaitingApproval { desk, .. }
            | Self::Cancelling { desk } => Some(*desk),
            _ => None,
        }
    }
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed { .. } | Self::Cancelled | Self::Interrupted
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSpec {
    #[serde(default)]
    pub base_revision: Option<String>,
    pub agent_id: String,
    pub title: String,
    pub project_path: String,
    pub parent_task_id: Option<String>,
    pub dependencies: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigurationSourceKind {
    Instruction,
    Skill,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigurationSourceScope {
    Global,
    Project,
    Directory,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigurationSource {
    pub path: String,
    pub hash: String,
    pub kind: ConfigurationSourceKind,
    pub scope: ConfigurationSourceScope,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigurationProvenance {
    pub adapter_version: String,
    pub configuration_revision: String,
    pub sources: Vec<ConfigurationSource>,
    pub limitations: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: String,
    pub run_id: RunId,
    pub configuration_revision: String,
    #[serde(default)]
    pub configuration_provenance: Option<ConfigurationProvenance>,
    pub thread_id: String,
    pub spec: TaskSpec,
    pub state: TaskState,
    pub configuration: AgentConfiguration,
    pub worktree_path: Option<String>,
    pub revision: Option<String>,
    #[serde(default)]
    pub base_revision: Option<String>,
    #[serde(default)]
    pub continuation: Option<ContinuationSummary>,
    #[serde(default)]
    pub delivery: Option<DeliveryTaskLink>,
    pub created_sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MessageKind {
    User,
    Assistant,
    System,
    Tool {
        call_id: String,
        operation: String,
        exit_code: Option<i32>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadMessage {
    pub id: String,
    pub run_id: RunId,
    pub thread_id: String,
    pub task_id: String,
    pub sequence: u64,
    pub kind: MessageKind,
    pub text: String,
    #[serde(default)]
    pub output: Option<MessageOutputReference>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageOutputReference {
    pub total_bytes: u64,
    pub next_offset: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub id: String,
    pub task_id: String,
    pub action: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub sequence: u64,
    pub agents: Vec<AgentConfiguration>,
    pub tasks: Vec<TaskRecord>,
    pub approvals: Vec<ApprovalRequest>,
    #[serde(default)]
    pub conversations: Vec<ConversationRecord>,
    #[serde(default)]
    pub deliveries: Vec<DeliveryRecord>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretValue(String);

impl SecretValue {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretValue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SecretValue(<redacted>)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretStatus {
    pub name: String,
    pub configured: bool,
    pub hint: Option<String>,
    pub updated_at_unix_seconds: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    SetSecret {
        name: String,
        value: SecretValue,
    },
    ClearSecret {
        name: String,
    },
    ListSecrets,
    RotateSecrets,
    SaveModelEndpoint {
        endpoint: ModelEndpoint,
    },
    RemoveModelEndpoint {
        endpoint_id: String,
    },
    ListModelEndpoints,
    DiscoverModels {
        endpoint_id: String,
    },
    AddModel {
        endpoint_id: String,
        model_id: String,
        display_name: String,
    },
    RemoveModel {
        endpoint_id: String,
        model_id: String,
    },
    ListRuntimes,
    TestConnection {
        agent_id: String,
    },
    RecordProviderUsage {
        task_id: String,
        usage: crate::workflow::ProviderUsage,
    },
    ReadProviderUsage {
        task_id: Option<String>,
    },
    ServiceInfo,
    ComposeEvidence {
        steps: Vec<crate::workflow::EvidenceReadStep>,
        return_step: usize,
        output_limit: usize,
    },
    ResumeChief {
        objective_id: String,
        event_sequence: u64,
    },
    PrepareUpdate,
    ReleaseUpdate,
    Settings {
        command: crate::settings::SettingsCommand,
    },
    Workflow {
        command: crate::workflow::WorkflowCommand,
    },
    SessionCredential {
        task_id: String,
    },
    Snapshot,
    ConfigureAgent {
        configuration: AgentConfiguration,
    },
    DelegateTask {
        spec: TaskSpec,
    },
    CancelTask {
        task_id: String,
        cascade: bool,
    },
    ReadThread {
        thread_id: String,
        before: Option<u64>,
        limit: usize,
        search: String,
    },
    ReadMessageOutput {
        message_id: String,
        offset: u64,
        limit: usize,
    },
    SendMessage {
        thread_id: String,
        text: String,
    },
    ReportMessage {
        task_id: String,
        message_id: String,
        kind: MessageKind,
        text: String,
        append: bool,
    },
    FinishTask {
        task_id: String,
        success: bool,
        summary: String,
        revision: Option<String>,
    },
    RequestApproval {
        task_id: String,
        action: String,
    },
    ResolveApproval {
        approval_id: String,
        allow: bool,
    },
    ReadDocument {
        project_path: String,
        relative_path: String,
    },
    WriteDocument {
        project_path: String,
        relative_path: String,
        expected_hash: String,
        text: String,
    },
    ListDocuments {
        project_path: String,
    },
    InspectCandidate {
        task_id: String,
        path_offset: usize,
        path_limit: usize,
    },
    ReadCandidateDiff {
        task_id: String,
        offset: u64,
        limit: usize,
    },
    ApplyCandidate {
        task_id: String,
        candidate_revision: CandidateRevision,
        expected_branch: String,
        expected_head: String,
    },
    ContinueConversation {
        thread_id: String,
        title: String,
        base_revision: Option<String>,
    },
    RunVerification {
        task_id: String,
        program: String,
        arguments: Vec<String>,
    },
    CancelVerification {
        verification_id: String,
    },
    ListVerifications {
        task_id: String,
    },
    ReadVerificationOutput {
        verification_id: String,
        offset: u64,
        limit: usize,
    },
    StartDelivery {
        spec: TaskSpec,
    },
    SubmitDeliveryPlan {
        planner_task_id: String,
        plan: DeliveryPlan,
    },
    ApprovePlan {
        planner_task_id: String,
        expected_plan_hash: String,
    },
    SubmitDeliveryEvidence {
        task_id: String,
        candidate_revision: CandidateRevision,
        submission: DeliveryEvidenceSubmission,
    },
    AcceptDelivery {
        planner_task_id: String,
        expected_revision: CandidateRevision,
    },
    CompleteDeliveryIntegration {
        planner_task_id: String,
        attempt: u8,
        candidate_revision: CandidateRevision,
        worktree: String,
    },
    ApplyDelivery {
        planner_task_id: String,
        candidate_revision: CandidateRevision,
        expected_branch: String,
        expected_head: String,
    },
    FailDelivery {
        planner_task_id: String,
        reason: String,
    },
    ProviderCapabilities,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub command_id: String,
    pub command: Command,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    pub relative_path: String,
    pub text: String,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Secret {
        secret: SecretStatus,
    },
    Secrets {
        secrets: Vec<SecretStatus>,
    },
    SecretsRotated {
        rewritten: u64,
    },
    ModelEndpoints {
        endpoints: Vec<ModelEndpointStatus>,
        verifications: Vec<PairingVerification>,
    },
    Runtimes {
        runtimes: Vec<RuntimeStatus>,
    },
    ConnectionTestStarted {
        task_id: String,
    },
    ProviderUsage {
        records: Vec<crate::workflow::ProviderUsage>,
    },
    ServiceInfo {
        version: String,
        protocol_version: u32,
        database_schema: u32,
    },
    EvidenceComposition {
        composition: crate::workflow::EvidenceComposition,
    },
    Settings {
        document: crate::settings::SettingsDocument,
    },
    Workflow {
        response: crate::workflow::WorkflowResponse,
    },
    Credential {
        token: String,
    },
    Snapshot {
        snapshot: Snapshot,
    },
    Accepted,
    TaskCreated {
        task: Box<TaskRecord>,
        token: String,
    },
    Messages {
        messages: Vec<ThreadMessage>,
        has_more: bool,
    },
    MessageOutput {
        request_id: String,
        message_id: String,
        run_id: RunId,
        offset: u64,
        next_offset: Option<u64>,
        total_bytes: u64,
        text: String,
    },
    ApprovalCreated {
        approval: ApprovalRequest,
    },
    Document {
        document: Document,
    },
    Documents {
        paths: Vec<String>,
    },
    Capabilities {
        description: String,
    },
    CandidateChanges {
        changes: Box<CandidateChanges>,
    },
    CandidateDiff {
        diff: Box<CandidateDiff>,
    },
    CandidateApplication {
        application: Box<CandidateApplication>,
    },
    Verification {
        verification: Box<VerificationRun>,
    },
    Verifications {
        verifications: Vec<VerificationRun>,
    },
    VerificationOutput {
        request_id: String,
        verification_id: String,
        offset: u64,
        next_offset: Option<u64>,
        total_bytes: u64,
        text: String,
    },
    DeliveryStarted {
        delivery: Box<DeliveryRecord>,
        task: Box<TaskRecord>,
        token: String,
    },
    Delivery {
        delivery: Box<DeliveryRecord>,
    },
    DeliveryConflict {
        conflict: DeliveryConflict,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reply {
    pub command_id: String,
    pub result: Result<Response, RpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerFrame {
    Reply { reply: Box<Reply> },
    Changed { sequence: u64 },
}

#[cfg(test)]
mod tests {
    use super::{
        ActiveWork, ActiveWorkClose, CandidateApplication, CandidateRevision, ChangedPath,
        ChangedPathStatus, Command, ContinuationContext, ContinuationSummary, RunId,
        ServiceInstance, ServiceLifecycle, ServiceOwnership,
    };

    #[test]
    fn external_run_ids_reject_empty_or_invalid_values() {
        for text in ["", "contains space", "run/escape", "世界"] {
            assert!(serde_json::from_str::<RunId>(&format!("\"{text}\"")).is_err());
        }
        assert!(RunId::parse("a".repeat(161)).is_err());
        assert!(RunId::parse("run-123_4".into()).is_ok());
    }

    #[test]
    fn candidate_revisions_require_a_full_commit_sha() {
        assert!(CandidateRevision::parse("a".repeat(39)).is_err());
        assert!(CandidateRevision::parse("g".repeat(40)).is_err());
        assert!(CandidateRevision::parse("A".repeat(64)).is_ok());
        assert!(serde_json::from_str::<CandidateRevision>("\"short\"").is_err());
    }

    #[test]
    fn lifecycle_distinguishes_owned_and_attached_readiness() {
        for ownership in [ServiceOwnership::Owned, ServiceOwnership::Attached] {
            let lifecycle = ServiceLifecycle::Ready {
                instance: ServiceInstance {
                    instance_id: "instance-1".into(),
                    endpoint: "http://127.0.0.1:4379".into(),
                    ownership,
                },
            };
            let encoded = match serde_json::to_string(&lifecycle) {
                Ok(encoded) => encoded,
                Err(error) => panic!("lifecycle serialization failed: {error}"),
            };
            assert!(encoded.contains("instance-1"));
            let decoded = match serde_json::from_str::<ServiceLifecycle>(&encoded) {
                Ok(decoded) => decoded,
                Err(error) => panic!("lifecycle deserialization failed: {error}"),
            };
            assert_eq!(decoded, lifecycle);
        }
        assert_eq!(
            serde_json::to_string(&ActiveWorkClose::CancelAndQuit).unwrap_or_default(),
            "\"cancel_and_quit\""
        );
        assert!(!ActiveWork::default().is_active());
        assert!(
            ActiveWork {
                queued: 0,
                running: 1,
                cancelling: 0
            }
            .is_active()
        );
    }

    #[test]
    fn application_outcomes_stay_distinguishable_and_typed() {
        let candidate = match CandidateRevision::parse("c".repeat(40)) {
            Ok(candidate) => candidate,
            Err(error) => panic!("fixture revision invalid: {error}"),
        };
        let outcomes = [
            CandidateApplication::Applied {
                revision: candidate.clone(),
                branch: "main".into(),
            },
            CandidateApplication::DirtyTarget {
                paths: vec!["src/main.rs".into()],
            },
            CandidateApplication::StaleTarget {
                expected_head: "a".repeat(40),
                actual_head: "b".repeat(40),
            },
            CandidateApplication::Conflict {
                reason: "overlapping edits".into(),
            },
        ];
        let mut tags = Vec::new();
        for outcome in outcomes {
            let encoded = match serde_json::to_string(&outcome) {
                Ok(encoded) => encoded,
                Err(error) => panic!("application outcome serialization failed: {error}"),
            };
            let decoded = match serde_json::from_str::<CandidateApplication>(&encoded) {
                Ok(decoded) => decoded,
                Err(error) => panic!("application outcome deserialization failed: {error}"),
            };
            assert_eq!(decoded, outcome);
            tags.push(encoded);
        }
        assert_ne!(tags[0], tags[1]);
        assert_ne!(tags[1], tags[2]);
    }

    #[test]
    fn changed_paths_carry_rename_and_binary_notices() {
        let path = ChangedPath {
            path: "new name.rs".into(),
            status: ChangedPathStatus::Renamed {
                from: "old name.rs".into(),
            },
            binary: true,
        };
        let encoded = match serde_json::to_string(&path) {
            Ok(encoded) => encoded,
            Err(error) => panic!("changed path serialization failed: {error}"),
        };
        assert!(encoded.contains("old name.rs"));
        assert!(encoded.contains("\"binary\":true"));
        let decoded = match serde_json::from_str::<ChangedPath>(&encoded) {
            Ok(decoded) => decoded,
            Err(error) => panic!("changed path deserialization failed: {error}"),
        };
        assert_eq!(decoded, path);
    }

    #[test]
    fn continuation_context_exposes_truncation_and_fresh_session() {
        let summary = ContinuationSummary {
            fresh_native_session: true,
            included_messages: 80,
            included_bytes: 64 * 1024,
            truncated: true,
            older_history: true,
        };
        let encoded = match serde_json::to_string(&summary) {
            Ok(encoded) => encoded,
            Err(error) => panic!("continuation summary serialization failed: {error}"),
        };
        assert!(encoded.contains("\"fresh_native_session\":true"));
        let context = ContinuationContext {
            conversation_id: "thread-1".into(),
            current_request: "Continue the repair".into(),
            selected_base: Some("d".repeat(40)),
            fresh_native_session: true,
            messages: Vec::new(),
            truncated: true,
            older_history: true,
        };
        let encoded = match serde_json::to_string(&context) {
            Ok(encoded) => encoded,
            Err(error) => panic!("continuation context serialization failed: {error}"),
        };
        let decoded = match serde_json::from_str::<ContinuationContext>(&encoded) {
            Ok(decoded) => decoded,
            Err(error) => panic!("continuation context deserialization failed: {error}"),
        };
        assert_eq!(decoded, context);
    }

    #[test]
    fn human_commands_round_trip_with_typed_candidate_binding() {
        let candidate = match CandidateRevision::parse("e".repeat(40)) {
            Ok(candidate) => candidate,
            Err(error) => panic!("fixture revision invalid: {error}"),
        };
        let command = Command::ApplyCandidate {
            task_id: "task-1".into(),
            candidate_revision: candidate.clone(),
            expected_branch: "main".into(),
            expected_head: "f".repeat(40),
        };
        let encoded = match serde_json::to_string(&command) {
            Ok(encoded) => encoded,
            Err(error) => panic!("apply command serialization failed: {error}"),
        };
        assert!(encoded.contains("\"apply_candidate\""));
        let decoded = match serde_json::from_str::<Command>(&encoded) {
            Ok(Command::ApplyCandidate {
                candidate_revision, ..
            }) => candidate_revision,
            _ => panic!("apply command did not round trip"),
        };
        assert_eq!(decoded, candidate);
    }

    #[test]
    fn delivery_states_plans_and_evidence_round_trip() {
        use super::{
            DeliveryBuildAssignment, DeliveryEvidenceSubmission, DeliveryPlan, DeliveryRoleBinding,
            DeliveryState, ReviewDecision, TestOutcome, ValidatedDeliveryPlan,
            ValidatedDeliveryRoleBinding,
        };
        let candidate = match CandidateRevision::parse("a".repeat(40)) {
            Ok(candidate) => candidate,
            Err(error) => panic!("fixture revision invalid: {error}"),
        };
        let plan = DeliveryPlan {
            role_bindings: vec![
                DeliveryRoleBinding {
                    role: crate::AgentRole::Builder,
                    agent_id: "builder".into(),
                },
                DeliveryRoleBinding {
                    role: crate::AgentRole::Reviewer,
                    agent_id: "reviewer".into(),
                },
                DeliveryRoleBinding {
                    role: crate::AgentRole::Tester,
                    agent_id: "tester".into(),
                },
            ],
            builders: vec![DeliveryBuildAssignment {
                id: "build-1".into(),
                title: "Build".into(),
                instructions: "Implement it".into(),
                dependencies: Vec::new(),
            }],
        };
        let validated = ValidatedDeliveryPlan {
            plan,
            bindings: vec![ValidatedDeliveryRoleBinding {
                role: crate::AgentRole::Builder,
                agent_id: "builder".into(),
                configuration_revision: "b".repeat(64),
            }],
            integration_order: vec!["build-1".into()],
            hash: "c".repeat(64),
        };
        for state in [
            DeliveryState::AwaitingPlanApproval {
                plan: validated.clone(),
            },
            DeliveryState::Reviewing {
                plan: validated.clone(),
                candidate: candidate.clone(),
                attempt: 0,
            },
            DeliveryState::Accepted {
                plan: validated.clone(),
                candidate: candidate.clone(),
            },
        ] {
            let encoded = match serde_json::to_string(&state) {
                Ok(encoded) => encoded,
                Err(error) => panic!("delivery state serialization failed: {error}"),
            };
            let decoded = match serde_json::from_str::<DeliveryState>(&encoded) {
                Ok(decoded) => decoded,
                Err(error) => panic!("delivery state deserialization failed: {error}"),
            };
            assert_eq!(decoded, state);
        }
        let submission = DeliveryEvidenceSubmission::Test {
            outcome: TestOutcome::Failed,
            verification_ids: vec!["verification-1".into()],
        };
        let encoded = match serde_json::to_string(&submission) {
            Ok(encoded) => encoded,
            Err(error) => panic!("delivery evidence serialization failed: {error}"),
        };
        assert!(encoded.contains("\"kind\":\"test\""));
        let review = DeliveryEvidenceSubmission::Review {
            decision: ReviewDecision::RequestCorrection,
            findings: Vec::new(),
        };
        assert_ne!(serde_json::to_string(&review).unwrap_or_default(), encoded);
    }

    #[test]
    fn verification_runs_carry_command_exit_and_output_bounds() {
        use super::{VerificationRun, VerificationState};
        let candidate = match CandidateRevision::parse("a".repeat(40)) {
            Ok(candidate) => candidate,
            Err(error) => panic!("fixture revision invalid: {error}"),
        };
        let run = VerificationRun {
            id: "verification-1".into(),
            task_id: "task-1".into(),
            run_id: match RunId::parse("run-1".into()) {
                Ok(run_id) => run_id,
                Err(error) => panic!("fixture run invalid: {error}"),
            },
            candidate_revision: candidate,
            program: "cargo".into(),
            arguments: vec!["test".into(), "-p".into(), "fixture".into()],
            working_directory: "/tmp/worktree".into(),
            state: VerificationState::Completed { exit_code: 0 },
            total_bytes: 128,
            started_sequence: 9,
        };
        let encoded = match serde_json::to_string(&run) {
            Ok(encoded) => encoded,
            Err(error) => panic!("verification serialization failed: {error}"),
        };
        assert!(encoded.contains("\"exit_code\":0"));
        assert!(encoded.contains("\"cargo\""));
        let decoded = match serde_json::from_str::<VerificationRun>(&encoded) {
            Ok(decoded) => decoded,
            Err(error) => panic!("verification deserialization failed: {error}"),
        };
        assert_eq!(decoded, run);
        let cancelled = serde_json::to_string(&VerificationState::Cancelled).unwrap_or_default();
        assert_eq!(cancelled, "{\"state\":\"cancelled\"}");
    }
}
