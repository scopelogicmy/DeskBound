use deskbound_protocol::application::{
    ActiveWork, ActiveWorkClose, Command, LaunchRecord, Reply, Request, ServiceInstance,
    ServiceLifecycle, ServiceOwnership, ServiceStartFailure, Snapshot, TaskState,
};
use std::{
    fmt, fs,
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command as ProcessCommand, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const LAUNCH_RECORD_FILE_NAME: &str = "launch.json";
pub const TOKEN_FILE_NAME: &str = "token";
pub const SERVICE_LOG_FILE_NAME: &str = "service.log";
pub const SERVICE_EXECUTABLE_NAME: &str = "deskbound-service";
pub const DEFAULT_LAUNCH_PORT: u16 = 4379;
pub const MINIMUM_TOKEN_LENGTH: usize = 24;

const RPC_TIMEOUT: Duration = Duration::from_secs(2);
const CONVERGENCE_WINDOW: Duration = Duration::from_secs(5);
const SERVICE_EXIT_INSTANCE_LOCKED: i32 = 3;
const SERVICE_EXIT_ENDPOINT_OCCUPIED: i32 = 4;
const SERVICE_EXIT_INCOMPATIBLE_SERVICE: i32 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartFailure {
    kind: ServiceStartFailure,
    detail: String,
}

impl StartFailure {
    fn new(kind: ServiceStartFailure, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }

    pub fn kind(&self) -> ServiceStartFailure {
        self.kind
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }
}

impl fmt::Display for StartFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:?}: {}", self.kind, self.detail)
    }
}

impl std::error::Error for StartFailure {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseFailure {
    detail: String,
}

impl CloseFailure {
    fn new(detail: impl Into<String>) -> Self {
        Self {
            detail: detail.into(),
        }
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }
}

impl fmt::Display for CloseFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.detail)
    }
}

impl std::error::Error for CloseFailure {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseOutcome {
    ReturnToApp,
    ContinuingInBackground,
    Quit {
        stopped_owned_service: bool,
        unresolved: ActiveWork,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DataDirectoryPlatform {
    MacOs,
    OtherUnix,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplicationPaths {
    data_directory: PathBuf,
}

impl ApplicationPaths {
    pub fn resolve() -> io::Result<Self> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "HOME is not set"))?;
        let xdg_data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|directory| !directory.as_os_str().is_empty());
        let platform = if cfg!(target_os = "macos") {
            DataDirectoryPlatform::MacOs
        } else {
            DataDirectoryPlatform::OtherUnix
        };
        let data_directory = resolve_data_directory(platform, &home, xdg_data_home.as_deref());
        ensure_outside_installation(&data_directory)?;
        Ok(Self { data_directory })
    }

    pub fn at(data_directory: PathBuf) -> Self {
        Self { data_directory }
    }

    pub fn data_directory(&self) -> &Path {
        &self.data_directory
    }

    pub fn launch_record(&self) -> PathBuf {
        self.data_directory.join(LAUNCH_RECORD_FILE_NAME)
    }

    pub fn token_file(&self) -> PathBuf {
        self.data_directory.join(TOKEN_FILE_NAME)
    }

    pub fn service_log(&self) -> PathBuf {
        self.data_directory.join(SERVICE_LOG_FILE_NAME)
    }

    pub fn prepare(&self) -> io::Result<()> {
        fs::create_dir_all(&self.data_directory)?;
        restrict_directory(&self.data_directory)
    }

    pub fn ensure_token(&self) -> io::Result<String> {
        self.prepare()?;
        match fs::read_to_string(self.token_file()) {
            Ok(token) if token.trim().len() >= MINIMUM_TOKEN_LENGTH => Ok(token.trim().to_owned()),
            Ok(_) => self.replace_token(),
            Err(error) if error.kind() == ErrorKind::NotFound => self.replace_token(),
            Err(error) => Err(error),
        }
    }

    pub fn store_token(&self, token: &str) -> io::Result<()> {
        self.prepare()?;
        write_private_file(&self.token_file(), token.as_bytes())
    }

    fn replace_token(&self) -> io::Result<String> {
        let token = random_token();
        self.store_token(&token)?;
        Ok(token)
    }
}

fn resolve_data_directory(
    platform: DataDirectoryPlatform,
    home: &Path,
    xdg_data_home: Option<&Path>,
) -> PathBuf {
    match platform {
        DataDirectoryPlatform::MacOs => home
            .join("Library")
            .join("Application Support")
            .join("DeskBound"),
        DataDirectoryPlatform::OtherUnix => xdg_data_home
            .map(|directory| directory.join("deskbound"))
            .unwrap_or_else(|| home.join(".local").join("share").join("deskbound")),
    }
}

fn ensure_outside_installation(data_directory: &Path) -> io::Result<()> {
    let executable = std::env::current_exe()?;
    let installation = executable
        .parent()
        .ok_or_else(|| io::Error::other("executable directory is unavailable"))?;
    if data_directory.starts_with(installation) {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "application data must live outside the installation directory",
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn restrict_directory(directory: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn restrict_directory(_directory: &Path) -> io::Result<()> {
    Ok(())
}

fn unique_suffix() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    format!(
        "{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = path.with_file_name(format!(".{}.{}.tmp", TOKEN_FILE_NAME, unique_suffix()));
    let written = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

fn random_token() -> String {
    let mut bytes = [0u8; 32];
    let drawn = fs::File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut bytes))
        .is_ok();
    if !drawn {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let mut state =
            nanos ^ (u128::from(std::process::id()) << 64) ^ unique_suffix().len() as u128;
        for chunk in bytes.chunks_mut(16) {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            chunk.copy_from_slice(&state.to_le_bytes()[..chunk.len()]);
        }
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RecordAssessment {
    Absent,
    Stale(StaleRecord),
    Candidate(LaunchRecord),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StaleRecord {
    Unreadable,
    ForeignDataDirectory,
    InvalidEndpoint,
    DeadProcess,
    ReusedProcess,
}

#[derive(Debug, Clone)]
struct LaunchRecordFile {
    path: PathBuf,
    data_directory: PathBuf,
}

enum RecordRead {
    Absent,
    Unreadable,
    Record(LaunchRecord),
}

impl LaunchRecordFile {
    fn at(paths: &ApplicationPaths) -> Self {
        Self {
            path: paths.launch_record(),
            data_directory: paths.data_directory().to_path_buf(),
        }
    }

    fn assess(&self) -> RecordAssessment {
        let record = match self.read() {
            RecordRead::Absent => return RecordAssessment::Absent,
            RecordRead::Unreadable => return RecordAssessment::Stale(StaleRecord::Unreadable),
            RecordRead::Record(record) => record,
        };
        if record.instance_id.trim().is_empty() {
            return RecordAssessment::Stale(StaleRecord::Unreadable);
        }
        if !self.names_data_directory(&record) {
            return RecordAssessment::Stale(StaleRecord::ForeignDataDirectory);
        }
        if !endpoint_is_valid(&record.endpoint) {
            return RecordAssessment::Stale(StaleRecord::InvalidEndpoint);
        }
        if !process_is_running(record.service_pid) {
            return RecordAssessment::Stale(StaleRecord::DeadProcess);
        }
        if !self.names_service_process(record.service_pid) {
            return RecordAssessment::Stale(StaleRecord::ReusedProcess);
        }
        RecordAssessment::Candidate(record)
    }

    fn names_data_directory(&self, record: &LaunchRecord) -> bool {
        let recorded = Path::new(&record.data_dir);
        recorded == self.data_directory
            || fs::canonicalize(&self.data_directory).is_ok_and(|canonical| recorded == canonical)
    }

    fn names_service_process(&self, pid: u32) -> bool {
        process_is_service_for(pid, &self.data_directory, SERVICE_EXECUTABLE_NAME)
    }

    fn remove(&self) -> io::Result<()> {
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn remove_if_owned_by(&self, service_pid: u32) -> io::Result<bool> {
        let names_process =
            matches!(self.read(), RecordRead::Record(record) if record.service_pid == service_pid);
        if !names_process {
            return Ok(false);
        }
        self.remove()?;
        Ok(true)
    }

    fn read(&self) -> RecordRead {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return RecordRead::Absent,
            Err(_) => return RecordRead::Unreadable,
        };
        match serde_json::from_slice(&bytes) {
            Ok(record) => RecordRead::Record(record),
            Err(_) => RecordRead::Unreadable,
        }
    }
}

fn process_is_running(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    ProcessCommand::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn process_command(pid: u32) -> Option<String> {
    let output = ProcessCommand::new("ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let command = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!command.is_empty()).then_some(command)
}

fn process_is_service_for(pid: u32, data_directory: &Path, executable_name: &str) -> bool {
    let Some(command) = process_command(pid) else {
        return false;
    };
    let data_directory = data_directory.to_string_lossy();
    command.contains(data_directory.as_ref()) && command.contains(executable_name)
}

pub fn service_binary_beside(executable: &Path) -> Option<PathBuf> {
    let mut directory = executable.parent();
    for _ in 0..4 {
        let candidate = directory?.join(SERVICE_EXECUTABLE_NAME);
        if candidate.is_file() {
            return Some(candidate);
        }
        directory = directory?.parent();
    }
    None
}

fn endpoint_is_valid(endpoint: &str) -> bool {
    match reqwest::Url::parse(endpoint) {
        Ok(url) => {
            url.scheme() == "http"
                && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
                && url.port().is_some_and(|port| port != 0)
        }
        Err(_) => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RpcFailure {
    Unreachable(String),
    Unauthorized,
    Rejected(String),
    Protocol(String),
}

impl RpcFailure {
    fn describe(&self) -> String {
        match self {
            Self::Unreachable(detail) => format!("endpoint is unreachable: {detail}"),
            Self::Unauthorized => "endpoint rejected the stored credential".into(),
            Self::Rejected(detail) => format!("service rejected the request: {detail}"),
            Self::Protocol(detail) => format!("service answered outside the protocol: {detail}"),
        }
    }
}

fn next_command_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    format!(
        "lifecycle-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

fn rpc_url(endpoint: &str) -> String {
    format!("{}/rpc", endpoint.trim_end_matches('/'))
}

fn rpc(
    endpoint: &str,
    token: &str,
    command: Command,
    timeout: Duration,
) -> Result<deskbound_protocol::application::Response, RpcFailure> {
    let client = reqwest::blocking::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|error| RpcFailure::Protocol(error.to_string()))?;
    let reply = client
        .post(rpc_url(endpoint))
        .bearer_auth(token)
        .json(&Request {
            command_id: next_command_id(),
            command,
        })
        .send()
        .map_err(|error| RpcFailure::Unreachable(error.to_string()))?;
    if reply.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(RpcFailure::Unauthorized);
    }
    let reply: Reply = reply
        .json()
        .map_err(|error| RpcFailure::Protocol(error.to_string()))?;
    reply
        .result
        .map_err(|error| RpcFailure::Rejected(error.message))
}

fn authenticated_snapshot(
    endpoint: &str,
    token: &str,
    timeout: Duration,
) -> Result<Snapshot, RpcFailure> {
    match rpc(endpoint, token, Command::Snapshot, timeout)? {
        deskbound_protocol::application::Response::Snapshot { snapshot } => Ok(snapshot),
        _ => Err(RpcFailure::Protocol(
            "service did not answer the snapshot query".into(),
        )),
    }
}

fn request_cancellation(endpoint: &str, token: &str, task_id: &str) -> Result<(), RpcFailure> {
    rpc(
        endpoint,
        token,
        Command::CancelTask {
            task_id: task_id.to_owned(),
            cascade: true,
        },
        RPC_TIMEOUT,
    )
    .map(|_| ())
}

fn active_work_of(snapshot: &Snapshot) -> (ActiveWork, Vec<String>) {
    let mut work = ActiveWork::default();
    let mut tasks = Vec::new();
    for task in &snapshot.tasks {
        let is_active = match &task.state {
            TaskState::Queued => {
                work.queued = work.queued.saturating_add(1);
                true
            }
            TaskState::Running { .. } | TaskState::AwaitingApproval { .. } => {
                work.running = work.running.saturating_add(1);
                true
            }
            TaskState::Cancelling { .. } => {
                work.cancelling = work.cancelling.saturating_add(1);
                true
            }
            _ => false,
        };
        if is_active {
            tasks.push(task.id.clone());
        }
    }
    (work, tasks)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadinessPolicy {
    pub start_deadline: Duration,
    pub poll_interval: Duration,
    pub cancellation_deadline: Duration,
    pub shutdown_deadline: Duration,
}

impl Default for ReadinessPolicy {
    fn default() -> Self {
        Self {
            start_deadline: Duration::from_secs(20),
            poll_interval: Duration::from_millis(50),
            cancellation_deadline: Duration::from_secs(10),
            shutdown_deadline: Duration::from_secs(5),
        }
    }
}

#[derive(Debug)]
struct OwnedService {
    child: Child,
    pid: u32,
}

#[derive(Debug)]
pub struct ServiceController {
    paths: Option<ApplicationPaths>,
    developer_endpoint: Option<String>,
    token: String,
    executable: Option<PathBuf>,
    launch_port: u16,
    readiness: ReadinessPolicy,
    instance: Option<ServiceInstance>,
    owned: Option<OwnedService>,
}

impl ServiceController {
    pub fn managed(paths: ApplicationPaths, token: String) -> io::Result<Self> {
        paths.store_token(&token)?;
        Ok(Self {
            paths: Some(paths),
            developer_endpoint: None,
            token,
            executable: None,
            launch_port: DEFAULT_LAUNCH_PORT,
            readiness: ReadinessPolicy::default(),
            instance: None,
            owned: None,
        })
    }

    pub fn managed_from_token_file(paths: ApplicationPaths) -> io::Result<Self> {
        let token = paths.ensure_token()?;
        Self::managed(paths, token)
    }

    pub fn developer(endpoint: String, token: String) -> Self {
        Self {
            paths: None,
            developer_endpoint: Some(endpoint),
            token,
            executable: None,
            launch_port: DEFAULT_LAUNCH_PORT,
            readiness: ReadinessPolicy::default(),
            instance: None,
            owned: None,
        }
    }

    pub fn with_executable(mut self, executable: impl Into<PathBuf>) -> Self {
        self.executable = Some(executable.into());
        self
    }

    pub fn with_launch_port(mut self, port: u16) -> Self {
        self.launch_port = port;
        self
    }

    pub fn with_readiness(mut self, readiness: ReadinessPolicy) -> Self {
        self.readiness = readiness;
        self
    }

    pub fn instance(&self) -> Option<&ServiceInstance> {
        self.instance.as_ref()
    }

    pub fn lifecycle(&self) -> ServiceLifecycle {
        match &self.instance {
            Some(instance) => ServiceLifecycle::Ready {
                instance: instance.clone(),
            },
            None => ServiceLifecycle::Stopped,
        }
    }

    pub fn start(&mut self) -> Result<ServiceInstance, StartFailure> {
        let instance = match self.developer_endpoint.clone() {
            Some(endpoint) => self.attach_developer(&endpoint)?,
            None => self.start_managed()?,
        };
        self.instance = Some(instance.clone());
        Ok(instance)
    }

    pub fn probe(&mut self) -> ServiceLifecycle {
        if let Some(owned) = self.owned.as_mut() {
            match owned.child.try_wait() {
                Ok(None) => {
                    if let Some(instance) = &self.instance {
                        return ServiceLifecycle::Ready {
                            instance: instance.clone(),
                        };
                    }
                }
                _ => {
                    let pid = owned.pid;
                    self.owned = None;
                    if let Some(paths) = &self.paths {
                        let _ = LaunchRecordFile::at(paths).remove_if_owned_by(pid);
                    }
                    self.instance = None;
                    return ServiceLifecycle::Stopped;
                }
            }
        }
        let Some(paths) = self.paths.clone() else {
            return self.lifecycle();
        };
        match LaunchRecordFile::at(&paths).assess() {
            RecordAssessment::Candidate(record) => {
                let matches_instance = self
                    .instance
                    .as_ref()
                    .is_none_or(|instance| instance.instance_id == record.instance_id);
                if matches_instance
                    && authenticated_snapshot(&record.endpoint, &self.token, RPC_TIMEOUT).is_ok()
                {
                    let instance = ServiceInstance {
                        instance_id: record.instance_id,
                        endpoint: record.endpoint,
                        ownership: ServiceOwnership::Attached,
                    };
                    self.instance = Some(instance.clone());
                    return ServiceLifecycle::Ready { instance };
                }
                self.instance = None;
                ServiceLifecycle::Failed {
                    reason: format!("recorded instance {} is not ready", record.instance_id),
                }
            }
            _ => {
                self.instance = None;
                ServiceLifecycle::Stopped
            }
        }
    }

    pub fn active_work(&self) -> Result<ActiveWork, CloseFailure> {
        let Some(instance) = &self.instance else {
            return Ok(ActiveWork::default());
        };
        let snapshot = authenticated_snapshot(&instance.endpoint, &self.token, RPC_TIMEOUT)
            .map_err(|failure| {
                CloseFailure::new(format!(
                    "active work could not be read: {}",
                    failure.describe()
                ))
            })?;
        Ok(active_work_of(&snapshot).0)
    }

    pub fn close(&mut self, decision: ActiveWorkClose) -> Result<CloseOutcome, CloseFailure> {
        match decision {
            ActiveWorkClose::ReturnToApp => Ok(CloseOutcome::ReturnToApp),
            ActiveWorkClose::ContinueInBackground => Ok(CloseOutcome::ContinuingInBackground),
            ActiveWorkClose::CancelAndQuit => self.cancel_and_quit(),
        }
    }

    fn attach_developer(&self, endpoint: &str) -> Result<ServiceInstance, StartFailure> {
        if !endpoint_is_valid(endpoint) {
            return Err(StartFailure::new(
                ServiceStartFailure::IncompatibleService,
                format!("developer endpoint {endpoint} is not a loopback http endpoint"),
            ));
        }
        authenticated_snapshot(endpoint, &self.token, RPC_TIMEOUT).map_err(|failure| {
            StartFailure::new(
                ServiceStartFailure::IncompatibleService,
                format!(
                    "developer endpoint is not a ready DeskBound service: {}",
                    failure.describe()
                ),
            )
        })?;
        Ok(ServiceInstance {
            instance_id: format!("attached:{endpoint}"),
            endpoint: endpoint.to_owned(),
            ownership: ServiceOwnership::Attached,
        })
    }

    fn start_managed(&mut self) -> Result<ServiceInstance, StartFailure> {
        let paths = self.paths.clone().ok_or_else(|| {
            StartFailure::new(
                ServiceStartFailure::IncompatibleService,
                "managed startup requires application paths",
            )
        })?;
        if let Some(instance) = self.adopt_existing(&paths)? {
            return Ok(instance);
        }
        self.launch_service(&paths)
    }

    fn adopt_existing(
        &mut self,
        paths: &ApplicationPaths,
    ) -> Result<Option<ServiceInstance>, StartFailure> {
        let record_file = LaunchRecordFile::at(paths);
        match record_file.assess() {
            RecordAssessment::Absent => Ok(None),
            RecordAssessment::Stale(_) => {
                record_file.remove().map_err(|error| {
                    StartFailure::new(
                        ServiceStartFailure::StaleLaunchRecord,
                        format!("stale launch record could not be replaced: {error}"),
                    )
                })?;
                Ok(None)
            }
            RecordAssessment::Candidate(record) => {
                authenticated_snapshot(&record.endpoint, &self.token, RPC_TIMEOUT).map_err(
                    |failure| {
                        StartFailure::new(
                            ServiceStartFailure::IncompatibleService,
                            format!(
                                "recorded instance {} failed authenticated readiness: {}",
                                record.instance_id,
                                failure.describe()
                            ),
                        )
                    },
                )?;
                Ok(Some(ServiceInstance {
                    instance_id: record.instance_id,
                    endpoint: record.endpoint,
                    ownership: ServiceOwnership::Attached,
                }))
            }
        }
    }

    fn launch_service(
        &mut self,
        paths: &ApplicationPaths,
    ) -> Result<ServiceInstance, StartFailure> {
        let executable = self.resolve_executable().ok_or_else(|| {
            StartFailure::new(
                ServiceStartFailure::MissingExecutable,
                format!(
                    "no {SERVICE_EXECUTABLE_NAME} binary beside {}",
                    std::env::current_exe()
                        .map(|path| path.display().to_string())
                        .unwrap_or_else(|error| error.to_string())
                ),
            )
        })?;
        let record_file = LaunchRecordFile::at(paths);
        let mut command = ProcessCommand::new(&executable);
        command
            .arg("--data-dir")
            .arg(paths.data_directory())
            .arg("--port")
            .arg(self.launch_port.to_string())
            .env("DESKBOUND_TOKEN", &self.token)
            .stdin(Stdio::null());
        attach_service_log(&mut command, &paths.service_log());
        let mut child = command.spawn().map_err(|error| {
            StartFailure::new(
                ServiceStartFailure::MissingExecutable,
                format!("{} cannot be launched: {error}", executable.display()),
            )
        })?;
        let pid = child.id();
        match self.await_owned_readiness(&mut child, &record_file, pid) {
            Ok((instance, ownership)) => {
                if ownership == ServiceOwnership::Owned {
                    self.owned = Some(OwnedService { child, pid });
                } else {
                    reap_in_background(child);
                }
                Ok(instance)
            }
            Err(failure) => {
                terminate_child(&mut child);
                Err(failure)
            }
        }
    }

    fn await_owned_readiness(
        &self,
        child: &mut Child,
        record_file: &LaunchRecordFile,
        pid: u32,
    ) -> Result<(ServiceInstance, ServiceOwnership), StartFailure> {
        let mut deadline = Instant::now() + self.readiness.start_deadline;
        let convergence_deadline = Instant::now() + CONVERGENCE_WINDOW;
        let mut observed_failure = None;
        loop {
            if let RecordAssessment::Candidate(record) = record_file.assess() {
                if authenticated_snapshot(&record.endpoint, &self.token, RPC_TIMEOUT).is_ok() {
                    let ownership = if record.service_pid == pid {
                        ServiceOwnership::Owned
                    } else {
                        ServiceOwnership::Attached
                    };
                    return Ok((
                        ServiceInstance {
                            instance_id: record.instance_id,
                            endpoint: record.endpoint,
                            ownership,
                        },
                        ownership,
                    ));
                }
            }
            if observed_failure.is_none() {
                match child.try_wait() {
                    Ok(Some(status)) => match status.code() {
                        Some(SERVICE_EXIT_INSTANCE_LOCKED) => {
                            observed_failure = Some(StartFailure::new(
                                ServiceStartFailure::InstanceLocked,
                                "another service owns the data directory and did not become ready",
                            ));
                        }
                        Some(SERVICE_EXIT_ENDPOINT_OCCUPIED) => {
                            return Err(StartFailure::new(
                                ServiceStartFailure::EndpointOccupied,
                                "the requested service port is bound by another process",
                            ));
                        }
                        Some(SERVICE_EXIT_INCOMPATIBLE_SERVICE) => {
                            observed_failure = Some(StartFailure::new(
                                ServiceStartFailure::IncompatibleService,
                                format!("service rejected startup with {status}"),
                            ));
                            if convergence_deadline < deadline {
                                deadline = convergence_deadline;
                            }
                        }
                        _ => {
                            observed_failure = Some(StartFailure::new(
                                ServiceStartFailure::IncompatibleService,
                                format!("service stopped during startup with {status}"),
                            ));
                            if convergence_deadline < deadline {
                                deadline = convergence_deadline;
                            }
                        }
                    },
                    Ok(None) => {}
                    Err(error) => {
                        return Err(StartFailure::new(
                            ServiceStartFailure::IncompatibleService,
                            format!("launched service cannot be observed: {error}"),
                        ));
                    }
                }
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(self.readiness.poll_interval);
        }
        Err(observed_failure.unwrap_or_else(|| {
            StartFailure::new(
                ServiceStartFailure::ReadinessTimeout,
                "the launched service did not answer authenticated readiness in time",
            )
        }))
    }

    fn resolve_executable(&self) -> Option<PathBuf> {
        if let Some(executable) = &self.executable {
            return executable.is_file().then(|| executable.clone());
        }
        service_binary_beside(&std::env::current_exe().ok()?)
    }

    fn cancel_and_quit(&mut self) -> Result<CloseOutcome, CloseFailure> {
        let unresolved = match &self.instance {
            Some(instance) if instance.ownership == ServiceOwnership::Attached => {
                self.active_work_for(instance)?
            }
            Some(instance) => self.cancel_active_work(instance)?,
            None => ActiveWork::default(),
        };
        let owns_service = self.owned.is_some();
        if owns_service {
            self.stop_owned_service()?;
        }
        self.instance = None;
        Ok(CloseOutcome::Quit {
            stopped_owned_service: owns_service,
            unresolved,
        })
    }

    fn cancel_active_work(&self, instance: &ServiceInstance) -> Result<ActiveWork, CloseFailure> {
        let snapshot = authenticated_snapshot(&instance.endpoint, &self.token, RPC_TIMEOUT)
            .map_err(|failure| {
                CloseFailure::new(format!(
                    "active work could not be read before quitting: {}",
                    failure.describe()
                ))
            })?;
        let (mut work, active_tasks) = active_work_of(&snapshot);
        if !work.is_active() {
            return Ok(work);
        }
        for task_id in active_tasks {
            request_cancellation(&instance.endpoint, &self.token, &task_id).map_err(|failure| {
                CloseFailure::new(format!(
                    "cancellation for task {task_id} could not be requested: {}",
                    failure.describe()
                ))
            })?;
        }
        let deadline = Instant::now() + self.readiness.cancellation_deadline;
        while Instant::now() < deadline {
            thread::sleep(self.readiness.poll_interval);
            let Ok(snapshot) = authenticated_snapshot(&instance.endpoint, &self.token, RPC_TIMEOUT)
            else {
                continue;
            };
            (work, _) = active_work_of(&snapshot);
            if !work.is_active() {
                return Ok(work);
            }
        }
        Ok(work)
    }

    fn active_work_for(&self, instance: &ServiceInstance) -> Result<ActiveWork, CloseFailure> {
        authenticated_snapshot(&instance.endpoint, &self.token, RPC_TIMEOUT)
            .map(|snapshot| active_work_of(&snapshot).0)
            .map_err(|failure| {
                CloseFailure::new(format!(
                    "active work could not be read before quitting: {}",
                    failure.describe()
                ))
            })
    }

    fn stop_owned_service(&mut self) -> Result<(), CloseFailure> {
        let Some(mut owned) = self.owned.take() else {
            return Ok(());
        };
        signal_process(owned.pid, "TERM");
        let deadline = Instant::now() + self.readiness.shutdown_deadline;
        let mut reaped = false;
        while !reaped {
            match owned.child.try_wait() {
                Ok(Some(_)) => reaped = true,
                Ok(None) if Instant::now() >= deadline => break,
                Ok(None) => thread::sleep(self.readiness.poll_interval),
                Err(error) => {
                    return Err(CloseFailure::new(format!(
                        "owned service cannot be observed: {error}"
                    )));
                }
            }
        }
        if !reaped {
            let _ = owned.child.kill();
            owned.child.wait().map_err(|error| {
                CloseFailure::new(format!("owned service cannot be reaped: {error}"))
            })?;
        }
        if let Some(paths) = &self.paths {
            LaunchRecordFile::at(paths)
                .remove_if_owned_by(owned.pid)
                .map_err(|error| {
                    CloseFailure::new(format!("owned launch record cannot be removed: {error}"))
                })?;
        }
        Ok(())
    }
}

fn attach_service_log(command: &mut ProcessCommand, path: &Path) {
    let opened =
        private_append_file(path).and_then(|file| file.try_clone().map(|copy| (file, copy)));
    match opened {
        Ok((stdout, stderr)) => {
            command.stdout(stdout).stderr(stderr);
        }
        Err(_) => {
            command.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
}

fn private_append_file(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn signal_process(pid: u32, signal: &str) {
    let _ = ProcessCommand::new("kill")
        .args([format!("-{signal}"), pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn terminate_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn reap_in_background(mut child: Child) {
    thread::spawn(move || {
        let _ = child.wait();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_directories_live_outside_the_installation() {
        let home = Path::new("/Users/example");
        assert_eq!(
            resolve_data_directory(DataDirectoryPlatform::MacOs, home, None),
            PathBuf::from("/Users/example/Library/Application Support/DeskBound")
        );
        assert_eq!(
            resolve_data_directory(
                DataDirectoryPlatform::OtherUnix,
                home,
                Some(Path::new("/data"))
            ),
            PathBuf::from("/data/deskbound")
        );
        assert_eq!(
            resolve_data_directory(DataDirectoryPlatform::OtherUnix, home, None),
            PathBuf::from("/Users/example/.local/share/deskbound")
        );
    }

    #[test]
    fn resolved_application_data_stays_outside_the_installation() -> io::Result<()> {
        match ApplicationPaths::resolve() {
            Ok(paths) => {
                let executable = std::env::current_exe()?;
                let installation = executable.parent().unwrap_or(Path::new("/"));
                assert!(
                    !paths.data_directory().starts_with(installation),
                    "{} is inside {}",
                    paths.data_directory().display(),
                    installation.display()
                );
                assert!(!paths.data_directory().as_os_str().is_empty());
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    #[test]
    fn token_files_are_private_and_stable() -> io::Result<()> {
        let directory = std::env::temp_dir().join(format!(
            "deskbound-desktop-lifecycle-token-{}",
            unique_suffix()
        ));
        let paths = ApplicationPaths::at(directory.clone());
        let token = paths.ensure_token()?;
        assert!(token.len() >= MINIMUM_TOKEN_LENGTH);
        assert_eq!(paths.ensure_token()?, token);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(paths.token_file())?.permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fs::metadata(paths.data_directory())?.permissions().mode() & 0o777,
                0o700
            );
        }
        fs::remove_dir_all(directory)
    }

    #[test]
    fn endpoint_validation_accepts_only_loopback_http() {
        for endpoint in [
            "http://127.0.0.1:4379",
            "http://localhost:1",
            "http://[::1]:8080",
        ] {
            assert!(endpoint_is_valid(endpoint), "{endpoint}");
        }
        for endpoint in [
            "https://127.0.0.1:4379",
            "http://example.com:4379",
            "http://127.0.0.1:0",
            "http://127.0.0.1",
            "socket://127.0.0.1:4379",
        ] {
            assert!(!endpoint_is_valid(endpoint), "{endpoint}");
        }
    }

    #[test]
    fn active_work_counts_queue_run_and_cancellation() {
        let mut snapshot = Snapshot::default();
        assert!(!active_work_of(&snapshot).0.is_active());
        let base = deskbound_protocol::application::TaskRecord {
            id: "task".into(),
            run_id: match deskbound_protocol::application::RunId::parse("run-1".into()) {
                Ok(run_id) => run_id,
                Err(error) => panic!("fixture run ID invalid: {error}"),
            },
            configuration_revision: "revision".into(),
            configuration_provenance: None,
            thread_id: "thread".into(),
            spec: deskbound_protocol::application::TaskSpec {
                base_revision: None,
                agent_id: "builder".into(),
                title: "task".into(),
                project_path: "/tmp/project".into(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
            state: TaskState::Queued,
            configuration: deskbound_protocol::application::AgentConfiguration {
                id: "builder".into(),
                name: "builder".into(),
                role: deskbound_protocol::AgentRole::Builder,
                runtime: deskbound_protocol::application::RuntimeKind::Simulated,
                model: String::new(),
                instructions: String::new(),
                skills: Vec::new(),
                allow_edits: true,
                allow_shell: true,
                require_approval: false,
            },
            worktree_path: None,
            revision: None,
            base_revision: None,
            continuation: None,
            delivery: None,
            created_sequence: 1,
        };
        for (state, queued, running, cancelling) in [
            (TaskState::Queued, 1, 0, 0),
            (TaskState::Running { desk: 1 }, 0, 1, 0),
            (
                TaskState::AwaitingApproval {
                    desk: 1,
                    approval_id: "approval".into(),
                },
                0,
                1,
                0,
            ),
            (TaskState::Cancelling { desk: 1 }, 0, 0, 1),
            (TaskState::Completed, 0, 0, 0),
        ] {
            snapshot.tasks = vec![deskbound_protocol::application::TaskRecord {
                state,
                ..base.clone()
            }];
            let (work, tasks) = active_work_of(&snapshot);
            assert_eq!(
                work,
                ActiveWork {
                    queued,
                    running,
                    cancelling
                }
            );
            assert_eq!(tasks.len(), usize::from(work.is_active()));
        }
    }

    #[test]
    fn stale_records_never_grant_an_instance() -> io::Result<()> {
        let directory = std::env::temp_dir().join(format!(
            "deskbound-desktop-lifecycle-record-{}",
            unique_suffix()
        ));
        let paths = ApplicationPaths::at(directory.clone());
        paths.prepare()?;
        let record_file = LaunchRecordFile::at(&paths);
        assert_eq!(record_file.assess(), RecordAssessment::Absent);

        fs::write(
            &record_file.path,
            br#"{"instance_id":"stale","endpoint":"http://127.0.0.1:4379","service_pid":4294967295,"data_dir":"/elsewhere","started_at_unix_seconds":1}"#,
        )?;
        assert_eq!(
            record_file.assess(),
            RecordAssessment::Stale(StaleRecord::ForeignDataDirectory)
        );

        fs::write(
            &record_file.path,
            br#"{"instance_id":"stale","endpoint":"http://127.0.0.1:4379","service_pid":4294967295,"data_dir":""}"#,
        )?;
        assert_eq!(
            record_file.assess(),
            RecordAssessment::Stale(StaleRecord::Unreadable)
        );
        fs::remove_dir_all(directory)
    }
}
