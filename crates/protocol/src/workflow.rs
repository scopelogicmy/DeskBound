use serde::{Deserialize, Serialize};

pub const HANDOFF_SCHEMA_VERSION: u32 = 1;
pub const MAXIMUM_EVIDENCE_PAGE_BYTES: usize = 32 * 1024;
pub const MAXIMUM_ARTIFACT_BYTES: usize = 4 * 1024 * 1024;
pub const MAXIMUM_HANDOFF_BYTES: usize = 32 * 1024;
pub const MAXIMUM_BOARD_PAGE_SIZE: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowRole {
    Chief,
    Gatekeeper,
    Scout,
    Spec,
    Builder,
    Breaker,
    Operator,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkBoundary {
    pub budget_units: u64,
    pub deadline: Option<String>,
    pub approval_rules: Vec<String>,
    pub correction_limit: u8,
}

impl Default for WorkBoundary {
    fn default() -> Self {
        Self {
            budget_units: 100,
            deadline: None,
            approval_rules: vec![
                "Ask before publishing, sending, purchasing, or changing production".into(),
            ],
            correction_limit: 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectiveRequest {
    pub goal: String,
    pub project_path: String,
    pub boundary: WorkBoundary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectiveRecord {
    pub id: String,
    pub request: ObjectiveRequest,
    pub chief_task_id: Option<String>,
    pub clarification: Option<String>,
    pub created_sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptanceCriterion {
    pub id: String,
    pub requirement: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecRevision {
    pub id: String,
    pub objective_id: String,
    pub criteria: Vec<AcceptanceCriterion>,
    pub out_of_scope: Vec<String>,
    pub supersedes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobDraft {
    pub objective_id: String,
    pub title: String,
    pub role: WorkflowRole,
    pub dependencies: Vec<String>,
    pub spec_revision: Option<String>,
    pub instructions: String,
    #[serde(default)]
    pub review_of: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum JobState {
    Backlog,
    Ready,
    Running,
    Blocked { reason: String },
    Review,
    Done { evidence_handoff_id: String },
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRecord {
    pub id: String,
    pub draft: JobDraft,
    pub state: JobState,
    pub owner_task_id: Option<String>,
    pub attempt: u8,
    pub handoff_id: Option<String>,
    #[serde(default)]
    pub review_handoff_id: Option<String>,
    pub created_sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Participant {
    pub role: WorkflowRole,
    pub task_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum GoverningSpec {
    Defined { revision: String },
    NotYetDefined { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceSource {
    pub location: String,
    pub checked_at: String,
    pub revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactReference {
    pub id: String,
    pub sha256: String,
    pub revision: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupportedDecision {
    pub claim: String,
    pub evidence: Vec<ArtifactReference>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CriterionProof {
    Verified {
        criterion_id: String,
        artifact: ArtifactReference,
        locator: String,
    },
    Unknown {
        criterion_id: String,
        reason: String,
    },
    NotApplicable {
        criterion_id: String,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationEvidence {
    pub verification_id: String,
    pub program: String,
    pub arguments: Vec<String>,
    pub environment: String,
    pub input_revision: String,
    pub exit_code: Option<i32>,
    pub output: ArtifactReference,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenQuestion {
    pub question: String,
    pub owner: String,
    pub required_input: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffOutcome {
    Submitted,
    Blocked,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffPackage {
    pub schema_version: u32,
    pub handoff_id: String,
    pub objective_id: String,
    pub job_id: String,
    pub attempt: u8,
    pub run_id: String,
    pub producer: Participant,
    pub recipient: Participant,
    pub created_at: String,
    pub spec: GoverningSpec,
    pub goal_scope: String,
    pub boundary: WorkBoundary,
    pub sources: Vec<EvidenceSource>,
    pub decisions: Vec<SupportedDecision>,
    pub artifacts: Vec<ArtifactReference>,
    pub criterion_proof: Vec<CriterionProof>,
    pub verification: Vec<VerificationEvidence>,
    pub open_questions: Vec<OpenQuestion>,
    pub blockers: Vec<OpenQuestion>,
    pub next_action: String,
    pub stop_conditions: Vec<String>,
    pub outcome: HandoffOutcome,
    pub supersedes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactUpload {
    pub objective_id: String,
    pub job_id: String,
    pub title: String,
    pub revision: String,
    pub source: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceHit {
    pub artifact: ArtifactReference,
    pub job_id: String,
    pub title: String,
    pub source: String,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactPage {
    pub artifact: ArtifactReference,
    pub offset: u64,
    pub next_offset: Option<u64>,
    pub total_bytes: u64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkflowCommand {
    CreateObjective {
        request: ObjectiveRequest,
    },
    ClarifyObjective {
        objective_id: String,
        request: ObjectiveRequest,
    },
    ReadBoard {
        objective_id: Option<String>,
        offset: usize,
        limit: usize,
    },
    GetJob {
        job_id: String,
    },
    RecordSpec {
        spec: SpecRevision,
    },
    CreateJob {
        draft: JobDraft,
    },
    ReadyJob {
        job_id: String,
    },
    StartJob {
        job_id: String,
        agent_id: String,
    },
    SubmitHandoff {
        package: Box<HandoffPackage>,
    },
    ReadHandoff {
        handoff_id: String,
    },
    AcceptHandoff {
        handoff_id: String,
    },
    AcceptJob {
        job_id: String,
        handoff_id: String,
    },
    ReworkJob {
        job_id: String,
        reason: String,
    },
    CancelJob {
        job_id: String,
    },
    StoreArtifact {
        upload: ArtifactUpload,
    },
    SearchEvidence {
        objective_id: String,
        query: String,
        offset: usize,
        limit: usize,
    },
    ReadArtifact {
        artifact: ArtifactReference,
        offset: u64,
        limit: usize,
    },
}

impl WorkflowCommand {
    pub fn is_read(&self) -> bool {
        matches!(
            self,
            Self::ReadBoard { .. }
                | Self::GetJob { .. }
                | Self::ReadHandoff { .. }
                | Self::SearchEvidence { .. }
                | Self::ReadArtifact { .. }
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkflowResponse {
    Objective {
        objective: ObjectiveRecord,
    },
    Board {
        objectives: Vec<ObjectiveRecord>,
        jobs: Vec<JobRecord>,
        next_offset: Option<usize>,
    },
    Job {
        job: JobRecord,
    },
    Spec {
        spec: SpecRevision,
    },
    Handoff {
        package: Box<HandoffPackage>,
    },
    Artifact {
        artifact: ArtifactReference,
    },
    Evidence {
        hits: Vec<EvidenceHit>,
        next_offset: Option<usize>,
    },
    ArtifactPage {
        page: ArtifactPage,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EvidenceReadStep {
    Query {
        command: WorkflowCommand,
    },
    ReadSearchHit {
        search_step: usize,
        hit: usize,
        offset: u64,
        limit: usize,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum EvidenceComposition {
    Completed {
        steps_completed: usize,
        result: Box<WorkflowResponse>,
    },
    Failed {
        steps_completed: usize,
        failed_step: usize,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderUsage {
    pub task_id: String,
    pub run_id: String,
    pub input_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_output_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub compactions: u64,
    pub model_calls: Option<u64>,
    pub provider_turns: u64,
}
