use deskbound_protocol::{DATABASE_SCHEMA_VERSION, PROTOCOL_VERSION, settings::UpdateChannel};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use reqwest::{Url, blocking::Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

const MAXIMUM_MANIFEST_BYTES: usize = 64 * 1024;
const MAXIMUM_PACKAGE_BYTES: u64 = 128 * 1024 * 1024;
const MAXIMUM_EXPANDED_PACKAGE_BYTES: u64 = 1024 * 1024 * 1024;
const MAXIMUM_ARCHIVE_ENTRIES: usize = 25_000;
const MAXIMUM_ARCHIVE_PATH_BYTES: usize = 4 * 1024 * 1024;
const HTTP_TIMEOUT: Duration = Duration::from_secs(45);
const DESKTOP_VERSION: &str = env!("CARGO_PKG_VERSION");
const STAGING_DIRECTORY: &str = "updates";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseManifest {
    pub schema_version: u32,
    pub version: String,
    pub service_version: String,
    pub protocol_version: u32,
    pub database_schema_min: u32,
    pub database_schema_max: u32,
    pub channel: UpdateChannel,
    pub platform: String,
    pub architecture: String,
    pub package_url: String,
    pub package_bytes: u64,
    pub package_sha256: String,
    pub team_identifier: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedManifest {
    pub payload: String,
    pub signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseTrust {
    pub public_key_hex: String,
    pub team_identifier: String,
}

impl SignedManifest {
    pub fn verify(&self, trust: &ReleaseTrust) -> Result<ReleaseManifest, String> {
        verify_signed_manifest(self, trust)
    }
}

impl ReleaseManifest {
    pub fn validate_for_install(
        &self,
        channel: UpdateChannel,
        trust: &ReleaseTrust,
        installed_schema: u32,
    ) -> Result<(), String> {
        validate_manifest(self, channel, trust, installed_schema)
    }
}

pub fn verify_release_archive(
    package: &Path,
    signed_manifest: &SignedManifest,
    trust: &ReleaseTrust,
    channel: UpdateChannel,
    installed_schema: u32,
) -> Result<ReleaseManifest, String> {
    let manifest = signed_manifest.verify(trust)?;
    manifest.validate_for_install(channel, trust, installed_schema)?;
    verify_package(package, &manifest)?;
    validate_zip_entries(package)?;
    Ok(manifest)
}

impl ReleaseTrust {
    pub fn configured() -> Option<Self> {
        let public_key_hex = option_env!("DESKBOUND_RELEASE_PUBLIC_KEY")?;
        let team_identifier = option_env!("DESKBOUND_RELEASE_TEAM_ID")?;
        if public_key_hex.trim().is_empty() || team_identifier.trim().is_empty() {
            return None;
        }
        Some(Self {
            public_key_hex: public_key_hex.into(),
            team_identifier: team_identifier.into(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    NotConfigured,
    Idle,
    Checking,
    Available { version: String },
    Downloading { received: u64, total: u64 },
    Staged { version: String },
    Deferred { reason: String },
    Failed { message: String },
}

#[derive(Debug, Clone)]
pub struct StagedInstall {
    pub app_bundle: PathBuf,
    pub package: PathBuf,
    pub manifest: ReleaseManifest,
    pub signed_manifest: SignedManifest,
    pub trust: ReleaseTrust,
    pub data_directory: PathBuf,
}

#[derive(Clone)]
pub struct Updater {
    data_directory: PathBuf,
    trust: Option<ReleaseTrust>,
    state: Arc<Mutex<UpdaterState>>,
}

#[derive(Default)]
struct UpdaterState {
    status: Option<UpdateStatus>,
    candidate: Option<VerifiedRelease>,
    staged: Option<StagedInstall>,
}

#[derive(Clone)]
struct VerifiedRelease {
    signed_manifest: SignedManifest,
    manifest: ReleaseManifest,
    trust: ReleaseTrust,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct InstallDescriptor {
    installed_app: PathBuf,
    package: PathBuf,
    manifest: ReleaseManifest,
    signed_manifest: SignedManifest,
    trust: ReleaseTrust,
    data_directory: PathBuf,
    desktop_pid: u32,
}

impl Updater {
    pub fn new(data_directory: PathBuf) -> Self {
        let trust = ReleaseTrust::configured();
        let status = trust
            .as_ref()
            .map(|_| UpdateStatus::Idle)
            .unwrap_or(UpdateStatus::NotConfigured);
        Self {
            data_directory,
            trust,
            state: Arc::new(Mutex::new(UpdaterState {
                status: Some(status),
                ..Default::default()
            })),
        }
    }

    pub fn status(&self) -> UpdateStatus {
        self.state
            .lock()
            .map(|state| state.status.clone())
            .unwrap_or(Some(UpdateStatus::Failed {
                message: "Updater state is unavailable".into(),
            }))
            .unwrap_or(UpdateStatus::NotConfigured)
    }

    pub fn check(
        &self,
        manifest_url: String,
        channel: UpdateChannel,
        automatic_download: bool,
    ) -> Result<(), String> {
        if !cfg!(target_os = "macos") {
            return Err("Built-in updates are currently supported only on macOS".into());
        }
        let Some(trust) = self.trust.clone() else {
            self.set_status(UpdateStatus::NotConfigured)?;
            return Ok(());
        };
        let manifest_url = require_https_url(&manifest_url)?;
        {
            let mut state = self
                .state
                .lock()
                .map_err(|_| "Updater state is unavailable")?;
            if matches!(
                state.status.as_ref(),
                Some(UpdateStatus::Checking | UpdateStatus::Downloading { .. })
            ) {
                return Err("An update operation is already running".into());
            }
            state.status = Some(UpdateStatus::Checking);
        }
        let state = self.state.clone();
        let data_directory = self.data_directory.clone();
        std::thread::Builder::new()
            .name("deskbound-update-check".into())
            .spawn(move || {
                match discover_release(&manifest_url, channel, &trust, &data_directory) {
                    Ok(None) => set_status_shared(&state, UpdateStatus::Idle),
                    Ok(Some(release)) => {
                        if automatic_download {
                            set_candidate_and_status(
                                &state,
                                release.clone(),
                                UpdateStatus::Downloading {
                                    received: 0,
                                    total: release.manifest.package_bytes,
                                },
                            );
                            let _ = stage_release(&state, &data_directory, release);
                        } else {
                            set_candidate_and_status(
                                &state,
                                release.clone(),
                                UpdateStatus::Available {
                                    version: release.manifest.version,
                                },
                            );
                        }
                    }
                    Err(error) => {
                        set_status_shared(&state, UpdateStatus::Failed { message: error })
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn download(&self) -> Result<(), String> {
        let release = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| "Updater state is unavailable")?;
            if !matches!(state.status.as_ref(), Some(UpdateStatus::Available { .. })) {
                return Err("No available release is ready to download".into());
            }
            let release = state
                .candidate
                .clone()
                .ok_or("No verified release is available")?;
            state.status = Some(UpdateStatus::Downloading {
                received: 0,
                total: release.manifest.package_bytes,
            });
            release
        };
        let state = self.state.clone();
        let data_directory = self.data_directory.clone();
        std::thread::Builder::new()
            .name("deskbound-update-download".into())
            .spawn(move || {
                if let Err(error) = stage_release(&state, &data_directory, release) {
                    set_status_shared(&state, UpdateStatus::Failed { message: error });
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn staged_install(&self) -> Result<Option<StagedInstall>, String> {
        self.state
            .lock()
            .map(|state| state.staged.clone())
            .map_err(|_| "Updater state is unavailable".into())
    }

    pub fn defer_install(&self, reason: String) -> Result<(), String> {
        if reason.trim().is_empty() {
            return Err("A deferral reason is required".into());
        }
        self.set_status(UpdateStatus::Deferred { reason })
    }

    pub fn launch_install(&self, installed_app: &Path, desktop_pid: u32) -> Result<(), String> {
        let staged = self
            .staged_install()?
            .ok_or("No verified update is staged")?;
        if !installed_app.is_absolute() || !installed_app.is_dir() || desktop_pid == 0 {
            return Err("Invalid installed application or process identity".into());
        }
        let helper = std::env::current_exe()
            .map_err(|error| error.to_string())?
            .parent()
            .ok_or("Updater executable has no containing directory")?
            .join("deskbound-updater");
        if !helper.is_file() {
            return Err("The signed update helper is unavailable beside the desktop app".into());
        }
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let bundle = executable
            .ancestors()
            .find(|path| path.file_name().is_some_and(|name| name == "DeskBound.app"))
            .ok_or("Desktop executable is outside DeskBound.app")?;
        verify_signed_app(
            bundle,
            &self
                .trust
                .as_ref()
                .ok_or("Release trust is not configured")?
                .team_identifier,
        )?;
        fs::create_dir_all(&self.data_directory).map_err(|error| error.to_string())?;
        let descriptor_path = self
            .data_directory
            .join(format!("install-{}.json", uuid::Uuid::new_v4()));
        let descriptor = InstallDescriptor {
            installed_app: installed_app
                .canonicalize()
                .map_err(|error| error.to_string())?,
            package: staged.package,
            manifest: staged.manifest,
            signed_manifest: staged.signed_manifest,
            trust: staged.trust,
            data_directory: staged.data_directory,
            desktop_pid,
        };
        write_private_json(&descriptor_path, &descriptor)?;
        let child = Command::new(helper)
            .arg("--install-descriptor")
            .arg(&descriptor_path)
            .spawn();
        match child {
            Ok(_) => Ok(()),
            Err(error) => {
                let _ = fs::remove_file(descriptor_path);
                Err(error.to_string())
            }
        }
    }

    fn set_status(&self, status: UpdateStatus) -> Result<(), String> {
        set_status_shared(&self.state, status);
        Ok(())
    }
}

fn discover_release(
    manifest_url: &Url,
    channel: UpdateChannel,
    trust: &ReleaseTrust,
    data_directory: &Path,
) -> Result<Option<VerifiedRelease>, String> {
    let client = http_client()?;
    let response = client
        .get(manifest_url.clone())
        .send()
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())?;
    if response
        .content_length()
        .is_some_and(|length| length > MAXIMUM_MANIFEST_BYTES as u64)
    {
        return Err("Release manifest exceeds the 64 KiB limit".into());
    }
    let mut bytes = Vec::new();
    response
        .take(MAXIMUM_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > MAXIMUM_MANIFEST_BYTES {
        return Err("Release manifest exceeds the 64 KiB limit".into());
    }
    let signed_manifest: SignedManifest =
        serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    let manifest: ReleaseManifest = signed_manifest.verify(trust)?;
    let service = std::env::current_exe()
        .map_err(|error| error.to_string())?
        .parent()
        .ok_or("Updater executable has no containing directory")?
        .join("deskbound-service");
    let installed_schema = database_schema(&service, data_directory)?;
    manifest.validate_for_install(channel, trust, installed_schema)?;
    let current = semver::Version::parse(DESKTOP_VERSION).map_err(|error| error.to_string())?;
    let available = semver::Version::parse(&manifest.version).map_err(|error| error.to_string())?;
    if available <= current {
        return Ok(None);
    }
    require_https_url(&manifest.package_url)?;
    Ok(Some(VerifiedRelease {
        signed_manifest,
        manifest,
        trust: trust.clone(),
    }))
}

fn validate_manifest(
    manifest: &ReleaseManifest,
    channel: UpdateChannel,
    trust: &ReleaseTrust,
    installed_schema: u32,
) -> Result<(), String> {
    if manifest.schema_version != 1 {
        return Err("Unsupported release manifest version".into());
    }
    if manifest.protocol_version != PROTOCOL_VERSION {
        return Err("Release protocol version is incompatible".into());
    }
    if manifest.database_schema_min > installed_schema
        || manifest.database_schema_max < installed_schema
        || manifest.database_schema_min > manifest.database_schema_max
    {
        return Err("Release does not support the installed database schema".into());
    }
    if manifest.service_version != manifest.version {
        return Err("Desktop and service release versions do not match".into());
    }
    if manifest.package_bytes == 0 || manifest.package_bytes > MAXIMUM_PACKAGE_BYTES {
        return Err("Release package exceeds the 128 MiB limit".into());
    }
    if manifest.package_sha256.len() != 64
        || !manifest
            .package_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("Release package digest is invalid".into());
    }
    if manifest.team_identifier != trust.team_identifier || trust.team_identifier.is_empty() {
        return Err("Release signing team does not match the trusted team".into());
    }
    if manifest.channel != channel {
        return Err("Release belongs to a different update channel".into());
    }
    if manifest.platform != "macos" {
        return Err("Release platform is not supported on this system".into());
    }
    let architecture = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        _ => return Err("This processor architecture is not supported".into()),
    };
    if manifest.architecture != architecture {
        return Err("Release architecture does not match this system".into());
    }
    semver::Version::parse(&manifest.version).map_err(|error| error.to_string())?;
    semver::Version::parse(&manifest.service_version).map_err(|error| error.to_string())?;
    require_https_url(&manifest.package_url)?;
    Ok(())
}

fn verify_signed_manifest(
    signed_manifest: &SignedManifest,
    trust: &ReleaseTrust,
) -> Result<ReleaseManifest, String> {
    let key_bytes = decode_hex(&trust.public_key_hex)?;
    let key_bytes: [u8; 32] = key_bytes
        .try_into()
        .map_err(|_| "Release trust key must contain 32 bytes")?;
    let key = VerifyingKey::from_bytes(&key_bytes).map_err(|error| error.to_string())?;
    let signature_bytes = decode_hex(&signed_manifest.signature)?;
    let signature = Signature::from_slice(&signature_bytes).map_err(|error| error.to_string())?;
    key.verify(signed_manifest.payload.as_bytes(), &signature)
        .map_err(|_| "Release manifest signature is invalid")?;
    serde_json::from_str(&signed_manifest.payload).map_err(|error| error.to_string())
}

fn stage_release(
    state: &Arc<Mutex<UpdaterState>>,
    data_directory: &Path,
    release: VerifiedRelease,
) -> Result<(), String> {
    let result = download_and_stage(state, data_directory, &release);
    match result {
        Ok(staged) => {
            if let Ok(mut state) = state.lock() {
                state.staged = Some(staged.clone());
                state.status = Some(UpdateStatus::Staged {
                    version: staged.manifest.version,
                });
            }
            Ok(())
        }
        Err(error) => {
            set_status_shared(
                state,
                UpdateStatus::Failed {
                    message: error.clone(),
                },
            );
            Err(error)
        }
    }
}

pub fn run_update_helper(descriptor_path: &Path) -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("Update installation is supported only on macOS".into());
    }
    let descriptor: InstallDescriptor =
        serde_json::from_slice(&fs::read(descriptor_path).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
    let data_directory = descriptor
        .data_directory
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let descriptor_path = descriptor_path
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if descriptor_path.parent() != Some(data_directory.as_path()) {
        return Err("Install descriptor is outside the application data directory".into());
    }
    let result = run_update_helper_inner(&descriptor, &descriptor_path);
    if let Err(error) = &result {
        let _ = fs::write(data_directory.join("last-update-error.txt"), error);
        relaunch_if_stopped(&descriptor.installed_app);
    }
    result
}

fn run_update_helper_inner(
    descriptor: &InstallDescriptor,
    descriptor_path: &Path,
) -> Result<(), String> {
    let trusted = ReleaseTrust::configured().ok_or("Release trust is not configured")?;
    if descriptor.trust != trusted {
        return Err("Install descriptor does not use this helper's release trust root".into());
    }
    let verified_manifest = descriptor.signed_manifest.verify(&trusted)?;
    if verified_manifest != descriptor.manifest {
        return Err("Install descriptor manifest does not match its signed payload".into());
    }
    let current_version =
        semver::Version::parse(DESKTOP_VERSION).map_err(|error| error.to_string())?;
    let next_version =
        semver::Version::parse(&verified_manifest.version).map_err(|error| error.to_string())?;
    if next_version <= current_version {
        return Err("Update release is not newer than the installed desktop".into());
    }
    let installed_app = descriptor
        .installed_app
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if installed_app
        .file_name()
        .is_none_or(|name| name != "DeskBound.app")
    {
        return Err("Update target must be DeskBound.app".into());
    }
    verify_signed_app(&installed_app, &trusted.team_identifier)?;
    let data_directory = descriptor
        .data_directory
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let updates_directory = data_directory.join(STAGING_DIRECTORY);
    let package = descriptor
        .package
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !package.starts_with(&updates_directory) {
        return Err("Install package is outside the update staging directory".into());
    }
    wait_for_process_exit(
        descriptor.desktop_pid,
        "deskbound-desktop",
        Duration::from_secs(120),
    )?;
    let launch_record_path = data_directory.join("launch.json");
    let old_launch_record = if launch_record_path.exists() {
        Some(read_launch_record(&launch_record_path)?)
    } else {
        None
    };
    if let Some(record) = &old_launch_record {
        wait_for_process_exit(
            record.service_pid,
            "deskbound-service",
            Duration::from_secs(120),
        )?;
    }
    wait_for_service_shutdown(&data_directory, Duration::from_secs(30))?;
    let current_schema = database_schema(
        &installed_app.join("Contents/MacOS/deskbound-service"),
        &data_directory,
    )?;
    if current_schema != DATABASE_SCHEMA_VERSION {
        return Err(
            "Installed database schema is outside this updater's rollback compatibility".into(),
        );
    }
    verified_manifest.validate_for_install(verified_manifest.channel, &trusted, current_schema)?;
    verify_package(&package, &verified_manifest)?;
    let helper_stage = updates_directory.join(format!("install-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&helper_stage).map_err(|error| error.to_string())?;
    let prepared = (|| {
        validate_zip_entries(&package)?;
        require_success(
            Command::new("ditto")
                .args(["-x", "-k"])
                .arg(&package)
                .arg(&helper_stage),
            "Update archive extraction",
        )?;
        let candidate = helper_stage.join("DeskBound.app");
        verify_signed_app(&candidate, &trusted.team_identifier)?;
        let app_executable = candidate.join("Contents/MacOS/deskbound-desktop");
        if !app_executable.is_file() {
            return Err("Update bundle has no desktop executable".into());
        }
        Ok(candidate)
    })();
    let candidate = match prepared {
        Ok(candidate) => candidate,
        Err(error) => {
            let _ = fs::remove_dir_all(helper_stage);
            return Err(error);
        }
    };
    let parent = installed_app
        .parent()
        .ok_or("Installed app has no parent directory")?;
    let sibling_stage = parent.join(format!(".DeskBound.app.next-{}", uuid::Uuid::new_v4()));
    let backup_app = parent.join(format!(".DeskBound.app.previous-{}", uuid::Uuid::new_v4()));
    require_success(
        Command::new("ditto").arg(&candidate).arg(&sibling_stage),
        "Copy update to application volume",
    )?;
    verify_signed_app(&sibling_stage, &trusted.team_identifier)?;
    let database_backup =
        updates_directory.join(format!("database-rollback-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&database_backup).map_err(|error| error.to_string())?;
    backup_database(&data_directory, &database_backup)?;
    let validation_marker = data_directory.join("update-validation");
    fs::rename(&installed_app, &backup_app).map_err(|error| error.to_string())?;
    if let Err(error) = fs::rename(&sibling_stage, &installed_app) {
        let _ = fs::rename(&backup_app, &installed_app);
        return Err(error.to_string());
    }
    if let Err(error) = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&validation_marker)
    {
        let _ = fs::rename(&installed_app, &sibling_stage);
        let _ = fs::rename(&backup_app, &installed_app);
        return Err(error.to_string());
    }
    let launch_result = launch_and_check(
        &installed_app,
        &data_directory,
        old_launch_record.as_ref(),
        &verified_manifest,
    );
    if let Err(error) = launch_result {
        wait_for_service_shutdown(&data_directory, Duration::from_secs(30))?;
        let observed_schema = database_schema(
            &installed_app.join("Contents/MacOS/deskbound-service"),
            &data_directory,
        )
        .unwrap_or(u32::MAX);
        if observed_schema != current_schema {
            return Err(format!(
                "Update validation failed after a database schema change; recovery files remain at {} and {}: {error}",
                backup_app.display(),
                database_backup.display()
            ));
        }
        rollback_install(
            &installed_app,
            &backup_app,
            &database_backup,
            &data_directory,
            &error,
        )?;
        return Err(error);
    }
    fs::remove_file(&validation_marker).map_err(|error| error.to_string())?;
    let record = read_launch_record(&data_directory.join("launch.json"))?;
    if !matches!(
        service_command(
            &data_directory,
            &record,
            deskbound_protocol::application::Command::ReleaseUpdate
        )?,
        deskbound_protocol::application::Response::Accepted
    ) {
        return Err("Updated service did not release its update barrier".into());
    }
    let _ = fs::remove_dir_all(&backup_app);
    let _ = fs::remove_dir_all(&database_backup);
    let _ = fs::remove_dir_all(helper_stage);
    let _ = fs::remove_file(descriptor_path);
    Ok(())
}

fn verify_package(package: &Path, manifest: &ReleaseManifest) -> Result<(), String> {
    let mut file = File::open(package).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut length = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        length = length.saturating_add(count as u64);
        if length > MAXIMUM_PACKAGE_BYTES || length > manifest.package_bytes {
            return Err("Staged package exceeds its declared size".into());
        }
        hasher.update(&buffer[..count]);
    }
    if length != manifest.package_bytes
        || !format!("{:x}", hasher.finalize()).eq_ignore_ascii_case(&manifest.package_sha256)
    {
        return Err("Staged package failed size or digest verification".into());
    }
    Ok(())
}

fn database_schema(service: &Path, data_directory: &Path) -> Result<u32, String> {
    let output = Command::new(service)
        .args(["--database-schema", "--data-dir"])
        .arg(data_directory)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err("Service could not read the installed database schema".into());
    }
    let response: deskbound_protocol::application::Response =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    match response {
        deskbound_protocol::application::Response::ServiceInfo {
            database_schema, ..
        } => Ok(database_schema),
        _ => Err("Service returned an invalid database schema response".into()),
    }
}

fn backup_database(data_directory: &Path, backup_directory: &Path) -> Result<(), String> {
    for name in ["deskbound.sqlite", "deskbound.sqlite-wal"] {
        let source = data_directory.join(name);
        if source.exists() {
            fs::copy(&source, backup_directory.join(name)).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn restore_database(data_directory: &Path, backup_directory: &Path) -> Result<(), String> {
    for name in ["deskbound.sqlite", "deskbound.sqlite-wal"] {
        let destination = data_directory.join(name);
        let backup = backup_directory.join(name);
        if backup.exists() {
            fs::copy(backup, destination).map_err(|error| error.to_string())?;
        } else if destination.exists() {
            fs::remove_file(destination).map_err(|error| error.to_string())?;
        }
    }
    let shared_memory = data_directory.join("deskbound.sqlite-shm");
    if shared_memory.exists() {
        fs::remove_file(shared_memory).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn read_launch_record(
    path: &Path,
) -> Result<deskbound_protocol::application::LaunchRecord, String> {
    serde_json::from_slice(&fs::read(path).map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())
}

fn wait_for_process_exit(pid: u32, expected_name: &str, timeout: Duration) -> Result<(), String> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let output = Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "command="])
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() || output.stdout.is_empty() {
            return Ok(());
        }
        let command = String::from_utf8_lossy(&output.stdout);
        if !command.contains(expected_name) {
            return Err("A process ID was reused before the update could verify shutdown".into());
        }
        if std::time::Instant::now() >= deadline {
            return Err(format!("Waiting for {expected_name} to stop timed out"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn launch_and_check(
    installed_app: &Path,
    data_directory: &Path,
    old_record: Option<&deskbound_protocol::application::LaunchRecord>,
    manifest: &ReleaseManifest,
) -> Result<(), String> {
    let executable = installed_app.join("Contents/MacOS/deskbound-desktop");
    let mut child = Command::new(executable)
        .spawn()
        .map_err(|error| error.to_string())?;
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(record) = read_launch_record(&data_directory.join("launch.json")) {
            let new_instance = old_record.is_none_or(|old| old.instance_id != record.instance_id);
            if new_instance
                && record.data_dir == data_directory.to_string_lossy()
                && process_is_running(record.service_pid)?
            {
                match service_info(data_directory, &record) {
                    Ok((version, protocol_version, schema))
                        if version == manifest.service_version
                            && protocol_version == manifest.protocol_version
                            && schema >= manifest.database_schema_min
                            && schema <= manifest.database_schema_max =>
                    {
                        return Ok(());
                    }
                    Ok(_) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err("Updated service health response is incompatible".into());
                    }
                    Err(_) => {}
                }
            }
        }
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Err(format!(
                "Updated desktop exited during health check: {status}"
            ));
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Updated service did not publish a ready launch record".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn service_info(
    data_directory: &Path,
    record: &deskbound_protocol::application::LaunchRecord,
) -> Result<(String, u32, u32), String> {
    match service_command(
        data_directory,
        record,
        deskbound_protocol::application::Command::ServiceInfo,
    )? {
        deskbound_protocol::application::Response::ServiceInfo {
            version,
            protocol_version,
            database_schema,
        } => Ok((version, protocol_version, database_schema)),
        _ => Err("Service returned the wrong health response".into()),
    }
}

fn service_command(
    data_directory: &Path,
    record: &deskbound_protocol::application::LaunchRecord,
    command: deskbound_protocol::application::Command,
) -> Result<deskbound_protocol::application::Response, String> {
    use std::{net::TcpStream, time::Duration};
    use tungstenite::{Message, client::IntoClientRequest};

    let token =
        fs::read_to_string(data_directory.join("token")).map_err(|error| error.to_string())?;
    let mut endpoint = Url::parse(&record.endpoint).map_err(|_| "Invalid service endpoint")?;
    endpoint.set_path("/ws");
    endpoint.set_query(None);
    endpoint.set_fragment(None);
    endpoint
        .set_scheme("ws")
        .map_err(|_| "Invalid service endpoint scheme")?;
    let address = endpoint
        .socket_addrs(|| Some(80))
        .map_err(|_| "Cannot resolve local service")?
        .into_iter()
        .find(|address| address.ip().is_loopback())
        .ok_or("Service endpoint is not loopback")?;
    let stream = TcpStream::connect_timeout(&address, Duration::from_secs(1))
        .map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(1)))
        .map_err(|error| error.to_string())?;
    let mut request = endpoint
        .as_str()
        .into_client_request()
        .map_err(|_| "Invalid service WebSocket request")?;
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {}", token.trim())
            .parse()
            .map_err(|_| "Invalid service credential")?,
    );
    let (mut socket, _) =
        tungstenite::client(request, stream).map_err(|error| error.to_string())?;
    let request = deskbound_protocol::application::Request {
        command_id: uuid::Uuid::new_v4().to_string(),
        command,
    };
    socket
        .send(Message::Text(
            serde_json::to_string(&request)
                .map_err(|error| error.to_string())?
                .into(),
        ))
        .map_err(|error| error.to_string())?;
    for _ in 0..20 {
        match socket.read().map_err(|error| error.to_string())? {
            Message::Text(text) => {
                let frame: deskbound_protocol::application::ServerFrame =
                    serde_json::from_str(&text).map_err(|error| error.to_string())?;
                if let deskbound_protocol::application::ServerFrame::Reply { reply } = frame {
                    return reply.result.map_err(|error| error.message);
                }
            }
            Message::Ping(payload) => socket
                .send(Message::Pong(payload))
                .map_err(|error| error.to_string())?,
            Message::Close(_) => return Err("Updated service closed the health connection".into()),
            _ => {}
        }
    }
    Err("Updated service did not return health information".into())
}

fn wait_for_service_shutdown(data_directory: &Path, timeout: Duration) -> Result<(), String> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let output = Command::new("ps")
            .args(["-axo", "pid=,command="])
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err("Cannot inspect service process state".into());
        }
        let processes = String::from_utf8_lossy(&output.stdout);
        let has_service = processes.lines().any(|line| {
            line.contains("deskbound-service")
                && line.contains(&data_directory.to_string_lossy().to_string())
        });
        if !has_service {
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            return Err("The service did not stop before update installation".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn process_is_running(pid: u32) -> Result<bool, String> {
    let output = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
        .map_err(|error| error.to_string())?;
    Ok(output.status.success() && !output.stdout.is_empty())
}

fn rollback_install(
    installed_app: &Path,
    backup_app: &Path,
    database_backup: &Path,
    data_directory: &Path,
    failure: &str,
) -> Result<(), String> {
    if let Ok(record) = read_launch_record(&data_directory.join("launch.json")) {
        let _ = wait_for_process_exit(
            record.service_pid,
            "deskbound-service",
            Duration::from_secs(30),
        );
    }
    let _ = wait_for_service_shutdown(data_directory, Duration::from_secs(30));
    let failed_app = installed_app.with_extension("failed");
    let _ = fs::rename(installed_app, &failed_app);
    fs::rename(backup_app, installed_app).map_err(|error| error.to_string())?;
    restore_database(data_directory, database_backup)?;
    let _ = fs::remove_file(data_directory.join("update-validation"));
    let error_path = data_directory.join("last-update-error.txt");
    fs::write(&error_path, failure).map_err(|error| error.to_string())?;
    let _ = Command::new("open").arg(installed_app).spawn();
    let _ = fs::remove_dir_all(failed_app);
    let _ = fs::remove_dir_all(database_backup);
    Ok(())
}

fn relaunch_if_stopped(installed_app: &Path) {
    let executable = installed_app.join("Contents/MacOS/deskbound-desktop");
    let output = Command::new("ps").args(["-axo", "command="]).output();
    let running = output.is_ok_and(|output| {
        output.status.success()
            && String::from_utf8_lossy(&output.stdout)
                .contains(&executable.to_string_lossy().to_string())
    });
    if !running {
        let _ = Command::new("open").arg(installed_app).spawn();
    }
}

fn download_and_stage(
    state: &Arc<Mutex<UpdaterState>>,
    data_directory: &Path,
    release: &VerifiedRelease,
) -> Result<StagedInstall, String> {
    let package_url = require_https_url(&release.manifest.package_url)?;
    let stage_directory = data_directory.join(STAGING_DIRECTORY);
    fs::create_dir_all(&stage_directory).map_err(|error| error.to_string())?;
    for entry in fs::read_dir(&stage_directory).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "download")
        {
            fs::remove_file(path).map_err(|error| error.to_string())?;
        }
    }
    let package = stage_directory.join(format!("{}.zip", uuid::Uuid::new_v4()));
    let temporary = stage_directory.join(format!("{}.download", uuid::Uuid::new_v4()));
    let _temporary_file = TemporaryFile(temporary.clone());
    let mut response = http_client()?
        .get(package_url)
        .send()
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())?;
    if response
        .content_length()
        .is_some_and(|length| length != release.manifest.package_bytes)
    {
        return Err("Release package size does not match its manifest".into());
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut received = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = response
            .read(&mut buffer)
            .map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        received = received.saturating_add(count as u64);
        if received > release.manifest.package_bytes || received > MAXIMUM_PACKAGE_BYTES {
            return Err("Release package exceeded its declared size".into());
        }
        file.write_all(&buffer[..count])
            .map_err(|error| error.to_string())?;
        hasher.update(&buffer[..count]);
        set_status_shared(
            state,
            UpdateStatus::Downloading {
                received,
                total: release.manifest.package_bytes,
            },
        );
    }
    file.sync_all().map_err(|error| error.to_string())?;
    if received != release.manifest.package_bytes {
        return Err("Release package was incomplete".into());
    }
    let digest = format!("{:x}", hasher.finalize());
    if !digest.eq_ignore_ascii_case(&release.manifest.package_sha256) {
        return Err("Release package digest does not match its manifest".into());
    }
    fs::rename(&temporary, &package).map_err(|error| error.to_string())?;
    let unpacked_directory = stage_directory.join(format!("unpacked-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&unpacked_directory).map_err(|error| error.to_string())?;
    let result = (|| {
        validate_zip_entries(&package)?;
        require_success(
            Command::new("ditto")
                .args(["-x", "-k"])
                .arg(&package)
                .arg(&unpacked_directory),
            "Archive extraction",
        )?;
        let app_bundle = unpacked_directory.join("DeskBound.app");
        verify_signed_app(&app_bundle, &release.trust.team_identifier)?;
        Ok(StagedInstall {
            app_bundle,
            package: package.clone(),
            manifest: release.manifest.clone(),
            signed_manifest: release.signed_manifest.clone(),
            trust: release.trust.clone(),
            data_directory: data_directory.to_path_buf(),
        })
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&unpacked_directory);
        let _ = fs::remove_file(&package);
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn validate_zip_entries(package: &Path) -> Result<(), String> {
    let mut file = File::open(package).map_err(|error| error.to_string())?;
    let file_length = file.metadata().map_err(|error| error.to_string())?.len();
    let tail_length = file_length.min(65_557) as usize;
    let tail_start = file_length.saturating_sub(tail_length as u64);
    file.seek(SeekFrom::Start(tail_start))
        .map_err(|error| error.to_string())?;
    let mut tail = vec![0; tail_length];
    file.read_exact(&mut tail)
        .map_err(|error| error.to_string())?;
    let eocd_tail_offset = (0..=tail.len().saturating_sub(22))
        .rev()
        .find(|offset| tail.get(*offset..offset.saturating_add(4)) == Some(b"PK\x05\x06"))
        .ok_or("Archive has no ZIP directory")?;
    let eocd = tail_start.saturating_add(eocd_tail_offset as u64);
    let disk_number = read_u16(&mut file, eocd + 4)?;
    let central_disk = read_u16(&mut file, eocd + 6)?;
    let entries_on_disk = read_u16(&mut file, eocd + 8)?;
    let entry_count_value = read_u16(&mut file, eocd + 10)?;
    let comment_bytes = read_u16(&mut file, eocd + 20)? as u64;
    if disk_number != 0
        || central_disk != 0
        || entries_on_disk != entry_count_value
        || eocd.saturating_add(22).saturating_add(comment_bytes) != file_length
    {
        return Err("Archive spans multiple disks or has a malformed end record".into());
    }
    let entry_count = entry_count_value as usize;
    let directory_size = read_u32(&mut file, eocd + 12)? as u64;
    let directory_offset = read_u32(&mut file, eocd + 16)? as u64;
    if entry_count == u16::MAX as usize
        || entry_count > MAXIMUM_ARCHIVE_ENTRIES
        || directory_offset.saturating_add(directory_size) > eocd
    {
        return Err("Archive uses an unsupported ZIP layout".into());
    }
    let mut offset = directory_offset;
    let mut app_root_seen = false;
    let mut expanded_bytes = 0_u64;
    let mut archive_path_bytes = 0_usize;
    let mut names = std::collections::HashSet::new();
    let mut local_headers = std::collections::HashSet::new();
    for _ in 0..entry_count {
        file.seek(SeekFrom::Start(offset))
            .map_err(|error| error.to_string())?;
        let mut header = [0_u8; 46];
        file.read_exact(&mut header)
            .map_err(|_| "Archive has a truncated ZIP entry")?;
        if &header[..4] != b"PK\x01\x02" {
            return Err("Archive has a malformed ZIP entry".into());
        }
        let flags = u16::from_le_bytes([header[8], header[9]]);
        let method = u16::from_le_bytes([header[10], header[11]]);
        let compressed_bytes =
            u32::from_le_bytes([header[20], header[21], header[22], header[23]]) as u64;
        let uncompressed_bytes =
            u32::from_le_bytes([header[24], header[25], header[26], header[27]]) as u64;
        let name_length = u16::from_le_bytes([header[28], header[29]]) as usize;
        let extra_length = u16::from_le_bytes([header[30], header[31]]) as u64;
        let comment_length = u16::from_le_bytes([header[32], header[33]]) as u64;
        let attributes = u32::from_le_bytes([header[38], header[39], header[40], header[41]]);
        let local_offset =
            u32::from_le_bytes([header[42], header[43], header[44], header[45]]) as u64;
        if compressed_bytes == u32::MAX as u64
            || uncompressed_bytes == u32::MAX as u64
            || local_offset == u32::MAX as u64
        {
            return Err("ZIP64 entries are not supported".into());
        }
        let mut name_bytes = vec![0; name_length];
        file.read_exact(&mut name_bytes)
            .map_err(|_| "Archive entry name is truncated")?;
        let name =
            std::str::from_utf8(&name_bytes).map_err(|_| "Archive contains a non-UTF-8 path")?;
        archive_path_bytes = archive_path_bytes.saturating_add(name_length);
        if archive_path_bytes > MAXIMUM_ARCHIVE_PATH_BYTES {
            return Err("Archive contains too much path metadata".into());
        }
        if flags & 1 != 0
            || name.contains('\\')
            || name.contains('\0')
            || !names.insert(name.to_owned())
        {
            return Err("Archive contains an unsupported or encrypted entry".into());
        }
        let mut segments = name.split('/').peekable();
        let mut unsafe_segment = false;
        while let Some(segment) = segments.next() {
            let trailing_directory_separator =
                segment.is_empty() && segments.peek().is_none() && name.ends_with('/');
            if !trailing_directory_separator
                && (segment.is_empty() || segment == "." || segment == "..")
            {
                unsafe_segment = true;
                break;
            }
        }
        if unsafe_segment {
            return Err("Archive contains an unsafe path segment".into());
        }
        let path = Path::new(name);
        if path.is_absolute()
            || path.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::CurDir | Component::Prefix(_)
                )
            })
            || !matches!(
                path.components().next(),
                Some(Component::Normal(name)) if name == "DeskBound.app"
            )
        {
            return Err("Archive contains a path outside DeskBound.app".into());
        }
        let file_type = (attributes >> 16) & 0o170000;
        if file_type != 0 && file_type != 0o100000 && file_type != 0o040000 && file_type != 0o120000
        {
            return Err("Archive contains a link or special file".into());
        }
        if method != 0 && method != 8 {
            return Err("Archive uses an unsupported compression method".into());
        }
        expanded_bytes = expanded_bytes.saturating_add(uncompressed_bytes);
        if expanded_bytes > MAXIMUM_EXPANDED_PACKAGE_BYTES {
            return Err("Archive expands beyond the 1 GiB limit".into());
        }
        if local_offset >= directory_offset || !local_headers.insert(local_offset) {
            return Err("Archive entry has an invalid local header reference".into());
        }
        file.seek(SeekFrom::Start(local_offset))
            .map_err(|error| error.to_string())?;
        let mut local_header = [0_u8; 30];
        file.read_exact(&mut local_header)
            .map_err(|_| "Archive local header is truncated")?;
        let local_name_length = u16::from_le_bytes([local_header[26], local_header[27]]) as usize;
        let local_extra_length = u16::from_le_bytes([local_header[28], local_header[29]]) as u64;
        let data_offset = local_offset
            .saturating_add(30)
            .saturating_add(local_name_length as u64)
            .saturating_add(local_extra_length);
        if &local_header[..4] != b"PK\x03\x04"
            || u16::from_le_bytes([local_header[6], local_header[7]]) != flags
            || u16::from_le_bytes([local_header[8], local_header[9]]) != method
            || local_name_length != name_length
            || data_offset.saturating_add(compressed_bytes) > directory_offset
        {
            return Err("Archive local and central headers disagree".into());
        }
        let mut local_name = vec![0; local_name_length];
        file.read_exact(&mut local_name)
            .map_err(|_| "Archive local path is truncated")?;
        if local_name != name.as_bytes() {
            return Err("Archive local and central paths disagree".into());
        }
        if file_type == 0o120000 {
            let target = read_zip_symlink_target(package, name)?;
            if !symlink_target_stays_in_bundle(name, &target) {
                return Err("Archive symlink escapes DeskBound.app".into());
            }
        }
        app_root_seen = true;
        offset = offset
            .saturating_add(46)
            .saturating_add(name_length as u64)
            .saturating_add(extra_length)
            .saturating_add(comment_length);
    }
    if !app_root_seen || offset != directory_offset.saturating_add(directory_size) {
        return Err("Archive does not contain a valid application bundle".into());
    }
    Ok(())
}

fn read_zip_symlink_target(package: &Path, name: &str) -> Result<String, String> {
    if name
        .bytes()
        .any(|byte| matches!(byte, b'*' | b'?' | b'[' | b']'))
    {
        return Err("Archive symlink path uses unsupported wildcard characters".into());
    }
    let mut child = Command::new("unzip")
        .args(["-p"])
        .arg(package)
        .arg(name)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let mut target_bytes = Vec::new();
    let stdout = child
        .stdout
        .take()
        .ok_or("Archive reader has no output stream")?;
    stdout
        .take(4097)
        .read_to_end(&mut target_bytes)
        .map_err(|error| error.to_string())?;
    if target_bytes.len() > 4096 {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Archive symlink target is too long".into());
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    if !status.success() {
        return Err("Cannot read archive symlink target".into());
    }
    String::from_utf8(target_bytes).map_err(|_| "Archive symlink target is not UTF-8".into())
}

fn symlink_target_stays_in_bundle(link_path: &str, target: &str) -> bool {
    if target.is_empty()
        || target.starts_with('/')
        || target.contains('\\')
        || target.contains('\0')
    {
        return false;
    }
    let mut resolved = link_path
        .split('/')
        .take_while(|segment| !segment.is_empty())
        .collect::<Vec<_>>();
    resolved.pop();
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if resolved.len() <= 1 {
                    return false;
                }
                resolved.pop();
            }
            segment => resolved.push(segment),
        }
    }
    resolved.first() == Some(&"DeskBound.app")
}

fn verify_signed_app(bundle: &Path, team_identifier: &str) -> Result<(), String> {
    if !bundle.is_dir() {
        return Err("Release archive does not contain DeskBound.app".into());
    }
    require_success(
        Command::new("codesign")
            .args(["--verify", "--strict", "--deep"])
            .arg(bundle),
        "Code signature verification",
    )?;
    let display = Command::new("codesign")
        .args(["--display", "--verbose=4"])
        .arg(bundle)
        .output()
        .map_err(|error| error.to_string())?;
    if !display.status.success() {
        return Err("Cannot inspect application signing identity".into());
    }
    let details = format!(
        "{}{}",
        String::from_utf8_lossy(&display.stderr),
        String::from_utf8_lossy(&display.stdout)
    );
    let actual_team = details
        .lines()
        .find_map(|line| line.strip_prefix("TeamIdentifier="))
        .ok_or("Application signature has no team identifier")?;
    if actual_team != team_identifier {
        return Err("Application team identifier does not match the release trust root".into());
    }
    require_success(
        Command::new("spctl")
            .args(["--assess", "--type", "execute", "--verbose=4"])
            .arg(bundle),
        "Notarization assessment",
    )
}

fn require_https_url(value: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|_| "Invalid update URL")?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(
            "Update URLs must use HTTPS without credentials, query tokens, or fragments".into(),
        );
    }
    Ok(url)
}

fn http_client() -> Result<Client, String> {
    Client::builder()
        .redirect(Policy::none())
        .timeout(HTTP_TIMEOUT)
        .user_agent(concat!("DeskBound/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| error.to_string())
}

fn set_candidate_and_status(
    state: &Arc<Mutex<UpdaterState>>,
    release: VerifiedRelease,
    status: UpdateStatus,
) {
    if let Ok(mut state) = state.lock() {
        state.candidate = Some(release);
        state.status = Some(status);
    }
}

fn set_status_shared(state: &Arc<Mutex<UpdaterState>>, status: UpdateStatus) {
    if let Ok(mut state) = state.lock() {
        state.status = Some(status);
    }
}

fn read_u16(file: &mut File, offset: u64) -> Result<u16, String> {
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| error.to_string())?;
    let mut bytes = [0; 2];
    file.read_exact(&mut bytes)
        .map_err(|_| "Archive metadata is truncated")?;
    Ok(u16::from_le_bytes(bytes))
}

fn read_u32(file: &mut File, offset: u64) -> Result<u32, String> {
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| error.to_string())?;
    let mut bytes = [0; 4];
    file.read_exact(&mut bytes)
        .map_err(|_| "Archive metadata is truncated")?;
    Ok(u32::from_le_bytes(bytes))
}

struct TemporaryFile(PathBuf);

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn decode_hex(value: &str) -> Result<Vec<u8>, String> {
    if value.len() % 2 != 0 {
        return Err("Invalid hexadecimal value".into());
    }
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let high = hex_digit(pair[0])?;
            let low = hex_digit(pair[1])?;
            Ok(high * 16 + low)
        })
        .collect()
}

fn hex_digit(value: u8) -> Result<u8, String> {
    match value {
        b'0'..=b'9' => Ok(value - b'0'),
        b'a'..=b'f' => Ok(value - b'a' + 10),
        b'A'..=b'F' => Ok(value - b'A' + 10),
        _ => Err("Invalid hexadecimal value".into()),
    }
}

fn write_private_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let contents = serde_json::to_vec(value).map_err(|error| error.to_string())?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|error| error.to_string())?;
    file.write_all(&contents)
        .map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())
}

fn require_success(command: &mut Command, operation: &str) -> Result<(), String> {
    let output = command
        .output()
        .map_err(|error| format!("{operation}: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if detail.is_empty() {
            format!("{operation} failed")
        } else {
            format!("{operation} failed: {detail}")
        })
    }
}
