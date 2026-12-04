use crate::Service;
use deskbound_protocol::AgentRole;
use deskbound_protocol::application::{
    CandidateRevision, Command, MAXIMUM_VERIFICATION_ARGUMENT_BYTES,
    MAXIMUM_VERIFICATION_ARGUMENTS, MAXIMUM_VERIFICATION_OUTPUT_PAGE_BYTES, Response, RunId,
    VerificationRun, VerificationState,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Child, Command as ProcessCommand, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const MAXIMUM_PROGRAM_BYTES: usize = 1024;
const MAXIMUM_ARGUMENT_TOTAL_BYTES: usize = 16 * 1024;
const DATABASE_BUSY_TIMEOUT: Duration = Duration::from_millis(5000);
const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(25);
const CANCELLATION_WAIT_LIMIT: Duration = Duration::from_secs(5);
const SPAWN_WAIT_LIMIT: Duration = Duration::from_secs(10);
const VERIFICATION_COLUMNS: &str = "id,task_id,run_id,candidate_revision,program,arguments,working_directory,state,exit_code,output_path,total_bytes,created_sequence";

struct OwnedProcess {
    identity: Option<String>,
    child: Mutex<Child>,
    cancelled: AtomicBool,
}

struct StoredVerification {
    id: String,
    task_id: String,
    run_id: String,
    candidate_revision: String,
    program: String,
    arguments: String,
    working_directory: String,
    state: String,
    exit_code: Option<i32>,
    output_path: String,
    total_bytes: i64,
    created_sequence: i64,
}

impl StoredVerification {
    fn into_run(self) -> Result<VerificationRun, String> {
        let arguments = serde_json::from_str::<Vec<String>>(&self.arguments)
            .map_err(|error| error.to_string())?;
        Ok(VerificationRun {
            id: self.id,
            task_id: self.task_id,
            run_id: RunId::parse(self.run_id)?,
            candidate_revision: CandidateRevision::parse(self.candidate_revision)?,
            program: self.program,
            arguments,
            working_directory: self.working_directory,
            state: decode_state(&self.state, self.exit_code)?,
            total_bytes: u64::try_from(self.total_bytes)
                .map_err(|_| "Recorded verification byte count is invalid")?,
            started_sequence: u64::try_from(self.created_sequence)
                .map_err(|_| "Recorded verification sequence is invalid")?,
        })
    }
}

fn owned_processes() -> &'static Mutex<HashMap<String, Arc<OwnedProcess>>> {
    static OWNED: OnceLock<Mutex<HashMap<String, Arc<OwnedProcess>>>> = OnceLock::new();
    OWNED.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn execute(
    service: &Service,
    command: &Command,
    scope: Option<&str>,
) -> Result<Response, String> {
    match command {
        Command::RunVerification {
            task_id,
            program,
            arguments,
        } => run(service, task_id, program, arguments, scope),
        Command::CancelVerification { verification_id } => {
            cancel(&service.data_dir, verification_id, scope)
        }
        Command::ListVerifications { task_id } => list(&service.data_dir, task_id, scope),
        Command::ReadVerificationOutput {
            verification_id,
            offset,
            limit,
        } => read_output(&service.data_dir, verification_id, *offset, *limit, scope),
        _ => Err("Unsupported verification command".into()),
    }
}

fn ensure_scope(scope: Option<&str>, task_id: &str) -> Result<(), String> {
    match scope {
        Some(scope) if scope != task_id => Err("Verification outside task scope".into()),
        _ => Ok(()),
    }
}

pub(crate) fn reconcile(data_dir: &Path) -> Result<(), String> {
    let database = database(data_dir)?;
    let table_exists: bool = database
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='verification_runs')",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    if !table_exists {
        return Ok(());
    }
    database
        .execute(
            "UPDATE verification_runs SET state='interrupted' WHERE state='running'",
            [],
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn run(
    service: &Service,
    task_id: &str,
    program: &str,
    arguments: &[String],
    scope: Option<&str>,
) -> Result<Response, String> {
    ensure_scope(scope, task_id)?;
    validate_command(program, arguments)?;
    let snapshot = service.snapshot()?;
    let task = snapshot
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .ok_or("Unknown task")?;
    if scope.is_some() && task.state.is_terminal() {
        return Err("Task credential expired".into());
    }
    if scope.is_some()
        && !matches!(
            task.configuration.role,
            AgentRole::Tester | AgentRole::Breaker
        )
    {
        return Err(
            "Only a Breaker or legacy tester task can run verification through its credential"
                .into(),
        );
    }
    let worktree = crate::workspaces::recorded_worktree(task)?.to_path_buf();
    let candidate = CandidateRevision::parse(crate::workspaces::git_head(&worktree)?)?;
    let verification_id = crate::new_id();
    let output_directory = service.data_dir.join("verification");
    create_private_directory(&output_directory)?;
    let output_path = output_directory.join(format!("{verification_id}.log"));
    let stdout = create_private_file(&output_path)?;
    let stderr = stdout.try_clone().map_err(|error| error.to_string())?;
    let started_sequence = insert_running(
        &service.data_dir,
        &verification_id,
        &task.id,
        task.run_id.as_str(),
        candidate.as_str(),
        program,
        arguments,
        &worktree,
        &output_path,
    )?;
    spawn_runner(
        service.data_dir.clone(),
        verification_id.clone(),
        worktree.clone(),
        program.to_owned(),
        arguments.to_vec(),
        stdout,
        stderr,
    )?;
    Ok(Response::Verification {
        verification: Box::new(VerificationRun {
            id: verification_id,
            task_id: task.id.clone(),
            run_id: task.run_id.clone(),
            candidate_revision: candidate,
            program: program.to_owned(),
            arguments: arguments.to_vec(),
            working_directory: worktree.to_string_lossy().into_owned(),
            state: VerificationState::Running,
            total_bytes: 0,
            started_sequence,
        }),
    })
}

fn validate_command(program: &str, arguments: &[String]) -> Result<(), String> {
    if program.is_empty() || program.len() > MAXIMUM_PROGRAM_BYTES || program.contains('\0') {
        return Err("Verification program must be a non-empty path without NUL bytes".into());
    }
    if arguments.len() > MAXIMUM_VERIFICATION_ARGUMENTS {
        return Err(format!(
            "Verification accepts at most {MAXIMUM_VERIFICATION_ARGUMENTS} arguments"
        ));
    }
    let mut total_bytes = 0usize;
    for argument in arguments {
        if argument.len() > MAXIMUM_VERIFICATION_ARGUMENT_BYTES {
            return Err(format!(
                "Verification argument exceeds {MAXIMUM_VERIFICATION_ARGUMENT_BYTES} bytes"
            ));
        }
        if argument.contains('\0') {
            return Err("Verification arguments cannot contain NUL bytes".into());
        }
        total_bytes = total_bytes.saturating_add(argument.len());
    }
    if total_bytes > MAXIMUM_ARGUMENT_TOTAL_BYTES {
        return Err(format!(
            "Verification arguments exceed {MAXIMUM_ARGUMENT_TOTAL_BYTES} total bytes"
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn insert_running(
    data_dir: &Path,
    verification_id: &str,
    task_id: &str,
    run_id: &str,
    candidate_revision: &str,
    program: &str,
    arguments: &[String],
    working_directory: &Path,
    output_path: &Path,
) -> Result<u64, String> {
    let arguments = serde_json::to_string(arguments).map_err(|error| error.to_string())?;
    let mut database = database(data_dir)?;
    let transaction = database.transaction().map_err(|error| error.to_string())?;
    let sequence: i64 = transaction
        .query_row(
            "SELECT COALESCE(MAX(created_sequence),0)+1 FROM verification_runs",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    transaction
        .execute(
            "INSERT INTO verification_runs(
                id,task_id,run_id,candidate_revision,program,arguments,working_directory,
                state,exit_code,output_path,total_bytes,created_sequence
            ) VALUES(?1,?2,?3,?4,?5,?6,?7,'running',NULL,?8,0,?9)",
            params![
                verification_id,
                task_id,
                run_id,
                candidate_revision,
                program,
                arguments,
                working_directory.to_string_lossy(),
                output_path.to_string_lossy(),
                sequence
            ],
        )
        .map_err(|error| error.to_string())?;
    transaction.commit().map_err(|error| error.to_string())?;
    u64::try_from(sequence).map_err(|_| "Verification sequence overflowed".into())
}

#[allow(clippy::too_many_arguments)]
fn spawn_runner(
    data_dir: PathBuf,
    verification_id: String,
    worktree: PathBuf,
    program: String,
    arguments: Vec<String>,
    stdout: File,
    stderr: File,
) -> Result<(), String> {
    let (sender, receiver) = mpsc::channel();
    let thread_id = verification_id.clone();
    let thread_data_dir = data_dir.clone();
    thread::Builder::new()
        .name(format!("verification-{verification_id}"))
        .spawn(move || {
            let spawned = runner_command(&program, &arguments, &worktree, stdout, stderr).spawn();
            let child = match spawned {
                Ok(child) => child,
                Err(error) => {
                    let reason = error.to_string();
                    let _ = persist_terminal(
                        &thread_data_dir,
                        &thread_id,
                        &VerificationState::Failed {
                            reason: reason.clone(),
                        },
                    );
                    let _ = sender.send(Err(reason));
                    return;
                }
            };
            let identity = process_identity(child.id());
            let owned = Arc::new(OwnedProcess {
                identity,
                child: Mutex::new(child),
                cancelled: AtomicBool::new(false),
            });
            match owned_processes().lock() {
                Ok(mut registry) => {
                    registry.insert(thread_id.clone(), owned.clone());
                }
                Err(_) => {
                    if let Ok(mut child) = owned.child.lock() {
                        let _ = child.kill();
                    }
                    let _ = sender.send(Err("Verification process registry is unavailable".into()));
                    return;
                }
            }
            let _ = sender.send(Ok(()));
            let status = wait_for_exit(&owned);
            if let Ok(mut registry) = owned_processes().lock() {
                registry.remove(&thread_id);
            }
            let state = if owned.cancelled.load(Ordering::SeqCst) {
                VerificationState::Cancelled
            } else {
                match status {
                    Some(status) => match status.code() {
                        Some(exit_code) => VerificationState::Completed { exit_code },
                        None => VerificationState::Failed {
                            reason: "Verification process terminated without an exit code".into(),
                        },
                    },
                    None => VerificationState::Failed {
                        reason: "Verification process status is unavailable".into(),
                    },
                }
            };
            let _ = persist_terminal(&thread_data_dir, &thread_id, &state);
        })
        .map_err(|error| error.to_string())?;
    receiver
        .recv_timeout(SPAWN_WAIT_LIMIT)
        .map_err(|_| "Verification process did not start in time".to_owned())?
}

fn runner_command(
    program: &str,
    arguments: &[String],
    worktree: &Path,
    stdout: File,
    stderr: File,
) -> ProcessCommand {
    let mut command = ProcessCommand::new(program);
    command
        .args(arguments)
        .current_dir(worktree)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
}

fn wait_for_exit(owned: &OwnedProcess) -> Option<std::process::ExitStatus> {
    loop {
        let mut child = match owned.child.lock() {
            Ok(child) => child,
            Err(_) => return None,
        };
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {}
            Err(_) => return None,
        }
        drop(child);
        thread::sleep(PROCESS_POLL_INTERVAL);
    }
}

fn cancel(data_dir: &Path, verification_id: &str, scope: Option<&str>) -> Result<Response, String> {
    let database = database(data_dir)?;
    let stored = read_stored(&database, verification_id)?.ok_or("Unknown verification")?;
    ensure_scope(scope, &stored.task_id)?;
    if !matches!(
        decode_state(&stored.state, stored.exit_code)?,
        VerificationState::Running
    ) {
        return Ok(Response::Verification {
            verification: Box::new(stored.into_run()?),
        });
    }
    let owned = owned_processes()
        .lock()
        .map_err(|_| "Verification process registry is unavailable")?
        .get(verification_id)
        .cloned();
    let Some(owned) = owned else {
        database
            .execute(
                "UPDATE verification_runs SET state='interrupted' WHERE id=?1 AND state='running'",
                [verification_id],
            )
            .map_err(|error| error.to_string())?;
        let stored = read_stored(&database, verification_id)?.ok_or("Unknown verification")?;
        return Ok(Response::Verification {
            verification: Box::new(stored.into_run()?),
        });
    };
    owned.cancelled.store(true, Ordering::SeqCst);
    signal_owned(&owned)?;
    wait_owned_exit(&owned)?;
    persist_state_if_running(data_dir, verification_id, &VerificationState::Cancelled)?;
    let stored = read_stored(&database, verification_id)?.ok_or("Unknown verification")?;
    Ok(Response::Verification {
        verification: Box::new(stored.into_run()?),
    })
}

fn signal_owned(owned: &OwnedProcess) -> Result<(), String> {
    let pid = match owned.child.lock() {
        Ok(child) => child.id(),
        Err(_) => return Err("Verification process handle is unavailable".into()),
    };
    let Some(expected) = owned.identity.as_deref() else {
        return Ok(());
    };
    if process_identity(pid).as_deref() != Some(expected) {
        return Ok(());
    }
    #[cfg(unix)]
    {
        let status = ProcessCommand::new("/bin/kill")
            .args(["-KILL", &format!("-{pid}")])
            .status()
            .map_err(|error| error.to_string())?;
        if status.success() {
            return Ok(());
        }
    }
    if let Ok(mut child) = owned.child.lock() {
        child.kill().map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn wait_owned_exit(owned: &OwnedProcess) -> Result<(), String> {
    let deadline = Instant::now() + CANCELLATION_WAIT_LIMIT;
    loop {
        let mut child = owned
            .child
            .lock()
            .map_err(|_| "Verification process handle is unavailable")?;
        match child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Ok(None) => {}
            Err(error) => return Err(error.to_string()),
        }
        drop(child);
        if Instant::now() >= deadline {
            return Err("Verification process did not stop after cancellation".into());
        }
        thread::sleep(PROCESS_POLL_INTERVAL);
    }
}

fn process_identity(pid: u32) -> Option<String> {
    let output = ProcessCommand::new("/bin/ps")
        .args(["-p", &pid.to_string(), "-o", "pgid=,lstart="])
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let fields: Vec<_> = text.split_whitespace().collect();
    if fields.is_empty() {
        None
    } else {
        Some(fields.join(" "))
    }
}

fn list(data_dir: &Path, task_id: &str, scope: Option<&str>) -> Result<Response, String> {
    ensure_scope(scope, task_id)?;
    let database = database(data_dir)?;
    let query = format!(
        "SELECT {VERIFICATION_COLUMNS} FROM verification_runs WHERE task_id=?1 ORDER BY created_sequence ASC"
    );
    let mut statement = database
        .prepare(&query)
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([task_id], stored_from_row)
        .map_err(|error| error.to_string())?;
    let mut verifications = Vec::new();
    for row in rows {
        verifications.push(row.map_err(|error| error.to_string())?.into_run()?);
    }
    Ok(Response::Verifications { verifications })
}

fn read_output(
    data_dir: &Path,
    verification_id: &str,
    offset: u64,
    limit: usize,
    scope: Option<&str>,
) -> Result<Response, String> {
    if limit == 0 || limit > MAXIMUM_VERIFICATION_OUTPUT_PAGE_BYTES {
        return Err("Verification output page limit must be between 1 and 64 KiB".into());
    }
    let database = database(data_dir)?;
    let stored = read_stored(&database, verification_id)?.ok_or("Unknown verification")?;
    ensure_scope(scope, &stored.task_id)?;
    let output_path = Path::new(&stored.output_path);
    let total_bytes = std::fs::metadata(output_path)
        .map_err(|_| "Verification output is unavailable")?
        .len();
    if offset > total_bytes {
        return Err("Invalid verification output cursor".into());
    }
    let mut file = File::open(output_path).map_err(|error| error.to_string())?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| error.to_string())?;
    let mut raw = Vec::new();
    file.take(limit as u64)
        .read_to_end(&mut raw)
        .map_err(|error| error.to_string())?;
    if raw.first().is_some_and(|byte| byte & 0xc0 == 0x80) {
        return Err("Invalid verification output cursor".into());
    }
    let page_end = match std::str::from_utf8(&raw) {
        Ok(_) => raw.len(),
        Err(error) if error.error_len().is_none() => error.valid_up_to(),
        Err(_) => return Err("Recorded verification output encoding is invalid".into()),
    };
    if page_end == 0 && offset < total_bytes {
        return Err(
            "Verification output page limit is too small for the next UTF-8 character".into(),
        );
    }
    let text = std::str::from_utf8(&raw[..page_end])
        .map_err(|error| error.to_string())?
        .to_owned();
    let next_value = offset.saturating_add(page_end as u64);
    let next_offset = (next_value < total_bytes).then_some(next_value);
    Ok(Response::VerificationOutput {
        request_id: crate::new_id(),
        verification_id: verification_id.to_owned(),
        offset,
        next_offset,
        total_bytes,
        text,
    })
}

fn persist_state_if_running(
    data_dir: &Path,
    verification_id: &str,
    state: &VerificationState,
) -> Result<(), String> {
    let (encoded, exit_code) = encode_terminal(state)?;
    let database = database(data_dir)?;
    database
        .execute(
            "UPDATE verification_runs SET state=?2, exit_code=?3 WHERE id=?1 AND state='running'",
            params![verification_id, encoded, exit_code],
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn persist_terminal(
    data_dir: &Path,
    verification_id: &str,
    state: &VerificationState,
) -> Result<(), String> {
    let (encoded, exit_code) = encode_terminal(state)?;
    let stored = read_stored(&database(data_dir)?, verification_id)?
        .ok_or("Verification record disappeared")?;
    let total_bytes = std::fs::metadata(&stored.output_path)
        .map(|metadata| metadata.len())
        .unwrap_or(stored.total_bytes.max(0) as u64);
    let database = database(data_dir)?;
    database
        .execute(
            "UPDATE verification_runs SET
                state=CASE WHEN state='running' THEN ?2 ELSE state END,
                exit_code=CASE WHEN state='running' THEN ?3 ELSE exit_code END,
                total_bytes=?4
             WHERE id=?1",
            params![verification_id, encoded, exit_code, total_bytes],
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn database(data_dir: &Path) -> Result<Connection, String> {
    let database =
        Connection::open(data_dir.join("deskbound.sqlite")).map_err(|error| error.to_string())?;
    database
        .busy_timeout(DATABASE_BUSY_TIMEOUT)
        .map_err(|error| error.to_string())?;
    Ok(database)
}

fn read_stored(
    database: &Connection,
    verification_id: &str,
) -> Result<Option<StoredVerification>, String> {
    let query = format!("SELECT {VERIFICATION_COLUMNS} FROM verification_runs WHERE id=?1");
    database
        .query_row(&query, [verification_id], stored_from_row)
        .optional()
        .map_err(|error| error.to_string())
}

fn stored_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredVerification> {
    Ok(StoredVerification {
        id: row.get(0)?,
        task_id: row.get(1)?,
        run_id: row.get(2)?,
        candidate_revision: row.get(3)?,
        program: row.get(4)?,
        arguments: row.get(5)?,
        working_directory: row.get(6)?,
        state: row.get(7)?,
        exit_code: row.get(8)?,
        output_path: row.get(9)?,
        total_bytes: row.get(10)?,
        created_sequence: row.get(11)?,
    })
}

fn decode_state(state: &str, exit_code: Option<i32>) -> Result<VerificationState, String> {
    match state {
        "running" => Ok(VerificationState::Running),
        "completed" => Ok(VerificationState::Completed {
            exit_code: exit_code.ok_or("Completed verification is missing an exit code")?,
        }),
        "cancelled" => Ok(VerificationState::Cancelled),
        "interrupted" => Ok(VerificationState::Interrupted),
        _ => match state.strip_prefix("failed:") {
            Some(reason) => Ok(VerificationState::Failed {
                reason: reason.to_owned(),
            }),
            None => Err("Recorded verification state is invalid".into()),
        },
    }
}

fn encode_terminal(state: &VerificationState) -> Result<(String, Option<i32>), String> {
    match state {
        VerificationState::Completed { exit_code } => Ok(("completed".into(), Some(*exit_code))),
        VerificationState::Failed { reason } => Ok((format!("failed:{reason}"), None)),
        VerificationState::Cancelled => Ok(("cancelled".into(), None)),
        VerificationState::Running | VerificationState::Interrupted => {
            Err("The requested verification state is not terminal".into())
        }
    }
}

fn create_private_directory(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .map_err(|error| error.to_string())
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(path).map_err(|error| error.to_string())
    }
}

fn create_private_file(path: &Path) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| error.to_string())?;
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use deskbound_protocol::application::{Request, TaskSpec};

    const TOKEN: &str = "verification-unit-test-admin-token";

    struct TemporaryDirectory(PathBuf);

    impl TemporaryDirectory {
        fn new(label: &str) -> Result<Self, String> {
            let path = std::env::temp_dir().join(format!("deskbound-{label}-{}", crate::new_id()));
            std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
            Ok(Self(path))
        }
    }

    impl Drop for TemporaryDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn dispatch(service: &Service, command: Command) -> Result<Response, String> {
        service
            .dispatch(
                TOKEN,
                Request {
                    command_id: crate::new_id(),
                    command,
                },
            )
            .result
            .map_err(|error| error.message)
    }

    fn task_without_worktree(service: &Service) -> Result<String, String> {
        match dispatch(
            service,
            Command::DelegateTask {
                spec: TaskSpec {
                    base_revision: None,
                    agent_id: "builder".into(),
                    title: "Verification unit task".into(),
                    project_path: "/tmp".into(),
                    parent_task_id: None,
                    dependencies: Vec::new(),
                },
            },
        )? {
            Response::TaskCreated { task, .. } => Ok(task.id),
            other => Err(format!("Unexpected task response {other:?}")),
        }
    }

    #[test]
    fn reconcile_marks_running_verification_rows_interrupted() -> Result<(), String> {
        let directory = TemporaryDirectory::new("verification-reconcile")?;
        let service =
            Service::open(&directory.0, TOKEN.into()).map_err(|error| error.to_string())?;
        let output_directory = directory.0.join("verification");
        create_private_directory(&output_directory)?;
        let output_path = output_directory.join("reconcile.log");
        create_private_file(&output_path)?;
        insert_running(
            &directory.0,
            "reconcile-verification",
            "task",
            "run",
            &"a".repeat(40),
            "sh",
            &["-c".into(), "exit 0".into()],
            &directory.0,
            &output_path,
        )?;
        drop(service);
        reconcile(&directory.0)?;
        let stored = read_stored(&database(&directory.0)?, "reconcile-verification")?
            .ok_or("Verification row is missing")?;
        assert_eq!(stored.into_run()?.state, VerificationState::Interrupted);
        Ok(())
    }

    #[test]
    fn terminal_state_and_actual_output_size_are_persisted_together() -> Result<(), String> {
        let directory = TemporaryDirectory::new("verification-terminal-metadata")?;
        let service =
            Service::open(&directory.0, TOKEN.into()).map_err(|error| error.to_string())?;
        let output_directory = directory.0.join("verification");
        create_private_directory(&output_directory)?;
        let output_path = output_directory.join("terminal.log");
        create_private_file(&output_path)?;
        let output = vec![b'x'; 65_536];
        std::fs::write(&output_path, &output).map_err(|error| error.to_string())?;
        insert_running(
            &directory.0,
            "terminal-verification",
            "terminal-task",
            "terminal-run",
            "terminal-revision",
            "sh",
            &[],
            Path::new("/tmp"),
            &output_path,
        )?;

        persist_terminal(
            &directory.0,
            "terminal-verification",
            &VerificationState::Completed { exit_code: 0 },
        )?;

        let stored = read_stored(&database(&directory.0)?, "terminal-verification")?
            .ok_or("Verification record disappeared")?;
        assert_eq!(
            decode_state(&stored.state, stored.exit_code)?,
            VerificationState::Completed { exit_code: 0 }
        );
        assert_eq!(stored.total_bytes, output.len() as i64);
        drop(service);
        Ok(())
    }

    #[test]
    fn execute_rejects_invalid_verification_requests() -> Result<(), String> {
        let directory = TemporaryDirectory::new("verification-validation")?;
        let service =
            Service::open(&directory.0, TOKEN.into()).map_err(|error| error.to_string())?;
        let task_id = task_without_worktree(&service)?;
        let run = |program: &str, arguments: Vec<String>| {
            execute(
                &service,
                &Command::RunVerification {
                    task_id: task_id.clone(),
                    program: program.into(),
                    arguments,
                },
                None,
            )
        };
        assert!(run("", Vec::new()).is_err());
        assert!(run("sh", vec!["a\0b".into()]).is_err());
        assert!(run("sh", vec![String::new(); 65]).is_err());
        assert!(run("sh", vec!["x".repeat(4097)]).is_err());
        assert!(run("sh", vec!["x".repeat(4096); 5]).is_err());
        assert!(run("sh", Vec::new()).is_err());
        assert!(
            execute(
                &service,
                &Command::RunVerification {
                    task_id: "missing-task".into(),
                    program: "sh".into(),
                    arguments: Vec::new(),
                },
                None,
            )
            .is_err()
        );
        assert!(
            execute(
                &service,
                &Command::ReadVerificationOutput {
                    verification_id: "missing-verification".into(),
                    offset: 0,
                    limit: 16,
                },
                None,
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn output_pages_respect_utf8_boundaries() -> Result<(), String> {
        let directory = TemporaryDirectory::new("verification-output")?;
        let service =
            Service::open(&directory.0, TOKEN.into()).map_err(|error| error.to_string())?;
        let output_directory = directory.0.join("verification");
        create_private_directory(&output_directory)?;
        let output_path = output_directory.join("paging.log");
        let mut bytes = vec![b'a'; 65535];
        bytes.extend_from_slice("é".as_bytes());
        bytes.extend_from_slice(b"tail");
        std::fs::write(&output_path, &bytes).map_err(|error| error.to_string())?;
        insert_running(
            &directory.0,
            "paging-verification",
            "task",
            "run",
            &"b".repeat(40),
            "sh",
            &[],
            &directory.0,
            &output_path,
        )?;
        let read = |offset: u64, limit: usize| {
            execute(
                &service,
                &Command::ReadVerificationOutput {
                    verification_id: "paging-verification".into(),
                    offset,
                    limit,
                },
                None,
            )
        };
        let Response::VerificationOutput {
            text,
            next_offset,
            total_bytes,
            ..
        } = read(0, 65536)?
        else {
            return Err("Unexpected output response".into());
        };
        assert_eq!(text.len(), 65535);
        assert_eq!(next_offset, Some(65535));
        assert_eq!(total_bytes, 65541);
        assert!(read(65536, 4).is_err());
        assert!(read(65535, 1).is_err());
        let Response::VerificationOutput { text, .. } = read(65535, 4)? else {
            return Err("Unexpected output response".into());
        };
        assert_eq!(text, "éta");
        assert!(read(0, 0).is_err());
        assert!(read(0, MAXIMUM_VERIFICATION_OUTPUT_PAGE_BYTES + 1).is_err());
        assert!(read(65542, 4).is_err());
        Ok(())
    }
}
