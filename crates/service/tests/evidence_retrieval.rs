use deskbound_protocol::{application::*, workflow::*};
use deskbound_service::{Failure, Service};
use std::{path::PathBuf, sync::Arc};

const ADMIN_TOKEN: &str = "deskbound-evidence-admin-token-at-least-24";

struct Project(PathBuf);

impl Project {
    fn new() -> Result<Self, Failure> {
        let path =
            std::env::temp_dir().join(format!("deskbound-evidence-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dispatch(service: &Arc<Service>, token: &str, command: Command) -> Result<Response, Failure> {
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

fn workflow(
    service: &Arc<Service>,
    token: &str,
    command: WorkflowCommand,
) -> Result<WorkflowResponse, Failure> {
    match dispatch(service, token, Command::Workflow { command })? {
        Response::Workflow { response } => Ok(response),
        _ => Err("Expected workflow response".into()),
    }
}

fn running_job(service: &Arc<Service>) -> Result<(String, String), Failure> {
    let objective = match workflow(
        service,
        ADMIN_TOKEN,
        WorkflowCommand::CreateObjective {
            request: ObjectiveRequest {
                goal: "Collect and inspect a durable evidence artifact".into(),
                project_path: "/tmp".into(),
                boundary: WorkBoundary::default(),
            },
        },
    )? {
        WorkflowResponse::Objective { objective } => objective,
        _ => return Err("Expected created objective".into()),
    };
    let job = match workflow(
        service,
        ADMIN_TOKEN,
        WorkflowCommand::CreateJob {
            draft: JobDraft {
                objective_id: objective.id.clone(),
                title: "Evidence upload".into(),
                role: WorkflowRole::Scout,
                dependencies: Vec::new(),
                spec_revision: None,
                instructions: "Store evidence".into(),
                review_of: None,
            },
        },
    )? {
        WorkflowResponse::Job { job } => job,
        _ => return Err("Expected created job".into()),
    };
    workflow(
        service,
        ADMIN_TOKEN,
        WorkflowCommand::ReadyJob {
            job_id: job.id.clone(),
        },
    )?;
    let specialist = service
        .snapshot()?
        .agents
        .into_iter()
        .find(|agent| agent.id == "scout")
        .ok_or("Missing builder profile")?;
    workflow(
        service,
        ADMIN_TOKEN,
        WorkflowCommand::StartJob {
            job_id: job.id.clone(),
            agent_id: specialist.id,
        },
    )?;
    Ok((objective.id, job.id))
}

#[test]
fn evidence_is_scoped_immutable_searchable_and_paged_after_database_reopen() -> Result<(), Failure>
{
    let directory = Project::new()?;
    let service = Service::open(&directory.0, ADMIN_TOKEN.into())?;
    let (objective_id, job_id) = running_job(&service)?;
    let text = "alpha🙂beta has durable-search evidence for revision exact-v1".to_owned();
    let upload = ArtifactUpload {
        objective_id: objective_id.clone(),
        job_id,
        title: "Build evidence".into(),
        revision: "exact-v1".into(),
        source: "builder report".into(),
        text: text.clone(),
    };
    let artifact = match workflow(
        &service,
        ADMIN_TOKEN,
        WorkflowCommand::StoreArtifact {
            upload: upload.clone(),
        },
    )? {
        WorkflowResponse::Artifact { artifact } => artifact,
        _ => return Err("Expected stored artifact reference".into()),
    };
    let duplicate = match workflow(
        &service,
        ADMIN_TOKEN,
        WorkflowCommand::StoreArtifact { upload },
    )? {
        WorkflowResponse::Artifact { artifact } => artifact,
        _ => return Err("Expected idempotent artifact reference".into()),
    };
    assert_eq!(artifact, duplicate);
    assert_eq!(artifact.revision, "exact-v1");

    let hits = match workflow(
        &service,
        ADMIN_TOKEN,
        WorkflowCommand::SearchEvidence {
            objective_id: objective_id.clone(),
            query: "durable-search".into(),
            offset: 0,
            limit: 10,
        },
    )? {
        WorkflowResponse::Evidence { hits, .. } => hits,
        _ => return Err("Expected evidence search response".into()),
    };
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].artifact, artifact);
    assert_eq!(hits[0].source, "builder report");
    let unrelated_objective = match workflow(
        &service,
        ADMIN_TOKEN,
        WorkflowCommand::CreateObjective {
            request: ObjectiveRequest {
                goal: "Search only within a separate objective scope".into(),
                project_path: "/tmp".into(),
                boundary: WorkBoundary::default(),
            },
        },
    )? {
        WorkflowResponse::Objective { objective } => objective.id,
        _ => return Err("Expected second objective".into()),
    };
    let unrelated_hits = match workflow(
        &service,
        ADMIN_TOKEN,
        WorkflowCommand::SearchEvidence {
            objective_id: unrelated_objective,
            query: "durable-search".into(),
            offset: 0,
            limit: 10,
        },
    )? {
        WorkflowResponse::Evidence { hits, .. } => hits,
        _ => return Err("Expected scoped evidence search".into()),
    };
    assert!(unrelated_hits.is_empty());
    let wrong_revision = ArtifactReference {
        revision: "later-revision".into(),
        ..artifact.clone()
    };
    assert!(
        workflow(
            &service,
            ADMIN_TOKEN,
            WorkflowCommand::ReadArtifact {
                artifact: wrong_revision,
                offset: 0,
                limit: 32
            }
        )
        .is_err()
    );

    let first = match workflow(
        &service,
        ADMIN_TOKEN,
        WorkflowCommand::ReadArtifact {
            artifact: artifact.clone(),
            offset: 0,
            limit: 7,
        },
    )? {
        WorkflowResponse::ArtifactPage { page } => page,
        _ => return Err("Expected artifact page".into()),
    };
    assert_eq!(first.text, "alpha");
    assert_eq!(first.next_offset, Some(5));
    let emoji = match workflow(
        &service,
        ADMIN_TOKEN,
        WorkflowCommand::ReadArtifact {
            artifact: artifact.clone(),
            offset: 5,
            limit: 4,
        },
    )? {
        WorkflowResponse::ArtifactPage { page } => page,
        _ => return Err("Expected UTF-8 artifact page".into()),
    };
    assert_eq!(emoji.text, "🙂");
    assert!(
        workflow(
            &service,
            ADMIN_TOKEN,
            WorkflowCommand::ReadArtifact {
                artifact: artifact.clone(),
                offset: 6,
                limit: 4
            }
        )
        .is_err()
    );
    assert!(
        workflow(
            &service,
            ADMIN_TOKEN,
            WorkflowCommand::ReadArtifact {
                artifact: artifact.clone(),
                offset: 0,
                limit: MAXIMUM_EVIDENCE_PAGE_BYTES + 1
            }
        )
        .is_err()
    );
    assert!(
        workflow(
            &service,
            ADMIN_TOKEN,
            WorkflowCommand::SearchEvidence {
                objective_id: objective_id.clone(),
                query: "\"".into(),
                offset: 0,
                limit: 10
            }
        )
        .is_ok()
    );
    assert!(
        workflow(
            &service,
            ADMIN_TOKEN,
            WorkflowCommand::SearchEvidence {
                objective_id: objective_id.clone(),
                query: "\0".into(),
                offset: 0,
                limit: 10
            }
        )
        .is_err()
    );

    let unauthorized = match dispatch(
        &service,
        ADMIN_TOKEN,
        Command::DelegateTask {
            spec: TaskSpec {
                base_revision: None,
                agent_id: "specialist".into(),
                title: "Unrelated task".into(),
                project_path: "/tmp".into(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
        },
    )? {
        Response::TaskCreated { token, .. } => token,
        _ => return Err("Expected unrelated task credential".into()),
    };
    assert!(
        workflow(
            &service,
            &unauthorized,
            WorkflowCommand::SearchEvidence {
                objective_id,
                query: "durable-search".into(),
                offset: 0,
                limit: 10
            }
        )
        .is_err()
    );
    drop(service);

    let reopened = Service::open(&directory.0, ADMIN_TOKEN.into())?;
    let recovered = match workflow(
        &reopened,
        ADMIN_TOKEN,
        WorkflowCommand::ReadArtifact {
            artifact: artifact.clone(),
            offset: 0,
            limit: 32,
        },
    )? {
        WorkflowResponse::ArtifactPage { page } => page,
        _ => return Err("Expected artifact after database reopen".into()),
    };
    assert_eq!(recovered.total_bytes, text.len() as u64);
    assert!(recovered.text.starts_with("alpha🙂beta"));

    let database = rusqlite::Connection::open(directory.0.join("deskbound.sqlite"))?;
    let relative_path: String = database.query_row(
        "SELECT relative_path FROM artifact_records WHERE id=?1",
        [&artifact.id],
        |row| row.get(0),
    )?;
    let artifact_path = directory.0.join("artifacts/evidence").join(relative_path);
    std::fs::write(&artifact_path, "truncated")?;
    assert!(
        workflow(
            &reopened,
            ADMIN_TOKEN,
            WorkflowCommand::ReadArtifact {
                artifact,
                offset: 0,
                limit: 32
            }
        )
        .is_err()
    );
    database.close().map_err(|(_, error)| error)?;
    Ok(())
}
