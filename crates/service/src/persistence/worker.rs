use super::database::{Backend, Database, Value};
use super::{initialize, snapshot};
use crate::{Failure, execution, hash, operations};
use deskbound_protocol::application::*;
use std::{
    sync::mpsc::{self, SyncSender, TrySendError},
    thread::{self, JoinHandle},
};

const QUEUE_CAPACITY: usize = 64;

#[derive(Debug)]
pub(crate) enum DatabaseError {
    Stopped,
    Overloaded,
    Failed(String),
}

impl std::fmt::Display for DatabaseError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stopped => formatter.write_str("Database worker stopped"),
            Self::Overloaded => formatter.write_str("Database worker overloaded"),
            Self::Failed(error) => formatter.write_str(error),
        }
    }
}

enum DatabaseRequest {
    Snapshot(mpsc::SyncSender<Result<Snapshot, String>>),
    Dispatch {
        token: String,
        admin_hash: String,
        request: deskbound_protocol::application::Request,
        reply: mpsc::SyncSender<Result<(Response, Option<u64>), String>>,
    },
    RecordMcpCall {
        token: String,
        admin_hash: String,
        tool: String,
        response_bytes: u64,
        reply: mpsc::SyncSender<Result<(), String>>,
    },
    TaskCredential {
        task_id: String,
        reply: mpsc::SyncSender<Result<String, String>>,
    },
    ClaimPending(mpsc::SyncSender<Result<Option<String>, String>>),
    SavePrepared {
        task_id: String,
        path: String,
        base: String,
        reply: mpsc::SyncSender<Result<Option<u64>, String>>,
    },
    RecordConfigurationProvenance {
        run_id: RunId,
        configuration_revision: String,
        provenance: ConfigurationProvenance,
        reply: mpsc::SyncSender<Result<Option<u64>, String>>,
    },
    SetOutbox {
        task_id: String,
        state: String,
        reply: mpsc::SyncSender<Result<(), String>>,
    },
    Recover(mpsc::SyncSender<Result<(), String>>),
    Shutdown,
}

pub(crate) struct DatabaseWorker {
    sender: SyncSender<DatabaseRequest>,
    join: Option<JoinHandle<()>>,
}

impl DatabaseWorker {
    pub(crate) fn open(backend: Backend) -> Result<Self, Failure> {
        let (sender, receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
        let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
        let join = thread::Builder::new()
            .name("deskbound-database".into())
            .spawn(move || {
                let opened = Database::open(&backend)
                    .map_err(|error| error.to_string())
                    .and_then(|mut database| {
                        initialize(&mut database).map_err(|error| error.to_string())?;
                        Ok(database)
                    });
                match opened {
                    Ok(mut database) => {
                        let _ = ready_sender.send(Ok(()));
                        run(&mut database, receiver);
                    }
                    Err(error) => {
                        let _ = ready_sender.send(Err(error));
                    }
                }
            })?;
        match ready_receiver.recv() {
            Ok(Ok(())) => Ok(Self {
                sender,
                join: Some(join),
            }),
            Ok(Err(error)) => {
                let _ = join.join();
                Err(error.into())
            }
            Err(error) => {
                let _ = join.join();
                Err(error.to_string().into())
            }
        }
    }

    fn request<T>(
        &self,
        build: impl FnOnce(mpsc::SyncSender<Result<T, String>>) -> DatabaseRequest,
    ) -> Result<T, DatabaseError> {
        let (reply, receive) = mpsc::sync_channel(1);
        self.sender
            .try_send(build(reply))
            .map_err(|error| match error {
                TrySendError::Full(_) => DatabaseError::Overloaded,
                TrySendError::Disconnected(_) => DatabaseError::Stopped,
            })?;
        receive
            .recv()
            .map_err(|_| DatabaseError::Stopped)?
            .map_err(DatabaseError::Failed)
    }

    pub(crate) fn snapshot(&self) -> Result<Snapshot, DatabaseError> {
        self.request(DatabaseRequest::Snapshot)
    }
    pub(crate) fn dispatch(
        &self,
        token: String,
        admin_hash: String,
        request: deskbound_protocol::application::Request,
    ) -> Result<(Response, Option<u64>), DatabaseError> {
        self.request(|reply| DatabaseRequest::Dispatch {
            token,
            admin_hash,
            request,
            reply,
        })
    }

    pub(crate) fn record_mcp_call(
        &self,
        token: String,
        admin_hash: String,
        tool: String,
        response_bytes: u64,
    ) -> Result<(), DatabaseError> {
        self.request(|reply| DatabaseRequest::RecordMcpCall {
            token,
            admin_hash,
            tool,
            response_bytes,
            reply,
        })
    }
    pub(crate) fn task_credential(&self, task_id: String) -> Result<String, DatabaseError> {
        self.request(|reply| DatabaseRequest::TaskCredential { task_id, reply })
    }
    pub(crate) fn claim_pending(&self) -> Result<Option<String>, DatabaseError> {
        self.request(DatabaseRequest::ClaimPending)
    }
    pub(crate) fn save_prepared(
        &self,
        task_id: String,
        path: String,
        base: String,
    ) -> Result<Option<u64>, DatabaseError> {
        self.request(|reply| DatabaseRequest::SavePrepared {
            task_id,
            path,
            base,
            reply,
        })
    }
    pub(crate) fn record_configuration_provenance(
        &self,
        run_id: RunId,
        configuration_revision: String,
        provenance: ConfigurationProvenance,
    ) -> Result<Option<u64>, DatabaseError> {
        self.request(|reply| DatabaseRequest::RecordConfigurationProvenance {
            run_id,
            configuration_revision,
            provenance,
            reply,
        })
    }
    pub(crate) fn set_outbox(&self, task_id: String, state: String) -> Result<(), DatabaseError> {
        self.request(|reply| DatabaseRequest::SetOutbox {
            task_id,
            state,
            reply,
        })
    }
    pub(crate) fn recover(&self) -> Result<(), DatabaseError> {
        self.request(DatabaseRequest::Recover)
    }
    pub(crate) fn shutdown(&mut self) {
        if let Some(join) = self.join.take() {
            let _ = self.sender.send(DatabaseRequest::Shutdown);
            let _ = join.join();
        }
    }
}

impl Drop for DatabaseWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run(database: &mut Database, receiver: mpsc::Receiver<DatabaseRequest>) {
    while let Ok(request) = receiver.recv() {
        match request {
            DatabaseRequest::Shutdown => break,
            DatabaseRequest::Snapshot(reply) => {
                let _ = reply.send(snapshot(database).map_err(|error| error.to_string()));
            }
            DatabaseRequest::Dispatch {
                token,
                admin_hash,
                request,
                reply,
            } => {
                let _ = reply.send(dispatch(database, &token, &admin_hash, request));
            }
            DatabaseRequest::RecordMcpCall {
                token,
                admin_hash,
                tool,
                response_bytes,
                reply,
            } => {
                let _ = reply.send(record_mcp_call(
                    database,
                    &token,
                    &admin_hash,
                    &tool,
                    response_bytes,
                ));
            }
            DatabaseRequest::TaskCredential { task_id, reply } => {
                let _ = reply.send(task_credential(database, &task_id));
            }
            DatabaseRequest::ClaimPending(reply) => {
                let _ = reply.send(claim_pending(database));
            }
            DatabaseRequest::SavePrepared {
                task_id,
                path,
                base,
                reply,
            } => {
                let _ = reply.send(save_prepared(database, &task_id, &path, &base));
            }
            DatabaseRequest::RecordConfigurationProvenance {
                run_id,
                configuration_revision,
                provenance,
                reply,
            } => {
                let _ = reply.send(record_configuration_provenance(
                    database,
                    &run_id,
                    &configuration_revision,
                    provenance,
                ));
            }
            DatabaseRequest::SetOutbox {
                task_id,
                state,
                reply,
            } => {
                let _ = reply.send(
                    database
                        .execute(
                            "UPDATE outbox SET state=?2 WHERE task_id=?1",
                            &[task_id.into(), state.into()],
                        )
                        .map(|_| ())
                        .map_err(String::from),
                );
            }
            DatabaseRequest::Recover(reply) => {
                let _ = reply.send(recover(database));
            }
        }
    }
}

fn record_configuration_provenance(
    database: &mut Database,
    run_id: &RunId,
    configuration_revision: &str,
    provenance: ConfigurationProvenance,
) -> Result<Option<u64>, String> {
    database.transaction(|database| {
        let mut state = snapshot(database)?;
        let Some(task) = state.tasks.iter_mut().find(|task| {
            task.run_id == *run_id && task.configuration_revision == configuration_revision
        }) else {
            return Err("Run configuration changed before provenance could be recorded".into());
        };
        if provenance.configuration_revision != task.configuration_revision {
            return Err("Provenance revision does not match the frozen run configuration".into());
        }
        if let Some(existing) = &task.configuration_provenance {
            if existing == &provenance {
                return Ok(None);
            }
            return Err("Configuration provenance was already recorded for this run".into());
        }
        task.configuration_provenance = Some(provenance);
        state.sequence += 1;
        super::save(database, &state)?;
        record_state_changed(database, state.sequence)?;
        Ok(Some(state.sequence))
    })
}

fn record_state_changed(database: &mut Database, sequence: u64) -> Result<(), String> {
    database.execute(
        "INSERT INTO events(sequence,kind) VALUES(?1,'state.changed')",
        &[Value::try_from(sequence)?],
    )?;
    Ok(())
}

fn scope_task(database: &mut Database, token: &str) -> Result<Option<String>, String> {
    Ok(database
        .query_optional(
            "SELECT task_id FROM principals WHERE hash=?1",
            &[hash(token).into()],
        )?
        .map(|row| row.text(0))
        .transpose()?)
}

fn dispatch(
    database: &mut Database,
    token: &str,
    admin_hash: &str,
    request: deskbound_protocol::application::Request,
) -> Result<(Response, Option<u64>), String> {
    let command_id = request.command_id;
    let scope = if hash(token) == admin_hash {
        None
    } else {
        Some(scope_task(database, token)?.ok_or("Unauthorized")?)
    };
    let mut state = snapshot(database)?;
    operations::authorize(database, &state, scope.as_deref(), &request.command)?;
    if matches!(
        request.command,
        Command::ReadDocument { .. }
            | Command::WriteDocument { .. }
            | Command::ListDocuments { .. }
    ) {
        if scope.is_some() {
            return Err("Document configuration requires desktop authorization".into());
        }
        return Err("Document command must execute outside the database worker".into());
    }
    if let Some(response) = operations::query(
        database,
        &state,
        scope.as_deref(),
        &command_id,
        &request.command,
    )? {
        return Ok((response, None));
    }
    let updating = database
        .query_optional("SELECT 1 FROM update_barrier LIMIT 1", &[])?
        .is_some();
    if updating
        && !matches!(
            request.command,
            Command::PrepareUpdate | Command::ReleaseUpdate
        )
    {
        return Err("An application update is preparing; new work is paused".into());
    }
    let receipt_key = format!("{}:{}", hash(token), command_id);
    let fingerprint = serde_json::to_string(&request.command).map_err(|error| error.to_string())?;
    if let Some(row) = database.query_optional(
        "SELECT fingerprint,response FROM receipts WHERE id=?1",
        &[receipt_key.as_str().into()],
    )? {
        let (stored, response) = (row.text(0)?, row.text(1)?);
        if stored != fingerprint {
            return Err("Command ID reused with different input".into());
        }
        return Ok((
            serde_json::from_str(&response).map_err(|error| error.to_string())?,
            None,
        ));
    }
    if let Command::ApplyCandidate {
        task_id,
        candidate_revision,
        expected_branch,
        expected_head,
    } = &request.command
    {
        let task = state
            .tasks
            .iter()
            .find(|task| task.id == *task_id)
            .cloned()
            .ok_or("Unknown task")?;
        let application = crate::workspaces::apply_candidate(
            database,
            &state,
            &task,
            candidate_revision,
            expected_branch,
            expected_head,
        )?;
        let response = Response::CandidateApplication {
            application: Box::new(application),
        };
        record_receipt(database, &receipt_key, &fingerprint, &response)?;
        return Ok((response, None));
    }
    database.transaction(|database| {
        state.sequence += 1;
        let completed_task = match &request.command {
            Command::FinishTask { task_id, .. } => Some(task_id.clone()),
            _ => None,
        };
        let response = match request.command {
            Command::PrepareUpdate => {
                if state.tasks.iter().any(|task| !task.state.is_terminal())
                    || !state.approvals.is_empty()
                {
                    return Err("Update restart deferred while jobs or approvals are active".into());
                }
                if database
                    .query_optional(
                        "SELECT 1 FROM verification_runs WHERE state='running' LIMIT 1",
                        &[],
                    )?
                    .is_some()
                {
                    return Err("Update restart deferred while verification is active".into());
                }
                database.execute(
                    "INSERT INTO update_barrier(id) VALUES(1) ON CONFLICT(id) DO NOTHING",
                    &[],
                )?;
                Response::Accepted
            }
            Command::ReleaseUpdate => {
                database.execute("DELETE FROM update_barrier", &[])?;
                Response::Accepted
            }
            Command::ResumeChief {
                objective_id,
                event_sequence,
            } => crate::chief::resume(database, &mut state, &objective_id, event_sequence)?,
            Command::ContinueConversation {
                thread_id,
                title,
                base_revision,
            } => crate::chief::continue_conversation(
                database,
                &mut state,
                &thread_id,
                &title,
                base_revision.as_deref(),
            )?,
            Command::Workflow { command } => {
                let response =
                    match crate::evidence::execute(database, &state, scope.as_deref(), &command)? {
                        Some(response) => response,
                        None => crate::workflow::mutate(
                            database,
                            &mut state,
                            scope.as_deref(),
                            command,
                        )?,
                    };
                Response::Workflow { response }
            }
            Command::Settings { command } => Response::Settings {
                document: crate::settings::execute(database, scope.as_deref(), &command)?,
            },
            command => operations::mutate(database, &mut state, command)?,
        };
        crate::workflow::reconcile(database, &state)?;
        if let Some(task_id) = completed_task {
            crate::chief::record_worker_completion(database, &state, &task_id)?;
        }
        let concurrency = crate::settings::values(database, None)?.role_concurrency;
        let mut project_capacities = std::collections::HashMap::new();
        for task in &state.tasks {
            if !project_capacities.contains_key(&task.spec.project_path)
                && std::path::Path::new(&task.spec.project_path).is_dir()
            {
                project_capacities.insert(
                    task.spec.project_path.clone(),
                    crate::settings::values(database, Some(&task.spec.project_path))?
                        .role_concurrency,
                );
            }
        }
        for task_id in execution::scheduler::admit_with_project_capacities(
            &mut state.tasks,
            concurrency,
            &project_capacities,
        ) {
            database.execute(
                "INSERT INTO outbox(task_id,state) VALUES(?1,'pending') ON CONFLICT(task_id) DO NOTHING",
                &[task_id.into()],
            )?;
        }
        super::save(database, &state)?;
        record_state_changed(database, state.sequence)?;
        record_receipt(database, &receipt_key, &fingerprint, &response)?;
        Ok((response, Some(state.sequence)))
    })
}

fn record_receipt(
    database: &mut Database,
    receipt_key: &str,
    fingerprint: &str,
    response: &Response,
) -> Result<(), String> {
    database.execute(
        "INSERT INTO receipts(id,fingerprint,response) VALUES(?1,?2,?3)",
        &[
            receipt_key.into(),
            fingerprint.into(),
            serde_json::to_string(response)
                .map_err(|error| error.to_string())?
                .into(),
        ],
    )?;
    Ok(())
}

fn record_mcp_call(
    database: &mut Database,
    token: &str,
    admin_hash: &str,
    tool: &str,
    response_bytes: u64,
) -> Result<(), String> {
    let task_id = if hash(token) == admin_hash {
        "desktop".to_owned()
    } else {
        scope_task(database, token)?.ok_or("Query returned no rows")?
    };
    database.execute(
        "INSERT INTO mcp_calls(task_id,tool,response_bytes) VALUES(?1,?2,?3)",
        &[
            task_id.into(),
            tool.into(),
            Value::try_from(response_bytes)?,
        ],
    )?;
    Ok(())
}
fn task_credential(database: &mut Database, task_id: &str) -> Result<String, String> {
    Ok(database
        .query_one(
            "SELECT token FROM session_credentials WHERE task_id=?1",
            &[task_id.into()],
        )?
        .text(0)?)
}

fn claim_pending(database: &mut Database) -> Result<Option<String>, String> {
    let task = database
        .query_optional(
            "SELECT task_id FROM outbox WHERE state='pending' ORDER BY rowid LIMIT 1",
            &[],
        )?
        .map(|row| row.text(0))
        .transpose()?;
    if let Some(task_id) = &task {
        database.execute(
            "UPDATE outbox SET state='running' WHERE task_id=?1",
            &[task_id.into()],
        )?;
    }
    Ok(task)
}
fn save_prepared(
    database: &mut Database,
    task_id: &str,
    path: &str,
    base: &str,
) -> Result<Option<u64>, String> {
    database.transaction(|database| {
        let mut state = snapshot(database)?;
        if let Some(task) = state
            .tasks
            .iter_mut()
            .find(|task| task.id == task_id && task.state.desk().is_some())
        {
            task.worktree_path = Some(path.into());
            task.base_revision = Some(base.into());
        } else {
            return Ok(None);
        }
        state.sequence += 1;
        super::save(database, &state)?;
        database.execute(
            "UPDATE outbox SET state='complete' WHERE task_id=?1",
            &[task_id.into()],
        )?;
        Ok(Some(state.sequence))
    })
}
fn recover(database: &mut Database) -> Result<(), String> {
    crate::workspaces::reconcile_applications(database)?;
    database.transaction(|database| {
        let mut state = snapshot(database)?;
        for task in &mut state.tasks {
            if task.state.desk().is_some() {
                task.state = TaskState::Interrupted;
            }
        }
        state.approvals.clear();
        state.sequence += 1;
        crate::workflow::reconcile(database, &state)?;
        super::save(database, &state)?;
        database.execute(
            "UPDATE outbox SET state='interrupted' WHERE state IN ('pending','running')",
            &[],
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_overload_and_stopped_worker() -> Result<(), Box<dyn std::error::Error + Send + Sync>>
    {
        let directory =
            std::env::temp_dir().join(format!("deskbound-db-worker-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory)?;
        let path = directory.join("database.sqlite");
        let external = rusqlite::Connection::open(&path)?;
        let worker = std::sync::Arc::new(DatabaseWorker::open(Backend::Sqlite { path })?);
        external.execute(
            "INSERT INTO outbox(task_id,state) VALUES('blocked','pending')",
            [],
        )?;
        external.execute_batch("BEGIN IMMEDIATE")?;
        let (first_reply, first_result) = mpsc::sync_channel(1);
        worker
            .sender
            .try_send(DatabaseRequest::SetOutbox {
                task_id: "blocked".into(),
                state: "running".into(),
                reply: first_reply,
            })
            .map_err(|_| "Unable to queue initial database write")?;
        let (mut replies, mut full) = (Vec::new(), false);
        for _ in 0..=QUEUE_CAPACITY {
            let (reply, receive) = mpsc::sync_channel(1);
            match worker.sender.try_send(DatabaseRequest::Snapshot(reply)) {
                Ok(()) => replies.push(receive),
                Err(TrySendError::Full(_)) => {
                    full = true;
                    break;
                }
                Err(TrySendError::Disconnected(_)) => {
                    return Err("worker stopped unexpectedly".into());
                }
            }
        }
        assert!(full);
        assert!(matches!(worker.snapshot(), Err(DatabaseError::Overloaded)));
        external.execute_batch("ROLLBACK")?;
        assert!(first_result.recv()?.is_ok());
        for reply in replies {
            let _ = reply.recv()?;
        }
        let mut worker =
            std::sync::Arc::try_unwrap(worker).map_err(|_| "worker reference remained")?;
        worker.shutdown();
        assert!(matches!(worker.snapshot(), Err(DatabaseError::Stopped)));
        drop(worker);
        drop(external);
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }
}
