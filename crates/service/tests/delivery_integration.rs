use deskbound_protocol::application::{CandidateRevision, Command, Request, Response};
use deskbound_service::Service;
use std::path::{Path, PathBuf};

const ADMIN_TOKEN: &str = "delivery-integration-boundary-token";

struct TemporaryDirectory {
    path: PathBuf,
}

impl TemporaryDirectory {
    fn create(label: &str) -> Result<Self, String> {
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

fn git(directory: &Path, arguments: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new("git")
        .args(arguments)
        .current_dir(directory)
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

fn repository_with_base_commit(directory: &Path) -> Result<String, String> {
    git(directory, &["init", "-q"])?;
    git(directory, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
    std::fs::write(directory.join("README.md"), b"base\n").map_err(|error| error.to_string())?;
    git(directory, &["add", "-A"])?;
    git(
        directory,
        &[
            "-c",
            "user.name=DeskBound Boundary",
            "-c",
            "user.email=boundary@deskbound.invalid",
            "commit",
            "-q",
            "-m",
            "base",
        ],
    )?;
    git(directory, &["rev-parse", "HEAD"])
}

#[test]
fn delivery_integration_is_rejected_without_recorded_delivery_state() -> Result<(), String> {
    let project = TemporaryDirectory::create("delivery-integration-project")?;
    let data_dir = TemporaryDirectory::create("delivery-integration-service")?;
    let base = repository_with_base_commit(&project.path)?;
    let service = Service::open(&data_dir.path, ADMIN_TOKEN.into())
        .map_err(|error| format!("service did not open: {error}"))?;
    let reply = service.dispatch(
        ADMIN_TOKEN,
        Request {
            command_id: "delivery-integration-boundary".into(),
            command: Command::CompleteDeliveryIntegration {
                planner_task_id: "missing-planner".into(),
                attempt: 0,
                worktree: "test-worktree".into(),
                candidate_revision: CandidateRevision::parse(base.clone())?,
            },
        },
    );
    match reply.result {
        Ok(Response::Delivery { .. }) | Ok(Response::DeliveryStarted { .. }) => {
            return Err("integration completed without a recorded delivery".into());
        }
        Ok(response) => return Err(format!("unexpected delivery response: {response:?}")),
        Err(error) => assert!(!error.message.is_empty()),
    }
    assert_eq!(git(&project.path, &["rev-parse", "HEAD"])?, base);
    assert_eq!(
        git(&project.path, &["rev-parse", "--abbrev-ref", "HEAD"])?,
        "main"
    );
    assert!(git(&project.path, &["status", "--porcelain"])?.is_empty());
    Ok(())
}
