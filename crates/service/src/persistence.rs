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
    if let Some(connection) = database.sqlite_connection() {
        let validation_marker = connection
            .path()
            .and_then(|path| std::path::Path::new(path).parent())
            .map(|directory| directory.join("update-validation"));
        if validation_marker.is_some_and(|path| path.exists()) {
            database.execute("INSERT OR IGNORE INTO update_barrier(id) VALUES(1)", &[])?;
        } else {
            database.execute("DELETE FROM update_barrier", &[])?;
        }
    } else {
        database.execute("DELETE FROM update_barrier", &[])?;
    }
    Ok(())
}

const SQLITE_BASE_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS mcp_calls(id INTEGER PRIMARY KEY, task_id TEXT NOT NULL, tool TEXT NOT NULL); PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000; CREATE TABLE IF NOT EXISTS state(id INTEGER PRIMARY KEY,json TEXT NOT NULL); CREATE TABLE IF NOT EXISTS receipts(id TEXT PRIMARY KEY,fingerprint TEXT NOT NULL,response TEXT NOT NULL); CREATE TABLE IF NOT EXISTS principals(hash TEXT PRIMARY KEY,task_id TEXT NOT NULL); CREATE TABLE IF NOT EXISTS messages(id TEXT PRIMARY KEY,thread_id TEXT NOT NULL,task_id TEXT NOT NULL,sequence INTEGER NOT NULL,kind TEXT NOT NULL,text TEXT NOT NULL); CREATE INDEX IF NOT EXISTS message_thread_sequence ON messages(thread_id,sequence); CREATE TABLE IF NOT EXISTS events(sequence INTEGER PRIMARY KEY,kind TEXT NOT NULL); CREATE TABLE IF NOT EXISTS outbox(task_id TEXT PRIMARY KEY,state TEXT NOT NULL);";

pub(super) fn add_chief_agents(state: &mut Snapshot) {
    for (id, role, instructions) in [
        (
            "chief",
            AgentRole::Chief,
            "You are the Chief of Staff, the user's sole conversation. Own intake, scope, budget, deadline, approvals, job board, delegation, synthesis, and bounded rework. Use DeskBound workflow MCP tools. Ask for clarification before starting workers when the request is not actionable. Create versioned acceptance criteria before building. Delegate only necessary roles. Require independent Breaker evidence before accepting Builder work. Never treat a successful provider turn as job completion. Respect Operator approval boundaries. Return compact summaries with evidence references; retrieve raw evidence only when needed.",
        ),
        (
            "gatekeeper",
            AgentRole::Gatekeeper,
            "Define the goal, budget, deadline, and approval boundary. Return unresolved questions to the Chief before launching workers. Use established defaults when sufficient.",
        ),
        (
            "scout",
            AgentRole::Scout,
            "Return a small evidence pack with sources, checked dates, and explicit unknowns. Do not make product decisions or write the final user answer. Submit a standardized handoff with retrievable artifacts.",
        ),
        (
            "spec",
            AgentRole::Spec,
            "Define versioned acceptance criteria and out-of-scope work. Do not silently change locked criteria. Record a new revision and return affected work for revalidation.",
        ),
        (
            "specialist",
            AgentRole::Builder,
            "Create the assigned artifact against the exact governing spec. Work only in assigned paths. Do not change acceptance criteria. Store artifacts and proof and submit the standard handoff.",
        ),
        (
            "breaker",
            AgentRole::Breaker,
            "Independently check the artifact against the assigned spec revision. Find missing sources, broken paths, edge cases and unsupported claims. Record real commands, exit codes, exact revisions, and evidence. Never certify your own Builder work.",
        ),
        (
            "operator",
            AgentRole::Operator,
            "Record passed criteria, failed criteria, and unresolved human decisions. Publish, send, purchase, or change production only within recorded approval rules. Otherwise request exact scoped approval through the Chief. Never infer approval from a worker handoff.",
        ),
    ] {
        if !state.agents.iter().any(|agent| agent.id == id) {
            state.agents.push(AgentConfiguration {
                id: id.into(),
                name: role.label().into(),
                role,
                runtime: RuntimeKind::Codex,
                model_endpoint_id: None,
                model: String::new(),
                instructions: instructions.into(),
                skills: Vec::new(),
                allow_edits: matches!(role, AgentRole::Builder),
                allow_shell: true,
                require_approval: true,
            });
        }
    }
}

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
    let mut state = Snapshot {
        agents,
        ..Default::default()
    };
    add_chief_agents(&mut state);
    save(database, &state)
}

pub(crate) fn snapshot(database: &mut Database) -> Result<Snapshot, DatabaseFailure> {
    let json = database
        .query_one("SELECT json FROM state WHERE id=1", &[])?
        .text(0)?;
    serde_json::from_str(&json).map_err(|error| DatabaseFailure::new(error.to_string()))
}

pub(super) fn stored_snapshot(
    database: &mut Database,
) -> Result<Option<Snapshot>, DatabaseFailure> {
    database
        .query_optional("SELECT json FROM state WHERE id=1", &[])?
        .map(|row| {
            serde_json::from_str(&row.text(0)?)
                .map_err(|error| DatabaseFailure::new(error.to_string()))
        })
        .transpose()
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
        assert_eq!(versions, 4);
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
        assert_eq!(
            agents,
            [
                "planner",
                "builder",
                "reviewer",
                "tester",
                "chief",
                "gatekeeper",
                "scout",
                "spec",
                "specialist",
                "breaker",
                "operator"
            ]
        );
        Ok(())
    }
}
