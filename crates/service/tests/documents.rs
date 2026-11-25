use deskbound_protocol::application::{Command, Request, Response};
use deskbound_service::{Failure, Service};
use std::{path::PathBuf, sync::Arc};

const TOKEN: &str = "deskbound-test-admin-token-at-least-24";

struct Project(PathBuf);

impl Project {
    fn new() -> Result<Self, Failure> {
        let path =
            std::env::temp_dir().join(format!("deskbound-documents-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn request(service: &Arc<Service>, command: Command) -> Result<Response, Failure> {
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

fn document(response: Response) -> Result<deskbound_protocol::application::Document, Failure> {
    match response {
        Response::Document { document } => Ok(document),
        _ => Err("Wrong response".into()),
    }
}

#[test]
fn create_read_and_write_agents_document() -> Result<(), Failure> {
    let project = Project::new()?;
    let service = Service::open(&project.0, TOKEN.into())?;
    let created = document(request(
        &service,
        Command::ReadDocument {
            project_path: project.0.to_string_lossy().into_owned(),
            relative_path: "AGENTS.md".into(),
        },
    )?)?;
    assert_eq!(created.text, "");
    let written = document(request(
        &service,
        Command::WriteDocument {
            project_path: project.0.to_string_lossy().into_owned(),
            relative_path: "AGENTS.md".into(),
            expected_hash: created.hash,
            text: "Project instructions".into(),
        },
    )?)?;
    assert_eq!(written.text, "Project instructions");
    let read = document(request(
        &service,
        Command::ReadDocument {
            project_path: project.0.to_string_lossy().into_owned(),
            relative_path: "AGENTS.md".into(),
        },
    )?)?;
    assert_eq!(read.text, "Project instructions");
    assert_eq!(read.hash, written.hash);
    Ok(())
}

#[test]
fn stale_hash_preserves_external_edit() -> Result<(), Failure> {
    let project = Project::new()?;
    let service = Service::open(&project.0, TOKEN.into())?;
    let path = project.0.join("AGENTS.md");
    std::fs::write(&path, "initial")?;
    let old = document(request(
        &service,
        Command::ReadDocument {
            project_path: project.0.to_string_lossy().into_owned(),
            relative_path: "AGENTS.md".into(),
        },
    )?)?;
    std::fs::write(&path, "external edit")?;
    assert!(
        request(
            &service,
            Command::WriteDocument {
                project_path: project.0.to_string_lossy().into_owned(),
                relative_path: "AGENTS.md".into(),
                expected_hash: old.hash,
                text: "overwrite".into()
            }
        )
        .is_err()
    );
    assert_eq!(std::fs::read_to_string(path)?, "external edit");
    Ok(())
}

#[test]
fn rejects_escape_and_arbitrary_source_file() -> Result<(), Failure> {
    let project = Project::new()?;
    let service = Service::open(&project.0, TOKEN.into())?;
    let root = project.0.to_string_lossy().into_owned();
    assert!(
        request(
            &service,
            Command::ReadDocument {
                project_path: root.clone(),
                relative_path: "../AGENTS.md".into()
            }
        )
        .is_err()
    );
    assert!(
        request(
            &service,
            Command::ReadDocument {
                project_path: root,
                relative_path: "src/main.rs".into()
            }
        )
        .is_err()
    );
    Ok(())
}
