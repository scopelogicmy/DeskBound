use deskbound_protocol::{AgentRole, application::*, workflow::*};
use deskbound_service::{Failure, Service};
use std::{path::PathBuf, sync::Arc};

const TOKEN: &str = "deskbound-chief-workflow-test-token";

struct Project(PathBuf);

impl Project {
    fn new() -> Result<Self, Failure> {
        let path =
            std::env::temp_dir().join(format!("deskbound-chief-workflow-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn workflow(service: &Arc<Service>, command: WorkflowCommand) -> Result<WorkflowResponse, Failure> {
    workflow_as(service, TOKEN, command)
}

fn workflow_as(
    service: &Arc<Service>,
    token: &str,
    command: WorkflowCommand,
) -> Result<WorkflowResponse, Failure> {
    match dispatch(service, token, Command::Workflow { command })? {
        Response::Workflow { response } => Ok(response),
        _ => Err("Wrong response for workflow command".into()),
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

fn chief_profile(service: &Arc<Service>) -> Result<(), Failure> {
    let reply = service.dispatch(
        TOKEN,
        Request {
            command_id: uuid::Uuid::new_v4().to_string(),
            command: Command::ConfigureAgent {
                configuration: AgentConfiguration {
                    id: "chief-profile".into(),
                    name: "Chief".into(),
                    role: AgentRole::Chief,
                    runtime: RuntimeKind::Simulated,
                    model_endpoint_id: None,
                    model: String::new(),
                    instructions: "Coordinate work from the objective.".into(),
                    skills: Vec::new(),
                    allow_edits: false,
                    allow_shell: false,
                    require_approval: true,
                },
            },
        },
    );
    reply
        .result
        .map(|_| ())
        .map_err(|error| error.message.into())
}

#[test]
fn vague_objectives_are_durable_clarifications_without_worker_launch() -> Result<(), Failure> {
    let directory = Project::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    chief_profile(&service)?;
    let response = workflow(
        &service,
        WorkflowCommand::CreateObjective {
            request: ObjectiveRequest {
                goal: "help me".into(),
                project_path: directory.0.to_string_lossy().into_owned(),
                boundary: WorkBoundary::default(),
            },
        },
    )?;
    let WorkflowResponse::Objective { objective } = response else {
        return Err("Wrong response".into());
    };
    assert!(objective.clarification.is_some());
    assert!(objective.chief_task_id.is_none());
    assert!(service.snapshot()?.tasks.is_empty());
    let board = workflow(
        &service,
        WorkflowCommand::ReadBoard {
            objective_id: Some(objective.id),
            offset: 0,
            limit: 20,
        },
    )?;
    let WorkflowResponse::Board {
        objectives, jobs, ..
    } = board
    else {
        return Err("Wrong response".into());
    };
    assert_eq!(objectives.len(), 1);
    assert!(jobs.is_empty());
    Ok(())
}

#[test]
fn actionable_objective_launches_only_the_chief_and_records_board_transitions()
-> Result<(), Failure> {
    let directory = Project::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    chief_profile(&service)?;
    let response = workflow(
        &service,
        WorkflowCommand::CreateObjective {
            request: ObjectiveRequest {
                goal: "Add a concise README section explaining how to run the service tests".into(),
                project_path: directory.0.to_string_lossy().into_owned(),
                boundary: WorkBoundary::default(),
            },
        },
    )?;
    let WorkflowResponse::Objective { objective } = response else {
        return Err("Wrong response".into());
    };
    let chief_task = objective
        .chief_task_id
        .as_ref()
        .ok_or("Missing Chief task")?;
    assert_eq!(
        service
            .snapshot()?
            .tasks
            .iter()
            .filter(|task| task.id == *chief_task)
            .count(),
        1
    );
    let spec_id = "revision-one".to_owned();
    let spec_response = workflow(
        &service,
        WorkflowCommand::RecordSpec {
            spec: SpecRevision {
                id: spec_id.clone(),
                objective_id: objective.id.clone(),
                criteria: vec![AcceptanceCriterion {
                    id: "readme-command".into(),
                    requirement: "README documents the service test command".into(),
                }],
                out_of_scope: Vec::new(),
                supersedes: None,
            },
        },
    )?;
    assert!(matches!(spec_response, WorkflowResponse::Spec { .. }));
    let created = workflow(
        &service,
        WorkflowCommand::CreateJob {
            draft: JobDraft {
                objective_id: objective.id.clone(),
                title: "Document service tests".into(),
                role: WorkflowRole::Builder,
                dependencies: Vec::new(),
                spec_revision: Some(spec_id),
                instructions: "Document how to run service tests.".into(),
                review_of: None,
            },
        },
    )?;
    let WorkflowResponse::Job { job } = created else {
        return Err("Wrong response".into());
    };
    assert!(matches!(job.state, JobState::Backlog));
    let ready = workflow(
        &service,
        WorkflowCommand::ReadyJob {
            job_id: job.id.clone(),
        },
    )?;
    let WorkflowResponse::Job { job } = ready else {
        return Err("Wrong response".into());
    };
    assert!(matches!(job.state, JobState::Ready));
    let board = workflow(
        &service,
        WorkflowCommand::ReadBoard {
            objective_id: Some(objective.id),
            offset: 0,
            limit: 20,
        },
    )?;
    let WorkflowResponse::Board { jobs, .. } = board else {
        return Err("Wrong response".into());
    };
    assert_eq!(jobs.len(), 1);
    assert!(matches!(jobs[0].state, JobState::Ready));
    Ok(())
}

#[test]
fn a_new_spec_blocks_old_work_until_chief_records_rework_against_it() -> Result<(), Failure> {
    let directory = Project::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    chief_profile(&service)?;
    let objective = match workflow(
        &service,
        WorkflowCommand::CreateObjective {
            request: ObjectiveRequest {
                goal: "Document how the service stores and retrieves evidence records".into(),
                project_path: directory.0.to_string_lossy().into_owned(),
                boundary: WorkBoundary::default(),
            },
        },
    )? {
        WorkflowResponse::Objective { objective } => objective,
        _ => return Err("Wrong response".into()),
    };
    workflow(
        &service,
        WorkflowCommand::RecordSpec {
            spec: SpecRevision {
                id: "evidence-spec-one".into(),
                objective_id: objective.id.clone(),
                criteria: vec![AcceptanceCriterion {
                    id: "storage-path".into(),
                    requirement: "The storage path is documented".into(),
                }],
                out_of_scope: Vec::new(),
                supersedes: None,
            },
        },
    )?;
    let job = match workflow(
        &service,
        WorkflowCommand::CreateJob {
            draft: JobDraft {
                objective_id: objective.id.clone(),
                title: "Document evidence storage".into(),
                role: WorkflowRole::Builder,
                dependencies: Vec::new(),
                spec_revision: Some("evidence-spec-one".into()),
                instructions: "Document the evidence storage path.".into(),
                review_of: None,
            },
        },
    )? {
        WorkflowResponse::Job { job } => job,
        _ => return Err("Wrong response".into()),
    };
    workflow(
        &service,
        WorkflowCommand::ReadyJob {
            job_id: job.id.clone(),
        },
    )?;
    workflow(
        &service,
        WorkflowCommand::RecordSpec {
            spec: SpecRevision {
                id: "evidence-spec-two".into(),
                objective_id: objective.id.clone(),
                criteria: vec![AcceptanceCriterion {
                    id: "retrieval-path".into(),
                    requirement: "The evidence retrieval path is documented".into(),
                }],
                out_of_scope: Vec::new(),
                supersedes: Some("evidence-spec-one".into()),
            },
        },
    )?;
    assert!(
        workflow(
            &service,
            WorkflowCommand::ReadyJob {
                job_id: job.id.clone()
            }
        )
        .is_err()
    );
    let reworked = workflow(
        &service,
        WorkflowCommand::ReworkJob {
            job_id: job.id.clone(),
            reason: "Use the current retrieval criterion".into(),
        },
    )?;
    let WorkflowResponse::Job { job: reworked } = reworked else {
        return Err("Wrong response".into());
    };
    assert_eq!(
        reworked.draft.spec_revision.as_deref(),
        Some("evidence-spec-two")
    );
    assert!(matches!(reworked.state, JobState::Ready));
    Ok(())
}

#[test]
fn builder_acceptance_waits_for_a_distinct_breaker_task_and_its_evidence() -> Result<(), Failure> {
    let directory = Project::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    let objective = match workflow(
        &service,
        WorkflowCommand::CreateObjective {
            request: ObjectiveRequest {
                goal: "Document the service evidence storage and retrieval behavior".into(),
                project_path: directory.0.to_string_lossy().into_owned(),
                boundary: WorkBoundary::default(),
            },
        },
    )? {
        WorkflowResponse::Objective { objective } => objective,
        _ => return Err("Wrong response".into()),
    };
    let revision = "storage-spec";
    workflow(
        &service,
        WorkflowCommand::RecordSpec {
            spec: SpecRevision {
                id: revision.into(),
                objective_id: objective.id.clone(),
                criteria: vec![AcceptanceCriterion {
                    id: "evidence-path".into(),
                    requirement: "Evidence storage path is identified".into(),
                }],
                out_of_scope: Vec::new(),
                supersedes: None,
            },
        },
    )?;
    let builder = match workflow(
        &service,
        WorkflowCommand::CreateJob {
            draft: JobDraft {
                objective_id: objective.id.clone(),
                title: "Document evidence storage".into(),
                role: WorkflowRole::Builder,
                dependencies: Vec::new(),
                spec_revision: Some(revision.into()),
                instructions: "Write a concise storage-path report.".into(),
                review_of: None,
            },
        },
    )? {
        WorkflowResponse::Job { job } => job,
        _ => return Err("Wrong response".into()),
    };
    workflow(
        &service,
        WorkflowCommand::ReadyJob {
            job_id: builder.id.clone(),
        },
    )?;
    let builder_task = match workflow(
        &service,
        WorkflowCommand::StartJob {
            job_id: builder.id.clone(),
            agent_id: "specialist".into(),
        },
    )? {
        WorkflowResponse::Job { job } => job.owner_task_id.ok_or("Missing Builder task")?,
        _ => return Err("Wrong response".into()),
    };
    let builder_token = match dispatch(
        &service,
        TOKEN,
        Command::SessionCredential {
            task_id: builder_task.clone(),
        },
    )? {
        Response::Credential { token } => token,
        _ => return Err("Missing Builder credential".into()),
    };
    let artifact=match workflow_as(&service,&builder_token,WorkflowCommand::StoreArtifact{upload:ArtifactUpload{objective_id:objective.id.clone(),job_id:builder.id.clone(),title:"Storage path findings".into(),revision:revision.into(),source:"Builder output".into(),text:"Evidence is written to a content-addressed file under the service data directory.".into()}}){
        Ok(WorkflowResponse::Artifact{artifact})=>artifact,
        Err(_)=>return Err("Builder-scoped artifact storage failed".into()),
        _=>return Err("Wrong response".into()),
    };
    let builder_package = HandoffPackage {
        schema_version: HANDOFF_SCHEMA_VERSION,
        handoff_id: "builder-handoff".into(),
        objective_id: objective.id.clone(),
        job_id: builder.id.clone(),
        attempt: 1,
        run_id: service
            .snapshot()?
            .tasks
            .iter()
            .find(|task| task.id == builder_task)
            .ok_or("Missing task")?
            .run_id
            .as_str()
            .into(),
        producer: Participant {
            role: WorkflowRole::Builder,
            task_id: builder_task.clone(),
        },
        recipient: Participant {
            role: WorkflowRole::Chief,
            task_id: objective
                .chief_task_id
                .clone()
                .ok_or("Missing Chief task")?,
        },
        created_at: "2026-12-04T00:00:00Z".into(),
        spec: GoverningSpec::Defined {
            revision: revision.into(),
        },
        goal_scope: "Document evidence storage path".into(),
        boundary: objective.request.boundary.clone(),
        sources: Vec::new(),
        decisions: Vec::new(),
        artifacts: vec![artifact.clone()],
        criterion_proof: vec![CriterionProof::Verified {
            criterion_id: "evidence-path".into(),
            artifact: artifact.clone(),
            locator: "storage path paragraph".into(),
        }],
        verification: Vec::new(),
        open_questions: Vec::new(),
        blockers: Vec::new(),
        next_action: "Independent review".into(),
        stop_conditions: vec!["Do not publish without recorded approval".into()],
        outcome: HandoffOutcome::Submitted,
        supersedes: None,
    };
    workflow_as(
        &service,
        &builder_token,
        WorkflowCommand::SubmitHandoff {
            package: Box::new(builder_package),
        },
    )?;
    dispatch(
        &service,
        TOKEN,
        Command::FinishTask {
            task_id: builder_task.clone(),
            success: true,
            summary: "Builder report submitted".into(),
            revision: None,
        },
    )?;
    assert!(
        workflow(
            &service,
            WorkflowCommand::AcceptJob {
                job_id: builder.id.clone(),
                handoff_id: "builder-handoff".into()
            }
        )
        .is_err()
    );
    let breaker = match workflow(
        &service,
        WorkflowCommand::CreateJob {
            draft: JobDraft {
                objective_id: objective.id.clone(),
                title: "Review evidence storage report".into(),
                role: WorkflowRole::Breaker,
                dependencies: Vec::new(),
                spec_revision: Some(revision.into()),
                instructions: "Check the Builder report against the pinned criterion.".into(),
                review_of: Some(builder.id.clone()),
            },
        },
    )? {
        WorkflowResponse::Job { job } => job,
        _ => return Err("Wrong response".into()),
    };
    workflow(
        &service,
        WorkflowCommand::ReadyJob {
            job_id: breaker.id.clone(),
        },
    )?;
    let breaker_task = match workflow(
        &service,
        WorkflowCommand::StartJob {
            job_id: breaker.id.clone(),
            agent_id: "breaker".into(),
        },
    )? {
        WorkflowResponse::Job { job } => job.owner_task_id.ok_or("Missing Breaker task")?,
        _ => return Err("Wrong response".into()),
    };
    let breaker_token = match dispatch(
        &service,
        TOKEN,
        Command::SessionCredential {
            task_id: breaker_task.clone(),
        },
    )? {
        Response::Credential { token } => token,
        _ => return Err("Missing Breaker credential".into()),
    };
    let breaker_package = HandoffPackage {
        schema_version: HANDOFF_SCHEMA_VERSION,
        handoff_id: "breaker-handoff".into(),
        objective_id: objective.id.clone(),
        job_id: breaker.id.clone(),
        attempt: 1,
        run_id: service
            .snapshot()?
            .tasks
            .iter()
            .find(|task| task.id == breaker_task)
            .ok_or("Missing task")?
            .run_id
            .as_str()
            .into(),
        producer: Participant {
            role: WorkflowRole::Breaker,
            task_id: breaker_task.clone(),
        },
        recipient: Participant {
            role: WorkflowRole::Chief,
            task_id: objective
                .chief_task_id
                .clone()
                .ok_or("Missing Chief task")?,
        },
        created_at: "2026-12-04T00:01:00Z".into(),
        spec: GoverningSpec::Defined {
            revision: revision.into(),
        },
        goal_scope: "Independently verify the evidence storage criterion".into(),
        boundary: objective.request.boundary.clone(),
        sources: Vec::new(),
        decisions: Vec::new(),
        artifacts: vec![artifact.clone()],
        criterion_proof: vec![CriterionProof::Verified {
            criterion_id: "evidence-path".into(),
            artifact,
            locator: "storage path paragraph".into(),
        }],
        verification: Vec::new(),
        open_questions: Vec::new(),
        blockers: Vec::new(),
        next_action: "Return verdict to Chief".into(),
        stop_conditions: vec!["Do not publish without recorded approval".into()],
        outcome: HandoffOutcome::Submitted,
        supersedes: None,
    };
    workflow_as(
        &service,
        &breaker_token,
        WorkflowCommand::SubmitHandoff {
            package: Box::new(breaker_package),
        },
    )?;
    dispatch(
        &service,
        TOKEN,
        Command::FinishTask {
            task_id: breaker_task,
            success: true,
            summary: "Independent review submitted".into(),
            revision: None,
        },
    )?;
    let accepted = workflow(
        &service,
        WorkflowCommand::AcceptJob {
            job_id: builder.id,
            handoff_id: "builder-handoff".into(),
        },
    )?;
    let WorkflowResponse::Job { job } = accepted else {
        return Err("Wrong response".into());
    };
    assert!(
        matches!(job.state,JobState::Done{evidence_handoff_id} if evidence_handoff_id=="breaker-handoff")
    );
    assert!(matches!(
        workflow(&service, WorkflowCommand::GetJob { job_id: breaker.id })?,
        WorkflowResponse::Job {
            job: JobRecord {
                state: JobState::Done { .. },
                ..
            }
        }
    ));
    assert_ne!(builder_token, breaker_token);
    Ok(())
}
