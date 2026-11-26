#[path = "../src/connection.rs"]
mod connection;

use connection::Connection;
use deskbound_protocol::application::*;
use std::net::TcpStream;
use std::time::{Duration, Instant};
use tungstenite::client::IntoClientRequest;

const TIMEOUT: Duration = Duration::from_secs(30);

#[test]
#[ignore = "run scripts/check_desktop_transport.py to provide a real service process"]
fn desktop_connection_verifies_authenticated_service_restart() -> Result<(), String> {
    let service_url = std::env::var("DESKBOUND_TEST_URL")
        .map_err(|_| "transport fixture URL is missing".to_owned())?;
    let service_token = std::env::var("DESKBOUND_TEST_TOKEN")
        .map_err(|_| "transport fixture credential is missing".to_owned())?;
    let control_directory = std::env::var("DESKBOUND_TEST_CONTROL")
        .map_err(|_| "transport fixture control directory is missing".to_owned())?;
    let control_directory = std::path::PathBuf::from(control_directory);
    verify_websocket_snapshot(&service_url, &service_token)?;
    let mut desktop = Connection::start(service_url.clone(), service_token.clone());

    let initial = await_snapshot(&mut desktop, |snapshot| {
        snapshot.agents.iter().any(|agent| agent.id == "builder")
    })?;
    let mut builder = initial
        .agents
        .iter()
        .find(|agent| agent.id == "builder")
        .cloned()
        .ok_or("initial snapshot did not contain builder")?;
    builder.name = "transport verification builder".to_owned();
    desktop
        .send(Command::ConfigureAgent {
            configuration: builder,
        })
        .map_err(|_| "desktop could not queue agent configuration".to_owned())?;
    await_configuration(&mut desktop)?;
    if !desktop.is_connected() {
        return Err("Authenticated socket was not connected".into());
    }
    desktop.send(Command::ResolveApproval {
        approval_id: "missing-approval".into(),
        allow: false,
    })?;
    await_error(&mut desktop)?;
    if !desktop.is_connected() {
        return Err("A rejected command disconnected a healthy socket".into());
    }
    desktop.send(Command::Snapshot)?;
    await_snapshot(&mut desktop, |snapshot| {
        snapshot
            .agents
            .iter()
            .any(|agent| agent.name == "transport verification builder")
    })?;

    let mut unauthorized = Connection::start(service_url, "invalid-transport-token".to_owned());
    await_error(&mut unauthorized)?;
    drop(unauthorized);

    std::fs::write(control_directory.join("restart.request"), "restart")
        .map_err(|_| "could not request service restart".to_owned())?;
    await_error(&mut desktop)?;
    await_file(&control_directory.join("restart.ready"))?;

    let recovered = await_snapshot(&mut desktop, |snapshot| {
        snapshot
            .agents
            .iter()
            .any(|agent| agent.name == "transport verification builder")
    })?;
    let persisted_builder = recovered
        .agents
        .iter()
        .find(|agent| agent.id == "builder")
        .ok_or("recovered snapshot did not contain builder")?;
    if persisted_builder.name != "transport verification builder" {
        return Err("configured agent did not survive service restart".to_owned());
    }
    Ok(())
}

fn verify_websocket_snapshot(service_url: &str, service_token: &str) -> Result<(), String> {
    let mut endpoint = reqwest::Url::parse(service_url).map_err(|_| "invalid fixture URL")?;
    endpoint.set_path("/ws");
    endpoint
        .set_scheme("ws")
        .map_err(|_| "invalid fixture WebSocket URL")?;
    let address = endpoint
        .socket_addrs(|| Some(80))
        .map_err(|_| "fixture address resolution failed")?
        .into_iter()
        .next()
        .ok_or("fixture address was unavailable")?;
    let stream = TcpStream::connect_timeout(&address, Duration::from_secs(1))
        .map_err(|_| "fixture WebSocket connection failed")?;
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .map_err(|_| "fixture WebSocket timeout setup failed")?;
    let mut request = endpoint
        .as_str()
        .into_client_request()
        .map_err(|_| "fixture WebSocket request failed")?;
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {service_token}")
            .parse()
            .map_err(|_| "fixture credential header failed")?,
    );
    let (mut socket, _) =
        tungstenite::client(request, stream).map_err(|_| "fixture WebSocket handshake failed")?;
    let request = Request {
        command_id: "direct-fixture-snapshot".to_owned(),
        command: Command::Snapshot,
    };
    socket
        .send(tungstenite::Message::Text(
            serde_json::to_string(&request)
                .map_err(|_| "fixture snapshot encoding failed")?
                .into(),
        ))
        .map_err(|_| "fixture snapshot send failed")?;
    let frame: ServerFrame = serde_json::from_str(
        socket
            .read()
            .map_err(|_| "fixture WebSocket response failed")?
            .to_text()
            .map_err(|_| "fixture WebSocket response was not text")?,
    )
    .map_err(|_| "fixture WebSocket response frame was invalid")?;
    if !matches!(
        frame,
        ServerFrame::Reply {
            reply: Reply {
                result: Ok(Response::Snapshot { .. }),
                ..
            }
        }
    ) {
        return Err("fixture WebSocket did not return a snapshot".to_owned());
    }
    Ok(())
}

fn await_snapshot(
    connection: &mut Connection,
    matches: impl Fn(&Snapshot) -> bool,
) -> Result<Snapshot, String> {
    let deadline = Instant::now() + TIMEOUT;
    let mut last_error = None;
    while Instant::now() < deadline {
        for result in connection.drain() {
            match result {
                Ok(Response::Snapshot { snapshot }) if matches(&snapshot) => {
                    return Ok(snapshot);
                }
                Err(error) => last_error = Some(error),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err(format!(
        "timed out waiting for matching service snapshot; last connection error: {}",
        last_error.unwrap_or_else(|| "none".to_owned())
    ))
}

fn await_configuration(connection: &mut Connection) -> Result<(), String> {
    let deadline = Instant::now() + TIMEOUT;
    let mut acknowledged = false;
    let mut updated = false;
    while Instant::now() < deadline {
        for result in connection.drain() {
            match result? {
                Response::Accepted => acknowledged = true,
                Response::Snapshot { snapshot } => {
                    updated |= snapshot
                        .agents
                        .iter()
                        .any(|agent| agent.name == "transport verification builder");
                }
                _ => {}
            }
        }
        if acknowledged && updated {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err(format!(
        "Configuration verification timed out; acknowledged={acknowledged}, updated={updated}"
    ))
}

fn await_error(connection: &mut Connection) -> Result<(), String> {
    let deadline = Instant::now() + TIMEOUT;
    while Instant::now() < deadline {
        if connection.drain().iter().any(Result::is_err) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err("timed out waiting for service connection loss".to_owned())
}

fn await_file(path: &std::path::Path) -> Result<(), String> {
    let deadline = Instant::now() + TIMEOUT;
    while Instant::now() < deadline {
        if path.exists() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err("timed out waiting for restarted service".to_owned())
}
