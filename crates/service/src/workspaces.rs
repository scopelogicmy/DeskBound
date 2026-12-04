use crate::WithoutServiceSecrets;
use deskbound_protocol::application::{CandidateIdentity, CandidateRevision, TaskRecord};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

mod application;
mod inspection;
mod integration;

pub(crate) use application::{
    apply as apply_candidate, apply_delivery, reconcile as reconcile_applications,
};
pub(crate) use inspection::{diff as read_candidate_diff, inspect as inspect_candidate};
pub(crate) use integration::integrate as integrate_delivery;

pub(crate) fn prepare(
    task: &TaskRecord,
    data_dir: &Path,
    preferred_base: Option<&str>,
) -> Result<(PathBuf, String), String> {
    if preferred_base.is_some_and(|base| {
        !matches!(base.len(), 40 | 64)
            || !base.chars().all(|character| character.is_ascii_hexdigit())
    }) {
        return Err("Explicit base must be a full commit SHA".into());
    }
    let project = Path::new(&task.spec.project_path)
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let status = Command::new("git")
        .without_service_secrets()
        .args(["rev-parse", "--verify", preferred_base.unwrap_or("HEAD")])
        .current_dir(&project)
        .output()
        .map_err(|error| error.to_string())?;
    if !status.status.success() {
        return Err("Project must be an existing Git repository with a commit".into());
    }
    let parent = data_dir.join("worktrees");
    std::fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
    let path = parent.join(&task.id);
    if path.exists() {
        return Err(
            "An existing workspace needs reconciliation; it will not be reused blindly".into(),
        );
    }
    let branch = format!("deskbound/{}", task.id);
    let base = String::from_utf8(status.stdout).map_err(|error| error.to_string())?;
    let output = Command::new("git")
        .without_service_secrets()
        .args(["worktree", "add", "-b", &branch])
        .arg(&path)
        .arg(base.trim())
        .current_dir(&project)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into());
    }
    Ok((path, base.trim().to_owned()))
}

pub(crate) fn checkpoint(task: &TaskRecord) -> Result<String, String> {
    let directory = task.worktree_path.as_deref().ok_or("Workspace missing")?;
    for arguments in [
        vec!["add", "-A"],
        vec![
            "-c",
            "user.name=DeskBound",
            "-c",
            "user.email=agent@deskbound.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "DeskBound task checkpoint",
        ],
    ] {
        let output = Command::new("git")
            .without_service_secrets()
            .args(arguments)
            .current_dir(directory)
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into());
        }
    }
    let output = Command::new("git")
        .without_service_secrets()
        .args(["rev-parse", "HEAD"])
        .current_dir(directory)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err("Could not read checkpoint revision".into());
    }
    Ok(String::from_utf8(output.stdout)
        .map_err(|error| error.to_string())?
        .trim()
        .into())
}

fn canonical_project_path(task: &TaskRecord) -> Result<PathBuf, String> {
    Path::new(&task.spec.project_path)
        .canonicalize()
        .map_err(|error| error.to_string())
}

pub(crate) fn recorded_worktree(task: &TaskRecord) -> Result<&Path, String> {
    let path = task
        .worktree_path
        .as_deref()
        .ok_or("Candidate worktree is missing")?;
    let path = Path::new(path);
    if path.is_dir() {
        Ok(path)
    } else {
        Err("Candidate worktree is missing".into())
    }
}

fn git_output(directory: &Path, arguments: &[&str]) -> Result<std::process::Output, String> {
    Command::new("git")
        .without_service_secrets()
        .args(arguments)
        .current_dir(directory)
        .output()
        .map_err(|error| error.to_string())
}

fn git_stdout_bytes(directory: &Path, arguments: &[&str]) -> Result<Vec<u8>, String> {
    let output = git_output(directory, arguments)?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

fn git_stdout_text(directory: &Path, arguments: &[&str]) -> Result<String, String> {
    let bytes = git_stdout_bytes(directory, arguments)?;
    String::from_utf8(bytes)
        .map(|text| text.trim().to_owned())
        .map_err(|error| error.to_string())
}

pub(crate) fn git_head(directory: &Path) -> Result<String, String> {
    git_stdout_text(directory, &["rev-parse", "HEAD"])
}

fn git_branch(directory: &Path) -> Result<String, String> {
    git_stdout_text(directory, &["rev-parse", "--abbrev-ref", "HEAD"])
}

fn git_common_directory(directory: &Path) -> Result<PathBuf, String> {
    let path = git_stdout_text(
        directory,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    PathBuf::from(path)
        .canonicalize()
        .map_err(|error| error.to_string())
}

fn is_ancestor(directory: &Path, ancestor: &str, descendant: &str) -> Result<bool, String> {
    let output = git_output(
        directory,
        &["merge-base", "--is-ancestor", ancestor, descendant],
    )?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => {
            let reason = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            Err(if reason.is_empty() {
                "git merge-base --is-ancestor failed".into()
            } else {
                reason
            })
        }
    }
}

fn dirty_paths(directory: &Path) -> Result<Vec<String>, String> {
    let bytes = git_stdout_bytes(
        directory,
        &["status", "--porcelain", "-z", "--untracked-files=all"],
    )?;
    let mut fields = bytes.split(|byte| *byte == 0);
    let mut paths = Vec::new();
    while let Some(field) = fields.next() {
        if field.is_empty() {
            continue;
        }
        let text = String::from_utf8(field.to_vec()).map_err(|error| error.to_string())?;
        let Some(status) = text.get(..2) else {
            continue;
        };
        let Some(path) = text.get(3..) else {
            continue;
        };
        paths.push(path.to_owned());
        if status.starts_with('R') || status.starts_with('C') {
            let _ = fields.next();
        }
    }
    Ok(paths)
}

fn target_is_clean(directory: &Path) -> Result<bool, String> {
    Ok(dirty_paths(directory)?.is_empty())
}

fn candidate_identity(task: &TaskRecord) -> Result<CandidateIdentity, String> {
    let base = CandidateRevision::parse(
        task.base_revision
            .clone()
            .ok_or("Candidate base revision is missing")?,
    )?;
    let worktree = recorded_worktree(task)?;
    let candidate = CandidateRevision::parse(git_head(worktree)?)?;
    let repository = canonical_project_path(task)?
        .to_str()
        .ok_or("Project path is not valid UTF-8")?
        .to_owned();
    Ok(CandidateIdentity {
        task_id: task.id.clone(),
        run_id: task.run_id.clone(),
        repository,
        base_revision: base.as_str().to_owned(),
        candidate_revision: candidate,
    })
}

#[cfg(test)]
pub(crate) mod fixtures {
    use crate::persistence::database::{Backend, Database};
    use deskbound_protocol::{
        AgentRole,
        application::{AgentConfiguration, RunId, RuntimeKind, TaskRecord, TaskSpec, TaskState},
    };
    use std::path::{Path, PathBuf};
    use std::process::Command;

    pub(crate) struct Repository {
        pub(crate) path: PathBuf,
    }

    impl Repository {
        pub(crate) fn create(name: &str) -> Result<Self, String> {
            let path =
                std::env::temp_dir().join(format!("deskbound-{name}-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
            git(&path, &["init", "-q"])?;
            git(&path, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
            commit(&path, &[("README.md", b"base\n")], "base")?;
            Ok(Self { path })
        }

        pub(crate) fn worktree(&self, branch: &str, base: &str) -> Result<Worktree, String> {
            let path =
                std::env::temp_dir().join(format!("deskbound-worktree-{}", uuid::Uuid::new_v4()));
            let path_text = path.to_str().ok_or("Worktree path is not valid UTF-8")?;
            git(
                &self.path,
                &["worktree", "add", "-q", "-b", branch, path_text, base],
            )?;
            Ok(Worktree { path })
        }
    }

    impl Drop for Repository {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    pub(crate) struct Worktree {
        pub(crate) path: PathBuf,
    }

    impl Drop for Worktree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    pub(crate) fn git(directory: &Path, arguments: &[&str]) -> Result<Vec<u8>, String> {
        let output = Command::new("git")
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

    pub(crate) fn git_text(directory: &Path, arguments: &[&str]) -> Result<String, String> {
        let bytes = git(directory, arguments)?;
        String::from_utf8(bytes)
            .map(|text| text.trim().to_owned())
            .map_err(|error| error.to_string())
    }

    pub(crate) fn head(directory: &Path) -> Result<String, String> {
        git_text(directory, &["rev-parse", "HEAD"])
    }

    pub(crate) fn branch(directory: &Path) -> Result<String, String> {
        git_text(directory, &["rev-parse", "--abbrev-ref", "HEAD"])
    }

    pub(crate) fn is_clean(directory: &Path) -> Result<bool, String> {
        Ok(git(directory, &["status", "--porcelain"])?.is_empty())
    }

    pub(crate) fn commit(
        directory: &Path,
        files: &[(&str, &[u8])],
        message: &str,
    ) -> Result<String, String> {
        for (relative, contents) in files {
            let path = directory.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(&path, contents).map_err(|error| error.to_string())?;
        }
        git(directory, &["add", "-A"])?;
        git(
            directory,
            &[
                "-c",
                "user.name=DeskBound Test",
                "-c",
                "user.email=test@deskbound.invalid",
                "commit",
                "-q",
                "-m",
                message,
            ],
        )?;
        head(directory)
    }

    pub(crate) fn intent_database() -> Result<Database, String> {
        let mut connection = Database::open(&Backend::Sqlite {
            path: ":memory:".into(),
        })?;
        connection
            .execute_batch(
                "CREATE TABLE application_intents(
                    id TEXT PRIMARY KEY,
                    task_id TEXT NOT NULL,
                    repository TEXT NOT NULL,
                    target_branch TEXT NOT NULL,
                    expected_head TEXT NOT NULL,
                    candidate_revision TEXT NOT NULL,
                    state TEXT NOT NULL,
                    applied_revision TEXT,
                    created_sequence INTEGER NOT NULL
                );",
            )
            .map_err(|error| error.to_string())?;
        Ok(connection)
    }

    pub(crate) fn task_record(
        repository: &Path,
        worktree: &Path,
        base: &str,
        revision: Option<&str>,
    ) -> Result<TaskRecord, String> {
        Ok(TaskRecord {
            id: "task-fixture".into(),
            run_id: RunId::parse("run-fixture".into())?,
            configuration_revision: "configuration-fixture".into(),
            configuration_provenance: None,
            thread_id: "thread-fixture".into(),
            spec: TaskSpec {
                base_revision: Some(base.into()),
                agent_id: "builder".into(),
                title: "Candidate fixture".into(),
                project_path: repository.to_string_lossy().into_owned(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
            state: TaskState::Completed,
            configuration: AgentConfiguration {
                id: "builder".into(),
                name: "Builder".into(),
                role: AgentRole::Builder,
                runtime: RuntimeKind::Simulated,
                model: String::new(),
                instructions: String::new(),
                skills: Vec::new(),
                allow_edits: true,
                allow_shell: false,
                require_approval: false,
                model_endpoint_id: None,
            },
            worktree_path: Some(worktree.to_string_lossy().into_owned()),
            revision: revision.map(str::to_owned),
            base_revision: Some(base.into()),
            continuation: None,
            delivery: None,
            created_sequence: 1,
        })
    }
}
