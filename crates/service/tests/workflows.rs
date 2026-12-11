use deskbound_protocol::application::*;
use deskbound_service::{Failure, Service};
use std::{path::PathBuf, sync::Arc};

const TOKEN: &str = "deskbound-test-admin-token-at-least-24";
struct Project(PathBuf);
impl Project {
    fn new() -> Result<Self, Failure> {
        let path =
            std::env::temp_dir().join(format!("deskbound-service-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn initialize_git_project(path: &std::path::Path) -> Result<(), Failure> {
    let run = |arguments: &[&str]| -> Result<(), Failure> {
        let status = std::process::Command::new("git")
            .args(arguments)
            .current_dir(path)
            .status()?;
        if !status.success() {
            return Err(format!("git {arguments:?} failed").into());
        }
        Ok(())
    };
    run(&["init", "-q"])?;
    std::fs::write(path.join("fixture.txt"), "fixture\n")?;
    run(&["add", "fixture.txt"])?;
    run(&[
        "-c",
        "user.name=DeskBound test",
        "-c",
        "user.email=test@deskbound.invalid",
        "commit",
        "-q",
        "-m",
        "Fixture commit",
    ])
}
fn request(service: &Arc<Service>, token: &str, command: Command) -> Result<Response, Failure> {
    service
        .dispatch(
            token,
            Request {
                command_id: uuid::Uuid::new_v4().to_string(),
                command,
            },
        )
        .result
        .map_err(|error| error.message.into())
}
fn task(
    service: &Arc<Service>,
    agent: &str,
    parent: Option<String>,
) -> Result<(TaskRecord, String), Failure> {
    match request(
        service,
        TOKEN,
        Command::DelegateTask {
            spec: TaskSpec {
                base_revision: None,
                agent_id: agent.into(),
                title: "Test coding task".into(),
                project_path: "/tmp".into(),
                parent_task_id: parent,
                dependencies: Vec::new(),
            },
        },
    )? {
        Response::TaskCreated { task, token } => Ok((*task, token)),
        _ => Err("Wrong response".into()),
    }
}

#[test]
fn durable_receipts_and_scoped_history_survive_reopen() -> Result<(), Failure> {
    let directory = Project::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    let command = Request {
        command_id: "one-task".into(),
        command: Command::DelegateTask {
            spec: TaskSpec {
                base_revision: None,
                agent_id: "builder".into(),
                title: "One task".into(),
                project_path: "/tmp".into(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
        },
    };
    let first = service
        .dispatch(TOKEN, command.clone())
        .result
        .map_err(|error| error.message)?;
    let second = service
        .dispatch(TOKEN, command)
        .result
        .map_err(|error| error.message)?;
    let (Response::TaskCreated { task: first, token }, Response::TaskCreated { task: second, .. }) =
        (first, second)
    else {
        return Err("Wrong response".into());
    };
    assert_eq!(first.id, second.id);
    assert_eq!(service.snapshot()?.tasks.len(), 1);
    request(
        &service,
        &token,
        Command::ReportMessage {
            task_id: first.id.clone(),
            message_id: "stream".into(),
            kind: MessageKind::Assistant,
            text: "Hello ".into(),
            append: true,
        },
    )?;
    request(
        &service,
        &token,
        Command::ReportMessage {
            task_id: first.id.clone(),
            message_id: "stream".into(),
            kind: MessageKind::Assistant,
            text: "世界".into(),
            append: true,
        },
    )?;
    let (other, other_token) = task(&service, "tester", None)?;
    assert!(
        request(
            &service,
            &other_token,
            Command::ReadThread {
                thread_id: first.thread_id.clone(),
                before: None,
                limit: 20,
                search: String::new()
            }
        )
        .is_err()
    );
    drop(service);
    let service = Service::open(&directory.0, TOKEN.into())?;
    assert!(
        service
            .snapshot()?
            .tasks
            .iter()
            .all(|task| matches!(task.state, TaskState::Interrupted | TaskState::Queued))
    );
    let result = request(
        &service,
        TOKEN,
        Command::ReadThread {
            thread_id: first.thread_id,
            before: None,
            limit: 20,
            search: "Hello".into(),
        },
    )?;
    let Response::Messages { messages, .. } = result else {
        return Err("Wrong response".into());
    };
    assert_eq!(messages[0].text, "Hello 世界");
    assert_ne!(other.id, first.id);
    Ok(())
}

#[test]
fn approvals_are_scoped_and_stale_decisions_are_rejected() -> Result<(), Failure> {
    let directory = Project::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    let (task, token) = task(&service, "builder", None)?;
    let Response::ApprovalCreated { approval } = request(
        &service,
        &token,
        Command::RequestApproval {
            task_id: task.id.clone(),
            action: "Run a test".into(),
        },
    )?
    else {
        return Err("Wrong response".into());
    };
    assert!(
        request(
            &service,
            &token,
            Command::ResolveApproval {
                approval_id: approval.id.clone(),
                allow: true
            }
        )
        .is_err()
    );
    request(
        &service,
        TOKEN,
        Command::ResolveApproval {
            approval_id: approval.id.clone(),
            allow: false,
        },
    )?;
    assert!(
        request(
            &service,
            TOKEN,
            Command::ResolveApproval {
                approval_id: approval.id,
                allow: true
            }
        )
        .is_err()
    );
    assert!(
        service
            .snapshot()?
            .tasks
            .iter()
            .any(|current| current.id == task.id
                && matches!(current.state, TaskState::Failed { .. }))
    );
    Ok(())
}

#[tokio::test]
async fn mcp_delegation_uses_real_authorized_command_path() -> Result<(), Failure> {
    let directory = Project::new()?;
    initialize_git_project(&directory.0)?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    let mut planner = service
        .snapshot()?
        .agents
        .into_iter()
        .find(|agent| agent.id == "planner")
        .ok_or("Planner missing")?;
    assert_eq!(planner.runtime, RuntimeKind::Simulated);
    planner.require_approval = true;
    request(
        &service,
        TOKEN,
        Command::ConfigureAgent {
            configuration: planner,
        },
    )?;
    let (parent, parent_token) = match request(
        &service,
        TOKEN,
        Command::DelegateTask {
            spec: TaskSpec {
                base_revision: None,
                agent_id: "planner".into(),
                title: "Test coding task".into(),
                project_path: directory.0.to_string_lossy().into_owned(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
        },
    )? {
        Response::TaskCreated { task, token } => (*task, token),
        _ => return Err("Wrong response".into()),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let server = tokio::spawn(deskbound_service::serve(listener, service.clone()));
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if service.snapshot().is_ok_and(|snapshot| {
                snapshot.tasks.iter().any(|task| {
                    task.id == parent.id
                        && task.worktree_path.is_some()
                        && matches!(task.state, TaskState::Running { .. })
                })
            }) {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await?;
    request(
        &service,
        &parent_token,
        Command::RequestApproval {
            task_id: parent.id.clone(),
            action: "Hold the simulated parent active for MCP delegation".into(),
        },
    )?;
    assert!(service.snapshot()?.tasks.iter().any(|task| {
        task.id == parent.id && matches!(task.state, TaskState::AwaitingApproval { .. })
    }));
    let client = reqwest::Client::new();
    let message = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"delegate_task","arguments":Request{command_id:"mcp-child".into(),command:Command::DelegateTask{spec:TaskSpec{base_revision:None,agent_id:"builder".into(),title:"Child through MCP".into(),project_path:directory.0.to_string_lossy().into_owned(),parent_task_id:Some(parent.id.clone()),dependencies:Vec::new()}}}}});
    let response: serde_json::Value = client
        .post(format!("http://{address}/mcp"))
        .bearer_auth(&parent_token)
        .json(&message)
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(
        response["result"]["isError"], false,
        "MCP call failed: {}",
        response["result"]["content"][0]["text"]
    );
    let encoded = response["result"]["content"][0]["text"]
        .as_str()
        .ok_or("Missing MCP response text")?;
    let reply: Reply = serde_json::from_str(encoded)?;
    let Response::TaskCreated { token, .. } = reply.result.map_err(|error| error.message)? else {
        return Err("Expected child task".into());
    };
    assert!(
        token.is_empty(),
        "MCP responses must not expose child credentials"
    );
    assert!(
        service
            .snapshot()?
            .tasks
            .iter()
            .any(|task| task.spec.parent_task_id.as_deref() == Some(&parent.id))
    );
    let unauthorized = client
        .post(format!("http://{address}/mcp"))
        .json(&message)
        .send()
        .await?;
    assert_eq!(unauthorized.status(), reqwest::StatusCode::UNAUTHORIZED);
    server.abort();
    Ok(())
}

#[test]
fn instance_lock_excludes_concurrent_service_and_releases_on_drop() -> Result<(), Failure> {
    let directory = Project::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    assert!(Service::open(&directory.0, TOKEN.into()).is_err());
    drop(service);
    let reopened = Service::open(&directory.0, TOKEN.into())?;
    assert!(!reopened.snapshot()?.agents.is_empty());
    Ok(())
}

#[test]
fn native_agent_cannot_release_its_own_desk_before_provider_shutdown() -> Result<(), Failure> {
    let directory = Project::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    let mut configuration = service
        .snapshot()?
        .agents
        .into_iter()
        .find(|agent| agent.id == "builder")
        .ok_or("Builder missing")?;
    configuration.runtime = RuntimeKind::Codex;
    request(&service, TOKEN, Command::ConfigureAgent { configuration })?;
    let (task, credential) = task(&service, "builder", None)?;
    let before = service
        .snapshot()?
        .tasks
        .into_iter()
        .find(|current| current.id == task.id)
        .ok_or("Task missing")?;
    assert!(before.state.desk().is_some());
    assert!(
        request(
            &service,
            &credential,
            Command::FinishTask {
                task_id: task.id.clone(),
                success: true,
                summary: "Claimed completion".into(),
                revision: None,
            }
        )
        .is_err()
    );
    let current = service
        .snapshot()?
        .tasks
        .into_iter()
        .find(|current| current.id == task.id)
        .ok_or("Task missing")?;
    assert_eq!(current.state, before.state);
    Ok(())
}
