mod documents;
mod execution;
mod operations;
mod persistence;
pub(crate) mod providers;
mod transport;
mod workspaces;

use deskbound_protocol::application::*;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::broadcast;

pub type Failure = Box<dyn std::error::Error + Send + Sync>;
pub use transport::serve;

pub struct Service {
    database: Mutex<Connection>,
    _instance_lock: std::fs::File,
    pub(crate) shutting_down: std::sync::atomic::AtomicBool,
    admin_hash: String,
    admin_token: String,
    pub(crate) data_dir: PathBuf,
    changes: broadcast::Sender<u64>,
    endpoint: Mutex<Option<String>>,
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = fs2::FileExt::unlock(&self._instance_lock);
    }
}

pub(crate) fn error(code: &str, message: impl Into<String>) -> RpcError {
    RpcError {
        code: code.into(),
        message: message.into(),
    }
}
pub(crate) fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Service {
    pub fn open(data_dir: &Path, admin_token: String) -> Result<Arc<Self>, Failure> {
        if admin_token.len() < 24 {
            return Err("Admin token must be at least 24 characters".into());
        }
        std::fs::create_dir_all(data_dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(data_dir, std::fs::Permissions::from_mode(0o700))?;
        }
        use fs2::FileExt;
        let instance_lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(data_dir.join("service.lock"))?;
        instance_lock
            .try_lock_exclusive()
            .map_err(|_| "Another service already owns this data directory")?;
        let database = Connection::open(data_dir.join("deskbound.sqlite"))?;
        persistence::initialize(&database)?;
        let (changes, _) = broadcast::channel(128);
        let service = Arc::new(Self {
            _instance_lock: instance_lock,
            shutting_down: std::sync::atomic::AtomicBool::new(false),
            database: Mutex::new(database),
            admin_hash: hash(&admin_token),
            admin_token,
            data_dir: data_dir.canonicalize()?,
            endpoint: Mutex::new(None),
            changes,
        });
        service.recover()?;
        Ok(service)
    }

    pub(crate) fn record_mcp_call(&self, token: &str, tool: &str) -> Result<(), String> {
        let database = self.database.lock().map_err(|_| "Database lock poisoned")?;
        let task_id = if hash(token) == self.admin_hash {
            "desktop".to_owned()
        } else {
            database
                .query_row(
                    "SELECT task_id FROM principals WHERE hash=?1",
                    [hash(token)],
                    |row| row.get::<_, String>(0),
                )
                .map_err(|error| error.to_string())?
        };
        database
            .execute(
                "INSERT INTO mcp_calls(task_id,tool) VALUES(?1,?2)",
                rusqlite::params![task_id, tool],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub(crate) fn task_credential(&self, task_id: &str) -> Result<String, String> {
        let database = self.database.lock().map_err(|_| "Database lock poisoned")?;
        let response: String = database
            .query_row(
                "SELECT response FROM receipts WHERE json_extract(response,'$.task.id')=?1 LIMIT 1",
                [task_id],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        match serde_json::from_str::<Response>(&response).map_err(|error| error.to_string())? {
            Response::TaskCreated { token, .. } => Ok(token),
            _ => Err("Task credential unavailable".into()),
        }
    }

    pub(crate) fn mcp_url(&self) -> Result<String, String> {
        self.endpoint
            .lock()
            .map_err(|_| "Endpoint lock poisoned")?
            .clone()
            .ok_or("Service endpoint not ready".into())
    }

    pub fn snapshot(&self) -> Result<Snapshot, String> {
        let database = self.database.lock().map_err(|_| "Database lock poisoned")?;
        persistence::snapshot(&database).map_err(|error| error.to_string())
    }

    pub fn dispatch(&self, token: &str, request: Request) -> Reply {
        let command_id = request.command_id.clone();
        let result = self
            .apply(token, request)
            .map_err(|failure| error("request_failed", failure));
        Reply { command_id, result }
    }

    fn apply(&self, token: &str, request: Request) -> Result<Response, String> {
        if request.command_id.is_empty() || request.command_id.len() > 160 {
            return Err("Invalid command ID".into());
        }
        let mut database = self.database.lock().map_err(|_| "Database lock poisoned")?;
        let scope = if hash(token) == self.admin_hash {
            None
        } else {
            Some(
                database
                    .query_row(
                        "SELECT task_id FROM principals WHERE hash=?1",
                        [hash(token)],
                        |row| row.get::<_, String>(0),
                    )
                    .map_err(|_| "Unauthorized")?,
            )
        };
        let mut snapshot = persistence::snapshot(&database).map_err(|error| error.to_string())?;
        operations::authorize(&snapshot, scope.as_deref(), &request.command)?;
        if matches!(
            request.command,
            Command::ReadDocument { .. }
                | Command::WriteDocument { .. }
                | Command::ListDocuments { .. }
        ) {
            if scope.is_some() {
                return Err("Document configuration requires desktop authorization".into());
            }
            drop(database);
            return documents::execute(&request.command).map_err(|error| error.message);
        }
        if let Some(response) =
            operations::query(&database, &snapshot, scope.as_deref(), &request.command)?
        {
            return Ok(response);
        }
        let receipt_key = format!("{}:{}", hash(token), request.command_id);
        let fingerprint =
            serde_json::to_string(&request.command).map_err(|error| error.to_string())?;
        if let Ok((stored_fingerprint, reply)) = database.query_row(
            "SELECT fingerprint,response FROM receipts WHERE id=?1",
            [&receipt_key],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        ) {
            if stored_fingerprint != fingerprint {
                return Err("Command ID reused with different input".into());
            }
            return serde_json::from_str(&reply).map_err(|error| error.to_string());
        }
        let transaction = database.transaction().map_err(|error| error.to_string())?;
        snapshot.sequence += 1;
        let response = operations::mutate(&transaction, &mut snapshot, request.command)?;
        let admitted = execution::scheduler::admit(&mut snapshot.tasks);
        for task_id in admitted {
            transaction
                .execute(
                    "INSERT OR IGNORE INTO outbox(task_id,state) VALUES(?1,'pending')",
                    [&task_id],
                )
                .map_err(|error| error.to_string())?;
        }
        persistence::save(&transaction, &snapshot).map_err(|error| error.to_string())?;
        transaction
            .execute(
                "INSERT INTO events(sequence,kind) VALUES(?1,'state.changed')",
                [snapshot.sequence],
            )
            .map_err(|error| error.to_string())?;
        transaction
            .execute(
                "INSERT INTO receipts(id,fingerprint,response) VALUES(?1,?2,?3)",
                rusqlite::params![
                    receipt_key,
                    fingerprint,
                    serde_json::to_string(&response).map_err(|error| error.to_string())?
                ],
            )
            .map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())?;
        let _ = self.changes.send(snapshot.sequence);
        Ok(response)
    }

    fn recover(&self) -> Result<(), Failure> {
        let mut database = self.database.lock().map_err(|_| "Database lock poisoned")?;
        let transaction = database.transaction()?;
        let mut snapshot = persistence::snapshot(&transaction)?;
        for task in &mut snapshot.tasks {
            if task.state.desk().is_some() {
                task.state = TaskState::Interrupted;
            }
        }
        snapshot.approvals.clear();
        snapshot.sequence += 1;
        persistence::save(&transaction, &snapshot)?;
        transaction.execute(
            "UPDATE outbox SET state='interrupted' WHERE state IN ('pending','running')",
            [],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub(crate) fn run_pending(self: &Arc<Self>, admin_token: &str) -> Result<(), String> {
        loop {
            if self
                .shutting_down
                .load(std::sync::atomic::Ordering::Relaxed)
            {
                break;
            }
            let pending = {
                let database = self.database.lock().map_err(|_| "Database lock poisoned")?;
                let mut statement = database
                    .prepare(
                        "SELECT task_id FROM outbox WHERE state='pending' ORDER BY rowid LIMIT 1",
                    )
                    .map_err(|error| error.to_string())?;
                let task = statement.query_row([], |row| row.get::<_, String>(0)).ok();
                if let Some(id) = &task {
                    database
                        .execute("UPDATE outbox SET state='running' WHERE task_id=?1", [id])
                        .map_err(|error| error.to_string())?;
                }
                task
            };
            let Some(task_id) = pending else {
                break;
            };
            let snapshot = self.snapshot()?;
            let Some(task) = snapshot
                .tasks
                .iter()
                .find(|task| task.id == task_id && task.state.desk().is_some())
            else {
                continue;
            };
            let preferred = task.spec.base_revision.as_deref().or_else(|| {
                task.spec
                    .dependencies
                    .iter()
                    .rev()
                    .filter_map(|id| {
                        snapshot
                            .tasks
                            .iter()
                            .find(|task| task.id == *id)
                            .and_then(|task| task.revision.as_deref())
                    })
                    .next()
                    .or_else(|| {
                        task.spec
                            .parent_task_id
                            .as_ref()
                            .and_then(|id| snapshot.tasks.iter().find(|task| task.id == *id))
                            .and_then(|task| task.base_revision.as_deref())
                    })
            });
            let prepared = workspaces::prepare(task, &self.data_dir, preferred);
            match prepared {
                Ok((path, base)) => {
                    let mut database =
                        self.database.lock().map_err(|_| "Database lock poisoned")?;
                    let mut snapshot =
                        persistence::snapshot(&database).map_err(|error| error.to_string())?;
                    if let Some(current) = snapshot
                        .tasks
                        .iter_mut()
                        .find(|current| current.id == task_id && current.state.desk().is_some())
                    {
                        current.worktree_path = Some(path.to_string_lossy().into());
                        current.base_revision = Some(base);
                    }
                    snapshot.sequence += 1;
                    let transaction = database.transaction().map_err(|error| error.to_string())?;
                    persistence::save(&transaction, &snapshot)
                        .map_err(|error| error.to_string())?;
                    transaction
                        .execute(
                            "UPDATE outbox SET state='complete' WHERE task_id=?1",
                            [&task_id],
                        )
                        .map_err(|error| error.to_string())?;
                    transaction.commit().map_err(|error| error.to_string())?;
                    let _ = self.changes.send(snapshot.sequence);
                }
                Err(reason) => {
                    self.dispatch(
                        admin_token,
                        Request {
                            command_id: new_id(),
                            command: Command::FinishTask {
                                task_id: task_id.clone(),
                                success: false,
                                summary: reason,
                                revision: None,
                            },
                        },
                    );
                    let database = self.database.lock().map_err(|_| "Database lock poisoned")?;
                    database
                        .execute(
                            "UPDATE outbox SET state='failed' WHERE task_id=?1",
                            [&task_id],
                        )
                        .map_err(|error| error.to_string())?;
                }
            }
        }
        Ok(())
    }
}
