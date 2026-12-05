mod claude_code;
mod codex;
mod connection_test;
mod detection;
mod direct_api;
mod process;
mod qwen_code;
mod runtime_home;
mod stream_json;

use crate::{Service, endpoints::ResolvedEndpoint, new_id};
use deskbound_protocol::AgentRole;
use deskbound_protocol::application::*;
use runtime_home::RuntimeHome;
use std::{sync::Arc, time::Duration};

pub(crate) use connection_test::start as start_connection_test;
pub(crate) use detection::detect_runtimes;

const MAXIMUM_TOOL_REPORT_CHARACTERS: usize = 32_000;

pub(crate) async fn launch(
    task: TaskRecord,
    service: Arc<Service>,
    admin: String,
) -> Result<(), String> {
    let directory = task
        .worktree_path
        .as_deref()
        .ok_or("Workspace not prepared")?;
    let runtime = task.configuration.runtime;
    if task.configuration.require_approval {
        let reply = service
            .dispatch_async(
                &admin,
                Request {
                    command_id: new_id(),
                    command: Command::RequestApproval {
                        task_id: task.id.clone(),
                        action: format!(
                            "Start {} in {directory} with the configured role permissions",
                            runtime_name(runtime)
                        ),
                    },
                },
            )
            .await;
        reply.result.map_err(|error| error.message)?;
        loop {
            let current = service
                .snapshot_async()
                .await?
                .tasks
                .into_iter()
                .find(|current| current.id == task.id)
                .ok_or("Task disappeared")?;
            match current.state {
                TaskState::Running { .. } => break,
                TaskState::AwaitingApproval { .. } => {
                    tokio::time::sleep(Duration::from_millis(100)).await
                }
                _ => return Err("Provider launch cancelled or denied".into()),
            }
        }
    }
    if runtime == RuntimeKind::Codex && !task.configuration.allow_shell {
        return Err("Codex cannot disable its native shell tools; choose a profile with shell access or another runtime".into());
    }
    let metadata_task = task.clone();
    let metadata_service = service.clone();
    let (configuration, endpoint) = tokio::task::spawn_blocking(move || {
        let endpoint = metadata_service.launch_endpoint(&metadata_task.configuration)?;
        session_configuration(&metadata_service, &metadata_task)
            .map(|configuration| (configuration, endpoint))
    })
    .await
    .map_err(|error| error.to_string())??;
    let SessionConfiguration {
        credential,
        endpoint: mcp_endpoint,
        instructions,
        provenance,
    } = configuration;
    service
        .record_configuration_provenance(
            task.run_id.clone(),
            task.configuration_revision.clone(),
            provenance,
        )
        .await?;
    let current = service
        .snapshot_async()
        .await?
        .tasks
        .into_iter()
        .find(|current| current.run_id == task.run_id)
        .ok_or("Provider run disappeared before launch")?;
    if !matches!(current.state, TaskState::Running { .. }) {
        return Err("Provider run is no longer eligible to launch".into());
    }
    let context = LaunchContext {
        task: &task,
        directory,
        credential,
        mcp_endpoint,
        instructions,
        endpoint,
        home: RuntimeHome::create(&service.data_dir, &task.id)?,
    };
    let reporter = Reporter {
        service: &service,
        admin: &admin,
        task_id: &task.id,
    };
    let outcome = match runtime {
        RuntimeKind::Codex => codex::run(&context, &reporter).await,
        RuntimeKind::ClaudeCode => claude_code::run(&context, &reporter).await,
        RuntimeKind::QwenCode => qwen_code::run(&context, &reporter).await,
        RuntimeKind::DirectApi => direct_api::run(&context, &reporter).await,
        RuntimeKind::Simulated => Err("A simulated profile does not launch a runtime".into()),
    };
    drop(context);
    let (success, summary) = match outcome? {
        SessionOutcome::Cancelled => (false, "Provider cancelled".to_owned()),
        SessionOutcome::Completed {
            success,
            native_thread,
        } => (
            success,
            format!(
                "Provider turn finished. Session {}",
                native_thread.as_deref().unwrap_or("unknown")
            ),
        ),
    };
    let checkpoint_task = task.clone();
    let checkpoint_service = service.clone();
    let revision = if success {
        Some(
            tokio::task::spawn_blocking(move || {
                connection_test::record_if_passed(&checkpoint_service, &checkpoint_task)?;
                crate::workspaces::checkpoint(&checkpoint_task)
            })
            .await
            .map_err(|error| error.to_string())??,
        )
    } else {
        None
    };
    service
        .dispatch_async(
            &admin,
            Request {
                command_id: new_id(),
                command: Command::FinishTask {
                    task_id: task.id,
                    success,
                    summary,
                    revision,
                },
            },
        )
        .await
        .result
        .map_err(|error| error.message)?;
    Ok(())
}

pub(crate) fn runtime_name(runtime: RuntimeKind) -> &'static str {
    match runtime {
        RuntimeKind::Simulated => "Simulation",
        RuntimeKind::Codex => "Codex",
        RuntimeKind::ClaudeCode => "Claude Code",
        RuntimeKind::QwenCode => "Qwen Code",
        RuntimeKind::DirectApi => "Direct API",
    }
}

pub(super) struct LaunchContext<'a> {
    task: &'a TaskRecord,
    directory: &'a str,
    credential: String,
    mcp_endpoint: String,
    instructions: String,
    endpoint: Option<ResolvedEndpoint>,
    home: RuntimeHome,
}

pub(super) enum SessionOutcome {
    Cancelled,
    Completed {
        success: bool,
        native_thread: Option<String>,
    },
}

pub(super) struct Reporter<'a> {
    service: &'a Arc<Service>,
    admin: &'a str,
    task_id: &'a str,
}

impl Reporter<'_> {
    async fn assistant(&self, item_id: &str, text: &str, append: bool) -> Result<(), String> {
        self.report(ReportedMessage {
            message_id: format!("{}-{item_id}", self.task_id),
            kind: MessageKind::Assistant,
            text: text.to_owned(),
            append,
        })
        .await
    }

    async fn tool(
        &self,
        call_id: &str,
        operation: &str,
        exit_code: Option<i32>,
        text: &str,
    ) -> Result<(), String> {
        self.report(ReportedMessage {
            message_id: format!("{}-{call_id}", self.task_id),
            kind: MessageKind::Tool {
                call_id: call_id.into(),
                operation: operation.into(),
                exit_code,
            },
            text: text.chars().take(MAXIMUM_TOOL_REPORT_CHARACTERS).collect(),
            append: false,
        })
        .await
    }

    async fn usage(
        &self,
        usage: &deskbound_protocol::workflow::ProviderUsage,
    ) -> Result<(), String> {
        self.service
            .dispatch_async(
                self.admin,
                Request {
                    command_id: new_id(),
                    command: Command::RecordProviderUsage {
                        task_id: self.task_id.to_owned(),
                        usage: usage.clone(),
                    },
                },
            )
            .await
            .result
            .map(|_| ())
            .map_err(|error| error.message)
    }

    async fn report(&self, message: ReportedMessage) -> Result<(), String> {
        self.service
            .dispatch_async(
                self.admin,
                Request {
                    command_id: new_id(),
                    command: Command::ReportMessage {
                        task_id: self.task_id.to_owned(),
                        message_id: message.message_id,
                        kind: message.kind,
                        text: message.text,
                        append: message.append,
                    },
                },
            )
            .await
            .result
            .map(|_| ())
            .map_err(|error| error.message)
    }

    async fn should_stop(&self) -> Result<bool, String> {
        let current = self
            .service
            .snapshot_async()
            .await?
            .tasks
            .into_iter()
            .find(|current| current.id == self.task_id)
            .ok_or("Task disappeared")?;
        Ok(self
            .service
            .shutting_down
            .load(std::sync::atomic::Ordering::Relaxed)
            || matches!(current.state, TaskState::Cancelling { .. })
            || current.state.is_terminal())
    }
}

struct ReportedMessage {
    message_id: String,
    kind: MessageKind,
    text: String,
    append: bool,
}

struct SessionConfiguration {
    credential: String,
    endpoint: String,
    instructions: String,
    provenance: ConfigurationProvenance,
}

fn session_configuration(
    service: &Service,
    task: &TaskRecord,
) -> Result<SessionConfiguration, String> {
    let credential = service.task_credential(&task.id)?;
    let endpoint = service.mcp_url()?;
    let resolved = crate::configuration::resolve(task)?;
    let mut instructions = task.configuration.instructions.clone();
    let mut database = service.open_database()?;
    if let Some(context) = crate::chief::context(&mut database, &service.snapshot()?, &task.id)? {
        instructions.push_str(&context);
    }
    instructions.push_str(&format!("\nDeskBound task ID: {}. Original project: {}. Use DeskBound MCP tools for delegation; native subagents are disabled. Child TaskSpec parent_task_id must be this task ID and project_path must be the original project. Do not call finish_task before your actual work is complete.",task.id,task.spec.project_path));
    match (&task.delivery, task.configuration.role) {
        (Some(_), AgentRole::Builder) => instructions.push_str(
            "\nThis is a delivery builder assignment. Implement the assigned change in your worktree, commit it, and finish only when the work is complete.",
        ),
        (Some(_), AgentRole::Reviewer) => instructions.push_str(
            "\nThis is a delivery review. Inspect the candidate read-only and submit exactly one review with the deskbound submit_delivery_evidence tool: decision approve or request_correction, with concise findings.",
        ),
        (Some(_), AgentRole::Tester) => instructions.push_str(
            "\nThis is a delivery test. Run the required commands with the deskbound run_verification tool, poll list_verifications until terminal, then submit test evidence with submit_delivery_evidence citing those verification IDs. Exit zero is a pass; any nonzero is a failure.",
        ),
        (None, AgentRole::Planner) => instructions.push_str(
            "\nIf this task is a DeskBound delivery, submit your plan with the deskbound submit_delivery_plan tool. Name exactly one existing builder, reviewer, and tester profile; give each builder assignment a stable unique id, instructions, and dependencies.",
        ),
        _ => {}
    }
    if task.continuation.is_some() {
        let mut context = service.continuation_context(
            &task.thread_id,
            &task.spec.title,
            task.base_revision.clone(),
        )?;
        if task.configuration.role == AgentRole::Chief {
            context.messages.retain(|message| {
                matches!(message.kind, MessageKind::User | MessageKind::Assistant)
            });
            let retained_from = context.messages.len().saturating_sub(8);
            context.messages.drain(..retained_from);
            for message in &mut context.messages {
                if message.text.len() > 1024 {
                    let mut end = 1024;
                    while !message.text.is_char_boundary(end) {
                        end -= 1;
                    }
                    message.text.truncate(end);
                    context.truncated = true;
                }
            }
            context.older_history = true;
        }
        instructions.push_str(&continuation_instructions(task, &context));
    }
    for (path, text) in resolved.selected_skills {
        instructions.push_str(&format!("\nSelected skill {}:\n{}", path, text));
    }
    Ok(SessionConfiguration {
        credential,
        endpoint,
        instructions,
        provenance: resolved.provenance,
    })
}

fn continuation_instructions(task: &TaskRecord, context: &ContinuationContext) -> String {
    let mut instructions = format!(
        "\nDeskBound continuation context. This is a fresh native session; prior messages are recorded below. truncated: {}; older history exists: {}.",
        context.truncated, context.older_history
    );
    for message in context
        .messages
        .iter()
        .filter(|message| message.run_id != task.run_id)
    {
        instructions.push_str(&format!(
            "\n[{}:{}] {}",
            message.run_id.as_str(),
            match &message.kind {
                MessageKind::User => "user",
                MessageKind::Assistant => "assistant",
                MessageKind::System => "system",
                MessageKind::Tool { operation, .. } => operation.as_str(),
            },
            message.text
        ));
    }
    instructions
}

#[cfg(test)]
mod tests {
    use super::continuation_instructions;
    use deskbound_protocol::application::{
        AgentConfiguration, ContinuationContext, MessageKind, RunId, TaskRecord, TaskSpec,
        TaskState,
    };
    use deskbound_protocol::{AgentRole, application::RuntimeKind};

    fn task(run: &str) -> TaskRecord {
        TaskRecord {
            id: "task-current".into(),
            run_id: match RunId::parse(run.into()) {
                Ok(run_id) => run_id,
                Err(error) => panic!("{error}"),
            },
            configuration_revision: "0".repeat(64),
            configuration_provenance: None,
            thread_id: "thread-1".into(),
            spec: TaskSpec {
                base_revision: Some("a".repeat(40)),
                agent_id: "builder".into(),
                title: "Continue".into(),
                project_path: "/tmp".into(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
            state: TaskState::Queued,
            configuration: AgentConfiguration {
                id: "builder".into(),
                name: "builder".into(),
                role: AgentRole::Builder,
                runtime: RuntimeKind::Simulated,
                model: String::new(),
                instructions: String::new(),
                skills: Vec::new(),
                allow_edits: true,
                allow_shell: true,
                require_approval: false,
                model_endpoint_id: None,
            },
            worktree_path: None,
            revision: None,
            base_revision: Some("a".repeat(40)),
            continuation: None,
            delivery: None,
            created_sequence: 1,
        }
    }

    #[test]
    fn continuation_instructions_include_prior_runs_but_not_the_current_duplicate() {
        let record = task("run-current");
        let prior = match RunId::parse("run-prior".into()) {
            Ok(run_id) => run_id,
            Err(error) => panic!("{error}"),
        };
        let context = ContinuationContext {
            conversation_id: "thread-1".into(),
            current_request: "Continue".into(),
            selected_base: Some("a".repeat(40)),
            fresh_native_session: true,
            messages: vec![
                deskbound_protocol::application::ThreadMessage {
                    id: "prior".into(),
                    run_id: prior,
                    thread_id: "thread-1".into(),
                    task_id: "task-prior".into(),
                    sequence: 1,
                    kind: MessageKind::User,
                    text: "Repair the parser".into(),
                    output: None,
                },
                deskbound_protocol::application::ThreadMessage {
                    id: "current".into(),
                    run_id: record.run_id.clone(),
                    thread_id: "thread-1".into(),
                    task_id: record.id.clone(),
                    sequence: 2,
                    kind: MessageKind::User,
                    text: "Continue".into(),
                    output: None,
                },
            ],
            truncated: true,
            older_history: true,
        };
        let instructions = continuation_instructions(&record, &context);
        assert!(instructions.contains("fresh native session"));
        assert!(instructions.contains("[run-prior:user] Repair the parser"));
        assert!(!instructions.contains("[run-current:user] Continue"));
        assert!(instructions.contains("truncated: true; older history exists: true"));
    }
}
