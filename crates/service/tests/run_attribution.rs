use deskbound_protocol::application::*;
use deskbound_service::{Failure, Service};
use rusqlite::Connection;
use serde_json::Value;
use std::path::PathBuf;

struct Directory(PathBuf);
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn legacy_tasks_receipts_and_messages_migrate_to_stable_run_attribution() -> Result<(), Failure> {
    let directory = Directory(
        std::env::temp_dir().join(format!("deskbound-run-migration-{}", uuid::Uuid::new_v4())),
    );
    let token = "run-attribution-administrator-token";
    let service = Service::open(&directory.0, token.into())?;
    let request = Request {
        command_id: "legacy-delegation".into(),
        command: Command::DelegateTask {
            spec: TaskSpec {
                base_revision: None,
                agent_id: "builder".into(),
                title: "Legacy task".into(),
                project_path: "/tmp".into(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
        },
    };
    let Response::TaskCreated { task, .. } = service
        .dispatch(token, request.clone())
        .result
        .map_err(|error| error.message)?
    else {
        return Err("Task was not created".into());
    };
    drop(service);
    {
        let database = Connection::open(directory.0.join("deskbound.sqlite"))?;
        let raw: String =
            database.query_row("SELECT json FROM state WHERE id=1", [], |row| row.get(0))?;
        let mut state: Value = serde_json::from_str(&raw)?;
        for task in state["tasks"].as_array_mut().ok_or("Missing tasks")? {
            let object = task.as_object_mut().ok_or("Invalid task")?;
            object.remove("run_id");
            object.remove("configuration_revision");
        }
        database.execute(
            "UPDATE state SET json=?1 WHERE id=1",
            [serde_json::to_string(&state)?],
        )?;
        let rows = {
            let mut statement = database.prepare("SELECT id,response FROM receipts")?;
            statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?
        };
        for (id, raw) in rows {
            let mut response: Value = serde_json::from_str(&raw)?;
            if let Some(task) = response.get_mut("task").and_then(Value::as_object_mut) {
                task.remove("run_id");
                task.remove("configuration_revision");
            }
            database.execute(
                "UPDATE receipts SET response=?2 WHERE id=?1",
                rusqlite::params![id, serde_json::to_string(&response)?],
            )?;
        }
        database
            .execute_batch("ALTER TABLE messages DROP COLUMN run_id; PRAGMA user_version=0;")?;
    }
    let service = Service::open(&directory.0, token.into())?;
    let migrated = service
        .snapshot()?
        .tasks
        .into_iter()
        .find(|candidate| candidate.id == task.id)
        .ok_or("Migrated task missing")?;
    assert_eq!(migrated.configuration_revision, task.configuration_revision);
    assert_ne!(migrated.run_id.as_str(), migrated.id);
    let Response::TaskCreated { task: retried, .. } = service
        .dispatch(token, request)
        .result
        .map_err(|error| error.message)?
    else {
        return Err("Retry receipt missing".into());
    };
    assert_eq!(retried.run_id, migrated.run_id);
    let Response::Messages { messages, .. } = service
        .dispatch(
            token,
            Request {
                command_id: "migrated-thread".into(),
                command: Command::ReadThread {
                    thread_id: migrated.thread_id,
                    before: None,
                    limit: 100,
                    search: String::new(),
                },
            },
        )
        .result
        .map_err(|error| error.message)?
    else {
        return Err("Thread messages missing".into());
    };
    assert!(!messages.is_empty());
    assert!(
        messages
            .iter()
            .all(|message| message.run_id == migrated.run_id)
    );
    drop(service);
    let reopened = Service::open(&directory.0, token.into())?;
    assert_eq!(reopened.snapshot()?.tasks[0].run_id, migrated.run_id);
    Ok(())
}

#[test]
fn configuration_edits_apply_to_new_runs_without_rewriting_prior_revision() -> Result<(), Failure> {
    let directory = Directory(
        std::env::temp_dir().join(format!("deskbound-run-revision-{}", uuid::Uuid::new_v4())),
    );
    let token = "run-configuration-administrator-token";
    let service = Service::open(&directory.0, token.into())?;
    let spec = TaskSpec {
        base_revision: None,
        agent_id: "builder".into(),
        title: "Versioned configuration".into(),
        project_path: "/tmp".into(),
        parent_task_id: None,
        dependencies: Vec::new(),
    };
    let Response::TaskCreated { task: first, .. } = service
        .dispatch(
            token,
            Request {
                command_id: "first-run".into(),
                command: Command::DelegateTask { spec: spec.clone() },
            },
        )
        .result
        .map_err(|error| error.message)?
    else {
        return Err("First run missing".into());
    };
    let mut configuration = first.configuration.clone();
    configuration.instructions = "Changed instructions for the next run".into();
    service
        .dispatch(
            token,
            Request {
                command_id: "edit-configuration".into(),
                command: Command::ConfigureAgent { configuration },
            },
        )
        .result
        .map_err(|error| error.message)?;
    let Response::TaskCreated { task: second, .. } = service
        .dispatch(
            token,
            Request {
                command_id: "second-run".into(),
                command: Command::DelegateTask { spec },
            },
        )
        .result
        .map_err(|error| error.message)?
    else {
        return Err("Second run missing".into());
    };
    assert_ne!(first.run_id, second.run_id);
    assert_ne!(first.configuration_revision, second.configuration_revision);
    let prior = service
        .snapshot()?
        .tasks
        .into_iter()
        .find(|task| task.id == first.id)
        .ok_or("Prior task missing")?;
    assert_eq!(prior.configuration_revision, first.configuration_revision);
    assert_eq!(
        prior.configuration.instructions,
        first.configuration.instructions
    );
    Ok(())
}
