use deskbound_protocol::application::LaunchRecord;
use deskbound_service::{EncryptionKeys, Service, serve};
use std::{
    net::Ipv4Addr,
    path::PathBuf,
    process::ExitCode,
    time::{SystemTime, UNIX_EPOCH},
};

mod lifecycle;

use lifecycle::{
    LaunchRecordAssessment, LaunchRecordFile, StartupError, StartupSignal, probe_database_lock,
    probe_instance_lock,
};

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("deskbound-service: {}", error.detail());
            ExitCode::from(error.signal().exit_code())
        }
    }
}

async fn run() -> Result<(), StartupError> {
    let arguments: Vec<String> = std::env::args().collect();
    let value = |name: &str| {
        arguments
            .iter()
            .position(|argument| argument == name)
            .and_then(|index| arguments.get(index + 1))
    };
    let directory = value("--data-dir")
        .map(PathBuf::from)
        .ok_or_else(|| StartupError::new(StartupSignal::Configuration, "--data-dir is required"))?;
    if arguments
        .iter()
        .any(|argument| argument == "--database-schema")
    {
        let database = rusqlite::Connection::open_with_flags(
            directory.join("deskbound.sqlite"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(|error| StartupError::new(StartupSignal::Configuration, error.to_string()))?;
        let database_schema: u32 = database
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|error| StartupError::new(StartupSignal::Configuration, error.to_string()))?;
        let response = deskbound_protocol::application::Response::ServiceInfo {
            version: env!("CARGO_PKG_VERSION").into(),
            protocol_version: deskbound_protocol::PROTOCOL_VERSION,
            database_schema,
        };
        println!(
            "{}",
            serde_json::to_string(&response).map_err(|error| StartupError::new(
                StartupSignal::Configuration,
                error.to_string()
            ))?
        );
        return Ok(());
    }
    let port = value("--port")
        .map(|value| value.parse::<u16>())
        .transpose()
        .map_err(|error| {
            StartupError::new(
                StartupSignal::Configuration,
                format!("invalid --port: {error}"),
            )
        })?
        .unwrap_or(4379);
    let token = std::env::var("DESKBOUND_TOKEN").map_err(|_| {
        StartupError::new(StartupSignal::Configuration, "DESKBOUND_TOKEN is required")
    })?;

    let database_url = std::env::var("DATABASE_URL")
        .ok()
        .filter(|url| !url.is_empty());

    let encryption_keys = encryption_keys(database_url.is_some())?;

    probe_instance_lock(&directory)?;
    let service_directory = directory.clone();
    let service = tokio::task::spawn_blocking(move || {
        if let Some(url) = &database_url {
            probe_database_lock(url)?;
        }
        Service::open_with(&service_directory, token, database_url, encryption_keys).map_err(
            |error| {
                StartupError::new(
                    StartupSignal::IncompatibleService,
                    format!("service rejected startup: {error}"),
                )
            },
        )
    })
    .await
    .map_err(|error| {
        StartupError::new(
            StartupSignal::IncompatibleService,
            format!("service startup stopped: {error}"),
        )
    })??;
    let data_dir = directory.canonicalize().map_err(|error| {
        StartupError::new(
            StartupSignal::Configuration,
            format!("data directory cannot be resolved: {error}"),
        )
    })?;
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|error| {
            let signal = if error.kind() == std::io::ErrorKind::AddrInUse {
                StartupSignal::EndpointOccupied
            } else {
                StartupSignal::Configuration
            };
            StartupError::new(signal, format!("endpoint cannot be bound: {error}"))
        })?;
    let address = listener.local_addr().map_err(|error| {
        StartupError::new(
            StartupSignal::Configuration,
            format!("bound endpoint cannot be read: {error}"),
        )
    })?;

    let record_file = LaunchRecordFile::in_data_dir(&data_dir);
    let service_executable = std::env::current_exe().map_err(|error| {
        StartupError::new(
            StartupSignal::Configuration,
            format!("service executable cannot be resolved: {error}"),
        )
    })?;
    match record_file.assess(&service_executable) {
        LaunchRecordAssessment::Live(record) => {
            return Err(StartupError::new(
                StartupSignal::IncompatibleService,
                format!(
                    "instance {} served by process {} already owns this data directory",
                    record.instance_id, record.service_pid
                ),
            ));
        }
        LaunchRecordAssessment::Stale(_) => record_file.remove().map_err(|error| {
            StartupError::new(
                StartupSignal::Configuration,
                format!("stale launch record cannot be replaced: {error}"),
            )
        })?,
        LaunchRecordAssessment::Absent => {}
    }

    let record = LaunchRecord {
        instance_id: uuid::Uuid::new_v4().to_string(),
        endpoint: format!("http://{address}"),
        service_pid: std::process::id(),
        data_dir: data_dir.to_string_lossy().into_owned(),
        started_at_unix_seconds: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or_default(),
    };
    record_file.publish(&record).map_err(|error| {
        StartupError::new(
            StartupSignal::Configuration,
            format!("launch record cannot be published: {error}"),
        )
    })?;
    println!("DeskBound service ready at {}", record.endpoint);

    let served = serve(listener, service).await;
    if let Err(error) = record_file.remove_if_owned_by(record.service_pid) {
        eprintln!("deskbound-service: launch record cleanup failed: {error}");
    }
    served.map_err(|error| {
        StartupError::new(
            StartupSignal::IncompatibleService,
            format!("service stopped with an error: {error}"),
        )
    })
}

fn encryption_keys(shared_database: bool) -> Result<EncryptionKeys, StartupError> {
    let variable = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let keys = match variable("DESKBOUND_ENCRYPTION_KEY") {
        Some(current) => EncryptionKeys::Provided {
            current,
            previous: variable("DESKBOUND_PREVIOUS_ENCRYPTION_KEY"),
        },
        None if shared_database => {
            return Err(StartupError::new(
                StartupSignal::Configuration,
                "DESKBOUND_ENCRYPTION_KEY is required with DATABASE_URL",
            ));
        }
        None => EncryptionKeys::DataDirectoryFile,
    };
    keys.check()
        .map_err(|error| StartupError::new(StartupSignal::Configuration, error))?;
    Ok(keys)
}
