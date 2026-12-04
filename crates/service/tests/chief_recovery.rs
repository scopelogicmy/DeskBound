use deskbound_protocol::{AgentRole, application::*, workflow::*};
use deskbound_service::{Failure, Service};
use rusqlite::Connection;
use std::{path::PathBuf, sync::Arc};

const ADMIN: &str = "deskbound-chief-recovery-test-token";

struct Project(PathBuf);

impl Project {
    fn new() -> Result<Self, Failure> {
        let path =
            std::env::temp_dir().join(format!("deskbound-chief-recovery-{}", uuid::Uuid::new_v4()));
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

fn create_objective(service: &Arc<Service>, project: &Project) -> Result<ObjectiveRecord, Failure> {
    match workflow(
        service,
        ADMIN,
        WorkflowCommand::CreateObjective {
            request: ObjectiveRequest {
                goal: "Record durable evidence and resume the Chief safely".into(),
                project_path: project.0.to_string_lossy().into_owned(),
                boundary: WorkBoundary::default(),
            },
        },
    )? {
        WorkflowResponse::Objective { objective } => Ok(objective),
        _ => Err("Expected objective response".into()),
    }
}

fn configure_scout(service: &Arc<Service>) -> Result<(), Failure> {
    let mut scout = service
        .snapshot()?
        .agents
        .into_iter()
        .find(|agent| agent.role == AgentRole::Scout)
        .ok_or("Default Scout profile is missing")?;
    scout.id = "scout".into();
    scout.runtime = RuntimeKind::Simulated;
    scout.model.clear();
    scout.allow_edits = false;
    scout.allow_shell = false;
    scout.require_approval = false;
    dispatch(
        service,
        ADMIN,
        Command::ConfigureAgent {
            configuration: scout,
        },
    )?;
    Ok(())
}

fn task_credential(service: &Arc<Service>, task_id: &str) -> Result<String, Failure> {
    match dispatch(
        service,
        ADMIN,
        Command::SessionCredential {
            task_id: task_id.into(),
        },
    )? {
        Response::Credential { token } => Ok(token),
        _ => Err("Expected task credential".into()),
    }
}

fn create_scout_job(
    service: &Arc<Service>,
    objective: &ObjectiveRecord,
) -> Result<JobRecord, Failure> {
    let job = match workflow(
        service,
        ADMIN,
        WorkflowCommand::CreateJob {
            draft: JobDraft {
                objective_id: objective.id.clone(),
                title: "Gather evidence".into(),
                role: WorkflowRole::Scout,
                dependencies: Vec::new(),
                spec_revision: None,
                instructions: "Collect a small evidence pack".into(),
                review_of: None,
            },
        },
    )? {
        WorkflowResponse::Job { job } => job,
        _ => return Err("Expected created job".into()),
    };
    workflow(
        service,
        ADMIN,
        WorkflowCommand::ReadyJob {
            job_id: job.id.clone(),
        },
    )?;
    match workflow(
        service,
        ADMIN,
        WorkflowCommand::StartJob {
            job_id: job.id.clone(),
            agent_id: "scout".into(),
        },
    )? {
        WorkflowResponse::Job { job } => Ok(job),
        _ => Err("Expected started job".into()),
    }
}

#[test]
fn submitted_handoff_and_file_artifact_survive_reopen_and_terminal_credentials_expire()
-> Result<(), Failure> {
    let data = Project::new()?;
    let project = Project::new()?;
    let service = Service::open(&data.0, ADMIN.into())?;
    configure_scout(&service)?;
    let objective = create_objective(&service, &project)?;
    let chief = objective
        .chief_task_id
        .clone()
        .ok_or("Missing Chief task")?;
    let job = create_scout_job(&service, &objective)?;
    let worker = job.owner_task_id.clone().ok_or("Missing Scout task")?;
    let token = task_credential(&service, &worker)?;
    let report = project.0.join("expiry-report.md");
    std::fs::write(
        &report,
        "The fixture session expires after thirty seconds.\n",
    )?;
    let report_text = std::fs::read_to_string(&report)?;
    let artifact = match workflow(
        &service,
        &token,
        WorkflowCommand::StoreArtifact {
            upload: ArtifactUpload {
                objective_id: objective.id.clone(),
                job_id: job.id.clone(),
                title: "Expiry report".into(),
                revision: "fixture-1".into(),
                source: report.display().to_string(),
                text: report_text.clone(),
            },
        },
    )? {
        WorkflowResponse::Artifact { artifact } => artifact,
        _ => return Err("Expected artifact reference".into()),
    };
    let package = HandoffPackage {
        schema_version: HANDOFF_SCHEMA_VERSION,
        handoff_id: "recovery-handoff".into(),
        objective_id: objective.id.clone(),
        job_id: job.id.clone(),
        attempt: job.attempt,
        run_id: service
            .snapshot()?
            .tasks
            .iter()
            .find(|task| task.id == worker)
            .ok_or("Missing worker task")?
            .run_id
            .as_str()
            .into(),
        producer: Participant {
            role: WorkflowRole::Scout,
            task_id: worker.clone(),
        },
        recipient: Participant {
            role: WorkflowRole::Chief,
            task_id: chief,
        },
        created_at: "2026-12-04T00:00:00Z".into(),
        spec: GoverningSpec::NotYetDefined {
            reason: "Scout evidence precedes the first locked spec".into(),
        },
        goal_scope: "Collect the expiry fact".into(),
        boundary: objective.request.boundary.clone(),
        sources: vec![EvidenceSource {
            location: report.display().to_string(),
            checked_at: "2026-12-04T00:00:00Z".into(),
            revision: Some("fixture-1".into()),
        }],
        decisions: Vec::new(),
        artifacts: vec![artifact.clone()],
        criterion_proof: vec![CriterionProof::Unknown {
            criterion_id: "expiry-policy".into(),
            reason: "No spec has defined this criterion yet".into(),
        }],
        verification: Vec::new(),
        open_questions: Vec::new(),
        blockers: Vec::new(),
        next_action: "Chief may define criteria using this evidence".into(),
        stop_conditions: vec!["Do not publish without recorded approval".into()],
        outcome: HandoffOutcome::Submitted,
        supersedes: None,
    };
    workflow(
        &service,
        &token,
        WorkflowCommand::SubmitHandoff {
            package: Box::new(package),
        },
    )?;
    dispatch(
        &service,
        ADMIN,
        Command::FinishTask {
            task_id: worker.clone(),
            success: true,
            summary: "Scout evidence submitted".into(),
            revision: None,
        },
    )?;
    assert!(
        workflow(
            &service,
            &token,
            WorkflowCommand::GetJob {
                job_id: job.id.clone()
            }
        )
        .is_err()
    );
    drop(service);
    let reopened = Service::open(&data.0, ADMIN.into())?;
    let handoff = workflow(
        &reopened,
        ADMIN,
        WorkflowCommand::ReadHandoff {
            handoff_id: "recovery-handoff".into(),
        },
    )?;
    assert!(
        matches!(handoff,WorkflowResponse::Handoff{package} if package.handoff_id=="recovery-handoff"&&package.objective_id==objective.id)
    );
    let stored = workflow(
        &reopened,
        ADMIN,
        WorkflowCommand::ReadArtifact {
            artifact,
            offset: 0,
            limit: 4096,
        },
    )?;
    assert!(matches!(stored,WorkflowResponse::ArtifactPage{page} if page.text==report_text));
    assert!(
        workflow(
            &reopened,
            &token,
            WorkflowCommand::ReadBoard {
                objective_id: Some(objective.id),
                offset: 0,
                limit: 10
            }
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn chief_resume_rebinds_objective_and_receipt_retry_does_not_duplicate_a_run() -> Result<(), Failure>
{
    let data = Project::new()?;
    let project = Project::new()?;
    let service = Service::open(&data.0, ADMIN.into())?;
    configure_scout(&service)?;
    let objective = create_objective(&service, &project)?;
    let old_chief = objective
        .chief_task_id
        .clone()
        .ok_or("Missing Chief task")?;
    let old_token = task_credential(&service, &old_chief)?;
    let job = create_scout_job(&service, &objective)?;
    let worker = job.owner_task_id.ok_or("Missing Scout task")?;
    dispatch(
        &service,
        ADMIN,
        Command::FinishTask {
            task_id: worker,
            success: true,
            summary: "Scout turn ended".into(),
            revision: None,
        },
    )?;
    dispatch(
        &service,
        ADMIN,
        Command::FinishTask {
            task_id: old_chief.clone(),
            success: true,
            summary: "Chief turn yielded".into(),
            revision: Some("a".repeat(40)),
        },
    )?;
    let database = Connection::open(data.0.join("deskbound.sqlite"))?;
    let event_sequence:u64=database.query_row("SELECT MAX(sequence) FROM workflow_events WHERE objective_id=?1 AND kind='worker_execution_ended'",[&objective.id],|row|row.get(0))?;
    let command = Request {
        command_id: format!("resume-{}-{event_sequence}", objective.id),
        command: Command::ResumeChief {
            objective_id: objective.id.clone(),
            event_sequence,
        },
    };
    let first = service
        .dispatch(ADMIN, command.clone())
        .result
        .map_err(|error| error.message)?;
    let after_first = service.snapshot()?.tasks.len();
    let retry = service
        .dispatch(ADMIN, command)
        .result
        .map_err(|error| error.message)?;
    let (Response::TaskCreated { task: first, .. }, Response::TaskCreated { task: retry, .. }) =
        (first, retry)
    else {
        return Err("ResumeChief did not return a task receipt".into());
    };
    assert_eq!(first.id, retry.id);
    assert_eq!(service.snapshot()?.tasks.len(), after_first);
    let response = workflow(
        &service,
        ADMIN,
        WorkflowCommand::ReadBoard {
            objective_id: Some(objective.id.clone()),
            offset: 0,
            limit: 10,
        },
    )?;
    let WorkflowResponse::Board { objectives, .. } = response else {
        return Err("Wrong board response".into());
    };
    let rebound = objectives
        .first()
        .and_then(|record| record.chief_task_id.clone())
        .ok_or("Chief continuation was not rebound")?;
    assert_ne!(rebound, old_chief);
    let new_token = task_credential(&service, &rebound)?;
    assert!(
        workflow(
            &service,
            &old_token,
            WorkflowCommand::ReadBoard {
                objective_id: Some(objective.id.clone()),
                offset: 0,
                limit: 10
            }
        )
        .is_err()
    );
    assert!(matches!(
        workflow(
            &service,
            &new_token,
            WorkflowCommand::ReadBoard {
                objective_id: Some(objective.id.clone()),
                offset: 0,
                limit: 10
            }
        )?,
        WorkflowResponse::Board { .. }
    ));
    let delivered: u64 = database.query_row(
        "SELECT last_event_sequence FROM chief_wakeups WHERE objective_id=?1",
        [&objective.id],
        |row| row.get(0),
    )?;
    assert_eq!(delivered, event_sequence);
    Ok(())
}

#[test]
fn update_barrier_rejects_active_work_and_survives_service_restart() -> Result<(), Failure> {
    let data = Project::new()?;
    let project = Project::new()?;
    let service = Service::open(&data.0, ADMIN.into())?;
    let objective = create_objective(&service, &project)?;
    let chief = objective.chief_task_id.ok_or("Missing Chief task")?;
    assert!(dispatch(&service, ADMIN, Command::PrepareUpdate).is_err());
    dispatch(
        &service,
        ADMIN,
        Command::FinishTask {
            task_id: chief,
            success: true,
            summary: "Idle before update".into(),
            revision: None,
        },
    )?;
    dispatch(&service, ADMIN, Command::PrepareUpdate)?;
    assert!(
        workflow(
            &service,
            ADMIN,
            WorkflowCommand::CreateObjective {
                request: ObjectiveRequest {
                    goal: "Create another objective during update".into(),
                    project_path: project.0.to_string_lossy().into_owned(),
                    boundary: WorkBoundary::default()
                }
            }
        )
        .is_err()
    );
    std::fs::write(
        data.0.join("update-validation"),
        "pending update health check",
    )?;
    drop(service);
    let reopened = Service::open(&data.0, ADMIN.into())?;
    assert!(
        workflow(
            &reopened,
            ADMIN,
            WorkflowCommand::CreateObjective {
                request: ObjectiveRequest {
                    goal: "Create an objective after restart".into(),
                    project_path: project.0.to_string_lossy().into_owned(),
                    boundary: WorkBoundary::default()
                }
            }
        )
        .is_err()
    );
    dispatch(&reopened, ADMIN, Command::ReleaseUpdate)?;
    assert!(matches!(
        workflow(
            &reopened,
            ADMIN,
            WorkflowCommand::CreateObjective {
                request: ObjectiveRequest {
                    goal: "Create an objective after release".into(),
                    project_path: project.0.to_string_lossy().into_owned(),
                    boundary: WorkBoundary::default()
                }
            }
        )?,
        WorkflowResponse::Objective { .. }
    ));
    Ok(())
}
