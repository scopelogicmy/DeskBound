use deskbound_protocol::AgentRole;
use deskbound_protocol::application::*;
use deskbound_service::{Failure, Service};
use rusqlite::{Connection, params};
use std::path::{Path, PathBuf};
use std::process::Command as ProcessCommand;
use std::time::Duration;

const TOKEN: &str = "delivery-integration-administrator-token";

struct TemporaryDirectory {
    path: PathBuf,
}

impl TemporaryDirectory {
    fn new(label: &str) -> Result<Self, Failure> {
        let path = std::env::temp_dir().join(format!("deskbound-{label}-{}", new_id()));
        std::fs::create_dir_all(&path)?;
        Ok(Self { path })
    }
}

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct Repository {
    path: PathBuf,
}

impl Repository {
    fn create(label: &str) -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("deskbound-{label}-{}", new_id()));
        std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        git(&path, &["init", "-q"])?;
        git(&path, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
        std::fs::write(path.join("README.md"), b"base contents\n")
            .map_err(|error| error.to_string())?;
        git(&path, &["add", "-A"])?;
        git(
            &path,
            &[
                "-c",
                "user.name=DeskBound Delivery",
                "-c",
                "user.email=delivery@deskbound.invalid",
                "commit",
                "-q",
                "-m",
                "base",
            ],
        )?;
        Ok(Self { path })
    }

    fn head(&self) -> Result<String, String> {
        git_text(&self.path, &["rev-parse", "HEAD"])
    }

    fn commit(&self, name: &str, contents: &str) -> Result<String, String> {
        std::fs::write(self.path.join(name), contents).map_err(|error| error.to_string())?;
        git(&self.path, &["add", "-A"])?;
        git(
            &self.path,
            &[
                "-c",
                "user.name=DeskBound Delivery",
                "-c",
                "user.email=delivery@deskbound.invalid",
                "commit",
                "-q",
                "-m",
                name,
            ],
        )?;
        self.head()
    }
}

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn git(directory: &Path, arguments: &[&str]) -> Result<Vec<u8>, String> {
    let output = ProcessCommand::new("git")
        .args(arguments)
        .current_dir(directory)
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

fn git_text(directory: &Path, arguments: &[&str]) -> Result<String, String> {
    String::from_utf8(git(directory, arguments)?)
        .map(|text| text.trim().to_owned())
        .map_err(|error| error.to_string())
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn dispatch(service: &Service, token: &str, command: Command) -> Result<Response, String> {
    service
        .dispatch(
            token,
            Request {
                command_id: new_id(),
                command,
            },
        )
        .result
        .map_err(|error| error.message)
}

fn admin(service: &Service, command: Command) -> Result<Response, String> {
    dispatch(service, TOKEN, command)
}

fn scoped(service: &Service, token: &str, command: Command) -> Result<Response, String> {
    dispatch(service, token, command)
}

fn ok<T, E: std::fmt::Display>(result: Result<T, E>, context: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{context}: {error}"),
    }
}

fn delivery_started(response: Response) -> (DeliveryRecord, TaskRecord, String) {
    match response {
        Response::DeliveryStarted {
            delivery,
            task,
            token,
        } => (*delivery, *task, token),
        other => panic!("expected DeliveryStarted, got {other:?}"),
    }
}

fn delivery_record(response: Response) -> DeliveryRecord {
    match response {
        Response::Delivery { delivery } => *delivery,
        other => panic!("expected Delivery, got {other:?}"),
    }
}

fn start_delivery(
    service: &Service,
    repository: &Repository,
) -> (DeliveryRecord, TaskRecord, String) {
    let base = ok(repository.head(), "base revision");
    let response = ok(
        admin(
            service,
            Command::StartDelivery {
                spec: TaskSpec {
                    base_revision: Some(base),
                    agent_id: "planner".into(),
                    title: "Delivery plan".into(),
                    project_path: repository.path.to_string_lossy().into_owned(),
                    parent_task_id: None,
                    dependencies: Vec::new(),
                },
            },
        ),
        "start delivery",
    );
    delivery_started(response)
}

fn valid_plan() -> DeliveryPlan {
    DeliveryPlan {
        role_bindings: vec![
            DeliveryRoleBinding {
                role: AgentRole::Builder,
                agent_id: "builder".into(),
            },
            DeliveryRoleBinding {
                role: AgentRole::Reviewer,
                agent_id: "reviewer".into(),
            },
            DeliveryRoleBinding {
                role: AgentRole::Tester,
                agent_id: "tester".into(),
            },
        ],
        builders: vec![
            DeliveryBuildAssignment {
                id: "first".into(),
                title: "First assignment".into(),
                instructions: "Implement the first assignment.".into(),
                dependencies: Vec::new(),
            },
            DeliveryBuildAssignment {
                id: "second".into(),
                title: "Second assignment".into(),
                instructions: "Implement the second assignment.".into(),
                dependencies: vec!["first".into()],
            },
        ],
    }
}

fn submit_plan(
    service: &Service,
    planner: &TaskRecord,
    token: &str,
    plan: DeliveryPlan,
) -> DeliveryRecord {
    delivery_record(ok(
        scoped(
            service,
            token,
            Command::SubmitDeliveryPlan {
                planner_task_id: planner.id.clone(),
                plan,
            },
        ),
        "submit plan",
    ))
}

fn finish_task(
    service: &Service,
    token: &str,
    task_id: &str,
    success: bool,
    revision: Option<String>,
) -> Result<Response, String> {
    scoped(
        service,
        token,
        Command::FinishTask {
            task_id: task_id.into(),
            success,
            summary: if success {
                "completed".into()
            } else {
                "failed".into()
            },
            revision,
        },
    )
}

fn credential(service: &Service, task_id: &str) -> String {
    match ok(
        admin(
            service,
            Command::SessionCredential {
                task_id: task_id.into(),
            },
        ),
        "task credential",
    ) {
        Response::Credential { token } => token,
        other => panic!("expected Credential, got {other:?}"),
    }
}

fn snapshot_delivery(service: &Service, planner_task_id: &str) -> DeliveryRecord {
    let snapshot = ok(service.snapshot(), "snapshot");
    snapshot
        .deliveries
        .into_iter()
        .find(|delivery| delivery.planner_task_id == planner_task_id)
        .unwrap_or_else(|| panic!("delivery {planner_task_id} is missing"))
}

fn snapshot_task(service: &Service, task_id: &str) -> TaskRecord {
    let snapshot = ok(service.snapshot(), "snapshot");
    snapshot
        .tasks
        .into_iter()
        .find(|task| task.id == task_id)
        .unwrap_or_else(|| panic!("task {task_id} is missing"))
}

fn delivery_tasks(service: &Service, planner_task_id: &str) -> Vec<TaskRecord> {
    ok(service.snapshot(), "snapshot")
        .tasks
        .into_iter()
        .filter(|task| {
            task.delivery
                .as_ref()
                .is_some_and(|link| link.planner_task_id == planner_task_id)
        })
        .collect()
}

fn approved_builders(service: &Service, planner_task_id: &str) -> Vec<TaskRecord> {
    delivery_tasks(service, planner_task_id)
        .into_iter()
        .filter(|task| {
            task.delivery
                .as_ref()
                .is_some_and(|link| link.role == AgentRole::Builder)
        })
        .collect()
}

fn review_tasks(service: &Service, planner_task_id: &str) -> (TaskRecord, TaskRecord) {
    let tasks = delivery_tasks(service, planner_task_id);
    let reviewer = tasks
        .iter()
        .find(|task| {
            task.delivery
                .as_ref()
                .is_some_and(|link| link.role == AgentRole::Reviewer)
        })
        .cloned()
        .unwrap_or_else(|| panic!("reviewer task is missing"));
    let tester = tasks
        .iter()
        .find(|task| {
            task.delivery
                .as_ref()
                .is_some_and(|link| link.role == AgentRole::Tester)
        })
        .cloned()
        .unwrap_or_else(|| panic!("tester task is missing"));
    (reviewer, tester)
}

fn plan_hash(delivery: &DeliveryRecord) -> String {
    match &delivery.state {
        DeliveryState::AwaitingPlanApproval { plan } => plan.hash.clone(),
        other => panic!("expected AwaitingPlanApproval, got {other:?}"),
    }
}

fn awaiting_plan(service: &Service, planner: &TaskRecord, token: &str) -> DeliveryRecord {
    submit_plan(service, planner, token, valid_plan());
    ok(
        finish_task(service, token, &planner.id, true, None),
        "finish planner",
    );
    snapshot_delivery(service, &planner.id)
}

fn approve(service: &Service, planner: &TaskRecord, expected_plan_hash: &str) -> DeliveryRecord {
    delivery_record(ok(
        admin(
            service,
            Command::ApprovePlan {
                planner_task_id: planner.id.clone(),
                expected_plan_hash: expected_plan_hash.into(),
            },
        ),
        "approve plan",
    ))
}

fn building(
    service: &Service,
    repository: &Repository,
) -> (DeliveryRecord, TaskRecord, String, String) {
    let (_delivery, planner, planner_token) = start_delivery(service, repository);
    let awaiting = awaiting_plan(service, &planner, &planner_token);
    let hash = plan_hash(&awaiting);
    let approved = approve(service, &planner, &hash);
    let base = ok(repository.head(), "base revision");
    (approved, planner, planner_token, base)
}

fn integrating(
    service: &Service,
    repository: &Repository,
    candidate: &str,
) -> (DeliveryRecord, TaskRecord, String, String) {
    let (approved, planner, planner_token, base) = building(service, repository);
    let _ = approved;
    for builder in approved_builders(service, &planner.id) {
        let token = credential(service, &builder.id);
        ok(
            finish_task(service, &token, &builder.id, true, Some(candidate.into())),
            "finish builder",
        );
    }
    let delivery = snapshot_delivery(service, &planner.id);
    assert!(matches!(delivery.state, DeliveryState::Integrating { .. }));
    (delivery, planner, planner_token, base)
}

fn reviewing(
    service: &Service,
    repository: &Repository,
    candidate: &str,
) -> (DeliveryRecord, TaskRecord, String, String) {
    let (delivery, planner, planner_token, base) = integrating(service, repository, candidate);
    let DeliveryState::Integrating { attempt, .. } = delivery.state else {
        panic!("expected Integrating");
    };
    let reviewed = delivery_record(ok(
        admin(
            service,
            Command::CompleteDeliveryIntegration {
                planner_task_id: planner.id.clone(),
                attempt,
                worktree: "test-worktree".into(),
                candidate_revision: CandidateRevision::parse(candidate.into())
                    .unwrap_or_else(|error| panic!("candidate: {error}")),
            },
        ),
        "complete integration",
    ));
    assert!(matches!(reviewed.state, DeliveryState::Reviewing { .. }));
    (reviewed, planner, planner_token, base)
}

fn insert_verification(
    directory: &Path,
    task: &TaskRecord,
    candidate: &str,
    exit_code: i32,
) -> String {
    let database = Connection::open(directory.join("deskbound.sqlite"))
        .unwrap_or_else(|error| panic!("open database: {error}"));
    database
        .busy_timeout(Duration::from_secs(5))
        .unwrap_or_else(|error| panic!("busy timeout: {error}"));
    let id = new_id();
    database
        .execute(
            "INSERT INTO verification_runs(
                id,task_id,run_id,candidate_revision,program,arguments,working_directory,
                state,exit_code,output_path,total_bytes,created_sequence
            ) VALUES(?1,?2,?3,?4,'test','[]','.', 'completed',?5,'.',0,1)",
            params![id, task.id, task.run_id.as_str(), candidate, exit_code],
        )
        .unwrap_or_else(|error| panic!("insert verification: {error}"));
    id
}

fn pending_effects(directory: &Path, planner_task_id: &str) -> i64 {
    let database = Connection::open(directory.join("deskbound.sqlite"))
        .unwrap_or_else(|error| panic!("open database: {error}"));
    database
        .query_row(
            "SELECT count(*) FROM delivery_effects WHERE planner_task_id=?1 AND kind='integrate' AND state='pending'",
            [planner_task_id],
            |row| row.get(0),
        )
        .unwrap_or_else(|error| panic!("count effects: {error}"))
}

#[test]
fn start_delivery_creates_planner_scope_and_rejects_invalid_specs() {
    let directory = ok(TemporaryDirectory::new("delivery-start"), "temp directory");
    let repository = ok(Repository::create("delivery-start-repo"), "repository");
    let service = ok(Service::open(&directory.path, TOKEN.into()), "service");
    let base = ok(repository.head(), "base revision");

    let (delivery, planner, token) = start_delivery(&service, &repository);
    assert!(matches!(
        delivery.state,
        DeliveryState::Planning { plan: None }
    ));
    assert_eq!(planner.state, TaskState::Queued);
    assert_eq!(planner.spec.base_revision.as_deref(), Some(base.as_str()));
    assert!(!token.is_empty());
    assert_eq!(credential(&service, &planner.id), token);
    let scoped_snapshot = ok(
        scoped(&service, &token, Command::Snapshot),
        "scoped snapshot",
    );
    assert!(matches!(scoped_snapshot, Response::Snapshot { .. }));

    let invalid_specs = [
        TaskSpec {
            base_revision: Some("not-a-sha".into()),
            agent_id: "planner".into(),
            title: "Invalid base".into(),
            project_path: repository.path.to_string_lossy().into_owned(),
            parent_task_id: None,
            dependencies: Vec::new(),
        },
        TaskSpec {
            base_revision: Some(base.clone()),
            agent_id: "missing".into(),
            title: "Unknown agent".into(),
            project_path: repository.path.to_string_lossy().into_owned(),
            parent_task_id: None,
            dependencies: Vec::new(),
        },
        TaskSpec {
            base_revision: Some(base.clone()),
            agent_id: "builder".into(),
            title: "Wrong role".into(),
            project_path: repository.path.to_string_lossy().into_owned(),
            parent_task_id: None,
            dependencies: Vec::new(),
        },
        TaskSpec {
            base_revision: Some(base),
            agent_id: "planner".into(),
            title: "Missing project".into(),
            project_path: repository
                .path
                .join("missing")
                .to_string_lossy()
                .into_owned(),
            parent_task_id: None,
            dependencies: Vec::new(),
        },
    ];
    for spec in invalid_specs {
        assert!(admin(&service, Command::StartDelivery { spec }).is_err());
    }
}

#[test]
fn plan_validation_rejects_invalid_plans() {
    let directory = ok(TemporaryDirectory::new("delivery-plan"), "temp directory");
    let repository = ok(Repository::create("delivery-plan-repo"), "repository");
    let service = ok(Service::open(&directory.path, TOKEN.into()), "service");
    let (_delivery, planner, token) = start_delivery(&service, &repository);

    let valid = submit_plan(&service, &planner, &token, valid_plan());
    assert!(matches!(
        valid.state,
        DeliveryState::Planning { plan: Some(_) }
    ));

    let mut missing_role = valid_plan();
    missing_role.role_bindings.pop();
    let mut duplicate_role = valid_plan();
    duplicate_role.role_bindings = vec![
        DeliveryRoleBinding {
            role: AgentRole::Builder,
            agent_id: "builder".into(),
        },
        DeliveryRoleBinding {
            role: AgentRole::Builder,
            agent_id: "builder".into(),
        },
        DeliveryRoleBinding {
            role: AgentRole::Reviewer,
            agent_id: "reviewer".into(),
        },
    ];
    let mut planner_binding = valid_plan();
    planner_binding.role_bindings[0] = DeliveryRoleBinding {
        role: AgentRole::Planner,
        agent_id: "planner".into(),
    };
    let mut duplicate_builder = valid_plan();
    duplicate_builder.builders[1].id = "first".into();
    let mut unknown_dependency = valid_plan();
    unknown_dependency.builders[0]
        .dependencies
        .push("missing".into());
    let mut cyclic = valid_plan();
    cyclic.builders[0].dependencies.push("second".into());
    let mut too_many = valid_plan();
    too_many.builders = (0..33)
        .map(|index| DeliveryBuildAssignment {
            id: format!("builder-{index}"),
            title: format!("Builder {index}"),
            instructions: String::new(),
            dependencies: Vec::new(),
        })
        .collect();
    let mut oversized = valid_plan();
    oversized.builders[0].instructions = "x".repeat(MAXIMUM_DELIVERY_PLAN_BYTES + 1);
    let mut unknown_agent = valid_plan();
    unknown_agent.role_bindings[0].agent_id = "missing".into();

    for plan in [
        missing_role,
        duplicate_role,
        planner_binding,
        duplicate_builder,
        unknown_dependency,
        cyclic,
        too_many,
        oversized,
        unknown_agent,
    ] {
        assert!(
            scoped(
                &service,
                &token,
                Command::SubmitDeliveryPlan {
                    planner_task_id: planner.id.clone(),
                    plan,
                },
            )
            .is_err()
        );
    }

    let still_valid = snapshot_delivery(&service, &planner.id);
    assert!(matches!(
        still_valid.state,
        DeliveryState::Planning { plan: Some(_) }
    ));
}

#[test]
fn planner_completion_and_approval_create_builder_tasks_once() {
    let directory = ok(
        TemporaryDirectory::new("delivery-approval"),
        "temp directory",
    );
    let repository = ok(Repository::create("delivery-approval-repo"), "repository");
    let service = ok(Service::open(&directory.path, TOKEN.into()), "service");
    let (_delivery, planner, token) = start_delivery(&service, &repository);

    let awaiting = awaiting_plan(&service, &planner, &token);
    assert!(matches!(
        awaiting.state,
        DeliveryState::AwaitingPlanApproval { .. }
    ));
    let hash = plan_hash(&awaiting);

    assert!(
        admin(
            &service,
            Command::ApprovePlan {
                planner_task_id: planner.id.clone(),
                expected_plan_hash: "stale".into(),
            },
        )
        .is_err()
    );

    let approved = approve(&service, &planner, &hash);
    assert!(matches!(approved.state, DeliveryState::Building { .. }));
    let builders = approved_builders(&service, &planner.id);
    assert_eq!(builders.len(), 2);
    let first = builders
        .iter()
        .find(|task| {
            task.delivery
                .as_ref()
                .and_then(|link| link.assignment_id.as_deref())
                == Some("first")
        })
        .cloned()
        .unwrap_or_else(|| panic!("first builder is missing"));
    let second = builders
        .iter()
        .find(|task| {
            task.delivery
                .as_ref()
                .and_then(|link| link.assignment_id.as_deref())
                == Some("second")
        })
        .cloned()
        .unwrap_or_else(|| panic!("second builder is missing"));
    assert_eq!(second.spec.dependencies, vec![first.id.clone()]);
    assert_eq!(
        second.spec.parent_task_id.as_deref(),
        Some(planner.id.as_str())
    );
    assert_eq!(
        second.spec.base_revision.as_deref(),
        Some(
            repository
                .head()
                .unwrap_or_else(|error| panic!("{error}"))
                .as_str()
        )
    );
    assert!(!credential(&service, &first.id).is_empty());

    let repeated = approve(&service, &planner, &hash);
    assert!(matches!(repeated.state, DeliveryState::Building { .. }));
    assert_eq!(approved_builders(&service, &planner.id).len(), 2);

    let (failed_delivery, failed_planner, failed_token) = start_delivery(&service, &repository);
    let _ = failed_delivery;
    ok(
        finish_task(&service, &failed_token, &failed_planner.id, true, None),
        "finish planner without plan",
    );
    let failed = snapshot_delivery(&service, &failed_planner.id);
    assert!(matches!(failed.state, DeliveryState::Failed { .. }));
}

#[test]
fn builders_produce_integrating_effect_and_review_tasks() {
    let directory = ok(
        TemporaryDirectory::new("delivery-integrating"),
        "temp directory",
    );
    let repository = ok(
        Repository::create("delivery-integrating-repo"),
        "repository",
    );
    let service = ok(Service::open(&directory.path, TOKEN.into()), "service");
    let base = ok(repository.head(), "base revision");
    let candidate = ok(
        repository.commit("candidate.txt", "candidate\n"),
        "candidate",
    );

    let (delivery, planner, _planner_token, _base) = integrating(&service, &repository, &candidate);
    let DeliveryState::Integrating {
        attempt,
        builder_revisions,
        ..
    } = delivery.state.clone()
    else {
        panic!("expected Integrating");
    };
    assert_eq!(attempt, 0);
    assert_eq!(builder_revisions.len(), 2);
    assert_eq!(pending_effects(&directory.path, &planner.id), 1);

    let reviewed = delivery_record(ok(
        admin(
            &service,
            Command::CompleteDeliveryIntegration {
                planner_task_id: planner.id.clone(),
                attempt,
                worktree: "test-worktree".into(),
                candidate_revision: CandidateRevision::parse(candidate.clone())
                    .unwrap_or_else(|error| panic!("{error}")),
            },
        ),
        "complete integration",
    ));
    assert!(matches!(reviewed.state, DeliveryState::Reviewing { .. }));
    let (reviewer, tester) = review_tasks(&service, &planner.id);
    assert_eq!(
        reviewer.delivery.as_ref().map(|link| link.role),
        Some(AgentRole::Reviewer)
    );
    assert_eq!(
        tester.delivery.as_ref().map(|link| link.role),
        Some(AgentRole::Tester)
    );
    assert_eq!(
        reviewer.spec.base_revision.as_deref(),
        Some(candidate.as_str())
    );
    assert!(!credential(&service, &reviewer.id).is_empty());
    assert!(!credential(&service, &tester.id).is_empty());
    let _ = base;
}

#[test]
fn evidence_validation_and_human_acceptance() {
    let directory = ok(
        TemporaryDirectory::new("delivery-evidence"),
        "temp directory",
    );
    let repository = ok(Repository::create("delivery-evidence-repo"), "repository");
    let service = ok(Service::open(&directory.path, TOKEN.into()), "service");
    let base = ok(repository.head(), "base");
    let candidate = ok(
        repository.commit("candidate.txt", "candidate\n"),
        "candidate",
    );
    let (_reviewed, planner, _planner_token, _base) = reviewing(&service, &repository, &candidate);
    let (reviewer, tester) = review_tasks(&service, &planner.id);
    let reviewer_token = credential(&service, &reviewer.id);
    let tester_token = credential(&service, &tester.id);

    // These rows are inserted directly to exercise evidence validation, not the runner.
    let passing = insert_verification(&directory.path, &tester, &candidate, 0);
    let failing = insert_verification(&directory.path, &tester, &candidate, 1);
    let wrong_candidate = insert_verification(&directory.path, &tester, &base, 0);

    let revision =
        CandidateRevision::parse(candidate.clone()).unwrap_or_else(|error| panic!("{error}"));
    for (index, submission) in [
        DeliveryEvidenceSubmission::Test {
            outcome: TestOutcome::Passed,
            verification_ids: vec![failing.clone()],
        },
        DeliveryEvidenceSubmission::Test {
            outcome: TestOutcome::Failed,
            verification_ids: vec![passing.clone()],
        },
        DeliveryEvidenceSubmission::Test {
            outcome: TestOutcome::Passed,
            verification_ids: vec![wrong_candidate.clone()],
        },
        DeliveryEvidenceSubmission::Test {
            outcome: TestOutcome::Passed,
            verification_ids: Vec::new(),
        },
    ]
    .into_iter()
    .enumerate()
    {
        let result = scoped(
            &service,
            &tester_token,
            Command::SubmitDeliveryEvidence {
                task_id: tester.id.clone(),
                candidate_revision: revision.clone(),
                submission,
            },
        );
        assert!(
            result.is_err(),
            "invalid submission {index} unexpectedly succeeded: {result:?}"
        );
    }

    let review = DeliveryEvidenceSubmission::Review {
        decision: ReviewDecision::Approve,
        findings: Vec::new(),
    };
    let test = DeliveryEvidenceSubmission::Test {
        outcome: TestOutcome::Passed,
        verification_ids: vec![passing],
    };
    let reviewed = delivery_record(ok(
        scoped(
            &service,
            &reviewer_token,
            Command::SubmitDeliveryEvidence {
                task_id: reviewer.id.clone(),
                candidate_revision: revision.clone(),
                submission: review,
            },
        ),
        "review evidence",
    ));
    assert_eq!(reviewed.evidence.len(), 1);
    let tested = delivery_record(ok(
        scoped(
            &service,
            &tester_token,
            Command::SubmitDeliveryEvidence {
                task_id: tester.id.clone(),
                candidate_revision: revision.clone(),
                submission: test,
            },
        ),
        "test evidence",
    ));
    assert_eq!(tested.evidence.len(), 2);

    ok(
        scoped(
            &service,
            &reviewer_token,
            Command::ReportMessage {
                task_id: reviewer.id.clone(),
                message_id: new_id(),
                kind: MessageKind::User,
                text: "I approve this without evidence".into(),
                append: false,
            },
        ),
        "forged review prose",
    );
    ok(
        finish_task(&service, &reviewer_token, &reviewer.id, true, None),
        "finish reviewer",
    );
    let after_reviewer = snapshot_delivery(&service, &planner.id);
    assert!(matches!(
        after_reviewer.state,
        DeliveryState::Reviewing { .. }
    ));

    ok(
        finish_task(&service, &tester_token, &tester.id, true, None),
        "finish tester",
    );
    let awaiting = snapshot_delivery(&service, &planner.id);
    assert!(matches!(
        awaiting.state,
        DeliveryState::AwaitingHumanAcceptance { .. }
    ));

    let stale = admin(
        &service,
        Command::AcceptDelivery {
            planner_task_id: planner.id.clone(),
            expected_revision: CandidateRevision::parse(base.clone())
                .unwrap_or_else(|error| panic!("{error}")),
        },
    );
    assert!(matches!(
        stale,
        Ok(Response::DeliveryConflict {
            conflict: DeliveryConflict::StaleCandidate
        })
    ));

    let accepted = delivery_record(ok(
        admin(
            &service,
            Command::AcceptDelivery {
                planner_task_id: planner.id.clone(),
                expected_revision: revision.clone(),
            },
        ),
        "accept delivery",
    ));
    assert!(matches!(accepted.state, DeliveryState::Accepted { .. }));
    assert!(accepted.acceptance.is_some());

    let duplicate = delivery_record(ok(
        admin(
            &service,
            Command::AcceptDelivery {
                planner_task_id: planner.id.clone(),
                expected_revision: revision.clone(),
            },
        ),
        "duplicate acceptance",
    ));
    assert!(matches!(duplicate.state, DeliveryState::Accepted { .. }));

    let wrong = admin(
        &service,
        Command::AcceptDelivery {
            planner_task_id: planner.id.clone(),
            expected_revision: CandidateRevision::parse(base.clone())
                .unwrap_or_else(|error| panic!("{error}")),
        },
    );
    assert!(matches!(
        wrong,
        Ok(Response::DeliveryConflict {
            conflict: DeliveryConflict::StaleCandidate
        })
    ));
}

#[test]
fn forged_prose_cannot_satisfy_acceptance_gate() {
    let directory = ok(TemporaryDirectory::new("delivery-forged"), "temp directory");
    let repository = ok(Repository::create("delivery-forged-repo"), "repository");
    let service = ok(Service::open(&directory.path, TOKEN.into()), "service");
    let candidate = ok(
        repository.commit("candidate.txt", "candidate\n"),
        "candidate",
    );
    let (_reviewed, planner, _planner_token, _base) = reviewing(&service, &repository, &candidate);
    let (reviewer, tester) = review_tasks(&service, &planner.id);
    let reviewer_token = credential(&service, &reviewer.id);
    let tester_token = credential(&service, &tester.id);

    ok(
        scoped(
            &service,
            &reviewer_token,
            Command::ReportMessage {
                task_id: reviewer.id.clone(),
                message_id: new_id(),
                kind: MessageKind::User,
                text: "Approved".into(),
                append: false,
            },
        ),
        "forged review",
    );
    ok(
        scoped(
            &service,
            &tester_token,
            Command::ReportMessage {
                task_id: tester.id.clone(),
                message_id: new_id(),
                kind: MessageKind::User,
                text: "Passed".into(),
                append: false,
            },
        ),
        "forged test",
    );
    ok(
        finish_task(&service, &reviewer_token, &reviewer.id, true, None),
        "finish reviewer",
    );
    ok(
        finish_task(&service, &tester_token, &tester.id, true, None),
        "finish tester",
    );
    let delivery = snapshot_delivery(&service, &planner.id);
    assert!(matches!(delivery.state, DeliveryState::Reviewing { .. }));
    let rejected = admin(
        &service,
        Command::AcceptDelivery {
            planner_task_id: planner.id.clone(),
            expected_revision: CandidateRevision::parse(candidate)
                .unwrap_or_else(|error| panic!("{error}")),
        },
    );
    assert!(matches!(
        rejected,
        Ok(Response::DeliveryConflict {
            conflict: DeliveryConflict::StateChanged { .. }
        })
    ));
}

#[test]
fn correction_creates_attempt_one_then_exhausts_after_second_correction() {
    let directory = ok(
        TemporaryDirectory::new("delivery-correction"),
        "temp directory",
    );
    let repository = ok(Repository::create("delivery-correction-repo"), "repository");
    let service = ok(Service::open(&directory.path, TOKEN.into()), "service");
    let candidate = ok(
        repository.commit("candidate.txt", "candidate\n"),
        "candidate",
    );
    let (_reviewed, planner, _planner_token, _base) = reviewing(&service, &repository, &candidate);
    let (reviewer, tester) = review_tasks(&service, &planner.id);
    let reviewer_token = credential(&service, &reviewer.id);
    let tester_token = credential(&service, &tester.id);
    let failing = insert_verification(&directory.path, &tester, &candidate, 1);
    let revision =
        CandidateRevision::parse(candidate.clone()).unwrap_or_else(|error| panic!("{error}"));

    ok(
        scoped(
            &service,
            &reviewer_token,
            Command::SubmitDeliveryEvidence {
                task_id: reviewer.id.clone(),
                candidate_revision: revision.clone(),
                submission: DeliveryEvidenceSubmission::Review {
                    decision: ReviewDecision::RequestCorrection,
                    findings: vec![ReviewFinding {
                        file: Some("src/lib.rs".into()),
                        line: Some(7),
                        detail: "The correction is needed".into(),
                    }],
                },
            },
        ),
        "review correction",
    );
    ok(
        scoped(
            &service,
            &tester_token,
            Command::SubmitDeliveryEvidence {
                task_id: tester.id.clone(),
                candidate_revision: revision,
                submission: DeliveryEvidenceSubmission::Test {
                    outcome: TestOutcome::Failed,
                    verification_ids: vec![failing.clone()],
                },
            },
        ),
        "test correction",
    );
    ok(
        finish_task(&service, &reviewer_token, &reviewer.id, true, None),
        "finish reviewer",
    );
    let after_reviewer = snapshot_delivery(&service, &planner.id);
    assert!(matches!(
        after_reviewer.state,
        DeliveryState::Reviewing { .. }
    ));
    ok(
        finish_task(&service, &tester_token, &tester.id, true, None),
        "finish tester",
    );

    let corrected = snapshot_delivery(&service, &planner.id);
    let DeliveryState::Building {
        prior_candidate,
        attempt,
        ..
    } = corrected.state.clone()
    else {
        panic!("expected correction Building");
    };
    assert_eq!(attempt, 1);
    assert_eq!(
        prior_candidate.as_ref().map(|value| value.as_str()),
        Some(candidate.as_str())
    );
    let attempt_one_builders: Vec<_> = approved_builders(&service, &planner.id)
        .into_iter()
        .filter(|task| task.delivery.as_ref().is_some_and(|link| link.attempt == 1))
        .collect();
    assert_eq!(attempt_one_builders.len(), 2);
    assert!(
        attempt_one_builders
            .iter()
            .all(|task| { task.spec.base_revision.as_deref() == Some(candidate.as_str()) })
    );
    let first = attempt_one_builders
        .iter()
        .find(|task| {
            task.delivery
                .as_ref()
                .and_then(|link| link.assignment_id.as_deref())
                == Some("first")
        })
        .cloned()
        .unwrap_or_else(|| panic!("first correction builder is missing"));
    let second = attempt_one_builders
        .iter()
        .find(|task| {
            task.delivery
                .as_ref()
                .and_then(|link| link.assignment_id.as_deref())
                == Some("second")
        })
        .cloned()
        .unwrap_or_else(|| panic!("second correction builder is missing"));
    assert_eq!(second.spec.dependencies, vec![first.id.clone()]);
    let messages = ok(
        admin(
            &service,
            Command::ReadThread {
                thread_id: first.thread_id.clone(),
                before: None,
                limit: 20,
                search: String::new(),
            },
        ),
        "read correction thread",
    );
    let text = match messages {
        Response::Messages { messages, .. } => messages
            .into_iter()
            .map(|message| message.text)
            .collect::<Vec<_>>()
            .join("\n"),
        other => panic!("expected Messages, got {other:?}"),
    };
    assert!(text.contains("The correction is needed"));
    assert!(text.contains(&failing));

    let candidate_two = ok(
        repository.commit("candidate-two.txt", "candidate two\n"),
        "candidate two",
    );
    for builder in attempt_one_builders {
        let token = credential(&service, &builder.id);
        ok(
            finish_task(
                &service,
                &token,
                &builder.id,
                true,
                Some(candidate_two.clone()),
            ),
            "finish correction builder",
        );
    }
    let integrated = snapshot_delivery(&service, &planner.id);
    let DeliveryState::Integrating { attempt, .. } = integrated.state else {
        panic!("expected correction Integrating");
    };
    assert_eq!(attempt, 1);
    let reviewed = delivery_record(ok(
        admin(
            &service,
            Command::CompleteDeliveryIntegration {
                planner_task_id: planner.id.clone(),
                attempt,
                worktree: "test-worktree".into(),
                candidate_revision: CandidateRevision::parse(candidate_two.clone())
                    .unwrap_or_else(|error| panic!("{error}")),
            },
        ),
        "complete correction integration",
    ));
    assert!(matches!(reviewed.state, DeliveryState::Reviewing { .. }));
    let tasks = delivery_tasks(&service, &planner.id);
    let reviewer_two = tasks
        .iter()
        .find(|task| {
            task.delivery
                .as_ref()
                .is_some_and(|link| link.role == AgentRole::Reviewer && link.attempt == 1)
        })
        .cloned()
        .unwrap_or_else(|| panic!("second reviewer is missing"));
    let tester_two = tasks
        .iter()
        .find(|task| {
            task.delivery
                .as_ref()
                .is_some_and(|link| link.role == AgentRole::Tester && link.attempt == 1)
        })
        .cloned()
        .unwrap_or_else(|| panic!("second tester is missing"));
    let reviewer_two_token = credential(&service, &reviewer_two.id);
    let tester_two_token = credential(&service, &tester_two.id);
    let failing_two = insert_verification(&directory.path, &tester_two, &candidate_two, 1);
    let revision_two =
        CandidateRevision::parse(candidate_two.clone()).unwrap_or_else(|error| panic!("{error}"));
    ok(
        scoped(
            &service,
            &reviewer_two_token,
            Command::SubmitDeliveryEvidence {
                task_id: reviewer_two.id.clone(),
                candidate_revision: revision_two.clone(),
                submission: DeliveryEvidenceSubmission::Review {
                    decision: ReviewDecision::RequestCorrection,
                    findings: vec![ReviewFinding {
                        file: Some("src/lib.rs".into()),
                        line: Some(9),
                        detail: "Still failing".into(),
                    }],
                },
            },
        ),
        "second review correction",
    );
    ok(
        scoped(
            &service,
            &tester_two_token,
            Command::SubmitDeliveryEvidence {
                task_id: tester_two.id.clone(),
                candidate_revision: revision_two,
                submission: DeliveryEvidenceSubmission::Test {
                    outcome: TestOutcome::Failed,
                    verification_ids: vec![failing_two],
                },
            },
        ),
        "second test correction",
    );
    ok(
        finish_task(&service, &reviewer_two_token, &reviewer_two.id, true, None),
        "finish second reviewer",
    );
    ok(
        finish_task(&service, &tester_two_token, &tester_two.id, true, None),
        "finish second tester",
    );
    let second_correction = snapshot_delivery(&service, &planner.id);
    let DeliveryState::Building {
        attempt,
        prior_candidate,
        ..
    } = second_correction.state.clone()
    else {
        panic!("expected second correction Building");
    };
    assert_eq!(attempt, 2);
    assert_eq!(
        prior_candidate.as_ref().map(|value| value.as_str()),
        Some(candidate_two.as_str())
    );

    let attempt_two_builders: Vec<_> = approved_builders(&service, &planner.id)
        .into_iter()
        .filter(|task| task.delivery.as_ref().is_some_and(|link| link.attempt == 2))
        .collect();
    assert_eq!(attempt_two_builders.len(), 2);
    let candidate_three = ok(
        repository.commit("candidate-three.txt", "candidate three\n"),
        "candidate three",
    );
    for builder in attempt_two_builders {
        let token = credential(&service, &builder.id);
        ok(
            finish_task(
                &service,
                &token,
                &builder.id,
                true,
                Some(candidate_three.clone()),
            ),
            "finish second correction builder",
        );
    }
    let integrated_three = snapshot_delivery(&service, &planner.id);
    let DeliveryState::Integrating { attempt, .. } = integrated_three.state else {
        panic!("expected second correction Integrating");
    };
    assert_eq!(attempt, 2);
    let reviewed_three = delivery_record(ok(
        admin(
            &service,
            Command::CompleteDeliveryIntegration {
                planner_task_id: planner.id.clone(),
                attempt,
                worktree: "test-worktree".into(),
                candidate_revision: CandidateRevision::parse(candidate_three.clone())
                    .unwrap_or_else(|error| panic!("{error}")),
            },
        ),
        "complete second correction integration",
    ));
    assert!(matches!(
        reviewed_three.state,
        DeliveryState::Reviewing { .. }
    ));
    let tasks = delivery_tasks(&service, &planner.id);
    let reviewer_three = tasks
        .iter()
        .find(|task| {
            task.delivery
                .as_ref()
                .is_some_and(|link| link.role == AgentRole::Reviewer && link.attempt == 2)
        })
        .cloned()
        .unwrap_or_else(|| panic!("third reviewer is missing"));
    let tester_three = tasks
        .iter()
        .find(|task| {
            task.delivery
                .as_ref()
                .is_some_and(|link| link.role == AgentRole::Tester && link.attempt == 2)
        })
        .cloned()
        .unwrap_or_else(|| panic!("third tester is missing"));
    let reviewer_three_token = credential(&service, &reviewer_three.id);
    let tester_three_token = credential(&service, &tester_three.id);
    let failing_three = insert_verification(&directory.path, &tester_three, &candidate_three, 1);
    let revision_three =
        CandidateRevision::parse(candidate_three).unwrap_or_else(|error| panic!("{error}"));
    ok(
        scoped(
            &service,
            &reviewer_three_token,
            Command::SubmitDeliveryEvidence {
                task_id: reviewer_three.id.clone(),
                candidate_revision: revision_three.clone(),
                submission: DeliveryEvidenceSubmission::Review {
                    decision: ReviewDecision::RequestCorrection,
                    findings: vec![ReviewFinding {
                        file: Some("src/lib.rs".into()),
                        line: Some(11),
                        detail: "Correction exhausted".into(),
                    }],
                },
            },
        ),
        "third review correction",
    );
    ok(
        scoped(
            &service,
            &tester_three_token,
            Command::SubmitDeliveryEvidence {
                task_id: tester_three.id.clone(),
                candidate_revision: revision_three,
                submission: DeliveryEvidenceSubmission::Test {
                    outcome: TestOutcome::Failed,
                    verification_ids: vec![failing_three],
                },
            },
        ),
        "third test correction",
    );
    ok(
        finish_task(
            &service,
            &reviewer_three_token,
            &reviewer_three.id,
            true,
            None,
        ),
        "finish third reviewer",
    );
    ok(
        finish_task(&service, &tester_three_token, &tester_three.id, true, None),
        "finish third tester",
    );
    let failed = snapshot_delivery(&service, &planner.id);
    assert!(matches!(failed.state, DeliveryState::Failed { .. }));
    assert!(failed.evidence.iter().any(|evidence| {
        evidence.role == AgentRole::Reviewer && evidence.candidate_revision.as_str() == candidate
    }));
}

#[test]
fn restart_preserves_delivery_state_and_credentials() {
    let directory = ok(
        TemporaryDirectory::new("delivery-restart"),
        "temp directory",
    );
    let repository = ok(Repository::create("delivery-restart-repo"), "repository");
    let candidate = ok(
        repository.commit("candidate.txt", "candidate\n"),
        "candidate",
    );
    let planner_id;
    let builder_id;
    let builder_token;
    {
        let service = ok(Service::open(&directory.path, TOKEN.into()), "service");
        let (_reviewed, planner, _planner_token, _base) =
            reviewing(&service, &repository, &candidate);
        planner_id = planner.id.clone();
        let builder = approved_builders(&service, &planner.id)
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("builder is missing"));
        builder_id = builder.id.clone();
        builder_token = credential(&service, &builder.id);
    }
    let service = ok(
        Service::open(&directory.path, TOKEN.into()),
        "reopened service",
    );
    let delivery = snapshot_delivery(&service, &planner_id);
    assert!(matches!(delivery.state, DeliveryState::Reviewing { .. }));
    assert!(delivery.evidence.is_empty());
    let builder = snapshot_task(&service, &builder_id);
    assert_eq!(
        builder.delivery.as_ref().map(|link| link.role),
        Some(AgentRole::Builder)
    );
    assert_eq!(credential(&service, &builder_id), builder_token);
}

#[test]
fn scoped_credentials_cannot_use_admin_delivery_commands() {
    let directory = ok(
        TemporaryDirectory::new("delivery-permissions"),
        "temp directory",
    );
    let repository = ok(
        Repository::create("delivery-permissions-repo"),
        "repository",
    );
    let service = ok(Service::open(&directory.path, TOKEN.into()), "service");
    let candidate = ok(
        repository.commit("candidate.txt", "candidate\n"),
        "candidate",
    );
    let (_reviewed, planner, _planner_token, _base) = reviewing(&service, &repository, &candidate);
    let (reviewer, _tester) = review_tasks(&service, &planner.id);
    let reviewer_token = credential(&service, &reviewer.id);
    let revision = CandidateRevision::parse(candidate).unwrap_or_else(|error| panic!("{error}"));

    for command in [
        Command::StartDelivery {
            spec: TaskSpec {
                base_revision: Some(ok(repository.head(), "head")),
                agent_id: "planner".into(),
                title: "Unauthorized".into(),
                project_path: repository.path.to_string_lossy().into_owned(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
        },
        Command::ApprovePlan {
            planner_task_id: planner.id.clone(),
            expected_plan_hash: "hash".into(),
        },
        Command::AcceptDelivery {
            planner_task_id: planner.id.clone(),
            expected_revision: revision.clone(),
        },
        Command::CompleteDeliveryIntegration {
            planner_task_id: planner.id.clone(),
            attempt: 0,
            worktree: "test-worktree".into(),
            candidate_revision: revision,
        },
        Command::FailDelivery {
            planner_task_id: planner.id.clone(),
            reason: "unauthorized".into(),
        },
    ] {
        assert!(scoped(&service, &reviewer_token, command).is_err());
    }
}

#[test]
fn cancellation_marks_the_delivery_and_stops_sibling_builders() {
    let directory = ok(TemporaryDirectory::new("delivery-cancel"), "directory");
    let repository = ok(Repository::create("delivery-cancel-repo"), "repository");
    let service = ok(Service::open(&directory.path, TOKEN.into()), "service");

    let (_, planner, _) = start_delivery(&service, &repository);
    ok(
        admin(
            &service,
            Command::CancelTask {
                task_id: planner.id.clone(),
                cascade: true,
            },
        ),
        "cancel planner",
    );
    assert!(matches!(
        snapshot_delivery(&service, &planner.id).state,
        DeliveryState::Cancelled
    ));

    let (_, planner, _, _) = building(&service, &repository);
    let builders = approved_builders(&service, &planner.id);
    assert_eq!(builders.len(), 2);
    ok(
        admin(
            &service,
            Command::CancelTask {
                task_id: builders[0].id.clone(),
                cascade: false,
            },
        ),
        "cancel first builder",
    );
    assert!(matches!(
        snapshot_delivery(&service, &planner.id).state,
        DeliveryState::Failed { .. }
    ));
    let sibling = snapshot_task(&service, &builders[1].id);
    assert!(matches!(
        sibling.state,
        TaskState::Cancelling { .. } | TaskState::Cancelled
    ));
}

#[test]
fn restart_during_integration_fails_the_delivery_conservatively() {
    let directory = ok(TemporaryDirectory::new("delivery-restart"), "directory");
    let repository = ok(Repository::create("delivery-restart-repo"), "repository");
    let service = ok(Service::open(&directory.path, TOKEN.into()), "service");
    let candidate = ok(
        repository.commit("candidate.txt", "candidate"),
        "candidate commit",
    );
    let (_delivery, planner, _, _) = integrating(&service, &repository, &candidate);
    {
        let database = ok(
            Connection::open(directory.path.join("deskbound.sqlite")),
            "database",
        );
        ok(
            database.execute(
                "UPDATE delivery_effects SET state='running' WHERE planner_task_id=?1",
                [&planner.id],
            ),
            "mark integration effect running",
        );
    }
    drop(service);
    let reopened = ok(
        Service::open(&directory.path, TOKEN.into()),
        "reopened service",
    );
    let delivery = snapshot_delivery(&reopened, &planner.id);
    assert!(
        matches!(&delivery.state, DeliveryState::Failed { reason } if reason.contains("interrupted")),
        "restart did not fail the interrupted integration: {:?}",
        delivery.state
    );
}

#[test]
fn codex_delivery_roles_are_rejected_until_live_enforcement_is_proven() {
    let directory = ok(TemporaryDirectory::new("delivery-codex"), "directory");
    let repository = ok(Repository::create("delivery-codex-repo"), "repository");
    let service = ok(Service::open(&directory.path, TOKEN.into()), "service");
    let (_delivery, planner, planner_token) = start_delivery(&service, &repository);
    let snapshot = ok(service.snapshot(), "snapshot");
    let mut builder = ok(
        snapshot
            .agents
            .into_iter()
            .find(|agent| agent.id == "builder")
            .ok_or_else(|| "builder profile is missing".to_string()),
        "builder profile",
    );
    builder.runtime = RuntimeKind::Codex;
    ok(
        admin(
            &service,
            Command::ConfigureAgent {
                configuration: builder,
            },
        ),
        "configure Codex builder",
    );
    let error = match dispatch(
        &service,
        &planner_token,
        Command::SubmitDeliveryPlan {
            planner_task_id: planner.id.clone(),
            plan: valid_plan(),
        },
    ) {
        Ok(_) => panic!("Codex delivery plan was accepted"),
        Err(error) => error,
    };
    assert!(
        error.contains("Native runtime delivery roles are unavailable"),
        "unexpected error: {error}"
    );
}
