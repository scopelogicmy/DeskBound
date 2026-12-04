use super::detection;
use crate::{Service, WithoutServiceSecrets, endpoints, new_id};
use deskbound_protocol::application::*;
use std::{
    path::{Path, PathBuf},
    process::{Command as ProcessCommand, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

const CHECK_DIRECTORY: &str = "connection-checks";
const CHECK_FILE: &str = "deskbound-connection-check.txt";
const CHECK_CONTENT: &str = "ok";
const CHECK_TITLE: &str = "DeskBound connection check: call the DeskBound read_task tool once, then create the file deskbound-connection-check.txt in the working directory containing exactly the two letters ok, then stop.";

pub(crate) fn start(service: &Service, admin: &str, agent_id: &str) -> Result<Response, String> {
    let agent = service
        .snapshot()?
        .agents
        .into_iter()
        .find(|agent| agent.id == agent_id)
        .ok_or_else(|| format!("Agent {agent_id} does not exist"))?;
    if agent.runtime == RuntimeKind::Simulated {
        return Err("A simulated profile has no runtime connection to test".into());
    }
    // shortcut: check repositories stay in the data directory, delete them when a cleanup policy for checks exists.
    let project = service.data_dir.join(CHECK_DIRECTORY).join(new_id());
    std::fs::create_dir_all(&project).map_err(|error| error.to_string())?;
    std::fs::write(project.join("README.md"), "DeskBound connection check\n")
        .map_err(|error| error.to_string())?;
    for arguments in [
        &["init", "-q", "-b", "main"][..],
        &[
            "-c",
            "user.name=DeskBound",
            "-c",
            "user.email=deskbound@localhost",
            "add",
            ".",
        ],
        &[
            "-c",
            "user.name=DeskBound",
            "-c",
            "user.email=deskbound@localhost",
            "commit",
            "-q",
            "-m",
            "Connection check",
        ],
    ] {
        git(&project, arguments)?;
    }
    let reply = service.dispatch(
        admin,
        Request {
            command_id: new_id(),
            command: Command::DelegateTask {
                spec: TaskSpec {
                    base_revision: None,
                    agent_id: agent_id.into(),
                    title: CHECK_TITLE.into(),
                    project_path: project.to_string_lossy().into_owned(),
                    parent_task_id: None,
                    dependencies: Vec::new(),
                },
            },
        },
    );
    match reply.result.map_err(|error| error.message)? {
        Response::TaskCreated { task, .. } => {
            Ok(Response::ConnectionTestStarted { task_id: task.id })
        }
        _ => Err("Connection check delegation returned an unexpected response".into()),
    }
}

pub(super) fn record_if_passed(service: &Service, task: &TaskRecord) -> Result<bool, String> {
    if !is_check(service, task) {
        return Ok(false);
    }
    let Some(worktree) = task.worktree_path.as_deref() else {
        return Ok(false);
    };
    let wrote_file = std::fs::read_to_string(Path::new(worktree).join(CHECK_FILE))
        .is_ok_and(|content| content.trim() == CHECK_CONTENT);
    let mut database = service.open_database()?;
    let called_read_task = !database
        .query(
            "SELECT 1 FROM mcp_calls WHERE task_id=?1 AND tool='read_task'",
            &[task.id.as_str().into()],
        )?
        .is_empty();
    if !(wrote_file && called_read_task) {
        return Ok(false);
    }
    let configuration = &task.configuration;
    endpoints::record_verification(
        &mut database,
        &PairingVerification {
            agent_id: task.spec.agent_id.clone(),
            runtime: configuration.runtime,
            runtime_version: detection::runtime_version(configuration.runtime)
                .unwrap_or_else(|| "unknown".into()),
            endpoint_id: configuration.model_endpoint_id.clone(),
            model: configuration.model.clone(),
            configuration_revision: task.configuration_revision.clone(),
            verified_at_unix_seconds: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_secs(),
        },
    )?;
    Ok(true)
}

fn is_check(service: &Service, task: &TaskRecord) -> bool {
    let checks: PathBuf = service.data_dir.join(CHECK_DIRECTORY);
    task.spec.title == CHECK_TITLE && Path::new(&task.spec.project_path).starts_with(checks)
}

fn git(directory: &Path, arguments: &[&str]) -> Result<(), String> {
    let status = ProcessCommand::new("git")
        .without_service_secrets()
        .args(arguments)
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| error.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {} failed in the connection check",
            arguments.join(" ")
        ))
    }
}
