use deskbound_protocol::application::{
    CandidateApplication, CandidateRevision, ChangedPath, Command, MAXIMUM_CANDIDATE_PATHS,
    MAXIMUM_DIFF_PAGE_BYTES, MAXIMUM_VERIFICATION_OUTPUT_PAGE_BYTES, MessageKind, Reply, Request,
    Response, Snapshot, TaskRecord, TaskSpec, TaskState, ThreadMessage, VerificationRun,
    VerificationState,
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

const WAIT_LIMIT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const RPC_TIMEOUT: Duration = Duration::from_secs(15);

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
    let path = std::env::temp_dir().join(format!("deskbound-gate-a-{}", unique_suffix()));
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

fn commit_with_deskbound_identity(directory: &Path, message: &str) -> Result<(), Failure> {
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
    Ok(())
}

fn create_repository(root: &Path) -> Result<(PathBuf, String), Failure> {
    let repository = root.join("repository");
    fs::create_dir_all(&repository)
        .map_err(|error| format!("repository directory cannot be created: {error}"))?;
    git(&repository, &["init", "-q"])?;
    git(&repository, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
    fs::write(
        repository.join("README.md"),
        "Disposable repository for the supervised Gate A journey.\n",
    )
    .map_err(|error| format!("repository README cannot be written: {error}"))?;
    fs::write(
        repository.join("check.sh"),
        "#!/bin/sh\nset -e\ntest -f fixed.txt\nprintf 'gate-a-check: fixed.txt present\\n'\n",
    )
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

fn wait_for_running_task(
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

fn run_verification(
    client: &Client,
    endpoint: &str,
    token: &str,
    task_id: &str,
    program: &str,
    arguments: &[&str],
) -> Result<VerificationRun, Failure> {
    match rpc(
        client,
        endpoint,
        token,
        &unique_id("run-verification"),
        Command::RunVerification {
            task_id: task_id.to_owned(),
            program: program.to_owned(),
            arguments: arguments
                .iter()
                .map(|argument| (*argument).to_owned())
                .collect(),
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

fn read_candidate_diff_text(
    client: &Client,
    endpoint: &str,
    token: &str,
    task_id: &str,
) -> Result<String, Failure> {
    let mut offset = 0u64;
    let mut collected = String::new();
    loop {
        let command_id = unique_id("read-candidate-diff");
        match rpc(
            client,
            endpoint,
            token,
            &command_id,
            Command::ReadCandidateDiff {
                task_id: task_id.to_owned(),
                offset,
                limit: MAXIMUM_DIFF_PAGE_BYTES,
            },
        )? {
            Response::CandidateDiff { diff } => {
                if diff.request_id != command_id {
                    return Err(format!(
                        "diff page request ID {} does not match {command_id}",
                        diff.request_id
                    ));
                }
                if diff.offset != offset {
                    return Err(format!(
                        "diff page offset {} does not match requested {offset}",
                        diff.offset
                    ));
                }
                if let Some(reason) = diff.unavailable {
                    return Err(format!("candidate diff is unavailable: {reason}"));
                }
                collected.push_str(&diff.text);
                match diff.next_offset {
                    Some(next) => {
                        if next <= offset {
                            return Err("candidate diff cursor did not advance".into());
                        }
                        offset = next;
                    }
                    None => return Ok(collected),
                }
            }
            other => return Err(format!("expected candidate diff, received {other:?}")),
        }
    }
}

fn read_all_thread_messages(
    client: &Client,
    endpoint: &str,
    token: &str,
    thread_id: &str,
) -> Result<Vec<ThreadMessage>, Failure> {
    match rpc(
        client,
        endpoint,
        token,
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

fn changed_paths_include(paths: &[ChangedPath], path: &str) -> bool {
    paths.iter().any(|changed| changed.path == path)
}

fn terminal_exit_code(run: &VerificationRun) -> Result<i32, Failure> {
    match &run.state {
        VerificationState::Completed { exit_code } => Ok(*exit_code),
        other => Err(format!(
            "verification ended without an exit code: {other:?}"
        )),
    }
}

#[test]
fn gate_a_supervised_single_agent_journey() -> Result<(), Failure> {
    run_journey(None)
}

#[test]
fn gate_a_journey_on_postgres() -> Result<(), Failure> {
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
    let (repository, base_sha) = create_repository(&root)?;
    let token = random_token()?;
    let service_binary = resolve_service_binary()?;
    let client = Client::new();

    let mut service = ServiceProcess::start(&service_binary, &data_dir, &token, database_url)?;
    let first_service_pid = service.pid;

    let delegate_id = unique_id("delegate-gate-a");
    let (first_task, first_credential) = match rpc(
        &client,
        &service.endpoint,
        &token,
        &delegate_id,
        Command::DelegateTask {
            spec: TaskSpec {
                base_revision: Some(base_sha.clone()),
                agent_id: "builder".into(),
                title: "Repair the failing check in the disposable repository".into(),
                project_path: repository.to_string_lossy().into_owned(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
        },
    )? {
        Response::TaskCreated { task, token } => (*task, token),
        other => return Err(format!("expected a created task, received {other:?}")),
    };

    let running_first = wait_for_running_task(&client, &service.endpoint, &token, &first_task.id)?;
    let first_worktree = running_first
        .worktree_path
        .clone()
        .ok_or("first run has no worktree after starting")?;
    assert_eq!(running_first.run_id, first_task.run_id);
    assert_eq!(
        running_first.base_revision.as_deref(),
        Some(base_sha.as_str())
    );

    let failing = run_verification(
        &client,
        &service.endpoint,
        &token,
        &first_task.id,
        "sh",
        &["-c", "./check.sh"],
    )?;
    assert_eq!(failing.candidate_revision.as_str(), base_sha);
    let failing = wait_for_terminal_verification(
        &client,
        &service.endpoint,
        &token,
        &first_task.id,
        &failing.id,
    )?;
    let failing_exit = terminal_exit_code(&failing)?;
    assert_ne!(failing_exit, 0, "the base fixture check must fail");
    let (failing_output, failing_bytes) =
        read_verification_text(&client, &service.endpoint, &token, &failing.id)?;
    assert!(failing_output.len() as u64 == failing_bytes);
    assert!(!failing_output.contains("gate-a-check"));

    let worktree = PathBuf::from(&first_worktree);
    fs::write(worktree.join("fixed.txt"), "fixed by the supervised run\n")
        .map_err(|error| format!("fixed.txt cannot be written in the worktree: {error}"))?;
    commit_with_deskbound_identity(&worktree, "repair the failing check")?;
    let candidate_sha = git_text(&worktree, &["rev-parse", "HEAD"])?;
    assert_ne!(candidate_sha, base_sha);

    match rpc(
        &client,
        &service.endpoint,
        &token,
        &unique_id("finish-first"),
        Command::FinishTask {
            task_id: first_task.id.clone(),
            success: true,
            summary: "Check repaired and committed".into(),
            revision: Some(candidate_sha.clone()),
        },
    )? {
        Response::Accepted => {}
        other => return Err(format!("expected finish acceptance, received {other:?}")),
    }

    let changes = match rpc(
        &client,
        &service.endpoint,
        &token,
        &unique_id("inspect-candidate"),
        Command::InspectCandidate {
            task_id: first_task.id.clone(),
            path_offset: 0,
            path_limit: MAXIMUM_CANDIDATE_PATHS,
        },
    )? {
        Response::CandidateChanges { changes } => *changes,
        other => return Err(format!("expected candidate changes, received {other:?}")),
    };
    assert_eq!(changes.identity.task_id, first_task.id);
    assert_eq!(changes.identity.run_id, first_task.run_id);
    assert_eq!(changes.identity.base_revision, base_sha);
    assert_eq!(changes.identity.candidate_revision.as_str(), candidate_sha);
    assert_eq!(changes.target_branch, "main");
    assert_eq!(changes.target_head.as_deref(), Some(base_sha.as_str()));
    assert!(changed_paths_include(&changes.paths, "fixed.txt"));
    assert!(!changes.incomplete);
    assert!(!changes.has_more);

    let diff_text = read_candidate_diff_text(&client, &service.endpoint, &token, &first_task.id)?;
    assert!(diff_text.contains("fixed.txt"));

    let passing = run_verification(
        &client,
        &service.endpoint,
        &token,
        &first_task.id,
        "sh",
        &["-c", "./check.sh"],
    )?;
    assert_eq!(passing.candidate_revision.as_str(), candidate_sha);
    let passing = wait_for_terminal_verification(
        &client,
        &service.endpoint,
        &token,
        &first_task.id,
        &passing.id,
    )?;
    let passing_exit = terminal_exit_code(&passing)?;
    assert_eq!(passing_exit, 0, "the repaired check must pass");
    let (passing_output, passing_bytes) =
        read_verification_text(&client, &service.endpoint, &token, &passing.id)?;
    assert!(passing_output.contains("gate-a-check: fixed.txt present"));
    assert_eq!(passing_output.len() as u64, passing_bytes);

    let target_head_before = git_text(&repository, &["rev-parse", "main"])?;
    assert_eq!(target_head_before, base_sha);
    let application = match rpc(
        &client,
        &service.endpoint,
        &token,
        &unique_id("apply-candidate"),
        Command::ApplyCandidate {
            task_id: first_task.id.clone(),
            candidate_revision: CandidateRevision::parse(candidate_sha.clone())?,
            expected_branch: changes.target_branch.clone(),
            expected_head: changes.identity.base_revision.clone(),
        },
    )? {
        Response::CandidateApplication { application } => *application,
        other => {
            return Err(format!(
                "expected an application outcome, received {other:?}"
            ));
        }
    };
    match &application {
        CandidateApplication::Applied { revision, branch } => {
            assert_eq!(revision.as_str(), candidate_sha);
            assert_eq!(branch, "main");
        }
        other => return Err(format!("candidate was not applied: {other:?}")),
    }
    let target_head_after = git_text(&repository, &["rev-parse", "main"])?;
    assert_eq!(target_head_after, candidate_sha);
    assert_eq!(
        fs::read_to_string(repository.join("fixed.txt"))
            .map_err(|error| format!("applied fixed.txt cannot be read: {error}"))?,
        "fixed by the supervised run\n"
    );

    let continuation_title = "Continue from the applied revision";
    let (second_task, second_credential) = match rpc(
        &client,
        &service.endpoint,
        &token,
        &unique_id("continue-conversation"),
        Command::ContinueConversation {
            thread_id: first_task.thread_id.clone(),
            title: continuation_title.into(),
            base_revision: Some(candidate_sha.clone()),
        },
    )? {
        Response::TaskCreated { task, token } => (*task, token),
        other => return Err(format!("expected a continued task, received {other:?}")),
    };
    assert_ne!(second_task.id, first_task.id);
    assert_ne!(second_task.run_id, first_task.run_id);
    assert_eq!(second_task.thread_id, first_task.thread_id);
    assert_ne!(second_credential, first_credential);
    assert_eq!(
        second_task.spec.base_revision.as_deref(),
        Some(candidate_sha.as_str())
    );

    let running_second =
        wait_for_running_task(&client, &service.endpoint, &token, &second_task.id)?;
    let second_worktree = running_second
        .worktree_path
        .clone()
        .ok_or("second run has no worktree after starting")?;
    assert_ne!(second_worktree, first_worktree);
    assert_eq!(
        running_second.base_revision.as_deref(),
        Some(candidate_sha.as_str())
    );

    let messages =
        read_all_thread_messages(&client, &service.endpoint, &token, &first_task.thread_id)?;
    assert!(
        messages
            .iter()
            .any(|message| message.run_id == first_task.run_id)
    );
    assert!(
        messages
            .iter()
            .any(|message| message.run_id == second_task.run_id)
    );
    assert!(
        messages
            .iter()
            .all(|message| message.thread_id == first_task.thread_id)
    );
    assert!(
        messages
            .iter()
            .any(|message| message.text == continuation_title)
    );

    let expired = rpc(
        &client,
        &service.endpoint,
        &first_credential,
        &unique_id("old-credential-note"),
        Command::ReportMessage {
            task_id: first_task.id.clone(),
            message_id: unique_id("old-credential-message"),
            kind: MessageKind::Assistant,
            text: "This mutation must be rejected".into(),
            append: false,
        },
    );
    let expired = expired.err().ok_or("the old run credential was accepted")?;
    assert!(
        expired.contains("expired"),
        "old credential rejection was unexpected: {expired}"
    );

    match rpc(
        &client,
        &service.endpoint,
        &token,
        &unique_id("finish-second"),
        Command::FinishTask {
            task_id: second_task.id.clone(),
            success: true,
            summary: "Continuation finished after the applied revision".into(),
            revision: Some(candidate_sha.clone()),
        },
    )? {
        Response::Accepted => {}
        other => return Err(format!("expected finish acceptance, received {other:?}")),
    }
    let messages_before_restart =
        read_all_thread_messages(&client, &service.endpoint, &token, &first_task.thread_id)?;

    service.stop()?;

    let mut restarted = ServiceProcess::start(&service_binary, &data_dir, &token, database_url)?;
    let second_service_pid = restarted.pid;
    let reopened = fetch_snapshot(&client, &restarted.endpoint, &token)?;
    assert_eq!(reopened.conversations.len(), 1);
    let conversation = reopened
        .conversations
        .iter()
        .find(|conversation| conversation.id == first_task.thread_id)
        .ok_or("the conversation did not survive the restart")?;
    assert_eq!(
        conversation.run_task_ids,
        vec![first_task.id.clone(), second_task.id.clone()]
    );
    assert_eq!(reopened.tasks.len(), 2);
    for expected in [&first_task, &second_task] {
        let restored = reopened
            .tasks
            .iter()
            .find(|task| task.id == expected.id)
            .ok_or_else(|| format!("run {} did not survive the restart", expected.id))?;
        assert_eq!(restored.run_id, expected.run_id);
        assert_eq!(restored.thread_id, first_task.thread_id);
        assert_eq!(restored.revision.as_deref(), Some(candidate_sha.as_str()));
        assert!(restored.state.is_terminal());
    }
    let restored_second = reopened
        .tasks
        .iter()
        .find(|task| task.id == second_task.id)
        .ok_or("second run did not survive the restart")?;
    assert_eq!(
        restored_second.base_revision.as_deref(),
        Some(candidate_sha.as_str())
    );
    let messages_after_restart =
        read_all_thread_messages(&client, &restarted.endpoint, &token, &first_task.thread_id)?;
    assert_eq!(messages_after_restart, messages_before_restart);
    assert!(
        messages_after_restart
            .iter()
            .any(|message| message.run_id == first_task.run_id)
    );
    assert!(
        messages_after_restart
            .iter()
            .any(|message| message.run_id == second_task.run_id)
    );

    let completed_at = unix_seconds();
    let report_directory = root.join("gate-a-report");
    fs::create_dir_all(&report_directory)
        .map_err(|error| format!("report directory cannot be created: {error}"))?;
    let report_path = report_directory.join("report.json");
    let report = serde_json::json!({
        "base_sha": base_sha,
        "candidate_sha": &candidate_sha,
        "worktree": first_worktree,
        "continued_worktree": second_worktree,
        "first_run_id": first_task.run_id.as_str(),
        "second_run_id": second_task.run_id.as_str(),
        "first_task_id": first_task.id,
        "second_task_id": second_task.id,
        "conversation_id": first_task.thread_id,
        "verification": {
            "failed_exit": failing_exit,
            "failed_output_bytes": failing_bytes,
            "passed_exit": passing_exit,
            "passed_output_bytes": passing_bytes
        },
        "apply": {
            "status": "applied",
            "revision": &candidate_sha,
            "branch": "main"
        },
        "target_head_before": target_head_before,
        "target_head_after": target_head_after,
        "message_count": messages_after_restart.len(),
        "service_pids": [first_service_pid, second_service_pid],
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
    println!("Gate A report: {}", report_path.display());

    restarted.stop()?;
    Ok(())
}
