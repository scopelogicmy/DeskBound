use deskbound_protocol::application::{
    Command, Reply, Request, Response, TaskSpec, VerificationRun, VerificationState,
};
use reqwest::Client;
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command as ProcessCommand, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

mod support;

const TOKEN: &str = "verification-integration-admin-token";
const TEST_ENCRYPTION_KEY: &str = "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=";
const WAIT_LIMIT: Duration = Duration::from_secs(20);

struct TemporaryDirectory {
    path: PathBuf,
}

impl TemporaryDirectory {
    fn new(label: &str) -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("deskbound-{label}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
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
        let path = std::env::temp_dir().join(format!("deskbound-{label}-{}", uuid::Uuid::new_v4()));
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
                "user.name=DeskBound Integration",
                "-c",
                "user.email=integration@deskbound.invalid",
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

    fn branch(&self) -> Result<String, String> {
        git_text(&self.path, &["rev-parse", "--abbrev-ref", "HEAD"])
    }

    fn is_clean(&self) -> Result<bool, String> {
        Ok(git(&self.path, &["status", "--porcelain"])?.is_empty())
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

struct ServiceProcess {
    child: Child,
    endpoint: String,
}

impl ServiceProcess {
    fn start(data_dir: &Path) -> Result<Self, String> {
        Self::start_with_database(data_dir, None)
    }

    fn start_with_database(data_dir: &Path, database_url: Option<&str>) -> Result<Self, String> {
        let stderr_path = data_dir.join("service.stderr");
        let stderr = std::fs::File::create(&stderr_path).map_err(|error| error.to_string())?;
        let mut child = ProcessCommand::new(env!("CARGO_BIN_EXE_deskbound-service"))
            .arg("--data-dir")
            .arg(data_dir)
            .arg("--port")
            .arg("0")
            .env("DESKBOUND_TOKEN", TOKEN)
            .env("DATABASE_URL", database_url.unwrap_or_default())
            .env("DESKBOUND_ENCRYPTION_KEY", TEST_ENCRYPTION_KEY)
            .stdout(Stdio::piped())
            .stderr(Stdio::from(stderr))
            .spawn()
            .map_err(|error| error.to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or("Service stdout was not captured")?;
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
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
            .map_err(|_| "Service did not report readiness".to_owned())?;
        let Some(ready) = ready else {
            let _ = child.kill();
            let _ = child.wait();
            let diagnostics = std::fs::read_to_string(&stderr_path).unwrap_or_default();
            return Err(format!("Service exited before readiness: {diagnostics}"));
        };
        let endpoint = ready
            .split(" at ")
            .nth(1)
            .ok_or("Service readiness line lacked an endpoint")?
            .trim()
            .to_owned();
        Ok(Self { child, endpoint })
    }
}

impl Drop for ServiceProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn rpc(
    client: &Client,
    endpoint: &str,
    token: &str,
    command: Command,
) -> Result<Response, String> {
    let request = Request {
        command_id: uuid::Uuid::new_v4().to_string(),
        command,
    };
    let reply = client
        .post(format!("{endpoint}/rpc"))
        .header("authorization", format!("Bearer {token}"))
        .timeout(Duration::from_secs(10))
        .json(&request)
        .send()
        .await
        .map_err(|error| error.to_string())?
        .json::<Reply>()
        .await
        .map_err(|error| error.to_string())?;
    reply.result.map_err(|error| error.message)
}

async fn delegate_task(
    client: &Client,
    endpoint: &str,
    repository: &Repository,
    base: &str,
) -> Result<(String, PathBuf), String> {
    let spec = TaskSpec {
        base_revision: Some(base.to_owned()),
        agent_id: "builder".into(),
        title: "Verification integration".into(),
        project_path: repository.path.to_string_lossy().into_owned(),
        parent_task_id: None,
        dependencies: Vec::new(),
    };
    let task_id = match rpc(client, endpoint, TOKEN, Command::DelegateTask { spec }).await? {
        Response::TaskCreated { task, .. } => task.id,
        other => return Err(format!("unexpected delegate response {other:?}")),
    };
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        if let Response::Snapshot { snapshot } =
            rpc(client, endpoint, TOKEN, Command::Snapshot).await?
        {
            if let Some(task) = snapshot.tasks.iter().find(|task| task.id == task_id) {
                if let Some(path) = &task.worktree_path {
                    if Path::new(path).is_dir() {
                        return Ok((task_id, PathBuf::from(path)));
                    }
                }
            }
        }
        if Instant::now() >= deadline {
            return Err("Timed out waiting for the candidate worktree".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn run_verification(
    client: &Client,
    endpoint: &str,
    task_id: &str,
    program: &str,
    arguments: Vec<&str>,
) -> Result<VerificationRun, String> {
    match rpc(
        client,
        endpoint,
        TOKEN,
        Command::RunVerification {
            task_id: task_id.to_owned(),
            program: program.to_owned(),
            arguments: arguments.into_iter().map(str::to_owned).collect(),
        },
    )
    .await?
    {
        Response::Verification { verification } => Ok(*verification),
        other => Err(format!("unexpected verification response {other:?}")),
    }
}

async fn wait_for_terminal(
    client: &Client,
    endpoint: &str,
    task_id: &str,
    verification_id: &str,
) -> Result<VerificationRun, String> {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        if let Response::Verifications { verifications } = rpc(
            client,
            endpoint,
            TOKEN,
            Command::ListVerifications {
                task_id: task_id.to_owned(),
            },
        )
        .await?
        {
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
            return Err("Verification did not reach a terminal state".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn read_page(
    client: &Client,
    endpoint: &str,
    verification_id: &str,
    offset: u64,
    limit: usize,
) -> Result<(String, Option<u64>, u64), String> {
    match rpc(
        client,
        endpoint,
        TOKEN,
        Command::ReadVerificationOutput {
            verification_id: verification_id.to_owned(),
            offset,
            limit,
        },
    )
    .await?
    {
        Response::VerificationOutput {
            text,
            next_offset,
            total_bytes,
            ..
        } => Ok((text, next_offset, total_bytes)),
        other => Err(format!("unexpected output response {other:?}")),
    }
}

fn marker_processes(marker: &str) -> Result<String, String> {
    let output = ProcessCommand::new("pgrep")
        .args(["-f", marker])
        .output()
        .map_err(|error| error.to_string())?;
    match output.status.code() {
        Some(0) | Some(1) => Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned()),
        _ => Err(String::from_utf8_lossy(&output.stderr).trim().to_owned()),
    }
}

#[tokio::test]
async fn rpc_runs_and_pages_verification_output() -> Result<(), String> {
    let data = TemporaryDirectory::new("verification-rpc-data")?;
    let repository = Repository::create("verification-rpc-repository")?;
    let base = repository.head()?;
    let service = ServiceProcess::start(&data.path)?;
    let client = Client::new();
    let (task_id, worktree) = delegate_task(&client, &service.endpoint, &repository, &base).await?;

    let verification = run_verification(
        &client,
        &service.endpoint,
        &task_id,
        "sh",
        vec!["-c", "printf 'failure-output'; exit 7"],
    )
    .await?;
    assert_eq!(verification.state, VerificationState::Running);
    assert_eq!(verification.task_id, task_id);
    assert_eq!(verification.candidate_revision.as_str(), base);
    assert_eq!(verification.working_directory, worktree.to_string_lossy());
    assert_eq!(verification.program, "sh");

    let completed =
        wait_for_terminal(&client, &service.endpoint, &task_id, &verification.id).await?;
    assert_eq!(
        completed.state,
        VerificationState::Completed { exit_code: 7 }
    );
    assert_eq!(completed.total_bytes, "failure-output".len() as u64);
    let (text, next_offset, total_bytes) =
        read_page(&client, &service.endpoint, &verification.id, 0, 64 * 1024).await?;
    assert_eq!(text, "failure-output");
    assert_eq!(next_offset, None);
    assert_eq!(total_bytes, "failure-output".len() as u64);

    let log_path = data
        .path
        .join("verification")
        .join(format!("{}.log", verification.id));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&log_path)
            .map_err(|error| error.to_string())?
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    let large = run_verification(
        &client,
        &service.endpoint,
        &task_id,
        "sh",
        vec![
            "-c",
            "printf '%*s' 65535 '' | tr ' ' 'a'; printf '\\303\\251'; printf 'tail'",
        ],
    )
    .await?;
    let large = wait_for_terminal(&client, &service.endpoint, &task_id, &large.id).await?;
    assert_eq!(large.state, VerificationState::Completed { exit_code: 0 });
    assert_eq!(large.total_bytes, 65541);

    let (first_page, first_next, first_total) =
        read_page(&client, &service.endpoint, &large.id, 0, 64 * 1024).await?;
    assert_eq!(first_page.len(), 65535);
    assert_eq!(first_next, Some(65535));
    assert_eq!(first_total, 65541);
    assert!(
        read_page(&client, &service.endpoint, &large.id, 65536, 4)
            .await
            .is_err()
    );
    assert!(
        read_page(&client, &service.endpoint, &large.id, 65535, 1)
            .await
            .is_err()
    );
    let (split, split_next, _) = read_page(&client, &service.endpoint, &large.id, 65535, 4).await?;
    assert_eq!(split, "éta");
    assert_eq!(split_next, Some(65539));

    let mut collected = Vec::new();
    let mut offset = 0u64;
    for _ in 0..4 {
        let (text, next, _) =
            read_page(&client, &service.endpoint, &large.id, offset, 64 * 1024).await?;
        collected.extend_from_slice(text.as_bytes());
        match next {
            Some(next) => {
                assert!(next > offset);
                offset = next;
            }
            None => break,
        }
    }
    let mut expected = vec![b'a'; 65535];
    expected.extend_from_slice("étail".as_bytes());
    assert_eq!(collected, expected);

    assert!(
        read_page(&client, &service.endpoint, "missing-verification", 0, 16)
            .await
            .is_err()
    );
    assert!(
        run_verification(&client, &service.endpoint, &task_id, "", Vec::new())
            .await
            .is_err()
    );
    assert!(
        run_verification(
            &client,
            &service.endpoint,
            &task_id,
            "sh",
            vec!["-c", "exit 0", "\0"]
        )
        .await
        .is_err()
    );
    assert!(
        run_verification(
            &client,
            &service.endpoint,
            &task_id,
            "sh",
            vec!["argument"; 65]
        )
        .await
        .is_err()
    );
    let long_argument = "x".repeat(4097);
    assert!(
        run_verification(
            &client,
            &service.endpoint,
            &task_id,
            "sh",
            vec![&long_argument]
        )
        .await
        .is_err()
    );
    assert!(
        run_verification(&client, &service.endpoint, "missing-task", "sh", Vec::new())
            .await
            .is_err()
    );

    assert_eq!(repository.head()?, base);
    assert_eq!(repository.branch()?, "main");
    assert!(repository.is_clean()?);
    Ok(())
}

#[tokio::test]
async fn rpc_cancels_a_running_verification() -> Result<(), String> {
    let data = TemporaryDirectory::new("verification-cancel-data")?;
    let repository = Repository::create("verification-cancel-repository")?;
    let base = repository.head()?;
    let service = ServiceProcess::start(&data.path)?;
    let client = Client::new();
    let (task_id, _) = delegate_task(&client, &service.endpoint, &repository, &base).await?;
    let marker = format!("deskbound-verification-marker-{}", uuid::Uuid::new_v4());
    let script = format!("while true; do sleep 1; done # {marker}");
    let verification = run_verification(
        &client,
        &service.endpoint,
        &task_id,
        "sh",
        vec!["-c", &script],
    )
    .await?;
    assert_eq!(verification.state, VerificationState::Running);

    let cancelled = match rpc(
        &client,
        &service.endpoint,
        TOKEN,
        Command::CancelVerification {
            verification_id: verification.id.clone(),
        },
    )
    .await?
    {
        Response::Verification { verification } => *verification,
        other => return Err(format!("unexpected cancellation response {other:?}")),
    };
    assert_eq!(cancelled.state, VerificationState::Cancelled);

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = marker_processes(&marker)?;
        if remaining.is_empty() {
            break;
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "Cancelled verification process survived: {remaining}"
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let repeated = match rpc(
        &client,
        &service.endpoint,
        TOKEN,
        Command::CancelVerification {
            verification_id: verification.id.clone(),
        },
    )
    .await?
    {
        Response::Verification { verification } => *verification,
        other => {
            return Err(format!(
                "unexpected repeated cancellation response {other:?}"
            ));
        }
    };
    assert_eq!(repeated.state, VerificationState::Cancelled);
    let listed = wait_for_terminal(&client, &service.endpoint, &task_id, &verification.id).await?;
    assert_eq!(listed.state, VerificationState::Cancelled);

    assert_eq!(repository.head()?, base);
    assert_eq!(repository.branch()?, "main");
    assert!(repository.is_clean()?);
    Ok(())
}

#[test]
fn verification_command_does_not_see_service_secrets() -> Result<(), String> {
    let database = support::TemporaryDatabase::create()?;
    let data = TemporaryDirectory::new("verification-secrets-data")?;
    let repository = Repository::create("verification-secrets-repository")?;
    let base = repository.head()?;
    let service = ServiceProcess::start_with_database(
        &data.path,
        database.as_ref().map(|database| database.url.as_str()),
    )?;
    let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
    runtime.block_on(async {
        let client = Client::new();
        let (task_id, _) = delegate_task(&client, &service.endpoint, &repository, &base).await?;
        let verification = run_verification(
            &client,
            &service.endpoint,
            &task_id,
            "sh",
            vec![
                "-c",
                "test -z \"${DATABASE_URL+set}\" && test -z \"${DESKBOUND_TOKEN+set}\" && test -z \"${DESKBOUND_ENCRYPTION_KEY+set}\"",
            ],
        )
        .await?;
        let completed =
            wait_for_terminal(&client, &service.endpoint, &task_id, &verification.id).await?;
        assert_eq!(
            completed.state,
            VerificationState::Completed { exit_code: 0 }
        );
        Ok(())
    })
}
