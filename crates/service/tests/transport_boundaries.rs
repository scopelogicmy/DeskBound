use deskbound_protocol::{AgentRole, application::*};
use deskbound_service::{Failure, Service, serve};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

const TOKEN: &str = "deskbound-transport-admin-token-at-least-24";
const IO_TIMEOUT: Duration = Duration::from_secs(3);

struct Project(PathBuf);

impl Project {
    fn new() -> Result<Self, Failure> {
        let path =
            std::env::temp_dir().join(format!("deskbound-transport-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct RunningService {
    address: std::net::SocketAddr,
    service: Arc<Service>,
    task: tokio::task::JoinHandle<Result<(), Failure>>,
}

impl RunningService {
    async fn new(project: &Project) -> Result<Self, Failure> {
        let service = Service::open(project.path(), TOKEN.into())?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let task = tokio::spawn(serve(listener, service.clone()));
        Ok(Self {
            address,
            service,
            task,
        })
    }
}

impl Drop for RunningService {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn send_request(
    address: std::net::SocketAddr,
    body: &[u8],
    credential: &str,
) -> Result<String, Failure> {
    let mut stream = timeout(IO_TIMEOUT, TcpStream::connect(address)).await??;
    let headers = format!(
        "POST /rpc HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {credential}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    timeout(IO_TIMEOUT, stream.write_all(headers.as_bytes())).await??;
    timeout(IO_TIMEOUT, stream.write_all(body)).await??;
    let mut response = Vec::new();
    timeout(IO_TIMEOUT, stream.read_to_end(&mut response)).await??;
    Ok(String::from_utf8(response)?)
}

fn status(response: &str) -> Result<u16, Failure> {
    let line = response.lines().next().ok_or("Missing HTTP status")?;
    Ok(line
        .split_whitespace()
        .nth(1)
        .ok_or("Missing HTTP status code")?
        .parse()?)
}

fn configure_request(configuration: AgentConfiguration) -> Result<Vec<u8>, Failure> {
    Ok(serde_json::to_vec(&Request {
        command_id: uuid::Uuid::new_v4().to_string(),
        command: Command::ConfigureAgent { configuration },
    })?)
}

fn agent(id: &str, instructions: &str) -> AgentConfiguration {
    AgentConfiguration {
        id: id.into(),
        name: "Boundary test agent".into(),
        role: AgentRole::Builder,
        runtime: RuntimeKind::Simulated,
        model: "fixture".into(),
        instructions: instructions.into(),
        skills: Vec::new(),
        allow_edits: true,
        allow_shell: false,
        require_approval: false,
        model_endpoint_id: None,
    }
}

#[tokio::test]
async fn malformed_json_and_invalid_command_types_do_not_mutate_and_service_recovers()
-> Result<(), Failure> {
    let project = Project::new()?;
    let server = RunningService::new(&project).await?;
    let initial = server.service.snapshot()?;
    let malformed = send_request(
        server.address,
        br#"{"command_id":"broken","command": "#,
        TOKEN,
    )
    .await?;
    assert_eq!(status(&malformed)?, 400);
    let invalid_types = send_request(
        server.address,
        br#"{"command_id":7,"command":{"type":"configure_agent","configuration":{}}}"#,
        TOKEN,
    )
    .await?;
    assert_eq!(status(&invalid_types)?, 422);
    assert_eq!(server.service.snapshot()?, initial);

    let valid = configure_request(agent("after-errors", "valid"))?;
    let response = send_request(server.address, &valid, TOKEN).await?;
    assert_eq!(status(&response)?, 200);
    assert_eq!(
        server.service.snapshot()?.agents.len(),
        initial.agents.len() + 1
    );
    Ok(())
}

#[tokio::test]
async fn bad_credentials_and_invalid_payloads_never_mutate_service_state() -> Result<(), Failure> {
    let project = Project::new()?;
    let server = RunningService::new(&project).await?;
    let initial = server.service.snapshot()?;
    let bad_credentials = configure_request(agent("unauthorized", "no"))?;
    let response = send_request(server.address, &bad_credentials, "incorrect-credential").await?;
    assert_eq!(status(&response)?, 200);
    let body = response
        .split_once("\r\n\r\n")
        .ok_or("Missing HTTP body")?
        .1;
    let reply: Reply = serde_json::from_str(body)?;
    assert!(reply.result.is_err());

    let invalid_payload = configure_request(agent("", "invalid id"))?;
    let response = send_request(server.address, &invalid_payload, TOKEN).await?;
    let body = response
        .split_once("\r\n\r\n")
        .ok_or("Missing HTTP body")?
        .1;
    let reply: Reply = serde_json::from_str(body)?;
    assert!(reply.result.is_err());
    assert_eq!(server.service.snapshot()?, initial);

    let valid = configure_request(agent("usable", "ready"))?;
    assert_eq!(
        status(&send_request(server.address, &valid, TOKEN).await?)?,
        200
    );
    assert_eq!(
        server.service.snapshot()?.agents.len(),
        initial.agents.len() + 1
    );
    Ok(())
}

#[tokio::test]
async fn fragmented_unicode_configure_mutates_only_after_complete_body() -> Result<(), Failure> {
    let project = Project::new()?;
    let server = RunningService::new(&project).await?;
    let initial = server.service.snapshot()?;
    let body = configure_request(agent("unicode-agent", "Configure 雪 and café safely"))?;
    let marker = "雪".as_bytes();
    let marker_start = body
        .windows(marker.len())
        .position(|window| window == marker)
        .ok_or("Unicode marker missing")?;
    let split = marker_start + 1;
    let mut stream = timeout(IO_TIMEOUT, TcpStream::connect(server.address)).await??;
    let headers = format!(
        "POST /rpc HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        server.address,
        TOKEN,
        body.len()
    );
    timeout(IO_TIMEOUT, stream.write_all(headers.as_bytes())).await??;
    timeout(IO_TIMEOUT, stream.write_all(&body[..split])).await??;
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert_eq!(server.service.snapshot()?, initial);

    timeout(IO_TIMEOUT, stream.write_all(&body[split..])).await??;
    let mut response = Vec::new();
    timeout(IO_TIMEOUT, stream.read_to_end(&mut response)).await??;
    let response = String::from_utf8(response)?;
    assert_eq!(status(&response)?, 200);
    let agents = server.service.snapshot()?.agents;
    assert_eq!(agents.len(), initial.agents.len() + 1);
    let configured = agents
        .iter()
        .find(|agent| agent.id == "unicode-agent")
        .ok_or("Configured Unicode agent missing")?;
    assert_eq!(configured.instructions, "Configure 雪 and café safely");
    Ok(())
}
