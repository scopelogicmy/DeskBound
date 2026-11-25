use crate::{Failure, hash, new_id};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::collections::HashMap;

pub(super) fn apply(database: &Connection) -> Result<(), Failure> {
    let version: u32 = database.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version >= 1 {
        return Ok(());
    }
    let transaction = database.unchecked_transaction()?;
    let has_run_id: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='run_id')",
        [],
        |row| row.get(0),
    )?;
    if !has_run_id {
        transaction
            .execute_batch("ALTER TABLE messages ADD COLUMN run_id TEXT NOT NULL DEFAULT ''")?;
    }
    let raw: String =
        transaction.query_row("SELECT json FROM state WHERE id=1", [], |row| row.get(0))?;
    let mut state: Value = serde_json::from_str(&raw)?;
    let tasks = state["tasks"]
        .as_array_mut()
        .ok_or("State task list missing")?;
    let mut runs = HashMap::new();
    for task in tasks {
        let id = task["id"].as_str().ok_or("Task ID missing")?.to_owned();
        let run = task
            .get("run_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(new_id);
        task["run_id"] = json!(run);
        let configuration = serde_json::from_value::<
            deskbound_protocol::application::AgentConfiguration,
        >(task["configuration"].clone())?;
        task["configuration_revision"] = json!(hash(&serde_json::to_string(&configuration)?));
        runs.insert(
            id.clone(),
            (run.clone(), task["configuration_revision"].clone()),
        );
        transaction.execute(
            "UPDATE messages SET run_id=?2 WHERE task_id=?1",
            params![id, run],
        )?;
    }
    serde_json::from_value::<deskbound_protocol::application::Snapshot>(state.clone())?;
    transaction.execute(
        "UPDATE state SET json=?1 WHERE id=1",
        [serde_json::to_string(&state)?],
    )?;
    let receipts = {
        let mut statement = transaction.prepare("SELECT id,response FROM receipts")?;
        statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
    };
    for (id, raw) in receipts {
        let mut response: Value = serde_json::from_str(&raw)?;
        if response["type"] == "task_created" {
            let task_id = response["task"]["id"]
                .as_str()
                .ok_or("Receipt task ID missing")?;
            let (run, revision) = runs.get(task_id).ok_or("Receipt task missing from state")?;
            response["task"]["run_id"] = json!(run);
            response["task"]["configuration_revision"] = revision.clone();
            transaction.execute(
                "UPDATE receipts SET response=?2 WHERE id=?1",
                params![id, serde_json::to_string(&response)?],
            )?;
        }
    }
    let unattributed: u64 =
        transaction.query_row("SELECT count(*) FROM messages WHERE run_id=''", [], |row| {
            row.get(0)
        })?;
    if unattributed != 0 {
        return Err("Messages lack an owning run during migration".into());
    }
    transaction.execute_batch("PRAGMA user_version=1")?;
    transaction.commit()?;
    Ok(())
}
