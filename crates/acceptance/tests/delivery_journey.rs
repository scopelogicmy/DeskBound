use deskbound_protocol::{
    AgentRole,
    application::{
        CandidateRevision, Command, DeliveryBuildAssignment, DeliveryConflict,
        DeliveryEvidenceSubmission, DeliveryPlan, DeliveryRecord, DeliveryRoleBinding,
        DeliveryState, MAXIMUM_VERIFICATION_OUTPUT_PAGE_BYTES, Reply, Request, Response,
        ReviewDecision, Snapshot, TaskRecord, TaskSpec, TaskState, TestOutcome, ThreadMessage,
        VerificationRun, VerificationState,
    },
};
use reqwest::blocking::Client;
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command as ProcessCommand, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

mod support;

type Failure = String;

const TEST_ENCRYPTION_KEY: &str = "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=";

fn ensure(condition: bool, message: String) -> Result<(), Failure> {
    if condition { Ok(()) } else { Err(message) }
}

const WAIT_LIMIT: Duration = Duration::from_secs(45);
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const RPC_TIMEOUT: Duration = Duration::from_secs(30);

static UNIQUE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    format!(
        "{}-{nanos}-{}",
        std::process::id(),
        UNIQUE_COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

fn unique_id(label: &str) -> String {
    format!("{label}-{}", unique_suffix())
}

fn random_token() -> Result<String, Failure> {
    let mut bytes = [0u8; 32];
    fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .map_err(|error| format!("random token bytes are unavailable: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn temporary_root() -> Result<PathBuf, Failure> {
    let path = std::env::temp_dir().join(format!("deskbound-gate-b-{}", unique_suffix()));
    fs::create_dir_all(&path)
        .map_err(|error| format!("temporary root cannot be created: {error}"))?;
    Ok(path)
}

fn git(directory: &Path, arguments: &[&str]) -> Result<Vec<u8>, Failure> {
    let output = ProcessCommand::new("git")
        .args(arguments)
        .current_dir(directory)
        .output()
        .map_err(|error| format!("git {arguments:?} could not run: {error}"))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(format!(
            "git {arguments:?} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn git_text(directory: &Path, arguments: &[&str]) -> Result<String, Failure> {
    String::from_utf8(git(directory, arguments)?)
        .map(|text| text.trim().to_owned())
        .map_err(|error| format!("git {arguments:?} produced invalid UTF-8: {error}"))
}

fn commit_with_deskbound_identity(directory: &Path, message: &str) -> Result<String, Failure> {
    git(directory, &["add", "-A"])?;
    git(
        directory,
        &[
            "-c",
            "user.name=DeskBound",
            "-c",
            "user.email=agent@deskbound.invalid",
            "commit",
            "-q",
            "-m",
            message,
        ],
    )?;
    git_text(directory, &["rev-parse", "HEAD"])
}

fn write_and_commit(
    worktree: &Path,
    file: &str,
    contents: &str,
    message: &str,
) -> Result<String, Failure> {
    fs::write(worktree.join(file), contents)
        .map_err(|error| format!("{file} cannot be written in the worktree: {error}"))?;
    commit_with_deskbound_identity(worktree, message)
}

fn create_repository(
    root: &Path,
    label: &str,
    check_script: &str,
) -> Result<(PathBuf, String), Failure> {
    let repository = root.join(label);
    fs::create_dir_all(&repository)
        .map_err(|error| format!("repository directory cannot be created: {error}"))?;
    git(&repository, &["init", "-q"])?;
    git(&repository, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
    fs::write(
        repository.join("README.md"),
        "Disposable repository for the Gate B delivery journey.\n",
    )
    .map_err(|error| format!("repository README cannot be written: {error}"))?;
    fs::write(repository.join("check.sh"), check_script)
        .map_err(|error| format!("check script cannot be written: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            repository.join("check.sh"),
            fs::Permissions::from_mode(0o755),
        )
        .map_err(|error| format!("check script cannot be made executable: {error}"))?;
    }
    commit_with_deskbound_identity(&repository, "base with failing check")?;
    let base = git_text(&repository, &["rev-parse", "HEAD"])?;
    Ok((repository, base))
}

fn resolve_service_binary() -> Result<PathBuf, Failure> {
    if let Some(binary) = find_service_binary()? {
        if service_binary_is_fresh(&binary)? {
            return Ok(binary);
        }
    }
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = ProcessCommand::new(cargo)
        .args(["build", "-p", "deskbound-service"])
        .current_dir(&workspace)
        .output()
        .map_err(|error| format!("deskbound-service cannot be built: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "deskbound-service build failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    find_service_binary()?.ok_or_else(|| {
        "deskbound-service was built but cannot be found above the test executable".into()
    })
}

fn service_binary_is_fresh(binary: &Path) -> Result<bool, Failure> {
    let binary_modified = fs::metadata(binary)
        .and_then(|metadata| metadata.modified())
        .map_err(|error| format!("service binary metadata is unavailable: {error}"))?;
    let executable = std::env::current_exe()
        .map_err(|error| format!("test executable cannot be resolved: {error}"))?;
    let executable_modified = fs::metadata(executable)
        .and_then(|metadata| metadata.modified())
        .map_err(|error| format!("test executable metadata is unavailable: {error}"))?;
    Ok(binary_modified >= executable_modified)
}

fn find_service_binary() -> Result<Option<PathBuf>, Failure> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("test executable cannot be resolved: {error}"))?;
    let mut directory = executable.parent();
    while let Some(current) = directory {
        let candidate = current.join("deskbound-service");
        if candidate.is_file() {
            return Ok(Some(candidate));
        }
        directory = current.parent();
    }
    Ok(None)
}

struct ServiceProcess {
    child: Child,
    endpoint: String,
    pid: u32,
    running: bool,
}

impl ServiceProcess {
    fn start(
        binary: &Path,
        data_dir: &Path,
        token: &str,
        database_url: Option<&str>,
    ) -> Result<Self, Failure> {
        let stderr_path = data_dir.join("service.stderr");
        let stderr = fs::File::create(&stderr_path)
            .map_err(|error| format!("service stderr cannot be created: {error}"))?;
        let mut command = ProcessCommand::new(binary);
        command
            .arg("--data-dir")
            .arg(data_dir)
            .arg("--port")
            .arg("0")
            .env("DESKBOUND_TOKEN", token);
        match database_url {
            Some(url) => command
                .env("DATABASE_URL", url)
                .env("DESKBOUND_ENCRYPTION_KEY", TEST_ENCRYPTION_KEY),
            None => command
                .env_remove("DATABASE_URL")
                .env_remove("DESKBOUND_ENCRYPTION_KEY"),
        };
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::from(stderr))
            .spawn()
            .map_err(|error| format!("service {} could not start: {error}", binary.display()))?;
        let pid = child.id();
        let stdout = child
            .stdout
            .take()
            .ok_or("service stdout was not captured")?;
        let (sender, receiver) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => {
                        let _ = sender.send(None);
                        return;
                    }
                    Ok(_) if line.contains("DeskBound service ready at") => {
                        let _ = sender.send(Some(line.trim().to_owned()));
                        return;
                    }
                    Ok(_) => {}
                    Err(_) => {
                        let _ = sender.send(None);
                        return;
                    }
                }
            }
        });
        let ready = receiver
            .recv_timeout(WAIT_LIMIT)
            .map_err(|_| "service did not report readiness before the deadline".to_owned())?;
        let Some(ready) = ready else {
            let _ = child.kill();
            let _ = child.wait();
            let diagnostics = fs::read_to_string(&stderr_path).unwrap_or_default();
            return Err(format!("service exited before readiness: {diagnostics}"));
        };
        let endpoint = ready
            .split_once(" at ")
            .map(|(_, endpoint)| endpoint.trim().to_owned())
            .ok_or("service readiness line lacked an endpoint")?;
        Ok(Self {
            child,
            endpoint,
            pid,
            running: true,
        })
    }

    fn stop(&mut self) -> Result<(), Failure> {
        if self.running {
            self.child
                .kill()
                .map_err(|error| format!("service {} could not stop: {error}", self.pid))?;
            self.child
                .wait()
                .map_err(|error| format!("service {} could not be reaped: {error}", self.pid))?;
            self.running = false;
        }
        Ok(())
    }
}

impl Drop for ServiceProcess {
    fn drop(&mut self) {
        if self.running {
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.running = false;
        }
    }
}

fn rpc(
    client: &Client,
    endpoint: &str,
    token: &str,
    command_id: &str,
    command: Command,
) -> Result<Response, Failure> {
    let request = Request {
        command_id: command_id.to_owned(),
        command,
    };
    let reply = client
        .post(format!("{endpoint}/rpc"))
        .bearer_auth(token)
        .timeout(RPC_TIMEOUT)
        .json(&request)
        .send()
        .map_err(|error| format!("RPC {command_id} could not be sent: {error}"))?
        .error_for_status()
        .map_err(|error| format!("RPC {command_id} returned an HTTP error: {error}"))?
        .json::<Reply>()
        .map_err(|error| format!("RPC {command_id} reply could not be parsed: {error}"))?;
    if reply.command_id != command_id {
        return Err(format!(
            "RPC reply command ID {} does not match {command_id}",
            reply.command_id
        ));
    }
    reply.result.map_err(|error| {
        format!(
            "RPC {command_id} was rejected: {} ({})",
            error.message, error.code
        )
    })
}

fn fetch_snapshot(client: &Client, endpoint: &str, token: &str) -> Result<Snapshot, Failure> {
    match rpc(
        client,
        endpoint,
        token,
        &unique_id("snapshot"),
        Command::Snapshot,
    )? {
        Response::Snapshot { snapshot } => Ok(snapshot),
        other => Err(format!("expected a snapshot response, received {other:?}")),
    }
}

fn expect_delivery(response: Response) -> Result<DeliveryRecord, Failure> {
    match response {
        Response::Delivery { delivery } => Ok(*delivery),
        other => Err(format!("expected a delivery response, received {other:?}")),
    }
}

fn expect_delivery_started(
    response: Response,
) -> Result<(DeliveryRecord, TaskRecord, String), Failure> {
    match response {
        Response::DeliveryStarted {
            delivery,
            task,
            token,
        } => Ok((*delivery, *task, token)),
        other => Err(format!(
            "expected a delivery start response, received {other:?}"
        )),
    }
}

fn expect_conflict(response: Response) -> Result<DeliveryConflict, Failure> {
    match response {
        Response::DeliveryConflict { conflict } => Ok(conflict),
        other => Err(format!("expected a delivery conflict, received {other:?}")),
    }
}

fn expect_credential(response: Response) -> Result<String, Failure> {
    match response {
        Response::Credential { token } => Ok(token),
        other => Err(format!(
            "expected a credential response, received {other:?}"
        )),
    }
}

fn expect_accepted(response: Response, context: &str) -> Result<(), Failure> {
    match response {
        Response::Accepted => Ok(()),
        other => Err(format!(
            "expected {context} to be accepted, received {other:?}"
        )),
    }
}

fn start_delivery(
    client: &Client,
    endpoint: &str,
    admin: &str,
    repository: &Path,
    base: &str,
) -> Result<(DeliveryRecord, TaskRecord, String), Failure> {
    let response = rpc(
        client,
        endpoint,
        admin,
        &unique_id("start-delivery"),
        Command::StartDelivery {
            spec: TaskSpec {
                base_revision: Some(base.to_owned()),
                agent_id: "planner".into(),
                title: "Deliver the requested change".into(),
                project_path: repository.to_string_lossy().into_owned(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
        },
    )?;
    expect_delivery_started(response)
}

fn delivery_plan() -> DeliveryPlan {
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
                id: "build-one".into(),
                title: "Fix the failing check".into(),
                instructions: "Fix the failing check by writing the required file.".into(),
                dependencies: Vec::new(),
            },
            DeliveryBuildAssignment {
                id: "build-two".into(),
                title: "Add the second file".into(),
                instructions: "Add the second file requested by the delivery.".into(),
                dependencies: vec!["build-one".into()],
            },
        ],
    }
}

fn submit_plan(
    client: &Client,
    endpoint: &str,
    planner_token: &str,
    planner_task_id: &str,
    plan: DeliveryPlan,
) -> Result<DeliveryRecord, Failure> {
    expect_delivery(rpc(
        client,
        endpoint,
        planner_token,
        &unique_id("submit-plan"),
        Command::SubmitDeliveryPlan {
            planner_task_id: planner_task_id.to_owned(),
            plan,
        },
    )?)
}

fn approve_plan(
    client: &Client,
    endpoint: &str,
    admin: &str,
    planner_task_id: &str,
    expected_plan_hash: &str,
) -> Result<DeliveryRecord, Failure> {
    expect_delivery(rpc(
        client,
        endpoint,
        admin,
        &unique_id("approve-plan"),
        Command::ApprovePlan {
            planner_task_id: planner_task_id.to_owned(),
            expected_plan_hash: expected_plan_hash.to_owned(),
        },
    )?)
}

fn finish_task_success(
    client: &Client,
    endpoint: &str,
    token: &str,
    task_id: &str,
    revision: Option<&str>,
) -> Result<(), Failure> {
    let response = rpc(
        client,
        endpoint,
        token,
        &unique_id("finish-task"),
        Command::FinishTask {
            task_id: task_id.to_owned(),
            success: true,
            summary: "Finished with recorded evidence".into(),
            revision: revision.map(str::to_owned),
        },
    )?;
    expect_accepted(response, "task finish")
}

fn session_credential(
    client: &Client,
    endpoint: &str,
    admin: &str,
    task_id: &str,
) -> Result<String, Failure> {
    expect_credential(rpc(
        client,
        endpoint,
        admin,
        &unique_id("session-credential"),
        Command::SessionCredential {
            task_id: task_id.to_owned(),
        },
    )?)
}

fn wait_for_delivery_state(
    client: &Client,
    endpoint: &str,
    token: &str,
    planner_task_id: &str,
    desired: &str,
    matches: fn(&DeliveryState) -> bool,
) -> Result<DeliveryRecord, Failure> {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        let snapshot = fetch_snapshot(client, endpoint, token)?;
        if let Some(delivery) = snapshot
            .deliveries
            .iter()
            .find(|delivery| delivery.planner_task_id == planner_task_id)
        {
            if matches(&delivery.state) {
                return Ok(delivery.clone());
            }
            if matches!(
                delivery.state,
                DeliveryState::Failed { .. } | DeliveryState::Cancelled
            ) {
                return Err(format!(
                    "delivery {planner_task_id} became {:?} while waiting for {desired}",
                    delivery.state
                ));
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "delivery {planner_task_id} did not reach {desired} before the deadline"
            ));
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn state_is_awaiting_approval(state: &DeliveryState) -> bool {
    matches!(state, DeliveryState::AwaitingPlanApproval { .. })
}

fn state_is_reviewing(state: &DeliveryState) -> bool {
    matches!(state, DeliveryState::Reviewing { .. })
}

fn state_is_awaiting_acceptance(state: &DeliveryState) -> bool {
    matches!(state, DeliveryState::AwaitingHumanAcceptance { .. })
}

fn state_is_building(state: &DeliveryState) -> bool {
    matches!(state, DeliveryState::Building { .. })
}

fn reviewing_candidate(delivery: &DeliveryRecord) -> Result<(CandidateRevision, u8), Failure> {
    match &delivery.state {
        DeliveryState::Reviewing {
            candidate, attempt, ..
        } => Ok((candidate.clone(), *attempt)),
        other => Err(format!("delivery is not reviewing: {other:?}")),
    }
}

fn awaiting_candidate(delivery: &DeliveryRecord) -> Result<CandidateRevision, Failure> {
    match &delivery.state {
        DeliveryState::AwaitingHumanAcceptance { candidate, .. } => Ok(candidate.clone()),
        other => Err(format!("delivery is not awaiting acceptance: {other:?}")),
    }
}

fn wait_for_task_running(
    client: &Client,
    endpoint: &str,
    token: &str,
    task_id: &str,
) -> Result<TaskRecord, Failure> {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        let snapshot = fetch_snapshot(client, endpoint, token)?;
        if let Some(task) = snapshot.tasks.iter().find(|task| task.id == task_id) {
            let worktree_ready = task
                .worktree_path
                .as_deref()
                .is_some_and(|path| Path::new(path).is_dir());
            if matches!(task.state, TaskState::Running { .. }) && worktree_ready {
                return Ok(task.clone());
            }
            if task.state.is_terminal() {
                return Err(format!(
                    "task {task_id} reached {:?} before its workspace was usable",
                    task.state
                ));
            }
        }
        if Instant::now() >= deadline {
            return Err(format!("task {task_id} did not start before the deadline"));
        }
        thread::sleep(POLL_INTERVAL);
    }
}

struct DeliveryTaskSelector<'a> {
    planner_task_id: &'a str,
    role: AgentRole,
    assignment_id: Option<&'a str>,
    attempt: u8,
    description: &'a str,
}

fn wait_for_delivery_task(
    client: &Client,
    endpoint: &str,
    admin: &str,
    selector: DeliveryTaskSelector<'_>,
) -> Result<TaskRecord, Failure> {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        let snapshot = fetch_snapshot(client, endpoint, admin)?;
        let found = snapshot.tasks.iter().find(|task| {
            task.delivery.as_ref().is_some_and(|link| {
                link.planner_task_id == selector.planner_task_id
                    && link.role == selector.role
                    && link.attempt == selector.attempt
                    && match selector.assignment_id {
                        Some(assignment_id) => link.assignment_id.as_deref() == Some(assignment_id),
                        None => true,
                    }
            })
        });
        if let Some(task) = found {
            let worktree_ready = task
                .worktree_path
                .as_deref()
                .is_some_and(|path| Path::new(path).is_dir());
            if matches!(task.state, TaskState::Running { .. }) && worktree_ready {
                return Ok(task.clone());
            }
            if task.state.is_terminal() {
                return Err(format!(
                    "{} reached {:?} before its workspace was usable",
                    selector.description, task.state
                ));
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "{} did not start before the deadline",
                selector.description
            ));
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn run_verification(
    client: &Client,
    endpoint: &str,
    token: &str,
    task_id: &str,
) -> Result<VerificationRun, Failure> {
    match rpc(
        client,
        endpoint,
        token,
        &unique_id("run-verification"),
        Command::RunVerification {
            task_id: task_id.to_owned(),
            program: "sh".into(),
            arguments: vec!["-c".into(), "./check.sh".into()],
        },
    )? {
        Response::Verification { verification } => Ok(*verification),
        other => Err(format!(
            "expected a verification response, received {other:?}"
        )),
    }
}

fn wait_for_terminal_verification(
    client: &Client,
    endpoint: &str,
    token: &str,
    task_id: &str,
    verification_id: &str,
) -> Result<VerificationRun, Failure> {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        if let Response::Verifications { verifications } = rpc(
            client,
            endpoint,
            token,
            &unique_id("list-verifications"),
            Command::ListVerifications {
                task_id: task_id.to_owned(),
            },
        )? {
            if let Some(run) = verifications
                .into_iter()
                .find(|run| run.id == verification_id)
            {
                if !matches!(run.state, VerificationState::Running) {
                    return Ok(run);
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "verification {verification_id} did not finish before the deadline"
            ));
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn read_verification_text(
    client: &Client,
    endpoint: &str,
    token: &str,
    verification_id: &str,
) -> Result<(String, u64), Failure> {
    let mut offset = 0u64;
    let mut collected = String::new();
    loop {
        let command_id = unique_id("read-verification-output");
        match rpc(
            client,
            endpoint,
            token,
            &command_id,
            Command::ReadVerificationOutput {
                verification_id: verification_id.to_owned(),
                offset,
                limit: MAXIMUM_VERIFICATION_OUTPUT_PAGE_BYTES,
            },
        )? {
            Response::VerificationOutput {
                next_offset,
                total_bytes,
                text,
                ..
            } => {
                collected.push_str(&text);
                match next_offset {
                    Some(next) => {
                        if next <= offset {
                            return Err("verification output cursor did not advance".into());
                        }
                        offset = next;
                    }
                    None => return Ok((collected, total_bytes)),
                }
            }
            other => return Err(format!("expected verification output, received {other:?}")),
        }
    }
}

fn terminal_exit_code(run: &VerificationRun) -> Result<i32, Failure> {
    match &run.state {
        VerificationState::Completed { exit_code } => Ok(*exit_code),
        other => Err(format!(
            "verification ended without an exit code: {other:?}"
        )),
    }
}

fn verify_with_tester(
    client: &Client,
    endpoint: &str,
    admin: &str,
    selector: DeliveryTaskSelector<'_>,
) -> Result<(TaskRecord, String, VerificationRun), Failure> {
    let tester = wait_for_delivery_task(client, endpoint, admin, selector)?;
    let token = session_credential(client, endpoint, admin, &tester.id)?;
    let started = run_verification(client, endpoint, &token, &tester.id)?;
    let finished =
        wait_for_terminal_verification(client, endpoint, &token, &tester.id, &started.id)?;
    Ok((tester, token, finished))
}

fn submit_evidence(
    client: &Client,
    endpoint: &str,
    token: &str,
    task_id: &str,
    candidate_revision: &CandidateRevision,
    submission: DeliveryEvidenceSubmission,
) -> Result<DeliveryRecord, Failure> {
    expect_delivery(rpc(
        client,
        endpoint,
        token,
        &unique_id("submit-evidence"),
        Command::SubmitDeliveryEvidence {
            task_id: task_id.to_owned(),
            candidate_revision: candidate_revision.clone(),
            submission,
        },
    )?)
}

fn submit_test(
    client: &Client,
    endpoint: &str,
    token: &str,
    task_id: &str,
    candidate_revision: &CandidateRevision,
    outcome: TestOutcome,
    verification_ids: Vec<String>,
) -> Result<DeliveryRecord, Failure> {
    submit_evidence(
        client,
        endpoint,
        token,
        task_id,
        candidate_revision,
        DeliveryEvidenceSubmission::Test {
            outcome,
            verification_ids,
        },
    )
}

fn submit_approving_review(
    client: &Client,
    endpoint: &str,
    token: &str,
    task_id: &str,
    candidate_revision: &CandidateRevision,
) -> Result<DeliveryRecord, Failure> {
    submit_evidence(
        client,
        endpoint,
        token,
        task_id,
        candidate_revision,
        DeliveryEvidenceSubmission::Review {
            decision: ReviewDecision::Approve,
            findings: Vec::new(),
        },
    )
}

fn accept_delivery(
    client: &Client,
    endpoint: &str,
    admin: &str,
    planner_task_id: &str,
    expected_revision: CandidateRevision,
) -> Result<Response, Failure> {
    rpc(
        client,
        endpoint,
        admin,
        &unique_id("accept-delivery"),
        Command::AcceptDelivery {
            planner_task_id: planner_task_id.to_owned(),
            expected_revision,
        },
    )
}

fn read_thread(
    client: &Client,
    endpoint: &str,
    admin: &str,
    thread_id: &str,
) -> Result<Vec<ThreadMessage>, Failure> {
    match rpc(
        client,
        endpoint,
        admin,
        &unique_id("read-thread"),
        Command::ReadThread {
            thread_id: thread_id.to_owned(),
            before: None,
            limit: 200,
            search: String::new(),
        },
    )? {
        Response::Messages { messages, .. } => Ok(messages),
        other => Err(format!("expected thread messages, received {other:?}")),
    }
}

struct BuilderRecord {
    assignment_id: String,
    task_id: String,
    run_id: String,
    revision: String,
}

fn build_assignment(
    client: &Client,
    endpoint: &str,
    admin: &str,
    selector: DeliveryTaskSelector<'_>,
    file: &str,
    contents: &str,
    message: &str,
) -> Result<BuilderRecord, Failure> {
    let assignment_id = selector
        .assignment_id
        .ok_or("builder selector requires an assignment ID")?
        .to_owned();
    let task = wait_for_delivery_task(client, endpoint, admin, selector)?;
    let worktree = task
        .worktree_path
        .as_deref()
        .ok_or("builder task has no worktree")?;
    let revision = write_and_commit(Path::new(worktree), file, contents, message)?;
    let token = session_credential(client, endpoint, admin, &task.id)?;
    finish_task_success(client, endpoint, &token, &task.id, Some(&revision))?;
    Ok(BuilderRecord {
        assignment_id,
        task_id: task.id,
        run_id: task.run_id.as_str().to_owned(),
        revision,
    })
}

struct CleanDelivery {
    planner_task_id: String,
    planner_run_id: String,
    plan_hash: String,
    builders: Vec<BuilderRecord>,
    candidate: String,
    tester_task_id: String,
    tester_run_id: String,
    tester_verification_id: String,
    tester_exit: i32,
    reviewer_task_id: String,
    reviewer_run_id: String,
    acceptance_revision: String,
}

struct CorrectedDelivery {
    planner_task_id: String,
    planner_run_id: String,
    plan_hash: String,
    initial_builders: Vec<BuilderRecord>,
    failing_candidate: String,
    failing_verification_id: String,
    failing_exit: i32,
    correction_count: u8,
    correction_task_ids: Vec<String>,
    correction_candidate: String,
    tester_task_id: String,
    tester_run_id: String,
    tester_verification_id: String,
    tester_exit: i32,
    reviewer_task_id: String,
    reviewer_run_id: String,
    acceptance_revision: String,
}

fn start_approved_delivery(
    client: &Client,
    endpoint: &str,
    admin: &str,
    repository: &Path,
    base: &str,
) -> Result<(TaskRecord, String), Failure> {
    let (_delivery, planner, planner_token) =
        start_delivery(client, endpoint, admin, repository, base)?;
    let running = wait_for_task_running(client, endpoint, admin, &planner.id)?;
    ensure(
        running.base_revision.as_deref() == Some(base),
        format!("planner worktree base does not match {base}"),
    )?;
    let planned = submit_plan(
        client,
        endpoint,
        &planner_token,
        &planner.id,
        delivery_plan(),
    )?;
    ensure(
        matches!(planned.state, DeliveryState::Planning { plan: Some(_) }),
        "the submitted plan was not recorded".into(),
    )?;
    finish_task_success(client, endpoint, &planner_token, &planner.id, None)?;
    let awaiting = wait_for_delivery_state(
        client,
        endpoint,
        admin,
        &planner.id,
        "awaiting plan approval",
        state_is_awaiting_approval,
    )?;
    let plan_hash = match &awaiting.state {
        DeliveryState::AwaitingPlanApproval { plan } => plan.hash.clone(),
        other => return Err(format!("delivery is not awaiting approval: {other:?}")),
    };
    let approved = approve_plan(client, endpoint, admin, &planner.id, &plan_hash)?;
    ensure(
        matches!(
            approved.state,
            DeliveryState::Building {
                attempt: 0,
                prior_candidate: None,
                ..
            }
        ),
        "the approved delivery did not start its initial build".into(),
    )?;
    Ok((planner, plan_hash))
}

fn run_clean_delivery(
    client: &Client,
    endpoint: &str,
    admin: &str,
    repository: &Path,
    base: &str,
) -> Result<CleanDelivery, Failure> {
    let (planner, plan_hash) = start_approved_delivery(client, endpoint, admin, repository, base)?;

    let builders = vec![
        build_assignment(
            client,
            endpoint,
            admin,
            DeliveryTaskSelector {
                planner_task_id: &planner.id,
                role: AgentRole::Builder,
                assignment_id: Some("build-one"),
                attempt: 0,
                description: "first builder",
            },
            "fixed.txt",
            "fixed by the delivery builder\n",
            "fix the failing check",
        )?,
        build_assignment(
            client,
            endpoint,
            admin,
            DeliveryTaskSelector {
                planner_task_id: &planner.id,
                role: AgentRole::Builder,
                assignment_id: Some("build-two"),
                attempt: 0,
                description: "second builder",
            },
            "second.txt",
            "second file from the delivery builder\n",
            "add the second file",
        )?,
    ];

    let reviewing = wait_for_delivery_state(
        client,
        endpoint,
        admin,
        &planner.id,
        "reviewing",
        state_is_reviewing,
    )?;
    let (candidate, _attempt) = reviewing_candidate(&reviewing)?;
    let candidate_sha = candidate.as_str().to_owned();
    ensure(
        candidate_sha != base,
        "the integrated candidate must differ from the base".into(),
    )?;
    ensure(
        git(
            repository,
            &["merge-base", "--is-ancestor", base, &candidate_sha],
        )
        .is_ok(),
        format!("candidate {candidate_sha} must descend from base {base}"),
    )?;
    ensure(
        git_text(repository, &["rev-parse", "main"])? == base,
        "the project branch changed before acceptance".into(),
    )?;

    let (tester, tester_token, verification) = verify_with_tester(
        client,
        endpoint,
        admin,
        DeliveryTaskSelector {
            planner_task_id: &planner.id,
            role: AgentRole::Tester,
            assignment_id: None,
            attempt: 0,
            description: "delivery tester",
        },
    )?;
    let tester_exit = terminal_exit_code(&verification)?;
    ensure(
        tester_exit == 0,
        format!("the repaired check must exit zero, exited {tester_exit}"),
    )?;
    ensure(
        verification.candidate_revision == candidate,
        "the verification ran against a different candidate".into(),
    )?;
    let (output, output_bytes) =
        read_verification_text(client, endpoint, &tester_token, &verification.id)?;
    ensure(
        output.contains("gate-b-check"),
        "verification output did not contain its marker".into(),
    )?;
    ensure(
        output.len() as u64 == output_bytes,
        "verification output paging did not cover the recorded bytes".into(),
    )?;
    submit_test(
        client,
        endpoint,
        &tester_token,
        &tester.id,
        &candidate,
        TestOutcome::Passed,
        vec![verification.id.clone()],
    )?;
    finish_task_success(client, endpoint, &tester_token, &tester.id, None)?;

    let reviewer = wait_for_delivery_task(
        client,
        endpoint,
        admin,
        DeliveryTaskSelector {
            planner_task_id: &planner.id,
            role: AgentRole::Reviewer,
            assignment_id: None,
            attempt: 0,
            description: "delivery reviewer",
        },
    )?;
    let reviewer_token = session_credential(client, endpoint, admin, &reviewer.id)?;
    submit_approving_review(client, endpoint, &reviewer_token, &reviewer.id, &candidate)?;
    finish_task_success(client, endpoint, &reviewer_token, &reviewer.id, None)?;

    let awaiting = wait_for_delivery_state(
        client,
        endpoint,
        admin,
        &planner.id,
        "awaiting human acceptance",
        state_is_awaiting_acceptance,
    )?;
    let awaiting_candidate = awaiting_candidate(&awaiting)?;
    ensure(
        awaiting_candidate == candidate,
        "awaiting acceptance does not bind the reviewed candidate".into(),
    )?;

    let stale = accept_delivery(
        client,
        endpoint,
        admin,
        &planner.id,
        CandidateRevision::parse(base.to_owned())?,
    )?;
    match expect_conflict(stale)? {
        DeliveryConflict::StaleCandidate | DeliveryConflict::StateChanged { .. } => {}
        other => return Err(format!("unexpected stale acceptance conflict: {other:?}")),
    }
    let after_stale = wait_for_delivery_state(
        client,
        endpoint,
        admin,
        &planner.id,
        "awaiting human acceptance",
        state_is_awaiting_acceptance,
    )?;
    ensure(
        after_stale.state == awaiting.state,
        "a stale acceptance changed the delivery state".into(),
    )?;

    let accepted = accept_delivery(client, endpoint, admin, &planner.id, candidate.clone())?;
    let accepted = expect_delivery(accepted)?;
    match &accepted.state {
        DeliveryState::Accepted {
            candidate: accepted_candidate,
            ..
        } => ensure(
            *accepted_candidate == candidate,
            "the accepted revision does not match the reviewed candidate".into(),
        )?,
        other => return Err(format!("delivery was not accepted: {other:?}")),
    }
    ensure(
        accepted
            .acceptance
            .as_ref()
            .map(|acceptance| &acceptance.revision)
            == Some(&candidate),
        "the acceptance record does not bind the candidate".into(),
    )?;
    ensure(
        git_text(repository, &["rev-parse", "main"])? == base,
        "acceptance modified the project branch".into(),
    )?;

    Ok(CleanDelivery {
        planner_task_id: planner.id,
        planner_run_id: planner.run_id.as_str().to_owned(),
        plan_hash,
        builders,
        candidate: candidate_sha,
        tester_task_id: tester.id,
        tester_run_id: tester.run_id.as_str().to_owned(),
        tester_verification_id: verification.id,
        tester_exit,
        reviewer_task_id: reviewer.id,
        reviewer_run_id: reviewer.run_id.as_str().to_owned(),
        acceptance_revision: candidate.as_str().to_owned(),
    })
}

fn run_corrected_delivery(
    client: &Client,
    endpoint: &str,
    admin: &str,
    repository: &Path,
    base: &str,
) -> Result<CorrectedDelivery, Failure> {
    let (planner, plan_hash) = start_approved_delivery(client, endpoint, admin, repository, base)?;

    let initial_builders = vec![
        build_assignment(
            client,
            endpoint,
            admin,
            DeliveryTaskSelector {
                planner_task_id: &planner.id,
                role: AgentRole::Builder,
                assignment_id: Some("build-one"),
                attempt: 0,
                description: "first builder",
            },
            "fixed.txt",
            "fixed by the delivery builder\n",
            "fix the failing check",
        )?,
        build_assignment(
            client,
            endpoint,
            admin,
            DeliveryTaskSelector {
                planner_task_id: &planner.id,
                role: AgentRole::Builder,
                assignment_id: Some("build-two"),
                attempt: 0,
                description: "second builder",
            },
            "second.txt",
            "second file from the delivery builder\n",
            "add the second file",
        )?,
    ];

    let reviewing = wait_for_delivery_state(
        client,
        endpoint,
        admin,
        &planner.id,
        "reviewing",
        state_is_reviewing,
    )?;
    let (failing_candidate, _attempt) = reviewing_candidate(&reviewing)?;
    ensure(
        failing_candidate.as_str() != base,
        "the first integrated candidate must differ from the base".into(),
    )?;

    let (tester, tester_token, failing_verification) = verify_with_tester(
        client,
        endpoint,
        admin,
        DeliveryTaskSelector {
            planner_task_id: &planner.id,
            role: AgentRole::Tester,
            assignment_id: None,
            attempt: 0,
            description: "delivery tester",
        },
    )?;
    let failing_exit = terminal_exit_code(&failing_verification)?;
    ensure(
        failing_exit != 0,
        "the first candidate must fail the check".into(),
    )?;
    let (failing_output, _) =
        read_verification_text(client, endpoint, &tester_token, &failing_verification.id)?;
    ensure(
        !failing_output.contains("gate-b-check"),
        "the failing verification printed the success marker".into(),
    )?;
    submit_test(
        client,
        endpoint,
        &tester_token,
        &tester.id,
        &failing_candidate,
        TestOutcome::Failed,
        vec![failing_verification.id.clone()],
    )?;
    finish_task_success(client, endpoint, &tester_token, &tester.id, None)?;

    let reviewer = wait_for_delivery_task(
        client,
        endpoint,
        admin,
        DeliveryTaskSelector {
            planner_task_id: &planner.id,
            role: AgentRole::Reviewer,
            assignment_id: None,
            attempt: 0,
            description: "delivery reviewer",
        },
    )?;
    let reviewer_token = session_credential(client, endpoint, admin, &reviewer.id)?;
    submit_approving_review(
        client,
        endpoint,
        &reviewer_token,
        &reviewer.id,
        &failing_candidate,
    )?;
    finish_task_success(client, endpoint, &reviewer_token, &reviewer.id, None)?;

    let correcting = wait_for_delivery_state(
        client,
        endpoint,
        admin,
        &planner.id,
        "building a correction",
        state_is_building,
    )?;
    match &correcting.state {
        DeliveryState::Building {
            attempt,
            prior_candidate,
            ..
        } => {
            ensure(*attempt == 1, "correction must start at attempt 1".into())?;
            ensure(
                *prior_candidate == Some(failing_candidate.clone()),
                "correction must start from the prior candidate".into(),
            )?;
        }
        other => return Err(format!("delivery is not building a correction: {other:?}")),
    }

    let correction_first = wait_for_delivery_task(
        client,
        endpoint,
        admin,
        DeliveryTaskSelector {
            planner_task_id: &planner.id,
            role: AgentRole::Builder,
            assignment_id: Some("build-one"),
            attempt: 1,
            description: "correction builder one",
        },
    )?;
    ensure(
        correction_first.base_revision.as_deref() == Some(failing_candidate.as_str()),
        "the first correction builder did not start from the prior candidate".into(),
    )?;
    ensure(
        initial_builders
            .iter()
            .all(|builder| builder.task_id != correction_first.id),
        "the correction reused an initial builder task".into(),
    )?;

    let instructions = read_thread(client, endpoint, admin, &correction_first.thread_id)?;
    let addendum = instructions
        .iter()
        .find(|message| message.text.contains("Correction addendum"))
        .ok_or("correction instructions are missing")?;
    ensure(
        addendum.text.contains(&failing_verification.id),
        "correction instructions do not cite the failing verification".into(),
    )?;
    ensure(
        addendum.text.contains(&format!("exited {failing_exit}")),
        "correction instructions do not cite the failing exit code".into(),
    )?;

    let repaired = write_and_commit(
        Path::new(
            correction_first
                .worktree_path
                .as_deref()
                .ok_or("correction builder one has no worktree")?,
        ),
        "repaired.txt",
        "repaired after the failed verification\n",
        "repair the failing check",
    )?;
    let correction_first_token = session_credential(client, endpoint, admin, &correction_first.id)?;
    finish_task_success(
        client,
        endpoint,
        &correction_first_token,
        &correction_first.id,
        Some(&repaired),
    )?;

    let correction_second = wait_for_delivery_task(
        client,
        endpoint,
        admin,
        DeliveryTaskSelector {
            planner_task_id: &planner.id,
            role: AgentRole::Builder,
            assignment_id: Some("build-two"),
            attempt: 1,
            description: "correction builder two",
        },
    )?;
    ensure(
        correction_second.base_revision.as_deref() == Some(failing_candidate.as_str()),
        "the second correction builder did not start from the prior candidate".into(),
    )?;
    ensure(
        initial_builders
            .iter()
            .all(|builder| builder.task_id != correction_second.id),
        "the correction reused an initial builder task".into(),
    )?;
    let correction_task_ids = vec![correction_first.id.clone(), correction_second.id.clone()];
    let corrected_second = write_and_commit(
        Path::new(
            correction_second
                .worktree_path
                .as_deref()
                .ok_or("correction builder two has no worktree")?,
        ),
        "second.txt",
        "second file corrected after the failed verification\n",
        "correct the second file",
    )?;
    let correction_second_token =
        session_credential(client, endpoint, admin, &correction_second.id)?;
    finish_task_success(
        client,
        endpoint,
        &correction_second_token,
        &correction_second.id,
        Some(&corrected_second),
    )?;

    let re_reviewing = wait_for_delivery_state(
        client,
        endpoint,
        admin,
        &planner.id,
        "reviewing the corrected candidate",
        state_is_reviewing,
    )?;
    let (correction_candidate, attempt) = reviewing_candidate(&re_reviewing)?;
    ensure(
        attempt == 1,
        "the corrected delivery is not attempt 1".into(),
    )?;
    ensure(
        correction_candidate != failing_candidate,
        "the corrected candidate must differ from the prior candidate".into(),
    )?;
    ensure(
        git(
            repository,
            &[
                "merge-base",
                "--is-ancestor",
                failing_candidate.as_str(),
                correction_candidate.as_str(),
            ],
        )
        .is_ok(),
        "corrected candidate must descend from the prior candidate".into(),
    )?;
    ensure(
        git_text(repository, &["rev-parse", "main"])? == base,
        "the project branch changed before correction acceptance".into(),
    )?;

    let (corrected_tester, corrected_tester_token, passing_verification) = verify_with_tester(
        client,
        endpoint,
        admin,
        DeliveryTaskSelector {
            planner_task_id: &planner.id,
            role: AgentRole::Tester,
            assignment_id: None,
            attempt: 1,
            description: "corrected delivery tester",
        },
    )?;
    let passing_exit = terminal_exit_code(&passing_verification)?;
    ensure(
        passing_exit == 0,
        format!("the corrected candidate must pass the check, exited {passing_exit}"),
    )?;
    ensure(
        passing_verification.candidate_revision == correction_candidate,
        "the corrected verification ran against a different candidate".into(),
    )?;
    let (passing_output, passing_bytes) = read_verification_text(
        client,
        endpoint,
        &corrected_tester_token,
        &passing_verification.id,
    )?;
    ensure(
        passing_output.contains("gate-b-check"),
        "corrected verification output did not contain its marker".into(),
    )?;
    ensure(
        passing_output.len() as u64 == passing_bytes,
        "corrected verification output paging did not cover the recorded bytes".into(),
    )?;

    let stale_evidence = submit_test(
        client,
        endpoint,
        &corrected_tester_token,
        &corrected_tester.id,
        &failing_candidate,
        TestOutcome::Passed,
        vec![passing_verification.id.clone()],
    );
    ensure(
        stale_evidence.is_err(),
        "old-candidate evidence must be rejected for the corrected candidate".into(),
    )?;
    submit_test(
        client,
        endpoint,
        &corrected_tester_token,
        &corrected_tester.id,
        &correction_candidate,
        TestOutcome::Passed,
        vec![passing_verification.id.clone()],
    )?;
    finish_task_success(
        client,
        endpoint,
        &corrected_tester_token,
        &corrected_tester.id,
        None,
    )?;

    let corrected_reviewer = wait_for_delivery_task(
        client,
        endpoint,
        admin,
        DeliveryTaskSelector {
            planner_task_id: &planner.id,
            role: AgentRole::Reviewer,
            assignment_id: None,
            attempt: 1,
            description: "corrected delivery reviewer",
        },
    )?;
    let corrected_reviewer_token =
        session_credential(client, endpoint, admin, &corrected_reviewer.id)?;
    submit_approving_review(
        client,
        endpoint,
        &corrected_reviewer_token,
        &corrected_reviewer.id,
        &correction_candidate,
    )?;
    finish_task_success(
        client,
        endpoint,
        &corrected_reviewer_token,
        &corrected_reviewer.id,
        None,
    )?;

    let awaiting = wait_for_delivery_state(
        client,
        endpoint,
        admin,
        &planner.id,
        "awaiting acceptance of the corrected candidate",
        state_is_awaiting_acceptance,
    )?;
    ensure(
        awaiting_candidate(&awaiting)? == correction_candidate,
        "awaiting acceptance does not bind the corrected candidate".into(),
    )?;
    let stale_accept = accept_delivery(
        client,
        endpoint,
        admin,
        &planner.id,
        failing_candidate.clone(),
    )?;
    match expect_conflict(stale_accept)? {
        DeliveryConflict::StaleCandidate | DeliveryConflict::StateChanged { .. } => {}
        other => return Err(format!("unexpected stale acceptance conflict: {other:?}")),
    }
    let after_stale = wait_for_delivery_state(
        client,
        endpoint,
        admin,
        &planner.id,
        "awaiting acceptance of the corrected candidate",
        state_is_awaiting_acceptance,
    )?;
    ensure(
        after_stale.state == awaiting.state,
        "a stale acceptance changed the corrected delivery state".into(),
    )?;

    let accepted = expect_delivery(accept_delivery(
        client,
        endpoint,
        admin,
        &planner.id,
        correction_candidate.clone(),
    )?)?;
    match &accepted.state {
        DeliveryState::Accepted {
            candidate: accepted_candidate,
            ..
        } => ensure(
            *accepted_candidate == correction_candidate,
            "the accepted revision does not match the corrected candidate".into(),
        )?,
        other => return Err(format!("corrected delivery was not accepted: {other:?}")),
    }
    ensure(
        accepted
            .acceptance
            .as_ref()
            .map(|acceptance| &acceptance.revision)
            == Some(&correction_candidate),
        "the acceptance record does not bind the corrected candidate".into(),
    )?;
    ensure(
        git_text(repository, &["rev-parse", "main"])? == base,
        "acceptance modified the project branch".into(),
    )?;

    Ok(CorrectedDelivery {
        planner_task_id: planner.id,
        planner_run_id: planner.run_id.as_str().to_owned(),
        plan_hash,
        initial_builders,
        failing_candidate: failing_candidate.as_str().to_owned(),
        failing_verification_id: failing_verification.id,
        failing_exit,
        correction_count: attempt,
        correction_task_ids,
        correction_candidate: correction_candidate.as_str().to_owned(),
        tester_task_id: corrected_tester.id,
        tester_run_id: corrected_tester.run_id.as_str().to_owned(),
        tester_verification_id: passing_verification.id,
        tester_exit: passing_exit,
        reviewer_task_id: corrected_reviewer.id,
        reviewer_run_id: corrected_reviewer.run_id.as_str().to_owned(),
        acceptance_revision: correction_candidate.as_str().to_owned(),
    })
}

struct ApplicationTarget<'a> {
    repository: &'a Path,
    planner_task_id: &'a str,
    candidate: &'a CandidateRevision,
    expected_head: &'a str,
}

fn apply_accepted_candidate(
    client: &Client,
    endpoint: &str,
    admin: &str,
    target: ApplicationTarget<'_>,
) -> Result<(), Failure> {
    let ApplicationTarget {
        repository,
        planner_task_id,
        candidate,
        expected_head,
    } = target;
    ensure(
        git_text(repository, &["rev-parse", "main"])? == expected_head,
        "the target branch moved before explicit application".into(),
    )?;
    let response = rpc(
        client,
        endpoint,
        admin,
        &unique_id("apply-candidate"),
        Command::ApplyDelivery {
            planner_task_id: planner_task_id.to_owned(),
            candidate_revision: candidate.clone(),
            expected_branch: "main".into(),
            expected_head: expected_head.to_owned(),
        },
    )?;
    match response {
        Response::CandidateApplication { application } => match *application {
            deskbound_protocol::application::CandidateApplication::Applied { revision, branch } => {
                ensure(
                    revision == *candidate,
                    "the applied revision does not match the accepted candidate".into(),
                )?;
                ensure(branch == "main", "the applied branch is not main".into())?;
            }
            other => return Err(format!("candidate was not applied: {other:?}")),
        },
        other => {
            return Err(format!(
                "expected an application outcome, received {other:?}"
            ));
        }
    }
    ensure(
        git_text(repository, &["rev-parse", "main"])? == candidate.as_str(),
        "the target branch did not advance to the accepted candidate".into(),
    )?;
    Ok(())
}

#[test]
fn gate_b_complete_team_delivery_journey() -> Result<(), Failure> {
    run_journey(None)
}

#[test]
fn delivery_journey_on_postgres() -> Result<(), Failure> {
    let Some(database) = support::TemporaryDatabase::create()? else {
        return Ok(());
    };
    run_journey(Some(&database.url))
}

fn run_journey(database_url: Option<&str>) -> Result<(), Failure> {
    let started_at = unix_seconds();
    let root = temporary_root()?;
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir)
        .map_err(|error| format!("service data directory cannot be created: {error}"))?;

    let clean_check =
        "#!/bin/sh\nset -e\ntest -f fixed.txt\nprintf 'gate-b-check: fixed.txt present\\n'\n";
    let (clean_repository, clean_base) = create_repository(&root, "clean-repository", clean_check)?;
    let correction_check = "#!/bin/sh\nset -e\ntest -f fixed.txt\ntest -f repaired.txt\nprintf 'gate-b-check: fixed.txt and repaired.txt present\\n'\n";
    let (correction_repository, correction_base) =
        create_repository(&root, "correction-repository", correction_check)?;

    let token = random_token()?;
    let service_binary = resolve_service_binary()?;
    let client = Client::new();
    let mut service = ServiceProcess::start(&service_binary, &data_dir, &token, database_url)?;
    let service_pid = service.pid;

    let clean = run_clean_delivery(
        &client,
        &service.endpoint,
        &token,
        &clean_repository,
        &clean_base,
    )?;

    let corrected = run_corrected_delivery(
        &client,
        &service.endpoint,
        &token,
        &correction_repository,
        &correction_base,
    )?;

    let target_head_before = git_text(&correction_repository, &["rev-parse", "main"])?;
    let acceptance_revision = CandidateRevision::parse(corrected.acceptance_revision.clone())?;
    apply_accepted_candidate(
        &client,
        &service.endpoint,
        &token,
        ApplicationTarget {
            repository: &correction_repository,
            planner_task_id: &corrected.planner_task_id,
            candidate: &acceptance_revision,
            expected_head: &correction_base,
        },
    )?;
    let target_head_after = git_text(&correction_repository, &["rev-parse", "main"])?;
    assert_eq!(target_head_after, corrected.acceptance_revision);
    assert_eq!(
        fs::read_to_string(correction_repository.join("repaired.txt"))
            .map_err(|error| format!("applied repaired.txt cannot be read: {error}"))?,
        "repaired after the failed verification\n"
    );
    assert_eq!(
        git_text(&clean_repository, &["rev-parse", "main"])?,
        clean_base
    );

    let completed_at = unix_seconds();
    let report_directory = root.join("gate-b-report");
    fs::create_dir_all(&report_directory)
        .map_err(|error| format!("report directory cannot be created: {error}"))?;
    let report_path = report_directory.join("report.json");

    let builder_records = |builders: &[BuilderRecord]| {
        builders
            .iter()
            .map(|builder| {
                serde_json::json!({
                    "assignment_id": builder.assignment_id,
                    "task_id": builder.task_id,
                    "run_id": builder.run_id,
                    "revision": builder.revision
                })
            })
            .collect::<Vec<_>>()
    };

    let report = serde_json::json!({
        "clean_delivery": {
            "repository": clean_repository.to_string_lossy(),
            "base_sha": clean_base,
            "candidate_sha": clean.candidate,
            "plan_hash": clean.plan_hash,
            "planner_task_id": clean.planner_task_id,
            "planner_run_id": clean.planner_run_id,
            "builders": builder_records(&clean.builders),
            "tester": {
                "task_id": clean.tester_task_id,
                "run_id": clean.tester_run_id,
                "verification_id": clean.tester_verification_id,
                "exit": clean.tester_exit
            },
            "reviewer": {
                "task_id": clean.reviewer_task_id,
                "run_id": clean.reviewer_run_id
            },
            "acceptance_revision": clean.acceptance_revision
        },
        "correction_delivery": {
            "repository": correction_repository.to_string_lossy(),
            "base_sha": correction_base,
            "plan_hash": corrected.plan_hash,
            "planner_task_id": corrected.planner_task_id,
            "planner_run_id": corrected.planner_run_id,
            "initial_builders": builder_records(&corrected.initial_builders),
            "failing_candidate_sha": corrected.failing_candidate,
            "failing_verification": {
                "verification_id": corrected.failing_verification_id,
                "exit": corrected.failing_exit
            },
            "correction_count": corrected.correction_count,
            "correction_task_ids": corrected.correction_task_ids,
            "candidate_sha": corrected.correction_candidate,
            "tester": {
                "task_id": corrected.tester_task_id,
                "run_id": corrected.tester_run_id,
                "verification_id": corrected.tester_verification_id,
                "exit": corrected.tester_exit
            },
            "reviewer": {
                "task_id": corrected.reviewer_task_id,
                "run_id": corrected.reviewer_run_id
            },
            "acceptance_revision": corrected.acceptance_revision
        },
        "acceptance_revision": acceptance_revision.as_str(),
        "target_head_before": target_head_before,
        "target_head_after": target_head_after,
        "service_pids": [service_pid],
        "timestamps": {
            "started_at_unix_seconds": started_at,
            "completed_at_unix_seconds": completed_at
        }
    });
    fs::write(
        &report_path,
        serde_json::to_vec_pretty(&report)
            .map_err(|error| format!("report cannot be serialized: {error}"))?,
    )
    .map_err(|error| format!("report cannot be written: {error}"))?;
    println!("Gate B report: {}", report_path.display());

    service.stop()?;
    Ok(())
}
