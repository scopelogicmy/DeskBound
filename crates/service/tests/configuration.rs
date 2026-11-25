use deskbound_protocol::application::{Command, Request, Response, TaskSpec};
use deskbound_service::{Failure, Service};
use std::{path::PathBuf, sync::Arc};

const TOKEN: &str = "deskbound-configuration-test-admin-token";

struct Directory(PathBuf);

impl Directory {
    fn new() -> Result<Self, Failure> {
        let path =
            std::env::temp_dir().join(format!("deskbound-configuration-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dispatch(service: &Arc<Service>, command: Command) -> Result<Response, Failure> {
    service
        .dispatch(
            TOKEN,
            Request {
                command_id: uuid::Uuid::new_v4().to_string(),
                command,
            },
        )
        .result
        .map_err(|error| error.message.into())
}

#[test]
fn profile_revision_is_frozen_and_external_instruction_edits_win() -> Result<(), Failure> {
    let directory = Directory::new()?;
    std::fs::write(directory.0.join("AGENTS.md"), "Original project guidance")?;
    let service = Service::open(&directory.0.join("data"), TOKEN.into())?;
    let mut agent = service
        .snapshot()?
        .agents
        .into_iter()
        .next()
        .ok_or("Default agent missing")?;
    let first_instructions = agent.instructions.clone();
    let spec = TaskSpec {
        base_revision: None,
        agent_id: agent.id.clone(),
        title: "Configuration history".into(),
        project_path: directory.0.to_string_lossy().into_owned(),
        parent_task_id: None,
        dependencies: Vec::new(),
    };
    let Response::TaskCreated { task: first, .. } =
        dispatch(&service, Command::DelegateTask { spec: spec.clone() })?
    else {
        return Err("First task missing".into());
    };

    agent.instructions = "Instructions for the next run".into();
    dispatch(
        &service,
        Command::ConfigureAgent {
            configuration: agent.clone(),
        },
    )?;
    let Response::TaskCreated { task: second, .. } =
        dispatch(&service, Command::DelegateTask { spec })?
    else {
        return Err("Second task missing".into());
    };
    assert_ne!(first.configuration_revision, second.configuration_revision);
    let snapshot = service.snapshot()?;
    let stored_first = snapshot
        .tasks
        .iter()
        .find(|task| task.run_id == first.run_id)
        .ok_or("First run missing")?;
    assert_eq!(stored_first.configuration.instructions, first_instructions);
    assert_eq!(
        stored_first.configuration_revision,
        first.configuration_revision
    );

    let stale = match dispatch(
        &service,
        Command::ReadDocument {
            project_path: directory.0.to_string_lossy().into_owned(),
            relative_path: "AGENTS.md".into(),
        },
    )? {
        Response::Document { document } => document,
        _ => return Err("Instruction document missing".into()),
    };
    std::fs::write(directory.0.join("AGENTS.md"), "External editor update")?;
    assert!(
        dispatch(
            &service,
            Command::WriteDocument {
                project_path: directory.0.to_string_lossy().into_owned(),
                relative_path: "AGENTS.md".into(),
                expected_hash: stale.hash,
                text: "DeskBound overwrite".into()
            }
        )
        .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(directory.0.join("AGENTS.md"))?,
        "External editor update"
    );
    Ok(())
}
