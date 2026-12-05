use deskbound_protocol::{application::*, workflow::*};
use deskbound_service::{Failure, Service};
use std::{path::PathBuf, sync::Arc};

const ADMIN: &str = "composition-test-administrator-at-least-24";

struct Fixture {
    directory: PathBuf,
    service: Arc<Service>,
    objective: String,
    job: String,
    worker_token: String,
}

impl Fixture {
    fn new() -> Result<Self, Failure> {
        let directory =
            std::env::temp_dir().join(format!("deskbound-composition-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory)?;
        let service = Service::open(&directory, ADMIN.into())?;
        let objective = match workflow(
            &service,
            WorkflowCommand::CreateObjective {
                request: ObjectiveRequest {
                    goal: "Find the actual session expiry evidence".into(),
                    project_path: directory.to_string_lossy().into(),
                    boundary: WorkBoundary::default(),
                },
            },
        )? {
            WorkflowResponse::Objective { objective } => objective.id,
            _ => return Err("Missing objective".into()),
        };
        let job = match workflow(
            &service,
            WorkflowCommand::CreateJob {
                draft: JobDraft {
                    objective_id: objective.clone(),
                    title: "Inspect session expiry".into(),
                    role: WorkflowRole::Scout,
                    dependencies: Vec::new(),
                    spec_revision: None,
                    instructions: "Gather source evidence".into(),
                    review_of: None,
                },
            },
        )? {
            WorkflowResponse::Job { job } => job.id,
            _ => return Err("Missing job".into()),
        };
        workflow(
            &service,
            WorkflowCommand::ReadyJob {
                job_id: job.clone(),
            },
        )?;
        let worker = match workflow(
            &service,
            WorkflowCommand::StartJob {
                job_id: job.clone(),
                agent_id: "scout".into(),
            },
        )? {
            WorkflowResponse::Job { job } => job.owner_task_id.ok_or("Missing worker")?,
            _ => return Err("Missing running job".into()),
        };
        let worker_token = match send(
            &service,
            ADMIN,
            Command::SessionCredential { task_id: worker },
        )? {
            Response::Credential { token } => token,
            _ => return Err("Missing worker credential".into()),
        };
        workflow(&service, WorkflowCommand::StoreArtifact { upload: ArtifactUpload {
            objective_id: objective.clone(), job_id: job.clone(), title: "Expiry report".into(),
            revision: "revision-1".into(), source: "actual stored fixture report".into(),
            text: "The expired session remains authenticated. Reproduction: fixture session expires at timestamp 42.".into(),
        } })?;
        Ok(Self {
            directory,
            service,
            objective,
            job,
            worker_token,
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn send(service: &Service, token: &str, command: Command) -> Result<Response, Failure> {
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

fn workflow(service: &Service, command: WorkflowCommand) -> Result<WorkflowResponse, Failure> {
    match send(service, ADMIN, Command::Workflow { command })? {
        Response::Workflow { response } => Ok(response),
        _ => Err("Missing workflow result".into()),
    }
}

#[test]
fn search_result_binds_to_exact_raw_page_without_returning_intermediates() -> Result<(), Failure> {
    let fixture = Fixture::new()?;
    let response = send(
        &fixture.service,
        &fixture.worker_token,
        Command::ComposeEvidence {
            steps: vec![
                EvidenceReadStep::Query {
                    command: WorkflowCommand::SearchEvidence {
                        objective_id: fixture.objective.clone(),
                        query: "expired".into(),
                        offset: 0,
                        limit: 5,
                    },
                },
                EvidenceReadStep::ReadSearchHit {
                    search_step: 0,
                    hit: 0,
                    offset: 0,
                    limit: 64,
                },
            ],
            return_step: 1,
            output_limit: 2048,
        },
    )?;
    let Response::EvidenceComposition {
        composition:
            EvidenceComposition::Completed {
                steps_completed,
                result,
            },
    } = response
    else {
        return Err("Composition did not complete".into());
    };
    assert_eq!(steps_completed, 2);
    let WorkflowResponse::ArtifactPage { page } = *result else {
        return Err("Expected only the final artifact page".into());
    };
    assert!(page.text.contains("expired session"));
    assert!(page.text.len() <= 64);
    assert_eq!(page.artifact.revision, "revision-1");
    assert!(page.next_offset.is_some());
    Ok(())
}

#[test]
fn a_chain_cannot_mutate_or_cross_its_objective_scope() -> Result<(), Failure> {
    let fixture = Fixture::new()?;
    for command in [
        WorkflowCommand::CancelJob {
            job_id: fixture.job.clone(),
        },
        WorkflowCommand::SearchEvidence {
            objective_id: "another-objective".into(),
            query: "expired".into(),
            offset: 0,
            limit: 1,
        },
    ] {
        let response = send(
            &fixture.service,
            &fixture.worker_token,
            Command::ComposeEvidence {
                steps: vec![EvidenceReadStep::Query { command }],
                return_step: 0,
                output_limit: 1024,
            },
        )?;
        assert!(matches!(
            response,
            Response::EvidenceComposition {
                composition: EvidenceComposition::Failed {
                    failed_step: 0,
                    steps_completed: 0,
                    ..
                }
            }
        ));
    }
    let result = workflow(
        &fixture.service,
        WorkflowCommand::GetJob {
            job_id: fixture.job.clone(),
        },
    )?;
    assert!(matches!(
        result,
        WorkflowResponse::Job {
            job: JobRecord {
                state: JobState::Running,
                ..
            }
        }
    ));
    Ok(())
}

#[test]
fn unavailable_bindings_stop_the_chain_and_limits_are_enforced() -> Result<(), Failure> {
    let fixture = Fixture::new()?;
    let response = send(
        &fixture.service,
        ADMIN,
        Command::ComposeEvidence {
            steps: vec![EvidenceReadStep::ReadSearchHit {
                search_step: 0,
                hit: 0,
                offset: 0,
                limit: 32,
            }],
            return_step: 0,
            output_limit: 512,
        },
    )?;
    assert!(matches!(
        response,
        Response::EvidenceComposition {
            composition: EvidenceComposition::Failed { .. }
        }
    ));
    assert!(
        send(
            &fixture.service,
            ADMIN,
            Command::ComposeEvidence {
                steps: Vec::new(),
                return_step: 0,
                output_limit: 512
            }
        )
        .is_err()
    );
    Ok(())
}
