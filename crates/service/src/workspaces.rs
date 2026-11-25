use deskbound_protocol::application::TaskRecord;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) mod application;
pub(crate) mod inspection;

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
            .args(arguments)
            .current_dir(directory)
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into());
        }
    }
    let output = Command::new("git")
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
