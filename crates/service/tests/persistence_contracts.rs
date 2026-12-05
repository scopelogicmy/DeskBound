use deskbound_protocol::application::*;
use deskbound_service::{Failure, Service};
use rusqlite::Connection;
use serde_json::Value;
use std::path::PathBuf;

const TOKEN: &str = "persistence-contract-administrator-token";
struct Directory(PathBuf);
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
impl Directory {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("deskbound-persistence-{}", uuid::Uuid::new_v4())))
    }
}

fn delegate(service: &Service, title: &str) -> Result<TaskRecord, Failure> {
    match service
        .dispatch(
            TOKEN,
            Request {
                command_id: format!("delegate-{title}"),
                command: Command::DelegateTask {
                    spec: TaskSpec {
                        base_revision: None,
                        agent_id: "builder".into(),
                        title: title.into(),
                        project_path: "/tmp".into(),
                        parent_task_id: None,
                        dependencies: Vec::new(),
                    },
                },
            },
        )
        .result
        .map_err(|error| error.message)?
    {
        Response::TaskCreated { task, .. } => Ok(*task),
        _ => Err("Delegation did not create a task".into()),
    }
}

#[test]
fn fresh_state_carries_conversations_and_application_intents() -> Result<(), Failure> {
    let directory = Directory::new();
    let service = Service::open(&directory.0, TOKEN.into())?;
    let task = delegate(&service, "Persistence contract")?;
    let snapshot = service.snapshot()?;
    assert_eq!(snapshot.conversations.len(), 1);
    assert_eq!(snapshot.conversations[0].id, task.thread_id);
    assert_eq!(snapshot.conversations[0].run_task_ids, [task.id.clone()]);
    assert!(task.continuation.is_none());
    drop(service);
    let database = Connection::open(directory.0.join("deskbound.sqlite"))?;
    let version: u32 = database.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    assert_eq!(version, deskbound_protocol::DATABASE_SCHEMA_VERSION);
    let intents: u64 = database.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('application_intents','verification_runs','delivery_effects','secrets','model_endpoints','models','pairing_verifications')",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(intents, 7);
    Ok(())
}

#[test]
fn version_one_state_derives_conversations_without_rewriting_identities() -> Result<(), Failure> {
    let directory = Directory::new();
    let service = Service::open(&directory.0, TOKEN.into())?;
    let first = delegate(&service, "First legacy run")?;
    let second = delegate(&service, "Second legacy run")?;
    drop(service);
    {
        let database = Connection::open(directory.0.join("deskbound.sqlite"))?;
        let raw: String =
            database.query_row("SELECT json FROM state WHERE id=1", [], |row| row.get(0))?;
        let mut state: Value = serde_json::from_str(&raw)?;
        state
            .as_object_mut()
            .ok_or("State is not an object")?
            .remove("conversations");
        database.execute(
            "UPDATE state SET json=?1 WHERE id=1",
            [serde_json::to_string(&state)?],
        )?;
        database.execute_batch("PRAGMA user_version=1")?;
    }
    let reopened = Service::open(&directory.0, TOKEN.into())?;
    let snapshot = reopened.snapshot()?;
    assert_eq!(snapshot.tasks.len(), 2);
    assert_eq!(snapshot.tasks[0].id, first.id);
    assert_eq!(snapshot.tasks[0].run_id, first.run_id);
    assert_eq!(snapshot.tasks[1].id, second.id);
    assert_eq!(snapshot.tasks[1].thread_id, second.thread_id);
    assert_eq!(snapshot.conversations.len(), 2);
    assert_eq!(snapshot.conversations[0].run_task_ids, [first.id]);
    assert_eq!(snapshot.conversations[1].run_task_ids, [second.id]);
    Ok(())
}

#[test]
fn scoped_credentials_cannot_inspect_apply_or_continue() -> Result<(), Failure> {
    let directory = Directory::new();
    let service = Service::open(&directory.0, TOKEN.into())?;
    let task = match service
        .dispatch(
            TOKEN,
            Request {
                command_id: "scoped-task".into(),
                command: Command::DelegateTask {
                    spec: TaskSpec {
                        base_revision: None,
                        agent_id: "builder".into(),
                        title: "Scoped task".into(),
                        project_path: "/tmp".into(),
                        parent_task_id: None,
                        dependencies: Vec::new(),
                    },
                },
            },
        )
        .result
        .map_err(|error| error.message)?
    {
        Response::TaskCreated { task, token } => (*task, token),
        _ => return Err("Delegation did not create a task".into()),
    };
    let (task, credential) = task;
    let candidate = CandidateRevision::parse("a".repeat(40))?;
    for command in [
        Command::ApplyCandidate {
            task_id: task.id.clone(),
            candidate_revision: candidate.clone(),
            expected_branch: "main".into(),
            expected_head: "b".repeat(40),
        },
        Command::ContinueConversation {
            thread_id: task.thread_id.clone(),
            title: "Continue".into(),
            base_revision: None,
        },
        Command::InspectCandidate {
            task_id: "another-task".into(),
            path_offset: 0,
            path_limit: MAXIMUM_CANDIDATE_PATHS,
        },
    ] {
        let reply = service.dispatch(
            &credential,
            Request {
                command_id: uuid::Uuid::new_v4().to_string(),
                command,
            },
        );
        assert_eq!(
            reply.result.err().map(|error| error.message),
            Some("Operation outside task scope".into())
        );
    }
    Ok(())
}
