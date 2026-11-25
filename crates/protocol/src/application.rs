use crate::AgentRole;
use serde::{Deserialize, Serialize};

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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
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
    ProviderCapabilities,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub command_id: String,
    pub command: Command,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    pub relative_path: String,
    pub text: String,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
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
    Reply { reply: Reply },
    Changed { sequence: u64 },
}

#[cfg(test)]
mod tests {
    use super::RunId;

    #[test]
    fn external_run_ids_reject_empty_or_invalid_values() {
        for text in ["", "contains space", "run/escape", "世界"] {
            assert!(serde_json::from_str::<RunId>(&format!("\"{text}\"")).is_err());
        }
        assert!(RunId::parse("a".repeat(161)).is_err());
        assert!(RunId::parse("run-123_4".into()).is_ok());
    }
}
