use deskbound_protocol::application::LaunchRecord;
use std::{
    fmt, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub const LAUNCH_RECORD_FILE_NAME: &str = "launch.json";
pub const INSTANCE_LOCK_FILE_NAME: &str = "service.lock";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupSignal {
    Configuration,
    InstanceLocked,
    EndpointOccupied,
    IncompatibleService,
}

impl StartupSignal {
    pub fn exit_code(self) -> u8 {
        match self {
            Self::Configuration => 2,
            Self::InstanceLocked => 3,
            Self::EndpointOccupied => 4,
            Self::IncompatibleService => 5,
        }
    }

    #[cfg(test)]
    pub fn from_exit_code(code: i32) -> Option<Self> {
        [
            Self::Configuration,
            Self::InstanceLocked,
            Self::EndpointOccupied,
            Self::IncompatibleService,
        ]
        .into_iter()
        .find(|signal| i32::from(signal.exit_code()) == code)
    }
}

#[derive(Debug)]
pub struct StartupError {
    signal: StartupSignal,
    detail: String,
}

impl StartupError {
    pub fn new(signal: StartupSignal, detail: impl Into<String>) -> Self {
        Self {
            signal,
            detail: detail.into(),
        }
    }

    pub fn signal(&self) -> StartupSignal {
        self.signal
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }
}

impl fmt::Display for StartupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.detail)
    }
}

impl std::error::Error for StartupError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchRecordAssessment {
    Absent,
    Stale(StaleLaunchRecord),
    Live(LaunchRecord),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaleLaunchRecord {
    Unreadable,
    ForeignDataDirectory,
    InvalidEndpoint,
    DeadProcess,
    ReusedProcess,
}

#[derive(Debug, Clone)]
pub struct LaunchRecordFile {
    data_dir: PathBuf,
}

enum RecordRead {
    Absent,
    Unreadable,
    Record(LaunchRecord),
}

impl LaunchRecordFile {
    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
        }
    }

    pub fn path(&self) -> PathBuf {
        self.data_dir.join(LAUNCH_RECORD_FILE_NAME)
    }

    pub fn publish(&self, record: &LaunchRecord) -> io::Result<()> {
        let encoded = serde_json::to_vec(record).map_err(io::Error::other)?;
        let temporary = self.data_dir.join(format!(
            ".launch-{}-{}.tmp",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let written = (|| {
            let mut file = create_private_file(&temporary)?;
            file.write_all(&encoded)?;
            file.sync_all()?;
            fs::rename(&temporary, self.path())
        })();
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        written
    }

    pub fn assess(&self, service_executable: &Path) -> LaunchRecordAssessment {
        let record = match self.read() {
            RecordRead::Absent => return LaunchRecordAssessment::Absent,
            RecordRead::Unreadable => {
                return LaunchRecordAssessment::Stale(StaleLaunchRecord::Unreadable);
            }
            RecordRead::Record(record) => record,
        };
        if record.instance_id.trim().is_empty() {
            return LaunchRecordAssessment::Stale(StaleLaunchRecord::Unreadable);
        }
        if !data_directory_matches(&record.data_dir, &self.data_dir) {
            return LaunchRecordAssessment::Stale(StaleLaunchRecord::ForeignDataDirectory);
        }
        if !endpoint_is_valid(&record.endpoint) {
            return LaunchRecordAssessment::Stale(StaleLaunchRecord::InvalidEndpoint);
        }
        if !process_is_running(record.service_pid) {
            return LaunchRecordAssessment::Stale(StaleLaunchRecord::DeadProcess);
        }
        if !process_owns_service(record.service_pid, &self.data_dir, service_executable) {
            return LaunchRecordAssessment::Stale(StaleLaunchRecord::ReusedProcess);
        }
        LaunchRecordAssessment::Live(record)
    }

    pub fn remove(&self) -> io::Result<()> {
        match fs::remove_file(self.path()) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub fn remove_if_owned_by(&self, service_pid: u32) -> io::Result<bool> {
        let names_process =
            matches!(self.read(), RecordRead::Record(record) if record.service_pid == service_pid);
        if !names_process {
            return Ok(false);
        }
        self.remove()?;
        Ok(true)
    }

    fn read(&self) -> RecordRead {
        let bytes = match fs::read(self.path()) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return RecordRead::Absent,
            Err(_) => return RecordRead::Unreadable,
        };
        match serde_json::from_slice(&bytes) {
            Ok(record) => RecordRead::Record(record),
            Err(_) => RecordRead::Unreadable,
        }
    }
}

pub fn probe_instance_lock(data_dir: &Path) -> Result<(), StartupError> {
    use fs2::FileExt;
    fs::create_dir_all(data_dir).map_err(|error| {
        StartupError::new(
            StartupSignal::Configuration,
            format!("data directory cannot be created: {error}"),
        )
    })?;
    let file = open_instance_lock(&data_dir.join(INSTANCE_LOCK_FILE_NAME)).map_err(|error| {
        StartupError::new(
            StartupSignal::Configuration,
            format!("instance lock cannot be opened: {error}"),
        )
    })?;
    let outcome = file.try_lock_exclusive().map_err(|_| {
        StartupError::new(
            StartupSignal::InstanceLocked,
            "another service already owns this data directory",
        )
    });
    let _ = fs2::FileExt::unlock(&file);
    outcome
}

pub fn probe_database_lock(database_url: &str) -> Result<(), StartupError> {
    match deskbound_service::database_lock_available(database_url) {
        Ok(true) => Ok(()),
        Ok(false) => Err(StartupError::new(
            StartupSignal::InstanceLocked,
            "another service already owns this database",
        )),
        Err(error) => Err(StartupError::new(StartupSignal::Configuration, error)),
    }
}

pub fn process_is_running(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    Command::new("kill")
        .env_remove(deskbound_service::SERVICE_SECRET_VARIABLES[0])
        .env_remove(deskbound_service::SERVICE_SECRET_VARIABLES[1])
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub fn process_command(pid: u32) -> Option<String> {
    let output = Command::new("ps")
        .env_remove(deskbound_service::SERVICE_SECRET_VARIABLES[0])
        .env_remove(deskbound_service::SERVICE_SECRET_VARIABLES[1])
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let command = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!command.is_empty()).then_some(command)
}

fn process_owns_service(pid: u32, data_dir: &Path, executable: &Path) -> bool {
    let Some(command) = process_command(pid) else {
        return false;
    };
    let executable = executable.to_string_lossy();
    let data_dir = data_dir.to_string_lossy();
    command.starts_with(executable.as_ref()) && command.contains(data_dir.as_ref())
}

fn data_directory_matches(recorded: &str, data_dir: &Path) -> bool {
    let recorded = Path::new(recorded);
    recorded == data_dir || fs::canonicalize(recorded).is_ok_and(|canonical| canonical == data_dir)
}

fn endpoint_is_valid(endpoint: &str) -> bool {
    let Some(authority) = endpoint.strip_prefix("http://") else {
        return false;
    };
    let authority = authority.split('/').next().unwrap_or_default();
    let Some((host, port)) = authority.rsplit_once(':') else {
        return false;
    };
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
        && port.parse::<u16>().is_ok_and(|port| port != 0)
}

fn open_instance_lock(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn create_private_file(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fs2::FileExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn data_directory(name: &str) -> io::Result<PathBuf> {
        let directory = std::env::temp_dir().join(format!(
            "deskbound-service-lifecycle-{name}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&directory)?;
        directory.canonicalize()
    }

    fn record(data_dir: &Path, service_pid: u32) -> LaunchRecord {
        LaunchRecord {
            instance_id: uuid::Uuid::new_v4().to_string(),
            endpoint: "http://127.0.0.1:4379".into(),
            service_pid,
            data_dir: data_dir.to_string_lossy().into_owned(),
            started_at_unix_seconds: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_secs())
                .unwrap_or_default(),
        }
    }

    #[test]
    fn publish_records_a_private_file_and_only_its_owner_removes_it() -> io::Result<()> {
        let directory = data_directory("publish")?;
        let file = LaunchRecordFile::in_data_dir(&directory);
        assert_eq!(
            file.assess(Path::new("/bin/sleep")),
            LaunchRecordAssessment::Absent
        );

        let record = record(&directory, std::process::id());
        file.publish(&record)?;
        assert_eq!(
            file.assess(Path::new("/bin/sleep")),
            LaunchRecordAssessment::Stale(StaleLaunchRecord::ReusedProcess)
        );
        let reread: LaunchRecord =
            serde_json::from_slice(&fs::read(file.path()).map_err(io::Error::other)?)
                .map_err(io::Error::other)?;
        assert_eq!(reread, record);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(file.path())?.permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        assert!(!file.remove_if_owned_by(std::process::id().wrapping_add(1))?);
        assert!(file.path().exists());
        assert!(file.remove_if_owned_by(std::process::id())?);
        assert!(!file.path().exists());
        assert_eq!(
            file.assess(Path::new("/bin/sleep")),
            LaunchRecordAssessment::Absent
        );
        fs::remove_dir_all(directory)
    }

    #[test]
    fn assessment_distinguishes_each_stale_reason() -> io::Result<()> {
        let directory = data_directory("stale")?;
        let file = LaunchRecordFile::in_data_dir(&directory);
        let executable = Path::new("/bin/sleep");

        fs::write(file.path(), b"{not json")?;
        assert_eq!(
            file.assess(executable),
            LaunchRecordAssessment::Stale(StaleLaunchRecord::Unreadable)
        );

        let mut foreign = record(&directory, std::process::id());
        foreign.data_dir = directory
            .parent()
            .unwrap_or(&directory)
            .to_string_lossy()
            .into_owned();
        fs::write(
            file.path(),
            serde_json::to_vec(&foreign).map_err(io::Error::other)?,
        )?;
        assert_eq!(
            file.assess(executable),
            LaunchRecordAssessment::Stale(StaleLaunchRecord::ForeignDataDirectory)
        );

        let mut endpoint = record(&directory, std::process::id());
        endpoint.endpoint = "https://example.com:443".into();
        fs::write(
            file.path(),
            serde_json::to_vec(&endpoint).map_err(io::Error::other)?,
        )?;
        assert_eq!(
            file.assess(executable),
            LaunchRecordAssessment::Stale(StaleLaunchRecord::InvalidEndpoint)
        );

        let dead = record(&directory, u32::MAX);
        fs::write(
            file.path(),
            serde_json::to_vec(&dead).map_err(io::Error::other)?,
        )?;
        assert_eq!(
            file.assess(executable),
            LaunchRecordAssessment::Stale(StaleLaunchRecord::DeadProcess)
        );

        let reused = record(&directory, std::process::id());
        fs::write(
            file.path(),
            serde_json::to_vec(&reused).map_err(io::Error::other)?,
        )?;
        assert_eq!(
            file.assess(executable),
            LaunchRecordAssessment::Stale(StaleLaunchRecord::ReusedProcess)
        );
        fs::remove_dir_all(directory)
    }

    #[test]
    fn assessment_reports_a_live_service_process_for_the_data_directory() -> io::Result<()> {
        let directory = data_directory("live")?;
        let keepalive = directory.join("keepalive");
        fs::write(&keepalive, b"live")?;
        let mut holder = Command::new("/usr/bin/tail")
            .arg("-f")
            .arg(&keepalive)
            .stdout(Stdio::null())
            .spawn()?;
        let file = LaunchRecordFile::in_data_dir(&directory);
        let live = record(&directory, holder.id());
        file.publish(&live)?;

        assert_eq!(
            file.assess(Path::new("/usr/bin/tail")),
            LaunchRecordAssessment::Live(live)
        );
        assert!(holder.kill().is_ok());
        let _ = holder.wait();
        assert_eq!(
            file.assess(Path::new("/usr/bin/tail")),
            LaunchRecordAssessment::Stale(StaleLaunchRecord::DeadProcess)
        );
        fs::remove_dir_all(directory)
    }

    #[test]
    fn probe_reports_a_directory_held_by_another_service() -> io::Result<()> {
        let directory = data_directory("lock")?;
        probe_instance_lock(&directory)
            .map_err(|error| io::Error::other(error.detail().to_owned()))?;

        let held = open_instance_lock(&directory.join(INSTANCE_LOCK_FILE_NAME))?;
        held.try_lock_exclusive().map_err(io::Error::other)?;
        let failure = probe_instance_lock(&directory)
            .err()
            .ok_or_else(|| io::Error::other("probe accepted a locked directory"))?;
        assert_eq!(failure.signal(), StartupSignal::InstanceLocked);
        assert_eq!(failure.signal().exit_code(), 3);

        fs2::FileExt::unlock(&held).map_err(io::Error::other)?;
        probe_instance_lock(&directory)
            .map_err(|error| io::Error::other(error.detail().to_owned()))?;
        fs::remove_dir_all(directory)
    }

    #[test]
    fn startup_signals_round_trip_through_exit_codes() {
        for signal in [
            StartupSignal::Configuration,
            StartupSignal::InstanceLocked,
            StartupSignal::EndpointOccupied,
            StartupSignal::IncompatibleService,
        ] {
            assert_eq!(
                StartupSignal::from_exit_code(i32::from(signal.exit_code())),
                Some(signal)
            );
        }
        assert_eq!(StartupSignal::from_exit_code(0), None);
    }
}
