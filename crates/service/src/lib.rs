mod chief;
mod composition;
mod configuration;
mod conversations;
mod delivery;
mod documents;
mod endpoints;
mod evidence;
mod execution;
mod operations;
mod persistence;
pub(crate) mod providers;
mod secrets;
mod settings;
mod transport;
mod usage;
mod verification;
mod workflow;
mod workspaces;

use deskbound_protocol::application::*;
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::broadcast;

pub type Failure = Box<dyn std::error::Error + Send + Sync>;
pub use transport::serve;

pub const SERVICE_SECRET_VARIABLES: [&str; 4] = [
    "DATABASE_URL",
    "DESKBOUND_TOKEN",
    "DESKBOUND_ENCRYPTION_KEY",
    "DESKBOUND_PREVIOUS_ENCRYPTION_KEY",
];

pub enum EncryptionKeys {
    DataDirectoryFile,
    Provided {
        current: String,
        previous: Option<String>,
    },
}

impl EncryptionKeys {
    pub fn check(&self) -> Result<(), String> {
        match self {
            Self::DataDirectoryFile => Ok(()),
            Self::Provided { current, previous } => {
                secrets::Keyring::from_encoded(current, previous.as_deref()).map(|_| ())
            }
        }
    }
}

pub(crate) trait WithoutServiceSecrets {
    fn without_service_secrets(&mut self) -> &mut Self;
}

impl WithoutServiceSecrets for std::process::Command {
    fn without_service_secrets(&mut self) -> &mut Self {
        for name in SERVICE_SECRET_VARIABLES {
            self.env_remove(name);
        }
        self
    }
}

impl WithoutServiceSecrets for tokio::process::Command {
    fn without_service_secrets(&mut self) -> &mut Self {
        for name in SERVICE_SECRET_VARIABLES {
            self.env_remove(name);
        }
        self
    }
}

pub fn database_lock_available(database_url: &str) -> Result<bool, String> {
    match persistence::acquire_instance_lock(database_url)? {
        persistence::InstanceLockOutcome::Acquired(_) => Ok(true),
        persistence::InstanceLockOutcome::HeldElsewhere => Ok(false),
    }
}

pub struct Service {
    database: persistence::DatabaseWorker,
    pub(crate) database_backend: persistence::database::Backend,
    _instance_lock: std::fs::File,
    _database_lock: Option<persistence::InstanceLock>,
    keyring: secrets::Keyring,
    pub(crate) shutting_down: std::sync::atomic::AtomicBool,
    admin_hash: String,
    admin_token: String,
    pub(crate) data_dir: PathBuf,
    changes: broadcast::Sender<u64>,
    endpoint: Mutex<Option<String>>,
    update_effects: std::sync::RwLock<()>,
}

impl Drop for Service {
    fn drop(&mut self) {
        self.database.shutdown();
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
    pub(crate) fn workflow_role(
        &self,
        token: &str,
    ) -> Result<Option<deskbound_protocol::AgentRole>, String> {
        let Some(scope) = self.task_scope(token)? else {
            return Ok(None);
        };
        let bound = self
            .open_database()?
            .query_optional(
                "SELECT 1 FROM jobs WHERE owner_task_id=?1 UNION ALL SELECT 1 FROM objectives WHERE chief_task_id=?1 LIMIT 1",
                &[scope.as_str().into()],
            )?
            .is_some();
        if !bound {
            return Ok(None);
        }
        Ok(self
            .snapshot()?
            .tasks
            .iter()
            .find(|task| task.id == scope)
            .map(|task| task.configuration.role))
    }

    pub(crate) fn update_preparing(&self) -> Result<bool, String> {
        Ok(self
            .open_database()?
            .query_optional("SELECT 1 FROM update_barrier LIMIT 1", &[])?
            .is_some())
    }

    pub fn open(data_dir: &Path, admin_token: String) -> Result<Arc<Self>, Failure> {
        Self::open_with(
            data_dir,
            admin_token,
            None,
            EncryptionKeys::DataDirectoryFile,
        )
    }

    pub fn open_with(
        data_dir: &Path,
        admin_token: String,
        database_url: Option<String>,
        encryption_keys: EncryptionKeys,
    ) -> Result<Arc<Self>, Failure> {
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
        let (database_backend, database_lock) = match database_url {
            None => (
                persistence::database::Backend::Sqlite {
                    path: data_dir.join("deskbound.sqlite"),
                },
                None,
            ),
            Some(url) => match persistence::acquire_instance_lock(&url)? {
                persistence::InstanceLockOutcome::Acquired(lock) => {
                    (persistence::database::Backend::Postgres { url }, Some(lock))
                }
                persistence::InstanceLockOutcome::HeldElsewhere => {
                    return Err("Another service already owns this database".into());
                }
            },
        };
        let keyring = secrets::Keyring::load(&encryption_keys, data_dir)?;
        let database = persistence::DatabaseWorker::open(database_backend.clone())?;
        let (changes, _) = broadcast::channel(128);
        let service = Arc::new(Self {
            _instance_lock: instance_lock,
            _database_lock: database_lock,
            keyring,
            shutting_down: std::sync::atomic::AtomicBool::new(false),
            database,
            database_backend,
            admin_hash: hash(&admin_token),
            admin_token,
            data_dir: data_dir.canonicalize()?,
            endpoint: Mutex::new(None),
            update_effects: std::sync::RwLock::new(()),
            changes,
        });
        secrets::verify_keys(&mut service.open_database()?, &service.keyring)?;
        service.recover()?;
        Ok(service)
    }

    pub(crate) fn record_mcp_call(
        &self,
        token: &str,
        tool: &str,
        response_bytes: u64,
    ) -> Result<(), String> {
        self.database
            .record_mcp_call(
                token.into(),
                self.admin_hash.clone(),
                tool.into(),
                response_bytes,
            )
            .map_err(|error| error.to_string())
    }

    pub(crate) fn launch_endpoint(
        &self,
        configuration: &AgentConfiguration,
    ) -> Result<Option<endpoints::ResolvedEndpoint>, String> {
        let resolved = endpoints::resolve(
            &mut self.open_database()?,
            &self.keyring,
            configuration.runtime,
            configuration.model_endpoint_id.as_deref(),
        )?;
        if resolved.is_none()
            && configuration.runtime != RuntimeKind::Simulated
            && matches!(
                self.database_backend,
                persistence::database::Backend::Postgres { .. }
            )
        {
            return Err(
                "Agents on a shared database must use a model endpoint; the service has no runtime login"
                    .into(),
            );
        }
        Ok(resolved)
    }

    pub(crate) fn task_credential(&self, task_id: &str) -> Result<String, String> {
        self.database
            .task_credential(task_id.into())
            .map_err(|error| error.to_string())
    }

    pub(crate) fn mcp_url(&self) -> Result<String, String> {
        self.endpoint
            .lock()
            .map_err(|_| "Endpoint lock poisoned")?
            .clone()
            .ok_or("Service endpoint not ready".into())
    }

    pub fn snapshot(&self) -> Result<Snapshot, String> {
        self.database.snapshot().map_err(|error| error.to_string())
    }

    pub fn dispatch(&self, token: &str, request: Request) -> Reply {
        let command_id = request.command_id.clone();
        let result = self
            .apply(token, request)
            .map_err(|failure| error("request_failed", failure));
        Reply { command_id, result }
    }

    pub(crate) async fn dispatch_async(self: &Arc<Self>, token: &str, request: Request) -> Reply {
        let command_id = request.command_id.clone();
        let service = self.clone();
        let token = token.to_owned();
        match tokio::task::spawn_blocking(move || service.dispatch(&token, request)).await {
            Ok(reply) => reply,
            Err(failure) => Reply {
                command_id,
                result: Err(error("internal", failure.to_string())),
            },
        }
    }

    pub(crate) async fn snapshot_async(self: &Arc<Self>) -> Result<Snapshot, String> {
        let service = self.clone();
        tokio::task::spawn_blocking(move || service.snapshot())
            .await
            .map_err(|error| error.to_string())?
    }

    pub(crate) fn open_database(&self) -> Result<persistence::database::Database, String> {
        Ok(persistence::database::Database::open(
            &self.database_backend,
        )?)
    }

    pub(crate) fn task_scope(&self, token: &str) -> Result<Option<String>, String> {
        if hash(token) == self.admin_hash {
            return Ok(None);
        }
        self.open_database()?
            .query_optional(
                "SELECT task_id FROM principals WHERE hash=?1",
                &[hash(token).into()],
            )
            .ok()
            .flatten()
            .map(|row| row.text(0))
            .transpose()?
            .ok_or_else(|| "Unauthorized".to_owned())
            .and_then(|task_id| {
                if self
                    .snapshot()?
                    .tasks
                    .iter()
                    .any(|task| task.id == task_id && !task.state.is_terminal())
                {
                    Ok(Some(task_id))
                } else {
                    Err("Task credential expired".into())
                }
            })
    }

    pub(crate) fn continuation_context(
        &self,
        thread_id: &str,
        current_request: &str,
        selected_base: Option<String>,
    ) -> Result<ContinuationContext, String> {
        let mut database = self.open_database()?;
        let snapshot = self.snapshot()?;
        let conversation = snapshot
            .conversations
            .iter()
            .find(|conversation| conversation.id == thread_id)
            .ok_or("Continuation conversation is missing")?;
        conversations::build_continuation_context(
            &mut database,
            conversation,
            current_request,
            selected_base,
        )
    }

    pub(crate) async fn record_configuration_provenance(
        self: &Arc<Self>,
        run_id: RunId,
        configuration_revision: String,
        provenance: ConfigurationProvenance,
    ) -> Result<(), String> {
        let service = self.clone();
        let sequence = tokio::task::spawn_blocking(move || {
            service.database.record_configuration_provenance(
                run_id,
                configuration_revision,
                provenance,
            )
        })
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
        if let Some(sequence) = sequence {
            let _ = self.changes.send(sequence);
        }
        Ok(())
    }

    fn apply(&self, token: &str, request: Request) -> Result<Response, String> {
        if request.command_id.is_empty() || request.command_id.len() > 160 {
            return Err("Invalid command ID".into());
        }
        let _update_exclusive = if matches!(
            request.command,
            Command::PrepareUpdate | Command::ReleaseUpdate
        ) {
            Some(
                self.update_effects
                    .write()
                    .map_err(|_| "Update effect lock poisoned")?,
            )
        } else {
            None
        };
        let _external_effect = if matches!(
            request.command,
            Command::ApplyCandidate { .. }
                | Command::ApplyDelivery { .. }
                | Command::RunVerification { .. }
                | Command::WriteDocument { .. }
        ) {
            let guard = self
                .update_effects
                .read()
                .map_err(|_| "Update effect lock poisoned")?;
            if self.update_preparing()? {
                return Err("Application update has paused new side effects".into());
            }
            Some(guard)
        } else {
            None
        };
        if let Command::ApplyDelivery {
            planner_task_id,
            candidate_revision,
            expected_branch,
            expected_head,
        } = &request.command
        {
            if hash(token) != self.admin_hash {
                return Err("Delivery application requires desktop authorization".into());
            }
            let mut database = self.open_database()?;
            let snapshot = self.snapshot()?;
            let application = workspaces::apply_delivery(
                &mut database,
                &snapshot,
                planner_task_id,
                candidate_revision,
                expected_branch,
                expected_head,
            )?;
            return Ok(Response::CandidateApplication {
                application: Box::new(application),
            });
        }
        if matches!(
            request.command,
            Command::RunVerification { .. }
                | Command::CancelVerification { .. }
                | Command::ListVerifications { .. }
                | Command::ReadVerificationOutput { .. }
        ) {
            let scope = self.task_scope(token)?;
            return verification::execute(self, &request.command, scope.as_deref());
        }
        if matches!(
            request.command,
            Command::SetSecret { .. }
                | Command::ClearSecret { .. }
                | Command::ListSecrets
                | Command::RotateSecrets
        ) {
            if hash(token) != self.admin_hash {
                return Err("Secret management requires desktop authorization".into());
            }
            return secrets::execute(&mut self.open_database()?, &self.keyring, &request.command);
        }
        if matches!(
            request.command,
            Command::SaveModelEndpoint { .. }
                | Command::RemoveModelEndpoint { .. }
                | Command::ListModelEndpoints
                | Command::DiscoverModels { .. }
                | Command::AddModel { .. }
                | Command::RemoveModel { .. }
        ) {
            if hash(token) != self.admin_hash {
                return Err("Model endpoint management requires desktop authorization".into());
            }
            return endpoints::execute(&mut self.open_database()?, &self.keyring, &request.command);
        }
        if let Command::TestConnection { agent_id } = &request.command {
            if hash(token) != self.admin_hash {
                return Err("Connection tests require desktop authorization".into());
            }
            return providers::start_connection_test(self, token, agent_id);
        }
        if matches!(request.command, Command::ListRuntimes) {
            if hash(token) != self.admin_hash {
                return Err("Runtime detection requires desktop authorization".into());
            }
            return Ok(Response::Runtimes {
                runtimes: providers::detect_runtimes(),
            });
        }
        if matches!(
            request.command,
            Command::ReadDocument { .. }
                | Command::WriteDocument { .. }
                | Command::ListDocuments { .. }
        ) {
            if hash(token) != self.admin_hash {
                return Err("Document configuration requires desktop authorization".into());
            }
            return documents::execute(&request.command).map_err(|error| error.message);
        }
        let (response, sequence) = self
            .database
            .dispatch(token.into(), self.admin_hash.clone(), request)
            .map_err(|error| error.to_string())?;
        if let Some(sequence) = sequence {
            let _ = self.changes.send(sequence);
        }
        Ok(response)
    }

    fn recover(self: &Arc<Self>) -> Result<(), Failure> {
        verification::reconcile(&self.database_backend)?;
        delivery::reconcile(self, &self.admin_token)?;
        self.database.recover().map_err(|error| error.to_string())?;
        Ok(())
    }

    pub(crate) fn run_delivery_pending(self: &Arc<Self>, admin_token: &str) -> Result<(), String> {
        delivery::run_pending(self, admin_token)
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
                self.database
                    .claim_pending()
                    .map_err(|error| error.to_string())?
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
                    if let Some(sequence) = self
                        .database
                        .save_prepared(task_id.clone(), path.to_string_lossy().into(), base)
                        .map_err(|error| error.to_string())?
                    {
                        let _ = self.changes.send(sequence);
                    }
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
                    self.database
                        .set_outbox(task_id, "failed".into())
                        .map_err(|error| error.to_string())?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn database_write_wait_does_not_block_async_timer() -> Result<(), Failure> {
        let directory = std::env::temp_dir().join(format!("deskbound-async-db-{}", new_id()));
        let token = "database-async-boundary-test-token";
        let service = Service::open(&directory, token.into())?;
        let mut configuration = service
            .snapshot()?
            .agents
            .into_iter()
            .next()
            .ok_or("No default agent")?;
        configuration.name = "Async boundary verification".into();
        let external = rusqlite::Connection::open(directory.join("deskbound.sqlite"))?;
        external.execute_batch("BEGIN IMMEDIATE")?;
        let writer = service.clone();
        let task = tokio::spawn(async move {
            writer
                .dispatch_async(
                    token,
                    Request {
                        command_id: "async-write-boundary".into(),
                        command: Command::ConfigureAgent { configuration },
                    },
                )
                .await
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !task.is_finished(),
            "Database wait blocked the executor until the write failed"
        );
        external.execute_batch("ROLLBACK")?;
        let reply = tokio::time::timeout(Duration::from_secs(2), task).await??;
        assert!(reply.result.is_ok());
        drop(external);
        drop(service);
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }
}
