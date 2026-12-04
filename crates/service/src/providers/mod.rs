mod process;

use crate::{Service, new_id};
use deskbound_protocol::AgentRole;
use deskbound_protocol::application::*;
use serde_json::{Value, json};
use std::{process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command as ProcessCommand},
};

pub(crate) async fn launch(
    task: TaskRecord,
    service: Arc<Service>,
    admin: String,
) -> Result<(), String> {
    let directory = task
        .worktree_path
        .as_deref()
        .ok_or("Workspace not prepared")?;
    if task.configuration.require_approval {
        let reply = service
            .dispatch_async(
                &admin,
                Request {
                    command_id: new_id(),
                    command: Command::RequestApproval {
                        task_id: task.id.clone(),
                        action: format!(
                            "Start Codex in {directory} with the configured role permissions"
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
    if !task.configuration.allow_shell {
        return Err("Disabling native shell tools is not verified for this provider; choose a supported profile".into());
    }
    let metadata_task = task.clone();
    let metadata_service = service.clone();
    let SessionConfiguration {
        credential,
        endpoint,
        instructions,
        provenance,
    } = tokio::task::spawn_blocking(move || {
        session_configuration(&metadata_service, &metadata_task)
    })
    .await
    .map_err(|error| error.to_string())??;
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
    let sandbox = if task.configuration.allow_edits {
        "workspace-write"
    } else {
        "read-only"
    };
    let mut command = ProcessCommand::new("codex");
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command
        .arg("app-server")
        .arg("--disable")
        .arg("multi_agent")
        .arg("--disable")
        .arg("multi_agent_v2")
        .arg("-c")
        .arg(format!("sandbox_mode=\"{sandbox}\""))
        .arg("-c")
        .arg(format!(
            "mcp_servers.deskbound.url={}",
            serde_json::to_string(&endpoint).map_err(|error| error.to_string())?
        ))
        .arg("-c")
        .arg("mcp_servers.deskbound.bearer_token_env_var=\"DESKBOUND_TASK_TOKEN\"")
        .arg("-c")
        .arg("mcp_servers.deskbound.default_tools_approval_mode=\"approve\"")
        .env("DESKBOUND_TASK_TOKEN", credential)
        .current_dir(directory)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| error.to_string())?;
    let outcome = run_session(
        &mut child,
        &task,
        &service,
        &admin,
        directory,
        sandbox,
        instructions,
    )
    .await;
    process::stop_and_reap(&mut child).await?;
    match outcome? {
        SessionOutcome::Cancelled => {
            service
                .dispatch_async(
                    &admin,
                    Request {
                        command_id: new_id(),
                        command: Command::FinishTask {
                            task_id: task.id,
                            success: false,
                            summary: "Provider cancelled".into(),
                            revision: None,
                        },
                    },
                )
                .await
                .result
                .map_err(|error| error.message)?;
        }
        SessionOutcome::Completed {
            success,
            native_thread,
        } => {
            let checkpoint_task = task.clone();
            let revision = if success {
                Some(
                    tokio::task::spawn_blocking(move || {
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
                            summary: format!(
                                "Provider turn finished. Session {}",
                                native_thread.as_deref().unwrap_or("unknown")
                            ),
                            revision,
                        },
                    },
                )
                .await
                .result
                .map_err(|error| error.message)?;
        }
    }
    Ok(())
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
    let database = rusqlite::Connection::open(service.data_dir.join("deskbound.sqlite"))
        .map_err(|error| error.to_string())?;
    database
        .busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|error| error.to_string())?;
    if let Some(context) = crate::chief::context(&database, &service.snapshot()?, &task.id)? {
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

enum SessionOutcome {
    Cancelled,
    Completed {
        success: bool,
        native_thread: Option<String>,
    },
}

async fn run_session(
    child: &mut Child,
    task: &TaskRecord,
    service: &Arc<Service>,
    admin: &str,
    directory: &str,
    sandbox: &str,
    instructions: String,
) -> Result<SessionOutcome, String> {
    let mut input = child.stdin.take().ok_or("Missing provider stdin")?;
    let output = child.stdout.take().ok_or("Missing provider stdout")?;
    let mut lines = BufReader::new(output).lines();
    input.write_all((json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"deskbound","version":"0.1.0"}}}).to_string()+"\n").as_bytes()).await.map_err(|error|error.to_string())?;
    let mut native_thread = None;
    let mut turn_started = false;
    let mut usage = deskbound_protocol::workflow::ProviderUsage {
        task_id: task.id.clone(),
        run_id: task.run_id.as_str().into(),
        input_tokens: None,
        cached_input_tokens: None,
        output_tokens: None,
        reasoning_output_tokens: None,
        total_tokens: None,
        compactions: 0,
        model_calls: None,
        provider_turns: 0,
    };
    loop {
        let line = tokio::select! {
            line=lines.next_line()=>line.map_err(|error|error.to_string())?,
            _=tokio::time::sleep(Duration::from_millis(100))=>{
                let current=service.snapshot_async().await?.tasks.into_iter().find(|current|current.id==task.id).ok_or("Task disappeared")?;
                if service.shutting_down.load(std::sync::atomic::Ordering::Relaxed)||matches!(current.state,TaskState::Cancelling{..})||current.state.is_terminal(){
                    return Ok(SessionOutcome::Cancelled);
                }
                continue;
            }
        };
        let Some(line) = line else {
            return Err("Provider exited before completing its turn".into());
        };
        let message: Value = serde_json::from_str(&line).map_err(|error| error.to_string())?;
        let usage_method = message["method"].as_str().unwrap_or("");
        let usage_changed = if usage_method == "thread/tokenUsage/updated" {
            let total = &message["params"]["tokenUsage"]["total"];
            usage.input_tokens = total["inputTokens"].as_u64();
            usage.cached_input_tokens = total["cachedInputTokens"].as_u64();
            usage.output_tokens = total["outputTokens"].as_u64();
            usage.reasoning_output_tokens = total["reasoningOutputTokens"].as_u64();
            usage.total_tokens = total["totalTokens"].as_u64();
            true
        } else if usage_method == "turn/started" {
            usage.provider_turns = usage.provider_turns.saturating_add(1);
            true
        } else if usage_method == "item/completed"
            && message["params"]["item"]["type"] == "contextCompaction"
        {
            usage.compactions = usage.compactions.saturating_add(1);
            true
        } else {
            false
        };
        if usage_changed {
            service
                .dispatch_async(
                    admin,
                    Request {
                        command_id: new_id(),
                        command: Command::RecordProviderUsage {
                            task_id: task.id.clone(),
                            usage: usage.clone(),
                        },
                    },
                )
                .await
                .result
                .map_err(|error| error.message)?;
        }

        if let Some(error) = message.get("error") {
            return Err(format!("Provider protocol error: {error}"));
        }
        if message.get("id") == Some(&json!(1)) {
            input
                .write_all(
                    (json!({"method":"initialized","params":{}}).to_string() + "\n").as_bytes(),
                )
                .await
                .map_err(|error| error.to_string())?;
            let model = if task.configuration.model.is_empty() {
                Value::Null
            } else {
                json!(task.configuration.model)
            };
            let request = json!({"id":2,"method":"thread/start","params":{"cwd":directory,"model":model,"approvalPolicy":"never","sandbox":sandbox,"baseInstructions":instructions}});
            input
                .write_all((request.to_string() + "\n").as_bytes())
                .await
                .map_err(|error| error.to_string())?;
        } else if message.get("id") == Some(&json!(2)) {
            let id = message["result"]["thread"]["id"]
                .as_str()
                .ok_or("Provider did not return thread ID")?
                .to_owned();
            native_thread = Some(id.clone());
            let request = json!({"id":3,"method":"turn/start","params":{"threadId":id,"input":[{"type":"text","text":task.spec.title}]}});
            input
                .write_all((request.to_string() + "\n").as_bytes())
                .await
                .map_err(|error| error.to_string())?;
            turn_started = true;
        }
        let method = message["method"].as_str().unwrap_or("");
        if method == "item/agentMessage/delta" {
            let text = message["params"]["delta"].as_str().unwrap_or("");
            let id = message["params"]["itemId"].as_str().unwrap_or("assistant");
            service
                .dispatch_async(
                    admin,
                    Request {
                        command_id: new_id(),
                        command: Command::ReportMessage {
                            task_id: task.id.clone(),
                            message_id: format!("{}-{id}", task.id),
                            kind: MessageKind::Assistant,
                            text: text.into(),
                            append: true,
                        },
                    },
                )
                .await
                .result
                .map_err(|error| error.message)?;
        } else if matches!(method, "item/started" | "item/completed") {
            let item = &message["params"]["item"];
            if matches!(
                item["type"].as_str(),
                Some("commandExecution" | "fileChange" | "mcpToolCall")
            ) {
                service
                    .dispatch_async(
                        admin,
                        Request {
                            command_id: new_id(),
                            command: Command::ReportMessage {
                                task_id: task.id.clone(),
                                message_id: format!(
                                    "{}-{}",
                                    task.id,
                                    item["id"].as_str().unwrap_or("native")
                                ),
                                kind: MessageKind::Tool {
                                    call_id: item["id"].as_str().unwrap_or("native").into(),
                                    operation: item["type"].as_str().unwrap_or("tool").into(),
                                    exit_code: item["exitCode"]
                                        .as_i64()
                                        .map(i32::try_from)
                                        .transpose()
                                        .map_err(|_| "Provider exit code is outside i32 range")?,
                                },
                                text: item.to_string().chars().take(32_000).collect(),
                                append: false,
                            },
                        },
                    )
                    .await
                    .result
                    .map_err(|error| error.message)?;
            }
        } else if method == "turn/completed" && turn_started {
            let success = message["params"]["turn"]["status"] == "completed";
            return Ok(SessionOutcome::Completed {
                success,
                native_thread,
            });
        }
    }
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
