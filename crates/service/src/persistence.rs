use crate::Failure;
use database::{Database, DatabaseFailure, Dialect};
use deskbound_protocol::{AgentRole, application::*};
pub(crate) mod conversations;
pub(crate) mod database;
mod migrations;
mod postgres_backend;
pub(crate) use postgres_backend::{InstanceLock, InstanceLockOutcome, acquire_instance_lock};
mod postgres_schema;
mod worker;
pub(crate) use worker::DatabaseWorker;

pub(crate) fn initialize(database: &mut Database) -> Result<(), Failure> {
    match database.dialect() {
        Dialect::Sqlite => database.execute_batch(SQLITE_BASE_SCHEMA)?,
        Dialect::Postgres => postgres_schema::apply(database)?,
    }
    if database
        .query_one("SELECT count(*) FROM state", &[])?
        .unsigned(0)?
        == 0
    {
        seed_default_agents(database)?;
    }
    if let Some(connection) = database.sqlite_connection() {
        migrations::apply(connection)?;
    }
    Ok(())
}

const SQLITE_BASE_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS mcp_calls(id INTEGER PRIMARY KEY, task_id TEXT NOT NULL, tool TEXT NOT NULL); PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000; CREATE TABLE IF NOT EXISTS state(id INTEGER PRIMARY KEY,json TEXT NOT NULL); CREATE TABLE IF NOT EXISTS receipts(id TEXT PRIMARY KEY,fingerprint TEXT NOT NULL,response TEXT NOT NULL); CREATE TABLE IF NOT EXISTS principals(hash TEXT PRIMARY KEY,task_id TEXT NOT NULL); CREATE TABLE IF NOT EXISTS messages(id TEXT PRIMARY KEY,thread_id TEXT NOT NULL,task_id TEXT NOT NULL,sequence INTEGER NOT NULL,kind TEXT NOT NULL,text TEXT NOT NULL); CREATE INDEX IF NOT EXISTS message_thread_sequence ON messages(thread_id,sequence); CREATE TABLE IF NOT EXISTS events(sequence INTEGER PRIMARY KEY,kind TEXT NOT NULL); CREATE TABLE IF NOT EXISTS outbox(task_id TEXT PRIMARY KEY,state TEXT NOT NULL);";

fn seed_default_agents(database: &mut Database) -> Result<(), DatabaseFailure> {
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
        instructions: format!("Act as the {id}. Inspect actual evidence and report your result."),
        skills: Vec::new(),
        allow_edits: matches!(role, AgentRole::Builder),
        allow_shell: !matches!(role, AgentRole::Reviewer),
        require_approval: true,
        model_endpoint_id: None,
    })
    .collect();
    save(
        database,
        &Snapshot {
            agents,
            ..Default::default()
        },
    )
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

#[cfg(test)]
mod tests {
    use super::{initialize, snapshot};
    use crate::persistence::database::{Database, postgres_testing};

    type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

    #[test]
    fn postgres_schema_is_idempotent() -> TestResult {
        let Some(admin_url) = postgres_testing::test_database_url() else {
            return Ok(());
        };
        let temporary = postgres_testing::TemporaryDatabase::create(&admin_url)?;
        let mut database = Database::open(&temporary.backend())?;
        initialize(&mut database)?;
        initialize(&mut database)?;
        let versions = database
            .query_one("SELECT count(*) FROM schema_migrations", &[])?
            .unsigned(0)?;
        assert_eq!(versions, 3);
        Ok(())
    }

    #[test]
    fn fresh_postgres_seeds_default_agents() -> TestResult {
        let Some(admin_url) = postgres_testing::test_database_url() else {
            return Ok(());
        };
        let temporary = postgres_testing::TemporaryDatabase::create(&admin_url)?;
        let mut database = Database::open(&temporary.backend())?;
        initialize(&mut database)?;
        let agents: Vec<String> = snapshot(&mut database)?
            .agents
            .into_iter()
            .map(|agent| agent.id)
            .collect();
        assert_eq!(agents, ["planner", "builder", "reviewer", "tester"]);
        Ok(())
    }
}
