use deskbound_protocol::application::{
    CandidateApplication, CandidateRevision, ChangedPathStatus, Command, Reply, Request, Response,
    TaskSpec,
};
use reqwest::Client;
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command as ProcessCommand, Stdio},
    sync::mpsc,
    time::Duration,
};

const TOKEN: &str = "repository-changes-integration-token";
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

fn commit_candidate(worktree: &Path, name: &str, contents: &[u8]) -> Result<String, String> {
    std::fs::write(worktree.join(name), contents).map_err(|error| error.to_string())?;
    git(worktree, &["add", "-A"])?;
    git(
        worktree,
        &[
            "-c",
            "user.name=DeskBound Integration",
            "-c",
            "user.email=integration@deskbound.invalid",
            "commit",
            "-q",
            "-m",
            "candidate change",
        ],
    )?;
    git_text(worktree, &["rev-parse", "HEAD"])
}

struct ServiceProcess {
    child: Child,
    endpoint: String,
}

impl ServiceProcess {
    fn start(data_dir: &Path, token: &str) -> Result<Self, String> {
        let stderr_path = data_dir.join("service.stderr");
        let stderr = std::fs::File::create(&stderr_path).map_err(|error| error.to_string())?;
        let mut child = ProcessCommand::new(env!("CARGO_BIN_EXE_deskbound-service"))
            .arg("--data-dir")
            .arg(data_dir)
            .arg("--port")
            .arg("0")
            .env("DESKBOUND_TOKEN", token)
            .env_remove("DATABASE_URL")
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

async fn wait_for_worktree(
    client: &Client,
    endpoint: &str,
    token: &str,
    task_id: &str,
) -> Result<(PathBuf, String), String> {
    let deadline = std::time::Instant::now() + WAIT_LIMIT;
    loop {
        if let Response::Snapshot { snapshot } =
            rpc(client, endpoint, token, Command::Snapshot).await?
        {
            if let Some(task) = snapshot.tasks.iter().find(|task| task.id == task_id) {
                if let (Some(path), Some(base)) = (&task.worktree_path, &task.base_revision) {
                    if Path::new(path).is_dir() {
                        return Ok((PathBuf::from(path), base.clone()));
                    }
                }
            }
        }
        if std::time::Instant::now() >= deadline {
            return Err("Timed out waiting for the candidate worktree".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn delegate_and_checkpoint(
    client: &Client,
    endpoint: &str,
    repository: &Repository,
    base: &str,
    file_name: &str,
) -> Result<(String, String), String> {
    let spec = TaskSpec {
        base_revision: Some(base.to_owned()),
        agent_id: "builder".into(),
        title: "Repository changes integration".into(),
        project_path: repository.path.to_string_lossy().into_owned(),
        parent_task_id: None,
        dependencies: Vec::new(),
    };
    let task_id = match rpc(client, endpoint, TOKEN, Command::DelegateTask { spec }).await? {
        Response::TaskCreated { task, .. } => task.id,
        other => return Err(format!("unexpected delegate response {other:?}")),
    };
    let (worktree, prepared_base) = wait_for_worktree(client, endpoint, TOKEN, &task_id).await?;
    assert_eq!(prepared_base, base);
    let candidate = commit_candidate(&worktree, file_name, b"candidate contents\n")?;
    assert_ne!(candidate, base);
    match rpc(
        client,
        endpoint,
        TOKEN,
        Command::FinishTask {
            task_id: task_id.clone(),
            success: true,
            summary: "candidate checkpointed".into(),
            revision: Some(candidate.clone()),
        },
    )
    .await?
    {
        Response::Accepted => {}
        other => return Err(format!("unexpected finish response {other:?}")),
    }
    Ok((task_id, candidate))
}

#[tokio::test]
async fn rpc_inspects_and_applies_a_candidate() -> Result<(), String> {
    let data = TemporaryDirectory::new("repository-changes-data")?;
    let repository = Repository::create("repository-changes-target")?;
    let base = repository.head()?;
    let service = ServiceProcess::start(&data.path, TOKEN)?;
    let client = Client::new();
    let (task_id, candidate) = delegate_and_checkpoint(
        &client,
        &service.endpoint,
        &repository,
        &base,
        "candidate.txt",
    )
    .await?;
    assert_eq!(repository.head()?, base);
    assert_eq!(repository.branch()?, "main");
    assert!(repository.is_clean()?);

    let changes = match rpc(
        &client,
        &service.endpoint,
        TOKEN,
        Command::InspectCandidate {
            task_id: task_id.clone(),
            path_offset: 0,
            path_limit: 200,
        },
    )
    .await?
    {
        Response::CandidateChanges { changes } => changes,
        other => return Err(format!("unexpected inspection response {other:?}")),
    };
    assert_eq!(changes.identity.base_revision, base);
    assert_eq!(changes.identity.candidate_revision.as_str(), candidate);
    assert_eq!(
        changes.identity.repository,
        repository
            .path
            .canonicalize()
            .map_err(|error| error.to_string())?
            .to_string_lossy()
    );
    assert!(!changes.incomplete);
    assert!(!changes.has_more);
    assert_eq!(
        changes.paths,
        vec![deskbound_protocol::application::ChangedPath {
            path: "candidate.txt".into(),
            status: ChangedPathStatus::Added,
            binary: false,
        }]
    );

    let diff = match rpc(
        &client,
        &service.endpoint,
        TOKEN,
        Command::ReadCandidateDiff {
            task_id: task_id.clone(),
            offset: 0,
            limit: 64 * 1024,
        },
    )
    .await?
    {
        Response::CandidateDiff { diff } => diff,
        other => return Err(format!("unexpected diff response {other:?}")),
    };
    assert_eq!(diff.identity.candidate_revision.as_str(), candidate);
    assert_eq!(diff.offset, 0);
    assert_eq!(diff.next_offset, None);
    assert!(diff.unavailable.is_none());
    assert!(diff.text.contains("candidate.txt"));
    assert!(diff.text.contains("candidate contents"));
    assert_eq!(diff.total_bytes, diff.text.len() as u64);

    let application = match rpc(
        &client,
        &service.endpoint,
        TOKEN,
        Command::ApplyCandidate {
            task_id: task_id.clone(),
            candidate_revision: CandidateRevision::parse(candidate.clone())?,
            expected_branch: "main".into(),
            expected_head: base.clone(),
        },
    )
    .await?
    {
        Response::CandidateApplication { application } => application,
        other => return Err(format!("unexpected application response {other:?}")),
    };
    match *application {
        CandidateApplication::Applied { revision, branch } => {
            assert_eq!(revision.as_str(), candidate);
            assert_eq!(branch, "main");
        }
        other => return Err(format!("unexpected application outcome {other:?}")),
    }
    assert_eq!(repository.head()?, candidate);
    assert_eq!(repository.branch()?, "main");
    assert!(repository.is_clean()?);
    assert_eq!(
        std::fs::read_to_string(repository.path.join("candidate.txt"))
            .map_err(|error| error.to_string())?,
        "candidate contents\n"
    );
    Ok(())
}

#[tokio::test]
async fn rpc_rejects_dirty_and_untracked_targets() -> Result<(), String> {
    let data = TemporaryDirectory::new("repository-changes-dirty-data")?;
    let repository = Repository::create("repository-changes-dirty-target")?;
    let base = repository.head()?;
    let service = ServiceProcess::start(&data.path, TOKEN)?;
    let client = Client::new();
    let (task_id, candidate) = delegate_and_checkpoint(
        &client,
        &service.endpoint,
        &repository,
        &base,
        "candidate.txt",
    )
    .await?;
    std::fs::write(repository.path.join("README.md"), b"modified target\n")
        .map_err(|error| error.to_string())?;
    let modified = match rpc(
        &client,
        &service.endpoint,
        TOKEN,
        Command::ApplyCandidate {
            task_id: task_id.clone(),
            candidate_revision: CandidateRevision::parse(candidate.clone())?,
            expected_branch: "main".into(),
            expected_head: base.clone(),
        },
    )
    .await?
    {
        Response::CandidateApplication { application } => application,
        other => return Err(format!("unexpected application response {other:?}")),
    };
    match *modified {
        CandidateApplication::DirtyTarget { paths } => {
            assert_eq!(paths, vec!["README.md".to_owned()]);
        }
        other => return Err(format!("unexpected application outcome {other:?}")),
    }
    assert_eq!(repository.head()?, base);
    assert!(!repository.is_clean()?);
    assert!(!repository.path.join("candidate.txt").exists());
    git(&repository.path, &["checkout", "--", "README.md"])?;
    std::fs::write(repository.path.join("untracked.txt"), b"untracked target\n")
        .map_err(|error| error.to_string())?;
    let untracked = match rpc(
        &client,
        &service.endpoint,
        TOKEN,
        Command::ApplyCandidate {
            task_id,
            candidate_revision: CandidateRevision::parse(candidate)?,
            expected_branch: "main".into(),
            expected_head: base.clone(),
        },
    )
    .await?
    {
        Response::CandidateApplication { application } => application,
        other => return Err(format!("unexpected application response {other:?}")),
    };
    match *untracked {
        CandidateApplication::DirtyTarget { paths } => {
            assert_eq!(paths, vec!["untracked.txt".to_owned()]);
        }
        other => return Err(format!("unexpected application outcome {other:?}")),
    }
    assert_eq!(repository.head()?, base);
    Ok(())
}
