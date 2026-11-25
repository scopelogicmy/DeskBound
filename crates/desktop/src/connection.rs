use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use deskbound_protocol::application::{Command, Reply, Request, Response};

pub(crate) struct Connection {
    commands: Option<SyncSender<(String, Command)>>,
    results: Receiver<Result<Response, String>>,
    worker: Option<JoinHandle<()>>,
    next_id: AtomicU64,
    prefix: String,
}

impl Connection {
    pub(crate) fn start(url: String, token: String) -> Self {
        let (command_tx, command_rx) = mpsc::sync_channel::<(String, Command)>(256);
        let (result_tx, result_rx) = mpsc::sync_channel::<Result<Response, String>>(256);
        let worker = thread::spawn(move || {
            let client = match reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
            {
                Ok(client) => client,
                Err(error) => {
                    let _ = result_tx.try_send(Err(error.to_string()));
                    return;
                }
            };
            loop {
                let (id, command) = match command_rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(command) => command,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        (format!("auto-{}", 0), Command::Snapshot)
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let request = Request {
                    command_id: id,
                    command,
                };
                let result = client
                    .post(format!("{}/rpc", url.trim_end_matches('/')))
                    .bearer_auth(&token)
                    .json(&request)
                    .send()
                    .and_then(reqwest::blocking::Response::error_for_status)
                    .and_then(|response| response.json::<Reply>())
                    .map_err(|error| error.to_string())
                    .and_then(|reply| {
                        reply
                            .result
                            .map_err(|error| format!("{}: {}", error.code, error.message))
                    });
                let _ = result_tx.try_send(result);
            }
        });
        Self {
            commands: Some(command_tx),
            results: result_rx,
            worker: Some(worker),
            next_id: AtomicU64::new(1),
            prefix: format!("{}-{:?}", std::process::id(), std::time::SystemTime::now()),
        }
    }

    pub(crate) fn send(&self, command: Command) -> Result<(), String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed).to_string();
        self.commands
            .as_ref()
            .ok_or("connection closed")?
            .try_send((format!("{}-{id}", self.prefix), command))
            .map_err(|error| match error {
                TrySendError::Full(_) => "connection command queue is full".to_string(),
                TrySendError::Disconnected(_) => "connection worker stopped".to_string(),
            })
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
        self.worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.commands.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
