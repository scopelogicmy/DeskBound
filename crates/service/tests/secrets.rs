use deskbound_protocol::application::{Command, Reply, Request, Response, SecretValue};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command as ProcessCommand, Output, Stdio},
    time::{Duration, Instant},
};

const TOKEN: &str = "secrets-integration-admin-token";
const SECRET_VALUE: &str = "sk-deskbound-leak-probe-7f3c9a1e";
const WAIT_LIMIT: Duration = Duration::from_secs(20);

type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

struct TemporaryDirectory {
    path: PathBuf,
}

impl TemporaryDirectory {
    fn new(label: &str) -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("deskbound-{label}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        Ok(Self { path })
    }
}

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn service_command(data_dir: &Path) -> ProcessCommand {
    let mut command = ProcessCommand::new(env!("CARGO_BIN_EXE_deskbound-service"));
    command
        .arg("--data-dir")
        .arg(data_dir)
        .arg("--port")
        .arg("0")
        .env("DESKBOUND_TOKEN", TOKEN)
        .env_remove("DATABASE_URL")
        .env_remove("DESKBOUND_ENCRYPTION_KEY")
        .env_remove("DESKBOUND_PREVIOUS_ENCRYPTION_KEY");
    command
}

struct ServiceProcess {
    child: Child,
    endpoint: String,
}

impl ServiceProcess {
    fn start(data_dir: &Path, logs: &Path, label: &str) -> Result<Self, String> {
        let stdout_path = logs.join(format!("{label}.stdout"));
        let stdout = std::fs::File::create(&stdout_path).map_err(|error| error.to_string())?;
        let stderr = std::fs::File::create(logs.join(format!("{label}.stderr")))
            .map_err(|error| error.to_string())?;
        let mut child = service_command(data_dir)
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr))
            .spawn()
            .map_err(|error| error.to_string())?;
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            let written = std::fs::read_to_string(&stdout_path).unwrap_or_default();
            if let Some(endpoint) = written
                .lines()
                .find_map(|line| line.split("DeskBound service ready at ").nth(1))
            {
                let endpoint = endpoint.trim().to_owned();
                return Ok(Self { child, endpoint });
            }
            if Instant::now() >= deadline
                || child
                    .try_wait()
                    .map_err(|error| error.to_string())?
                    .is_some()
            {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Service did not report readiness".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn stop(mut self) -> Result<(), String> {
        self.child.kill().map_err(|error| error.to_string())?;
        self.child.wait().map_err(|error| error.to_string())?;
        Ok(())
    }
}

impl Drop for ServiceProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn rpc(endpoint: &str, token: &str, command: Command) -> Result<(String, Reply), String> {
    let request = Request {
        command_id: uuid::Uuid::new_v4().to_string(),
        command,
    };
    let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
    runtime.block_on(async {
        let body = reqwest::Client::new()
            .post(format!("{endpoint}/rpc"))
            .header("authorization", format!("Bearer {token}"))
            .timeout(Duration::from_secs(10))
            .json(&request)
            .send()
            .await
            .map_err(|error| error.to_string())?
            .text()
            .await
            .map_err(|error| error.to_string())?;
        let reply = serde_json::from_str(&body).map_err(|error| error.to_string())?;
        Ok((body, reply))
    })
}

fn files_containing(directory: &Path, needle: &[u8]) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(directory).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.is_dir() {
            found.extend(files_containing(&path, needle)?);
        } else {
            let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
            if bytes.windows(needle.len()).any(|window| window == needle) {
                found.push(path);
            }
        }
    }
    Ok(found)
}

fn run_to_exit(command: &mut ProcessCommand) -> Result<Output, String> {
    let mut child = command
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let deadline = Instant::now() + WAIT_LIMIT;
    while child
        .try_wait()
        .map_err(|error| error.to_string())?
        .is_none()
    {
        if Instant::now() >= deadline {
            let _ = child.kill();
            return Err("Service did not exit".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.wait_with_output().map_err(|error| error.to_string())
}

#[test]
fn secret_value_never_leaves_the_service() -> TestResult {
    let data = TemporaryDirectory::new("secrets-data")?;
    let logs = TemporaryDirectory::new("secrets-logs")?;
    let service = ServiceProcess::start(&data.path, &logs.path, "first")?;
    let mut bodies = Vec::new();
    let (body, reply) = rpc(
        &service.endpoint,
        TOKEN,
        Command::SetSecret {
            name: "provider.openai".into(),
            value: SecretValue::new(SECRET_VALUE),
        },
    )?;
    bodies.push(body);
    let Ok(Response::Secret { secret }) = reply.result else {
        return Err("SetSecret did not report the secret status".into());
    };
    assert_eq!(secret.hint.as_deref(), Some("9a1e"));
    for command in [Command::ListSecrets, Command::Snapshot] {
        bodies.push(rpc(&service.endpoint, TOKEN, command)?.0);
    }
    service.stop()?;

    let restarted = ServiceProcess::start(&data.path, &logs.path, "second")?;
    let (body, reply) = rpc(&restarted.endpoint, TOKEN, Command::ListSecrets)?;
    bodies.push(body);
    let Ok(Response::Secrets { secrets }) = reply.result else {
        return Err("ListSecrets failed after restart".into());
    };
    assert_eq!(secrets.len(), 1);
    assert!(secrets[0].configured);
    restarted.stop()?;

    assert!(
        !files_containing(&data.path, b"provider.openai")?.is_empty(),
        "the scan did not reach the stored secret row"
    );
    for body in &bodies {
        assert!(!body.contains(SECRET_VALUE), "{body}");
    }
    assert_eq!(
        files_containing(&data.path, SECRET_VALUE.as_bytes())?,
        Vec::<PathBuf>::new()
    );
    assert_eq!(
        files_containing(&logs.path, SECRET_VALUE.as_bytes())?,
        Vec::<PathBuf>::new()
    );
    Ok(())
}

#[test]
fn non_admin_credential_cannot_manage_secrets() -> TestResult {
    let data = TemporaryDirectory::new("secrets-scope-data")?;
    let logs = TemporaryDirectory::new("secrets-scope-logs")?;
    let service = ServiceProcess::start(&data.path, &logs.path, "service")?;
    let commands = [
        Command::SetSecret {
            name: "provider.openai".into(),
            value: SecretValue::new(SECRET_VALUE),
        },
        Command::ListSecrets,
        Command::RotateSecrets,
        Command::ClearSecret {
            name: "provider.openai".into(),
        },
    ];
    for command in commands {
        let (_, reply) = rpc(
            &service.endpoint,
            "not-the-admin-credential-at-all",
            command,
        )?;
        assert!(reply.result.is_err());
    }
    let (_, reply) = rpc(&service.endpoint, TOKEN, Command::ListSecrets)?;
    let Ok(Response::Secrets { secrets }) = reply.result else {
        return Err("ListSecrets failed".into());
    };
    assert!(secrets.is_empty());
    service.stop()?;
    Ok(())
}

#[test]
fn missing_or_malformed_key_is_a_configuration_failure() -> TestResult {
    let data = TemporaryDirectory::new("secrets-key-data")?;
    let missing = run_to_exit(
        service_command(&data.path).env("DATABASE_URL", "postgres://u:p@127.0.0.1:1/x"),
    )?;
    let stderr = String::from_utf8_lossy(&missing.stderr);
    assert_eq!(missing.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("DESKBOUND_ENCRYPTION_KEY"), "{stderr}");

    let malformed_key = "malformed-key-material";
    let malformed =
        run_to_exit(service_command(&data.path).env("DESKBOUND_ENCRYPTION_KEY", malformed_key))?;
    let stderr = String::from_utf8_lossy(&malformed.stderr);
    assert_eq!(malformed.status.code(), Some(2), "{stderr}");
    assert!(!stderr.contains(malformed_key), "{stderr}");
    Ok(())
}

#[test]
fn restart_with_a_different_key_is_refused() -> TestResult {
    let data = TemporaryDirectory::new("secrets-wrong-key-data")?;
    let logs = TemporaryDirectory::new("secrets-wrong-key-logs")?;
    let service = ServiceProcess::start(&data.path, &logs.path, "service")?;
    rpc(
        &service.endpoint,
        TOKEN,
        Command::SetSecret {
            name: "provider.openai".into(),
            value: SecretValue::new(SECRET_VALUE),
        },
    )?;
    service.stop()?;
    let other_key = "MTExMTExMTExMTExMTExMTExMTExMTExMTExMTExMTE=";
    let refused =
        run_to_exit(service_command(&data.path).env("DESKBOUND_ENCRYPTION_KEY", other_key))?;
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert_ne!(refused.status.code(), Some(0), "{stderr}");
    assert!(stderr.contains("not configured"), "{stderr}");
    Ok(())
}
