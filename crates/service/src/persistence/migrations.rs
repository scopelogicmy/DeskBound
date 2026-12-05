use crate::{Failure, hash, new_id};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::collections::HashMap;

pub(super) fn apply(database: &Connection) -> Result<(), Failure> {
    let version: u32 = database.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version < 1 {
        migrate_run_attribution(database)?;
    }
    if version < 2 {
        migrate_conversations_and_application_intents(database)?;
    }
    if version < 3 {
        migrate_verification_runs(database)?;
    }
    if version < 4 {
        migrate_delivery_effects(database)?;
    }
    if version < 5 {
        migrate_chief_workflow(database)?;
    }
    if version < 6 {
        let transaction = database.unchecked_transaction()?;
        transaction.execute_batch(
            "CREATE TABLE IF NOT EXISTS application_settings(scope TEXT PRIMARY KEY,json TEXT NOT NULL,revision TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS application_settings_audit(id INTEGER PRIMARY KEY AUTOINCREMENT,scope TEXT NOT NULL,revision TEXT NOT NULL,json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS chief_wakeups(objective_id TEXT PRIMARY KEY,last_event_sequence INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS update_barrier(id INTEGER PRIMARY KEY CHECK(id=1));
             CREATE TABLE IF NOT EXISTS provider_usage(task_id TEXT PRIMARY KEY,run_id TEXT NOT NULL,json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS session_credentials(task_id TEXT PRIMARY KEY,token TEXT NOT NULL);
             INSERT OR IGNORE INTO session_credentials(task_id,token)
                SELECT json_extract(response,'$.task.id'),json_extract(response,'$.token') FROM receipts
                WHERE json_type(response,'$.task.id')='text' AND json_type(response,'$.token')='text';
             PRAGMA user_version=6;
             ",
        )?;
        let has_size: bool = transaction.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('mcp_calls') WHERE name='response_bytes')", [], |row| row.get(0))?;
        if !has_size {
            transaction.execute_batch("ALTER TABLE mcp_calls ADD COLUMN response_bytes INTEGER")?;
        }
        transaction.commit()?;
    }
    if version < 7 {
        migrate_secrets(database)?;
    }
    if version < 8 {
        migrate_model_endpoints(database)?;
    }
    Ok(())
}

fn migrate_chief_workflow(database: &Connection) -> Result<(), Failure> {
    let transaction = database.unchecked_transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS objectives(id TEXT PRIMARY KEY,chief_task_id TEXT,json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS job_specs(id TEXT PRIMARY KEY,objective_id TEXT NOT NULL,json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS jobs(id TEXT PRIMARY KEY,objective_id TEXT NOT NULL,owner_task_id TEXT,json TEXT NOT NULL);
         CREATE INDEX IF NOT EXISTS jobs_objective ON jobs(objective_id,id);
         CREATE INDEX IF NOT EXISTS jobs_owner ON jobs(owner_task_id);
         CREATE TABLE IF NOT EXISTS handoffs(id TEXT PRIMARY KEY,objective_id TEXT NOT NULL,job_id TEXT NOT NULL,json TEXT NOT NULL,accepted INTEGER NOT NULL DEFAULT 0);
         CREATE INDEX IF NOT EXISTS handoffs_job ON handoffs(job_id);
         CREATE TABLE IF NOT EXISTS workflow_events(sequence INTEGER PRIMARY KEY AUTOINCREMENT,objective_id TEXT NOT NULL,job_id TEXT,kind TEXT NOT NULL,payload TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS artifact_records(id TEXT PRIMARY KEY,objective_id TEXT NOT NULL,job_id TEXT NOT NULL,title TEXT NOT NULL,revision TEXT NOT NULL,source TEXT NOT NULL,sha256 TEXT NOT NULL,relative_path TEXT NOT NULL,total_bytes INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS artifacts_objective ON artifact_records(objective_id,id);
         CREATE VIRTUAL TABLE IF NOT EXISTS evidence_fts USING fts5(artifact_id UNINDEXED,objective_id UNINDEXED,title,source,body);",
    )?;
    let json: String =
        transaction.query_row("SELECT json FROM state WHERE id=1", [], |row| row.get(0))?;
    let mut state: deskbound_protocol::application::Snapshot = serde_json::from_str(&json)?;
    super::add_chief_agents(&mut state);
    transaction.execute(
        "UPDATE state SET json=?1 WHERE id=1",
        params![serde_json::to_string(&state)?],
    )?;
    transaction.execute_batch("PRAGMA user_version=5")?;
    transaction.commit()?;
    Ok(())
}

fn migrate_run_attribution(database: &Connection) -> Result<(), Failure> {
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

fn migrate_conversations_and_application_intents(database: &Connection) -> Result<(), Failure> {
    let transaction = database.unchecked_transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS application_intents(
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
    )?;
    let raw: String =
        transaction.query_row("SELECT json FROM state WHERE id=1", [], |row| row.get(0))?;
    let mut state: Value = serde_json::from_str(&raw)?;
    if state.get("conversations").is_none() {
        let tasks = state["tasks"].as_array().ok_or("State task list missing")?;
        let mut conversations: Vec<deskbound_protocol::application::ConversationRecord> =
            Vec::new();
        let mut indices = HashMap::new();
        for task in tasks {
            let thread_id = task["thread_id"]
                .as_str()
                .ok_or("Task thread identity missing")?;
            let task_id = task["id"].as_str().ok_or("Task ID missing")?;
            let index = match indices.get(thread_id) {
                Some(index) => *index,
                None => {
                    let index = conversations.len();
                    indices.insert(thread_id.to_owned(), index);
                    conversations.push(deskbound_protocol::application::ConversationRecord {
                        id: thread_id.to_owned(),
                        project_path: task["spec"]["project_path"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned(),
                        run_task_ids: Vec::new(),
                        created_sequence: task["created_sequence"].as_u64().unwrap_or(0),
                    });
                    index
                }
            };
            conversations[index].run_task_ids.push(task_id.to_owned());
        }
        conversations.sort_by(|left, right| {
            left.created_sequence
                .cmp(&right.created_sequence)
                .then_with(|| left.id.cmp(&right.id))
        });
        state["conversations"] = serde_json::to_value(conversations)?;
    }
    serde_json::from_value::<deskbound_protocol::application::Snapshot>(state.clone())?;
    transaction.execute(
        "UPDATE state SET json=?1 WHERE id=1",
        [serde_json::to_string(&state)?],
    )?;
    transaction.execute_batch("PRAGMA user_version=2")?;
    transaction.commit()?;
    Ok(())
}

fn migrate_verification_runs(database: &Connection) -> Result<(), Failure> {
    let transaction = database.unchecked_transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS verification_runs(
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            run_id TEXT NOT NULL,
            candidate_revision TEXT NOT NULL,
            program TEXT NOT NULL,
            arguments TEXT NOT NULL,
            working_directory TEXT NOT NULL,
            state TEXT NOT NULL,
            exit_code INTEGER,
            output_path TEXT NOT NULL,
            total_bytes INTEGER NOT NULL,
            created_sequence INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS verification_task_sequence
            ON verification_runs(task_id,created_sequence);
        PRAGMA user_version=3;",
    )?;
    transaction.commit()?;
    Ok(())
}

fn migrate_delivery_effects(database: &Connection) -> Result<(), Failure> {
    let transaction = database.unchecked_transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS delivery_effects(
            id TEXT PRIMARY KEY,
            planner_task_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            state TEXT NOT NULL,
            attempt INTEGER NOT NULL,
            created_sequence INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS delivery_effect_state
            ON delivery_effects(state,created_sequence);
        PRAGMA user_version=4;",
    )?;
    transaction.commit()?;
    Ok(())
}

fn migrate_secrets(database: &Connection) -> Result<(), Failure> {
    let transaction = database.unchecked_transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS secrets(
            name TEXT PRIMARY KEY,
            key_id TEXT NOT NULL,
            nonce BLOB NOT NULL,
            ciphertext BLOB NOT NULL,
            hint TEXT,
            updated_at INTEGER NOT NULL
        );
        PRAGMA user_version=7;",
    )?;
    transaction.commit()?;
    Ok(())
}

fn migrate_model_endpoints(database: &Connection) -> Result<(), Failure> {
    let transaction = database.unchecked_transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS model_endpoints(
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            protocol TEXT NOT NULL,
            base_url TEXT NOT NULL,
            enabled INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS models(
            endpoint_id TEXT NOT NULL,
            model_id TEXT NOT NULL,
            display_name TEXT NOT NULL,
            source TEXT NOT NULL,
            last_seen INTEGER NOT NULL,
            PRIMARY KEY(endpoint_id, model_id)
        );
        CREATE TABLE IF NOT EXISTS pairing_verifications(
            agent_id TEXT PRIMARY KEY,
            runtime TEXT NOT NULL,
            runtime_version TEXT NOT NULL,
            endpoint_id TEXT,
            model TEXT NOT NULL,
            configuration_revision TEXT NOT NULL,
            verified_at INTEGER NOT NULL
        );
        PRAGMA user_version=8;",
    )?;
    transaction.commit()?;
    Ok(())
}
