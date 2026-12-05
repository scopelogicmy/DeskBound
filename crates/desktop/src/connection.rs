use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tungstenite::{Message, WebSocket, client::IntoClientRequest};

use deskbound_protocol::application::{Command, Request, Response, ServerFrame};

pub(crate) struct Connection {
    commands: Option<SyncSender<(String, Command)>>,
    results: Receiver<Result<Response, String>>,
    worker: Option<JoinHandle<()>>,
    next_id: AtomicU64,
    prefix: String,
    stopped: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
}

impl Connection {
    pub(crate) fn start(url: String, token: String) -> Self {
        let (command_tx, command_rx) = mpsc::sync_channel::<(String, Command)>(256);
        let (result_tx, result_rx) = mpsc::sync_channel::<Result<Response, String>>(256);
        let stopped = Arc::new(AtomicBool::new(false));
        let worker_stopped = stopped.clone();
        let connected = Arc::new(AtomicBool::new(false));
        let worker_connected = connected.clone();
        let worker = thread::spawn(move || {
            while !worker_stopped.load(Ordering::Relaxed) {
                let result = connect_socket(&url, &token).and_then(|mut socket| {
                    worker_connected.store(true, Ordering::Release);
                    let result =
                        serve_socket(&mut socket, &command_rx, &result_tx, &worker_stopped);
                    worker_connected.store(false, Ordering::Release);
                    result
                });
                worker_connected.store(false, Ordering::Release);
                if let Err(error) = result {
                    if result_tx.send(Err(error)).is_err() {
                        break;
                    }
                }
                for _ in 0..20 {
                    if worker_stopped.load(Ordering::Relaxed) {
                        return;
                    }
                    match command_rx.recv_timeout(Duration::from_millis(50)) {
                        Ok(_) => {
                            if result_tx
                                .send(Err("Service disconnected; command was not sent".into()))
                                .is_err()
                            {
                                return;
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
            }
        });
        Self {
            stopped,
            connected,
            commands: Some(command_tx),
            results: result_rx,
            worker: Some(worker),
            next_id: AtomicU64::new(1),
            prefix: format!("{}-{:?}", std::process::id(), std::time::SystemTime::now()),
        }
    }

    pub(crate) fn send(&self, command: Command) -> Result<String, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed).to_string();
        let command_id = format!("{}-{id}", self.prefix);
        self.commands
            .as_ref()
            .ok_or("connection closed")?
            .try_send((command_id.clone(), command))
            .map_err(|error| match error {
                TrySendError::Full(_) => "connection command queue is full".to_string(),
                TrySendError::Disconnected(_) => "connection worker stopped".to_string(),
            })?;
        Ok(command_id)
    }

    pub(crate) fn drain(&mut self) -> Vec<Result<Response, String>> {
        let mut output = Vec::with_capacity(64);
        for _ in 0..64 {
            match self.results.try_recv() {
                Ok(result) => output.push(result),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        output
    }

    pub(crate) fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        self.commands.take();
        self.worker.take();
    }
}

fn connect_socket(url: &str, token: &str) -> Result<WebSocket<TcpStream>, String> {
    let mut endpoint = reqwest::Url::parse(url).map_err(|_| "Invalid service URL")?;
    if endpoint.scheme() != "http" {
        return Err("Service requires a loopback HTTP URL".into());
    }
    endpoint.set_path("/ws");
    endpoint.set_query(None);
    endpoint.set_fragment(None);
    endpoint
        .set_scheme("ws")
        .map_err(|_| "Invalid service scheme")?;
    let addresses = endpoint
        .socket_addrs(|| Some(80))
        .map_err(|_| "Cannot resolve service address")?;
    let address = addresses
        .into_iter()
        .find(|address| address.ip().is_loopback())
        .ok_or("Service address must be loopback")?;
    let stream = TcpStream::connect_timeout(&address, Duration::from_secs(1))
        .map_err(|_| "Cannot connect to service")?;
    stream
        .set_read_timeout(Some(Duration::from_secs(1)))
        .map_err(|_| "Cannot set read timeout")?;
    stream
        .set_write_timeout(Some(Duration::from_secs(1)))
        .map_err(|_| "Cannot set write timeout")?;
    let mut request = endpoint
        .as_str()
        .into_client_request()
        .map_err(|_| "Invalid WebSocket request")?;
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {token}")
            .parse()
            .map_err(|_| "Invalid service credential")?,
    );
    let (socket, _) =
        tungstenite::client(request, stream).map_err(|_| "Service WebSocket handshake failed")?;
    socket
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(50)))
        .map_err(|_| "Cannot set socket read timeout")?;
    Ok(socket)
}

fn write_request(socket: &mut WebSocket<TcpStream>, request: &Request) -> Result<(), String> {
    let encoded = serde_json::to_string(request).map_err(|_| "Cannot encode command")?;
    socket
        .send(Message::Text(encoded.into()))
        .map_err(|_| "Service command send failed; outcome unknown".into())
}

fn serve_socket(
    socket: &mut WebSocket<TcpStream>,
    commands: &Receiver<(String, Command)>,
    results: &SyncSender<Result<Response, String>>,
    stopped: &AtomicBool,
) -> Result<(), String> {
    let mut snapshot_pending = false;
    let mut snapshot_dirty = true;
    let mut next_snapshot = 0_u64;
    let mut snapshot_id = String::new();
    while !stopped.load(Ordering::Relaxed) {
        for _ in 0..32 {
            match commands.try_recv() {
                Ok((command_id, command)) => write_request(
                    socket,
                    &Request {
                        command_id,
                        command,
                    },
                )?,
                Err(TryRecvError::Disconnected) => return Ok(()),
                Err(TryRecvError::Empty) => break,
            }
        }
        if snapshot_dirty && !snapshot_pending {
            next_snapshot += 1;
            snapshot_id = format!("desktop-snapshot-{next_snapshot}");
            write_request(
                socket,
                &Request {
                    command_id: snapshot_id.clone(),
                    command: Command::Snapshot,
                },
            )?;
            snapshot_pending = true;
            snapshot_dirty = false;
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                let frame = serde_json::from_str::<ServerFrame>(&text)
                    .map_err(|_| "Invalid service frame")?;
                match frame {
                    ServerFrame::Changed { .. } => snapshot_dirty = true,
                    ServerFrame::Reply { reply } => {
                        if reply.command_id == snapshot_id {
                            snapshot_pending = false;
                        }
                        let response = reply
                            .result
                            .map_err(|error| format!("{}: {}", error.code, error.message));
                        results
                            .send(response)
                            .map_err(|_| "Desktop result receiver closed")?;
                    }
                }
            }
            Ok(Message::Close(_)) => {
                return Err("Service connection closed; pending command outcomes unknown".into());
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => {
                return Err("Service connection lost; pending command outcomes unknown".into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use deskbound_protocol::application::Reply;
    use std::net::TcpListener;

    #[test]
    fn authenticated_socket_refreshes_on_push_and_reconnects_without_idle_polling()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}", listener.local_addr()?);
        let (ready_tx, ready_rx) = mpsc::channel();
        let server = thread::spawn(
            move || -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
                for attempt in 0..2 {
                    let (stream, _) = listener.accept()?;
                    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
                    let mut socket = tungstenite::accept_hdr(
                        stream,
                        |request: &tungstenite::handshake::server::Request, response| {
                            assert_eq!(request.uri().path(), "/ws");
                            assert_eq!(request.headers()["authorization"], "Bearer test-secret");
                            Ok(response)
                        },
                    )?;
                    let request: Request = serde_json::from_str(socket.read()?.to_text()?)?;
                    assert!(matches!(request.command, Command::Snapshot));
                    let frame = ServerFrame::Reply {
                        reply: Box::new(Reply {
                            command_id: request.command_id,
                            result: Ok(Response::Accepted),
                        }),
                    };
                    socket.send(Message::Text(serde_json::to_string(&frame)?.into()))?;
                    if attempt == 0 {
                        socket
                            .get_mut()
                            .set_read_timeout(Some(Duration::from_millis(700)))?;
                        assert!(
                            matches!(socket.read(), Err(tungstenite::Error::Io(error)) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut))
                        );
                        let changed = ServerFrame::Changed { sequence: 1 };
                        socket.send(Message::Text(serde_json::to_string(&changed)?.into()))?;
                        socket
                            .get_mut()
                            .set_read_timeout(Some(Duration::from_secs(2)))?;
                        let request: Request = serde_json::from_str(socket.read()?.to_text()?)?;
                        assert!(matches!(request.command, Command::Snapshot));
                        socket.close(None)?;
                    }
                }
                ready_tx.send(())?;
                Ok(())
            },
        );
        let connection = Connection::start(url, "test-secret".into());
        let connection_deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !connection.is_connected() && std::time::Instant::now() < connection_deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(connection.is_connected());
        ready_rx.recv_timeout(Duration::from_secs(6))?;
        let disconnect_deadline = std::time::Instant::now() + Duration::from_secs(2);
        while connection.is_connected() && std::time::Instant::now() < disconnect_deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!connection.is_connected());
        let started = std::time::Instant::now();
        drop(connection);
        assert!(started.elapsed() < Duration::from_millis(100));
        server.join().map_err(|_| "Socket server panicked")??;
        Ok(())
    }
    #[test]
    fn slow_consumer_receives_more_replies_than_queue_capacity()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}", listener.local_addr()?);
        let (sent_tx, sent_rx) = mpsc::channel();
        let server = thread::spawn(
            move || -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
                let (stream, _) = listener.accept()?;
                stream.set_read_timeout(Some(Duration::from_secs(2)))?;
                stream.set_write_timeout(Some(Duration::from_secs(2)))?;
                let mut socket = tungstenite::accept(stream)?;
                socket.read()?;
                for index in 0..300 {
                    let frame = ServerFrame::Reply {
                        reply: Box::new(Reply {
                            command_id: format!("reply-{index}"),
                            result: Ok(Response::Accepted),
                        }),
                    };
                    socket.send(Message::Text(serde_json::to_string(&frame)?.into()))?;
                }
                sent_tx.send(())?;
                Ok(())
            },
        );
        let connection = Connection::start(url, "fixture-token".into());
        sent_rx.recv_timeout(Duration::from_secs(3))?;
        thread::sleep(Duration::from_millis(100));
        for _ in 0..300 {
            assert!(matches!(
                connection.results.recv_timeout(Duration::from_secs(3))?,
                Ok(Response::Accepted)
            ));
        }
        drop(connection);
        server.join().map_err(|_| "Socket server panicked")??;
        Ok(())
    }
}
