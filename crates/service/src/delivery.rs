use crate::Service;
use deskbound_protocol::application::{Command, Response, Snapshot};
use rusqlite::Connection;
use std::sync::Arc;

pub(crate) fn task_finished(
    _database: &Connection,
    _snapshot: &mut Snapshot,
    _task_id: &str,
) -> Result<(), String> {
    Ok(())
}

pub(crate) fn mutate(
    _database: &Connection,
    _snapshot: &mut Snapshot,
    _command: Command,
) -> Result<Response, String> {
    Err("Delivery commands are not implemented".into())
}

pub(crate) fn run_pending(_service: &Arc<Service>, _admin: &str) -> Result<(), String> {
    let _ = &crate::workspaces::integration::integrate;
    let _: Option<crate::workspaces::integration::IntegratedCandidate> = None;
    Ok(())
}
