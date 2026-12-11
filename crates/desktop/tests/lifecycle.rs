#[path = "../src/lifecycle.rs"]
mod lifecycle;

use deskbound_protocol::application::{
    ActiveWork, ActiveWorkClose, Command, LaunchRecord, Reply, Request, Response, ServiceLifecycle,
    ServiceOwnership, ServiceStartFailure, Snapshot, TaskSpec, TaskState,
};
use lifecycle::{
    ApplicationPaths, CloseOutcome, ReadinessPolicy, SERVICE_EXECUTABLE_NAME, ServiceController,
    service_binary_beside,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command as ProcessCommand, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const TEST_TOKEN: &str = "lifecycle-integration-token-0123456789abcdef";
const POLL: Duration = Duration::from_millis(25);

fn policy() -> ReadinessPolicy {
    ReadinessPolicy {
        start_deadline: Duration::from_secs(20),
        poll_interval: POLL,
        cancellation_deadline: Duration::from_secs(5),
        shutdown_deadline: Duration::from_secs(5),
    }
}

fn unique() -> String {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    format!(
        "{}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    )
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

fn service_binary() -> Result<PathBuf, String> {
    static BINARY: std::sync::OnceLock<Result<PathBuf, String>> = std::sync::OnceLock::new();
    BINARY.get_or_init(build_service_binary).clone()
}

fn build_service_binary() -> Result<PathBuf, String> {
    let executable =
        std::env::current_exe().map_err(|error| format!("test executable unknown: {error}"))?;
    if let Some(binary) = service_binary_beside(&executable) {
        if service_binary_is_fresh(&binary, &executable)? {
            return Ok(binary);
        }
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let status = ProcessCommand::new(cargo)
        .args(["build", "-p", "deskbound-service"])
        .current_dir(workspace_root())
        .status()
        .map_err(|error| format!("service build could not start: {error}"))?;
    if !status.success() {
        return Err(format!("service build failed with {status}"));
    }
    service_binary_beside(&executable).ok_or_else(|| {
        format!(
            "no {SERVICE_EXECUTABLE_NAME} binary beside {}",
            executable.display()
        )
    })
}

fn service_binary_is_fresh(binary: &Path, executable: &Path) -> Result<bool, String> {
    let binary_modified = fs::metadata(binary)
        .and_then(|metadata| metadata.modified())
        .map_err(|error| format!("service binary metadata is unavailable: {error}"))?;
    let executable_modified = fs::metadata(executable)
        .and_then(|metadata| metadata.modified())
        .map_err(|error| format!("test executable metadata is unavailable: {error}"))?;
    Ok(binary_modified >= executable_modified)
}

struct Fixture {
    root: PathBuf,
    paths: ApplicationPaths,
    executable: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Result<Self, String> {
        let root = std::env::temp_dir().join(format!("deskbound-lifecycle-{name}-{}", unique()));
        fs::create_dir_all(&root).map_err(|error| format!("fixture root failed: {error}"))?;
        let root = root
            .canonicalize()
            .map_err(|error| format!("fixture root cannot be resolved: {error}"))?;
        let paths = ApplicationPaths::at(root.join("data"));
        let source = service_binary()?;
        let executable = root.join(SERVICE_EXECUTABLE_NAME);
        fs::copy(source, &executable)
            .map_err(|error| format!("fixture executable copy failed: {error}"))?;
        Ok(Self {
            root,
            paths,
            executable,
        })
    }

    fn controller(&self) -> Result<ServiceController, String> {
        ServiceController::managed(self.paths.clone(), TEST_TOKEN.to_owned())
            .map(|controller| {
                controller
                    .with_executable(self.executable.clone())
                    .with_launch_port(0)
                    .with_readiness(policy())
            })
            .map_err(|error| format!("controller cannot be created: {error}"))
    }

    fn record_path(&self) -> PathBuf {
        self.paths.launch_record()
    }

    fn read_record(&self) -> Result<LaunchRecord, String> {
        let bytes = fs::read(self.record_path())
            .map_err(|error| format!("launch record is unavailable: {error}"))?;
        serde_json::from_slice(&bytes).map_err(|error| format!("launch record is invalid: {error}"))
    }

    fn write_record(&self, record: &LaunchRecord) -> Result<(), String> {
        self.paths
            .prepare()
            .map_err(|error| format!("fixture data directory failed: {error}"))?;
        let encoded = serde_json::to_vec(record)
            .map_err(|error| format!("record encoding failed: {error}"))?;
        fs::write(self.record_path(), encoded)
            .map_err(|error| format!("launch record cannot be written: {error}"))
    }

    fn service_pids(&self) -> Vec<u32> {
        let data_directory = self.paths.data_directory().to_string_lossy().into_owned();
        let Ok(output) = ProcessCommand::new("ps")
            .args(["-axo", "pid=,command="])
            .output()
        else {
            return Vec::new();
        };
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let (pid, command) = line.trim().split_once(char::is_whitespace)?;
                (command.contains(&data_directory) && command.contains(SERVICE_EXECUTABLE_NAME))
                    .then(|| pid.parse::<u32>().ok())
                    .flatten()
            })
            .collect()
    }

    fn parent_pid(&self, pid: u32) -> Result<u32, String> {
        let output = ProcessCommand::new("ps")
            .args(["-p", &pid.to_string(), "-o", "ppid="])
            .output()
            .map_err(|error| format!("process parent cannot be read: {error}"))?;
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<u32>()
            .map_err(|error| format!("process parent is unreadable: {error}"))
    }

    fn repository(&self) -> Result<PathBuf, String> {
        let repository = self.root.join("repository");
        fs::create_dir_all(&repository)
            .map_err(|error| format!("fixture repository failed: {error}"))?;
        git(&repository, &["init", "-q"])?;
        fs::write(repository.join("README.md"), "lifecycle fixture\n")
            .map_err(|error| format!("fixture file failed: {error}"))?;
        git(&repository, &["add", "README.md"])?;
        git(
            &repository,
            &[
                "-c",
                "user.name=DeskBound Lifecycle",
                "-c",
                "user.email=lifecycle@deskbound.invalid",
                "commit",
                "-q",
                "-m",
                "fixture",
            ],
        )?;
        Ok(repository)
    }

    fn spawn_detached_service(&self) -> Result<u32, String> {
        self.paths
            .prepare()
            .map_err(|error| format!("fixture data directory failed: {error}"))?;
        let output = ProcessCommand::new("/bin/sh")
            .arg("-c")
            .arg("\"$1\" --data-dir \"$2\" --port 0 >\"$3\" 2>&1 </dev/null & echo $!")
            .arg("deskbound-detached-launch")
            .arg(&self.executable)
            .arg(self.paths.data_directory())
            .arg(self.paths.service_log())
            .env("DESKBOUND_TOKEN", TEST_TOKEN)
            .env_remove("DATABASE_URL")
            .output()
            .map_err(|error| format!("detached service launch failed: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "detached service launch exited with {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<u32>()
            .map_err(|error| format!("detached service identity is unreadable: {error}"))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for pid in self.service_pids() {
            let _ = ProcessCommand::new("kill")
                .args(["-9", &pid.to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn git(directory: &Path, arguments: &[&str]) -> Result<(), String> {
    let status = ProcessCommand::new("git")
        .args(arguments)
        .current_dir(directory)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("git is unavailable: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("git {arguments:?} exited with {status}"))
    }
}

fn rpc(endpoint: &str, command: Command) -> Result<Response, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|error| format!("rpc client failed: {error}"))?;
    let reply = client
        .post(format!("{}/rpc", endpoint.trim_end_matches('/')))
        .bearer_auth(TEST_TOKEN)
        .json(&Request {
            command_id: format!("lifecycle-test-{}", unique()),
            command,
        })
        .send()
        .map_err(|error| format!("rpc request failed: {error}"))?;
    let reply: Reply = reply
        .json()
        .map_err(|error| format!("rpc reply is invalid: {error}"))?;
    reply.result.map_err(|error| error.message)
}

fn snapshot(endpoint: &str) -> Result<Snapshot, String> {
    match rpc(endpoint, Command::Snapshot)? {
        Response::Snapshot { snapshot } => Ok(snapshot),
        _ => Err("service did not answer a snapshot".into()),
    }
}

fn delegate(endpoint: &str, project: &Path) -> Result<String, String> {
    let spec = TaskSpec {
        base_revision: None,
        agent_id: "builder".into(),
        title: "lifecycle cancellation target".into(),
        project_path: project.to_string_lossy().into_owned(),
        parent_task_id: None,
        dependencies: Vec::new(),
    };
    match rpc(endpoint, Command::DelegateTask { spec })? {
        Response::TaskCreated { task, .. } => Ok(task.id),
        _ => Err("task creation was not acknowledged".into()),
    }
}

fn task_state(endpoint: &str, task_id: &str) -> Result<TaskState, String> {
    snapshot(endpoint)?
        .tasks
        .into_iter()
        .find(|task| task.id == task_id)
        .map(|task| task.state)
        .ok_or_else(|| format!("task {task_id} is missing"))
}

fn wait_until(timeout: Duration, mut check: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if check() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(POLL);
    }
}

fn describe(failure: lifecycle::StartFailure) -> String {
    format!("{} ({})", failure.detail(), failure)
}

#[test]
fn first_launch_publishes_a_private_record_for_one_owned_service() -> Result<(), String> {
    let fixture = Fixture::new("first-launch")?;
    let mut controller = fixture.controller()?;
    let instance = controller.start().map_err(describe)?;
    assert_eq!(instance.ownership, ServiceOwnership::Owned);
    assert!(instance.endpoint.starts_with("http://127.0.0.1:"));
    assert!(matches!(
        controller.lifecycle(),
        ServiceLifecycle::Ready { .. }
    ));

    let record = fixture.read_record()?;
    assert_eq!(record.instance_id, instance.instance_id);
    assert_eq!(record.endpoint, instance.endpoint);
    assert_eq!(
        record.data_dir,
        fixture
            .paths
            .data_directory()
            .canonicalize()
            .map_err(|error| error.to_string())?
            .to_string_lossy()
            .to_string()
    );
    assert_eq!(fixture.service_pids(), vec![record.service_pid]);
    assert_eq!(
        snapshot(&instance.endpoint)?
            .agents
            .iter()
            .filter(|agent| agent.id == "builder")
            .count(),
        1
    );
    assert_eq!(
        controller
            .active_work()
            .map_err(|error| error.detail().to_owned())?,
        ActiveWork::default()
    );
    assert!(matches!(controller.probe(), ServiceLifecycle::Ready { .. }));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(fixture.record_path())
                .map_err(|error| error.to_string())?
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(fixture.paths.data_directory())
                .map_err(|error| error.to_string())?
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
    Ok(())
}

#[test]
fn token_file_is_created_privately_for_managed_startup() -> Result<(), String> {
    let fixture = Fixture::new("token-file")?;
    let mut controller = ServiceController::managed_from_token_file(fixture.paths.clone())
        .map_err(|error| format!("controller cannot be created: {error}"))?
        .with_executable(fixture.executable.clone())
        .with_launch_port(0)
        .with_readiness(policy());
    controller.start().map_err(describe)?;
    let token = fs::read_to_string(fixture.paths.token_file())
        .map_err(|error| format!("token file is unavailable: {error}"))?;
    assert!(token.trim().len() >= lifecycle::MINIMUM_TOKEN_LENGTH);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(fixture.paths.token_file())
                .map_err(|error| error.to_string())?
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    Ok(())
}

#[test]
fn repeated_launch_attaches_without_starting_a_duplicate_service() -> Result<(), String> {
    let fixture = Fixture::new("repeated-launch")?;
    let mut owner = fixture.controller()?;
    let owned = owner.start().map_err(describe)?;
    let mut second = fixture.controller()?;
    let attached = second.start().map_err(describe)?;

    assert_eq!(attached.ownership, ServiceOwnership::Attached);
    assert_eq!(attached.instance_id, owned.instance_id);
    assert_eq!(attached.endpoint, owned.endpoint);
    assert_eq!(fixture.service_pids().len(), 1);

    match second
        .close(ActiveWorkClose::CancelAndQuit)
        .map_err(|error| error.detail().to_owned())?
    {
        CloseOutcome::Quit {
            stopped_owned_service,
            unresolved,
        } => {
            assert!(!stopped_owned_service);
            assert!(!unresolved.is_active());
        }
        outcome => return Err(format!("attached close reported {outcome:?}")),
    }
    assert_eq!(
        fixture.service_pids(),
        vec![fixture.read_record()?.service_pid]
    );
    Ok(())
}

#[test]
fn stale_record_with_a_dead_process_is_replaced() -> Result<(), String> {
    let fixture = Fixture::new("stale-dead")?;
    let stale = LaunchRecord {
        instance_id: "stale-instance".into(),
        endpoint: "http://127.0.0.1:9".into(),
        service_pid: u32::MAX,
        data_dir: fixture
            .paths
            .data_directory()
            .to_string_lossy()
            .into_owned(),
        started_at_unix_seconds: 1,
    };
    fixture.write_record(&stale)?;
    assert!(fixture.service_pids().is_empty());

    let mut controller = fixture.controller()?;
    let instance = controller.start().map_err(describe)?;
    assert_ne!(instance.instance_id, stale.instance_id);
    let record = fixture.read_record()?;
    assert_eq!(record.instance_id, instance.instance_id);
    assert_ne!(record.service_pid, stale.service_pid);
    assert_eq!(fixture.service_pids(), vec![record.service_pid]);
    Ok(())
}

#[test]
fn record_naming_a_reused_pid_never_grants_a_service_instance() -> Result<(), String> {
    let fixture = Fixture::new("reused-pid")?;
    let mut impostor = ProcessCommand::new("/bin/sleep")
        .args(["30"])
        .stdout(Stdio::null())
        .spawn()
        .map_err(|error| format!("impostor process failed: {error}"))?;
    let reused = LaunchRecord {
        instance_id: "reused-process".into(),
        endpoint: "http://127.0.0.1:9".into(),
        service_pid: impostor.id(),
        data_dir: fixture
            .paths
            .data_directory()
            .to_string_lossy()
            .into_owned(),
        started_at_unix_seconds: 1,
    };
    fixture.write_record(&reused)?;

    let mut controller = fixture.controller()?;
    let instance = controller.start().map_err(describe)?;
    let record = fixture.read_record()?;
    assert_ne!(record.service_pid, impostor.id());
    assert_eq!(record.instance_id, instance.instance_id);
    assert_eq!(instance.ownership, ServiceOwnership::Owned);

    let impostor_alive = impostor
        .try_wait()
        .map_err(|error| error.to_string())?
        .is_none();
    assert!(impostor_alive, "the unrelated process was terminated");
    let _ = impostor.kill();
    let _ = impostor.wait();
    Ok(())
}

#[test]
fn service_crash_is_detected_and_replaced() -> Result<(), String> {
    let fixture = Fixture::new("crash")?;
    let mut controller = fixture.controller()?;
    let crashed = controller.start().map_err(describe)?;
    let pid = fixture.read_record()?.service_pid;

    let status = ProcessCommand::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .map_err(|error| format!("service crash could not be simulated: {error}"))?;
    assert!(status.success());
    let detected = wait_until(Duration::from_secs(10), || {
        matches!(controller.probe(), ServiceLifecycle::Stopped)
    });
    assert!(detected, "the crashed service was not detected");
    assert!(!fixture.record_path().exists());

    let restarted = controller.start().map_err(describe)?;
    assert_ne!(restarted.instance_id, crashed.instance_id);
    let record = fixture.read_record()?;
    assert_ne!(record.service_pid, pid);
    assert_eq!(record.instance_id, restarted.instance_id);
    Ok(())
}

#[test]
fn continue_in_background_then_reopen_attaches_to_the_same_instance() -> Result<(), String> {
    let fixture = Fixture::new("background")?;
    let mut controller = fixture.controller()?;
    let instance = controller.start().map_err(describe)?;

    assert_eq!(
        controller
            .close(ActiveWorkClose::ContinueInBackground)
            .map_err(|error| error.detail().to_owned())?,
        CloseOutcome::ContinuingInBackground
    );
    drop(controller);

    let record = fixture.read_record()?;
    assert_eq!(record.instance_id, instance.instance_id);
    assert_eq!(fixture.service_pids(), vec![record.service_pid]);

    let mut reopened = fixture.controller()?;
    let attached = reopened.start().map_err(describe)?;
    assert_eq!(attached.ownership, ServiceOwnership::Attached);
    assert_eq!(attached.instance_id, instance.instance_id);
    assert_eq!(fixture.service_pids().len(), 1);
    Ok(())
}

#[test]
fn cancel_and_quit_cancels_tasks_and_keeps_an_attached_service() -> Result<(), String> {
    let fixture = Fixture::new("attached-cancel")?;
    let repository = fixture.repository()?;
    let mut owner = fixture.controller()?;
    let instance = owner.start().map_err(describe)?;
    let running = delegate(&instance.endpoint, &repository)?;
    if !wait_until(Duration::from_secs(15), || {
        task_state(&instance.endpoint, &running).is_ok_and(|state| state.desk().is_some())
    }) {
        return Err(format!(
            "task never reached a desk: {:?}",
            task_state(&instance.endpoint, &running)
        ));
    }
    let queued = delegate(&instance.endpoint, &repository)?;
    if !wait_until(Duration::from_secs(15), || {
        task_state(&instance.endpoint, &queued).is_ok_and(|state| state == TaskState::Queued)
    }) {
        return Err(format!(
            "second task was not queued behind the same agent: {:?}",
            task_state(&instance.endpoint, &queued)
        ));
    }

    let mut attached = fixture.controller()?.with_readiness(ReadinessPolicy {
        cancellation_deadline: Duration::from_millis(500),
        ..policy()
    });
    let attached_instance = attached.start().map_err(describe)?;
    assert_eq!(attached_instance.ownership, ServiceOwnership::Attached);
    let outcome = attached
        .close(ActiveWorkClose::CancelAndQuit)
        .map_err(|error| error.detail().to_owned())?;
    match outcome {
        CloseOutcome::Quit {
            stopped_owned_service,
            unresolved,
        } => {
            assert!(!stopped_owned_service, "an attached service was stopped");
            assert!(
                unresolved.is_active(),
                "the running task was reported terminal while it is still cancelling"
            );
        }
        outcome => return Err(format!("attached close reported {outcome:?}")),
    }

    assert_eq!(
        fixture.service_pids(),
        vec![fixture.read_record()?.service_pid]
    );
    assert_eq!(
        task_state(&instance.endpoint, &queued)?,
        TaskState::Cancelled
    );
    assert!(matches!(
        task_state(&instance.endpoint, &running)?,
        TaskState::Cancelling { .. }
    ));
    Ok(())
}

#[test]
fn cancel_and_quit_waits_while_bounded_then_stops_only_the_owned_service() -> Result<(), String> {
    let fixture = Fixture::new("owned-cancel")?;
    let repository = fixture.repository()?;
    let cancellation_deadline = Duration::from_millis(600);
    let mut controller = fixture.controller()?.with_readiness(ReadinessPolicy {
        cancellation_deadline,
        ..policy()
    });
    let instance = controller.start().map_err(describe)?;
    let running = delegate(&instance.endpoint, &repository)?;
    if !wait_until(Duration::from_secs(15), || {
        task_state(&instance.endpoint, &running).is_ok_and(|state| state.desk().is_some())
    }) {
        return Err(format!(
            "task never reached a desk: {:?}",
            task_state(&instance.endpoint, &running)
        ));
    }
    let initial = controller
        .active_work()
        .map_err(|error| error.detail().to_owned())?;
    assert!(initial.is_active());

    let started = Instant::now();
    let outcome = controller
        .close(ActiveWorkClose::CancelAndQuit)
        .map_err(|error| error.detail().to_owned())?;
    let elapsed = started.elapsed();
    match outcome {
        CloseOutcome::Quit {
            stopped_owned_service,
            unresolved,
        } => {
            assert!(stopped_owned_service);
            assert_eq!(unresolved.cancelling, 1);
            assert!(unresolved.is_active());
        }
        outcome => return Err(format!("owned close reported {outcome:?}")),
    }
    assert!(
        elapsed >= cancellation_deadline,
        "close quit after {elapsed:?} without waiting for cancellation"
    );
    assert!(
        elapsed < cancellation_deadline + Duration::from_secs(10),
        "close ignored the cancellation bound: {elapsed:?}"
    );
    assert!(fixture.service_pids().is_empty());
    assert!(!fixture.record_path().exists());
    Ok(())
}

#[test]
fn missing_executable_and_occupied_endpoint_are_distinct_failures() -> Result<(), String> {
    let fixture = Fixture::new("start-failures")?;
    let mut missing = fixture
        .controller()?
        .with_executable(fixture.root.join("absent").join(SERVICE_EXECUTABLE_NAME));
    let failure = missing.start().err().ok_or("missing executable started")?;
    assert_eq!(failure.kind(), ServiceStartFailure::MissingExecutable);

    let occupied = std::net::TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("occupied endpoint fixture failed: {error}"))?;
    let port = occupied
        .local_addr()
        .map_err(|error| format!("occupied endpoint is unreadable: {error}"))?
        .port();
    let mut blocked = fixture.controller()?.with_launch_port(port);
    let failure = blocked.start().err().ok_or("occupied endpoint started")?;
    assert_eq!(failure.kind(), ServiceStartFailure::EndpointOccupied);
    drop(occupied);
    Ok(())
}

#[test]
fn simultaneous_launches_converge_on_a_single_service_instance() -> Result<(), String> {
    let fixture = Fixture::new("convergence")?;
    let paths = fixture.paths.clone();
    let executable = fixture.executable.clone();
    let launch = move || -> Result<ServiceController, String> {
        let mut controller = ServiceController::managed(paths.clone(), TEST_TOKEN.to_owned())
            .map_err(|error| format!("controller cannot be created: {error}"))?
            .with_executable(executable.clone())
            .with_launch_port(0)
            .with_readiness(policy());
        controller.start().map_err(describe)?;
        Ok(controller)
    };
    let first = thread::spawn(launch.clone());
    let second = thread::spawn(launch);
    let first = first
        .join()
        .map_err(|_| "first launch thread panicked".to_owned())??;
    let second = second
        .join()
        .map_err(|_| "second launch thread panicked".to_owned())??;
    let first_instance = first
        .instance()
        .cloned()
        .ok_or("first launch has no instance")?;
    let second_instance = second
        .instance()
        .cloned()
        .ok_or("second launch has no instance")?;
    let ownerships = [first_instance.ownership, second_instance.ownership];
    assert_eq!(
        ownerships
            .iter()
            .filter(|ownership| **ownership == ServiceOwnership::Owned)
            .count(),
        1
    );
    assert_eq!(
        ownerships
            .iter()
            .filter(|ownership| **ownership == ServiceOwnership::Attached)
            .count(),
        1
    );
    assert_eq!(first_instance.instance_id, second_instance.instance_id);
    assert_eq!(first_instance.endpoint, second_instance.endpoint);
    assert_eq!(
        fixture.service_pids(),
        vec![fixture.read_record()?.service_pid]
    );
    Ok(())
}

#[test]
fn pid_identity_is_verified_after_reparenting() -> Result<(), String> {
    let fixture = Fixture::new("reparenting")?;
    let pid = fixture.spawn_detached_service()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut published = false;
    let mut running = true;
    while Instant::now() < deadline {
        if fixture
            .read_record()
            .is_ok_and(|record| record.service_pid == pid)
        {
            published = true;
            break;
        }
        if !process_alive(pid) {
            running = false;
            break;
        }
        thread::sleep(POLL);
    }
    if !published {
        let log = fs::read_to_string(fixture.paths.service_log()).unwrap_or_default();
        return Err(format!(
            "detached service {pid} did not publish its launch record (running={running}): {log}"
        ));
    }
    assert_eq!(fixture.parent_pid(pid)?, 1, "service was not reparented");

    let mut controller = fixture.controller()?;
    let instance = controller.start().map_err(describe)?;
    assert_eq!(instance.ownership, ServiceOwnership::Attached);
    assert_eq!(fixture.read_record()?.service_pid, pid);
    assert_eq!(fixture.service_pids(), vec![pid]);
    Ok(())
}

fn process_alive(pid: u32) -> bool {
    ProcessCommand::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[test]
fn developer_attach_mode_uses_an_explicit_endpoint_and_never_stops_it() -> Result<(), String> {
    let fixture = Fixture::new("developer")?;
    let mut owner = fixture.controller()?;
    let instance = owner.start().map_err(describe)?;

    let mut developer =
        ServiceController::developer(instance.endpoint.clone(), TEST_TOKEN.to_owned());
    let attached = developer.start().map_err(describe)?;
    assert_eq!(attached.ownership, ServiceOwnership::Attached);
    assert_eq!(attached.endpoint, instance.endpoint);

    match developer
        .close(ActiveWorkClose::CancelAndQuit)
        .map_err(|error| error.detail().to_owned())?
    {
        CloseOutcome::Quit {
            stopped_owned_service,
            ..
        } => assert!(!stopped_owned_service),
        outcome => return Err(format!("developer close reported {outcome:?}")),
    }
    assert_eq!(
        fixture.service_pids(),
        vec![fixture.read_record()?.service_pid]
    );

    let mut unavailable =
        ServiceController::developer(format!("http://127.0.0.1:{}", 9), TEST_TOKEN.to_owned());
    let failure = unavailable
        .start()
        .err()
        .ok_or("an unavailable developer endpoint started")?;
    assert_eq!(failure.kind(), ServiceStartFailure::IncompatibleService);
    Ok(())
}

#[test]
fn return_to_app_leaves_active_work_and_the_owned_service_untouched() -> Result<(), String> {
    let fixture = Fixture::new("return-to-app")?;
    let repository = fixture.repository()?;
    let mut controller = fixture.controller()?;
    let instance = controller.start().map_err(describe)?;
    let running = delegate(&instance.endpoint, &repository)?;
    if !wait_until(Duration::from_secs(15), || {
        task_state(&instance.endpoint, &running).is_ok_and(|state| state.desk().is_some())
    }) {
        return Err("task never reached a desk".into());
    }

    assert_eq!(
        controller
            .close(ActiveWorkClose::ReturnToApp)
            .map_err(|error| error.detail().to_owned())?,
        CloseOutcome::ReturnToApp
    );
    assert!(
        controller
            .active_work()
            .map_err(|error| error.detail().to_owned())?
            .is_active()
    );
    assert_eq!(
        fixture.service_pids(),
        vec![fixture.read_record()?.service_pid]
    );
    assert!(matches!(
        controller.lifecycle(),
        ServiceLifecycle::Ready { .. }
    ));
    Ok(())
}
