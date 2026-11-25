use deskbound_protocol::application::*;
use deskbound_service::{Failure, Service};
use std::{path::PathBuf, thread};

const TOKEN: &str = "deskbound-worker-test-token-at-least-24";

struct Directory(PathBuf);
impl Directory {
    fn new() -> Result<Self, Failure> {
        let path = std::env::temp_dir().join(format!("deskbound-worker-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn concurrent_retries_commit_once_and_survive_worker_reopen() -> Result<(), Failure> {
    let directory = Directory::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    let request = Request {
        command_id: "worker-deduplicate".into(),
        command: Command::DelegateTask {
            spec: TaskSpec {
                base_revision: None,
                agent_id: "builder".into(),
                title: "Persisted task".into(),
                project_path: "/tmp".into(),
                parent_task_id: None,
                dependencies: vec![],
            },
        },
    };
    let workers = (0..12)
        .map(|_| {
            let service = service.clone();
            let request = request.clone();
            thread::spawn(move || service.dispatch(TOKEN, request).result)
        })
        .collect::<Vec<_>>();
    let replies = workers
        .into_iter()
        .map(|worker| {
            worker
                .join()
                .map_err(|_| "worker panicked".to_string())?
                .map_err(|error| error.message)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let ids = replies
        .into_iter()
        .map(|reply| match reply {
            Response::TaskCreated { task, .. } => Ok(task.id),
            _ => Err("Unexpected response".to_string()),
        })
        .collect::<Result<Vec<_>, String>>()?;
    assert!(ids.iter().all(|id| id == &ids[0]));
    assert_eq!(service.snapshot()?.tasks.len(), 1);
    drop(service);
    let reopened = Service::open(&directory.0, TOKEN.into())?;
    assert_eq!(reopened.snapshot()?.tasks.len(), 1);
    Ok(())
}
