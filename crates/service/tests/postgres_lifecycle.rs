use deskbound_protocol::application::{Command, Reply, Request, Response};
use reqwest::Client;
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command as ProcessCommand, Output, Stdio},
    sync::mpsc,
    time::Duration,
};

const TOKEN: &str = "postgres-lifecycle-admin-token";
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

struct TemporaryDatabase {
    admin_url: String,
    name: String,
    url: String,
}

impl TemporaryDatabase {
    fn create() -> Result<Option<Self>, String> {
        let Ok(admin_url) = std::env::var("DESKBOUND_TEST_DATABASE_URL") else {
            println!("skipped: DESKBOUND_TEST_DATABASE_URL is not set");
            return Ok(None);
        };
        let name = format!("deskbound_test_{}", uuid::Uuid::new_v4().simple());
        let mut client = postgres::Client::connect(&admin_url, postgres::NoTls)
            .map_err(|error| error.to_string())?;
        client
            .batch_execute(&format!("CREATE DATABASE {name}"))
            .map_err(|error| error.to_string())?;
        let base = admin_url
            .rsplit_once('/')
            .map_or(admin_url.as_str(), |(base, _)| base);
        let url = format!("{base}/{name}");
        Ok(Some(Self {
            admin_url,
            name,
            url,
        }))
    }
}

impl Drop for TemporaryDatabase {
    fn drop(&mut self) {
        if let Ok(mut client) = postgres::Client::connect(&self.admin_url, postgres::NoTls) {
            let _ = client.batch_execute(&format!(
                "DROP DATABASE IF EXISTS {} WITH (FORCE)",
                self.name
            ));
        }
    }
}

fn service_command(data_dir: &Path, database_url: &str) -> ProcessCommand {
    let mut command = ProcessCommand::new(env!("CARGO_BIN_EXE_deskbound-service"));
    command
        .arg("--data-dir")
        .arg(data_dir)
        .arg("--port")
        .arg("0")
        .env("DESKBOUND_TOKEN", TOKEN)
        .env("DATABASE_URL", database_url);
    command
}

struct ServiceProcess {
    child: Child,
    endpoint: String,
}

impl ServiceProcess {
    fn start(data_dir: &Path, database_url: &str) -> Result<Self, String> {
        let stderr_path = data_dir.join("service.stderr");
        let stderr = std::fs::File::create(&stderr_path).map_err(|error| error.to_string())?;
        let mut child = service_command(data_dir, database_url)
            .stdout(Stdio::piped())
            .stderr(Stdio::from(stderr))
            .spawn()
            .map_err(|error| error.to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or("Service stdout was not captured")?;
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let ready = BufReader::new(stdout)
                .lines()
                .map_while(Result::ok)
                .find(|line| line.contains("DeskBound service ready at"));
            let _ = sender.send(ready);
        });
        let ready = receiver.recv_timeout(WAIT_LIMIT).ok().flatten();
        let Some(ready) = ready else {
            let _ = child.kill();
            let _ = child.wait();
            let diagnostics = std::fs::read_to_string(&stderr_path).unwrap_or_default();
            return Err(format!("Service did not report readiness: {diagnostics}"));
        };
        let endpoint = ready
            .split(" at ")
            .nth(1)
            .ok_or("Service readiness line lacked an endpoint")?
            .trim()
            .to_owned();
        Ok(Self { child, endpoint })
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

fn run_to_exit(data_dir: &Path, database_url: &str) -> Result<Output, String> {
    let mut child = service_command(data_dir, database_url)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let deadline = std::time::Instant::now() + WAIT_LIMIT;
    while child
        .try_wait()
        .map_err(|error| error.to_string())?
        .is_none()
    {
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            return Err("Service did not exit".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.wait_with_output().map_err(|error| error.to_string())
}

async fn rpc(client: &Client, endpoint: &str, command: Command) -> Result<Response, String> {
    let request = Request {
        command_id: uuid::Uuid::new_v4().to_string(),
        command,
    };
    let reply = client
        .post(format!("{endpoint}/rpc"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .timeout(Duration::from_secs(10))
        .json(&request)
        .send()
        .await
        .map_err(|error| error.to_string())?
        .json::<Reply>()
        .await
        .map_err(|error| error.to_string())?;
    reply.result.map_err(|error| error.message)
}

#[test]
fn second_service_on_same_database_is_instance_locked() -> TestResult {
    let Some(database) = TemporaryDatabase::create()? else {
        return Ok(());
    };
    let first_directory = TemporaryDirectory::new("postgres-lock-first")?;
    let second_directory = TemporaryDirectory::new("postgres-lock-second")?;
    let first = ServiceProcess::start(&first_directory.path, &database.url)?;
    let output = run_to_exit(&second_directory.path, &database.url)?;
    assert_eq!(
        output.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    first.stop()?;
    Ok(())
}

#[test]
fn unreachable_database_is_a_configuration_failure() -> TestResult {
    let directory = TemporaryDirectory::new("postgres-unreachable")?;
    let output = run_to_exit(&directory.path, "postgres://u:secret-xyz@127.0.0.1:1/x")?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(!stderr.contains("secret-xyz"), "{stderr}");
    Ok(())
}

#[test]
fn postgres_service_survives_restart() -> TestResult {
    let Some(database) = TemporaryDatabase::create()? else {
        return Ok(());
    };
    tokio::runtime::Runtime::new()?.block_on(async {
        let directory = TemporaryDirectory::new("postgres-restart")?;
        let client = Client::new();
        let service = ServiceProcess::start(&directory.path, &database.url)?;
        let Response::Snapshot { snapshot } =
            rpc(&client, &service.endpoint, Command::Snapshot).await?
        else {
            return Err("Expected a snapshot".into());
        };
        let mut configuration = snapshot
            .agents
            .into_iter()
            .find(|agent| agent.id == "planner")
            .ok_or("Planner is not seeded")?;
        configuration.name = "Planner kept in PostgreSQL".into();
        rpc(
            &client,
            &service.endpoint,
            Command::ConfigureAgent { configuration },
        )
        .await?;
        service.stop()?;

        let restarted = ServiceProcess::start(&directory.path, &database.url)?;
        let Response::Snapshot { snapshot } =
            rpc(&client, &restarted.endpoint, Command::Snapshot).await?
        else {
            return Err("Expected a snapshot".into());
        };
        assert!(
            snapshot
                .agents
                .iter()
                .any(|agent| agent.name == "Planner kept in PostgreSQL")
        );
        restarted.stop()?;
        Ok(())
    })
}
