use crate::Service;
use deskbound_protocol::application::{Command, Response};
use std::path::Path;

pub(crate) fn execute(service: &Service, command: &Command) -> Result<Response, String> {
    let _ = (service, command);
    Err("Verification is not implemented".into())
}

pub(crate) fn reconcile(data_dir: &Path) -> Result<(), String> {
    let _ = data_dir;
    Ok(())
}
