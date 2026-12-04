use crate::Failure;
use database::{Database, DatabaseFailure};
use deskbound_protocol::{AgentRole, application::*};
pub(crate) mod conversations;
pub(crate) mod database;
mod migrations;
mod postgres_backend;
mod worker;
pub(crate) use worker::DatabaseWorker;

pub(crate) fn initialize(database: &mut Database) -> Result<(), Failure> {
    database.execute_batch("CREATE TABLE IF NOT EXISTS mcp_calls(id INTEGER PRIMARY KEY, task_id TEXT NOT NULL, tool TEXT NOT NULL); PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000; CREATE TABLE IF NOT EXISTS state(id INTEGER PRIMARY KEY,json TEXT NOT NULL); CREATE TABLE IF NOT EXISTS receipts(id TEXT PRIMARY KEY,fingerprint TEXT NOT NULL,response TEXT NOT NULL); CREATE TABLE IF NOT EXISTS principals(hash TEXT PRIMARY KEY,task_id TEXT NOT NULL); CREATE TABLE IF NOT EXISTS messages(id TEXT PRIMARY KEY,thread_id TEXT NOT NULL,task_id TEXT NOT NULL,sequence INTEGER NOT NULL,kind TEXT NOT NULL,text TEXT NOT NULL); CREATE INDEX IF NOT EXISTS message_thread_sequence ON messages(thread_id,sequence); CREATE TABLE IF NOT EXISTS events(sequence INTEGER PRIMARY KEY,kind TEXT NOT NULL); CREATE TABLE IF NOT EXISTS outbox(task_id TEXT PRIMARY KEY,state TEXT NOT NULL);")?;
    if database
        .query_one("SELECT count(*) FROM state", &[])?
        .unsigned(0)?
        == 0
    {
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
    let connection = database
        .sqlite_connection()
        .ok_or("SQLite migrations require a SQLite connection")?;
    migrations::apply(connection)?;
    Ok(())
}

pub(crate) fn snapshot(database: &mut Database) -> Result<Snapshot, DatabaseFailure> {
    let json = database
        .query_one("SELECT json FROM state WHERE id=1", &[])?
        .text(0)?;
    serde_json::from_str(&json).map_err(|error| DatabaseFailure::new(error.to_string()))
}

pub(crate) fn save(database: &mut Database, snapshot: &Snapshot) -> Result<(), DatabaseFailure> {
    let json =
        serde_json::to_string(snapshot).map_err(|error| DatabaseFailure::new(error.to_string()))?;
    database.execute(
        "INSERT INTO state(id,json) VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET json=excluded.json",
        &[json.into()],
    )?;
    Ok(())
}
