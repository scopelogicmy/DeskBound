use crate::Failure;
use deskbound_protocol::{AgentRole, application::*};
use rusqlite::Connection;
pub(crate) mod conversations;
mod migrations;
mod worker;
pub(crate) use worker::DatabaseWorker;

pub(crate) fn initialize(database: &Connection) -> Result<(), Failure> {
    database.execute_batch("CREATE TABLE IF NOT EXISTS mcp_calls(id INTEGER PRIMARY KEY, task_id TEXT NOT NULL, tool TEXT NOT NULL); PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000; CREATE TABLE IF NOT EXISTS state(id INTEGER PRIMARY KEY,json TEXT NOT NULL); CREATE TABLE IF NOT EXISTS receipts(id TEXT PRIMARY KEY,fingerprint TEXT NOT NULL,response TEXT NOT NULL); CREATE TABLE IF NOT EXISTS principals(hash TEXT PRIMARY KEY,task_id TEXT NOT NULL); CREATE TABLE IF NOT EXISTS messages(id TEXT PRIMARY KEY,thread_id TEXT NOT NULL,task_id TEXT NOT NULL,sequence INTEGER NOT NULL,kind TEXT NOT NULL,text TEXT NOT NULL); CREATE INDEX IF NOT EXISTS message_thread_sequence ON messages(thread_id,sequence); CREATE TABLE IF NOT EXISTS events(sequence INTEGER PRIMARY KEY,kind TEXT NOT NULL); CREATE TABLE IF NOT EXISTS outbox(task_id TEXT PRIMARY KEY,state TEXT NOT NULL);")?;
    if database.query_row("SELECT count(*) FROM state", [], |row| row.get::<_, u64>(0))? == 0 {
        let agents = [
            ("planner", AgentRole::Planner),
            ("builder", AgentRole::Builder),
            ("reviewer", AgentRole::Reviewer),
            ("tester", AgentRole::Tester),
        ]
        .into_iter()
        .map(|(id, role)| AgentConfiguration {
            id: id.into(),
            name: id.into(),
            role,
            runtime: RuntimeKind::Simulated,
            model: String::new(),
            instructions: format!(
                "Act as the {id}. Inspect actual evidence and report your result."
            ),
            skills: Vec::new(),
            allow_edits: matches!(role, AgentRole::Builder),
            allow_shell: !matches!(role, AgentRole::Reviewer),
            require_approval: true,
        })
        .collect();
        save(
            database,
            &Snapshot {
                agents,
                ..Default::default()
            },
        )?;
    }
    migrations::apply(database)?;
    let validation_marker = database
        .path()
        .and_then(|path| std::path::Path::new(path).parent())
        .map(|directory| directory.join("update-validation"));
    if validation_marker.is_some_and(|path| path.exists()) {
        database.execute("INSERT OR IGNORE INTO update_barrier(id) VALUES(1)", [])?;
    } else {
        database.execute("DELETE FROM update_barrier", [])?;
    }
    Ok(())
}

pub(crate) fn snapshot(database: &Connection) -> Result<Snapshot, Failure> {
    let json: String =
        database.query_row("SELECT json FROM state WHERE id=1", [], |row| row.get(0))?;
    Ok(serde_json::from_str(&json)?)
}

pub(crate) fn save(database: &Connection, snapshot: &Snapshot) -> Result<(), Failure> {
    database.execute(
        "INSERT INTO state(id,json) VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET json=excluded.json",
        [serde_json::to_string(snapshot)?],
    )?;
    Ok(())
}
