use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;

use bevy_egui::egui;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RepositoryState {
    Empty,
    Checking,
    Ready(Repository),
    NotRepository(String),
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Repository {
    pub(super) path: PathBuf,
    pub(super) head: String,
    pub(super) branch: String,
    pub(super) dirty: bool,
}

#[derive(Clone)]
struct Worker {
    requests: SyncSender<Request>,
    results: Arc<Mutex<Receiver<ResultMessage>>>,
}

enum Request {
    Probe(String),
    Browse,
}

struct ResultMessage {
    requested_path: Option<String>,
    result: WorkerResult,
}

enum WorkerResult {
    Probe(RepositoryState),
    Browse(Option<PathBuf>),
}

#[derive(Clone)]
pub(super) struct ProjectState {
    worker: Worker,
    requested_path: String,
    repository: RepositoryState,
    browse_pending: bool,
    probe_queued: bool,
}

impl Default for ProjectState {
    fn default() -> Self {
        let (request_sender, request_receiver) = mpsc::sync_channel(1);
        let (result_sender, result_receiver) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("deskbound-project-probe".into())
            .spawn(move || worker_loop(request_receiver, result_sender))
            .ok();
        Self {
            worker: Worker {
                requests: request_sender,
                results: Arc::new(Mutex::new(result_receiver)),
            },
            requested_path: String::new(),
            repository: RepositoryState::Empty,
            browse_pending: false,
            probe_queued: false,
        }
    }
}

impl ProjectState {
    pub(super) fn project_path(&self) -> &str {
        &self.requested_path
    }

    pub(super) fn repository(&self) -> &RepositoryState {
        &self.repository
    }

    pub(super) fn browse_pending(&self) -> bool {
        self.browse_pending
    }
}

pub(super) fn update(context: &egui::Context, path: &str) -> ProjectState {
    let id = egui::Id::new("task_composer_project_state");
    let mut state = context.data_mut(|data| data.get_temp::<ProjectState>(id).unwrap_or_default());
    receive_results(&mut state);
    if state.requested_path != path {
        state.requested_path = path.to_owned();
        state.probe_queued = false;
        state.repository = if path.trim().is_empty() {
            RepositoryState::Empty
        } else {
            RepositoryState::Checking
        };
    }
    if matches!(state.repository, RepositoryState::Checking) && !state.probe_queued {
        state.probe_queued = state
            .worker
            .requests
            .try_send(Request::Probe(state.requested_path.clone()))
            .is_ok();
    }
    context.data_mut(|data| data.insert_temp(id, state.clone()));
    state
}

pub(super) fn browse(state: &mut ProjectState) {
    state.browse_pending = state.worker.requests.try_send(Request::Browse).is_ok();
}

fn receive_results(state: &mut ProjectState) {
    let Ok(receiver) = state.worker.results.lock() else {
        return;
    };
    loop {
        match receiver.try_recv() {
            Ok(message) => match message.result {
                WorkerResult::Probe(repository)
                    if message.requested_path.as_deref() == Some(&state.requested_path) =>
                {
                    state.repository = repository;
                    state.probe_queued = false;
                }
                WorkerResult::Browse(path) => {
                    state.browse_pending = false;
                    if let Some(path) = path {
                        state.requested_path = path.to_string_lossy().into_owned();
                    }
                }
                WorkerResult::Probe(_) => state.probe_queued = false,
            },
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
        }
    }
}

fn worker_loop(requests: Receiver<Request>, results: SyncSender<ResultMessage>) {
    while let Ok(request) = requests.recv() {
        let message = match request {
            Request::Probe(path) => ResultMessage {
                result: WorkerResult::Probe(probe_repository(Path::new(&path))),
                requested_path: Some(path),
            },
            Request::Browse => ResultMessage {
                requested_path: None,
                result: WorkerResult::Browse(choose_project_directory()),
            },
        };
        if results.send(message).is_err() {
            break;
        }
    }
}

fn probe_repository(path: &Path) -> RepositoryState {
    if path.as_os_str().is_empty() {
        return RepositoryState::Empty;
    }
    let output = match Command::new("git")
        .args(["-C"])
        .arg(path)
        .args(["rev-parse", "--show-toplevel"])
        .output()
    {
        Ok(output) if output.status.success() => output,
        Ok(_) => {
            return RepositoryState::NotRepository("This folder is not a Git repository.".into());
        }
        Err(error) => return RepositoryState::Unavailable(format!("Could not run Git: {error}")),
    };
    let root = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let root_path = PathBuf::from(root);
    let head = git_value(&root_path, &["rev-parse", "HEAD"]);
    let branch = git_value(&root_path, &["branch", "--show-current"]);
    let (Some(head), Some(branch)) = (head, branch) else {
        return RepositoryState::NotRepository(
            "Git could not read this repository's HEAD and branch.".into(),
        );
    };
    let status = match Command::new("git")
        .args(["-C"])
        .arg(&root_path)
        .args(["status", "--porcelain", "--untracked-files=normal"])
        .output()
    {
        Ok(output) if output.status.success() => output,
        _ => {
            return RepositoryState::Unavailable(
                "Git could not inspect working tree changes.".into(),
            );
        }
    };
    RepositoryState::Ready(Repository {
        path: root_path,
        head,
        branch,
        dirty: !status.stdout.is_empty(),
    })
}

fn git_value(path: &Path, arguments: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(["-C"])
        .arg(path)
        .args(arguments)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn choose_project_directory() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let output = Command::new("osascript")
            .args([
                "-e",
                "POSIX path of (choose folder with prompt \"Choose a project folder\")",
            ])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        return (!path.is_empty()).then(|| PathBuf::from(path));
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct RepositoryDirectory(PathBuf);

    impl RepositoryDirectory {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos());
            let path = std::env::temp_dir().join(format!("deskbound-project-probe-{nonce}"));
            fs::create_dir_all(&path).expect("create test directory");
            Self(path)
        }

        fn git(&self, arguments: &[&str]) {
            let output = Command::new("git")
                .arg("-C")
                .arg(&self.0)
                .args(arguments)
                .output()
                .expect("run git");
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    impl Drop for RepositoryDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn probe_reports_head_branch_and_dirty_files_without_modifying_them() {
        let directory = RepositoryDirectory::new();
        directory.git(&["init", "-b", "probe-test"]);
        directory.git(&["config", "user.email", "probe@example.invalid"]);
        directory.git(&["config", "user.name", "Probe Test"]);
        fs::write(directory.0.join("tracked.txt"), "committed\n").expect("write fixture");
        directory.git(&["add", "tracked.txt"]);
        directory.git(&["commit", "-m", "initial"]);
        let committed_head = git_value(&directory.0, &["rev-parse", "HEAD"]).expect("head");
        fs::write(directory.0.join("tracked.txt"), "changed\n").expect("modify fixture");
        fs::write(directory.0.join("untracked.txt"), "new\n").expect("add fixture");

        let RepositoryState::Ready(repository) = probe_repository(&directory.0) else {
            panic!("expected a Git repository");
        };
        assert_eq!(repository.path, directory.0);
        assert_eq!(repository.head, committed_head);
        assert_eq!(repository.branch, "probe-test");
        assert!(repository.dirty);
        assert_eq!(
            fs::read_to_string(directory.0.join("tracked.txt")).expect("read fixture"),
            "changed\n"
        );
        assert_eq!(
            fs::read_to_string(directory.0.join("untracked.txt")).expect("read fixture"),
            "new\n"
        );
    }

    #[test]
    fn probe_reports_non_repository_directory() {
        let directory = RepositoryDirectory::new();
        assert!(matches!(
            probe_repository(&directory.0),
            RepositoryState::NotRepository(_)
        ));
    }
}
