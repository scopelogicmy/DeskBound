use crate::state::{Lifecycle, Network, Office, UpdateService};
use bevy::prelude::*;
use deskbound_desktop::{lifecycle::CloseOutcome, updater::UpdateStatus};
use deskbound_protocol::{
    application::{ActiveWorkClose, Command, Reply, Request, Response, ServiceOwnership},
    settings::{SettingsCommand, SettingsScope},
};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};

#[derive(Resource)]
pub(crate) struct UpdateRuntime {
    endpoint: String,
    token: String,
    enabled: bool,
    next_check: Instant,
    settings_requested: bool,
    settings_revision: String,
    install_result: Option<Mutex<mpsc::Receiver<Result<(), String>>>>,
}

impl UpdateRuntime {
    pub(crate) fn new(endpoint: String, token: String, enabled: bool) -> Self {
        Self {
            endpoint,
            token,
            enabled,
            next_check: Instant::now(),
            settings_requested: false,
            settings_revision: String::new(),
            install_result: None,
        }
    }
}

pub(crate) fn maintain_updates(
    mut runtime: ResMut<UpdateRuntime>,
    updates: Res<UpdateService>,
    lifecycle: Res<Lifecycle>,
    network: Res<Network>,
    mut office: ResMut<Office>,
    mut exit: EventWriter<AppExit>,
) {
    if let Some(receiver) = &runtime.install_result {
        let result = receiver
            .lock()
            .ok()
            .and_then(|receiver| match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Update installer stopped unexpectedly".into()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            });
        if let Some(result) = result {
            runtime.install_result = None;
            match result {
                Ok(()) => {
                    exit.write(AppExit::Success);
                }
                Err(error) => {
                    office.update_installing = false;
                    office.update_deferred = true;
                    office.error = format!("Update deferred: {error}");
                }
            }
        }
        return;
    }
    if !runtime.enabled || office.update_installing {
        return;
    }
    if office.settings_document.is_none() && !runtime.settings_requested && office.connected {
        if network
            .send(Command::Settings {
                command: SettingsCommand::Read {
                    scope: SettingsScope::Global,
                },
            })
            .is_ok()
        {
            runtime.settings_requested = true;
        }
        return;
    }
    let Some(document) = office.settings_document.as_ref() else {
        return;
    };
    let settings = document.effective.clone();
    if runtime.settings_revision != document.revision {
        runtime.settings_revision = document.revision.clone();
        runtime.next_check = Instant::now();
    }
    if runtime.next_check <= Instant::now() {
        runtime.next_check = Instant::now() + Duration::from_secs(3600);
        if let Some(feed) = settings.release_feed.clone() {
            if !matches!(
                updates.0.status(),
                UpdateStatus::NotConfigured
                    | UpdateStatus::Checking
                    | UpdateStatus::Downloading { .. }
                    | UpdateStatus::Staged { .. }
            ) {
                if let Err(error) =
                    updates
                        .0
                        .check(feed, settings.update_channel, settings.automatic_downloads)
                {
                    office.status = format!("Update check unavailable: {error}");
                }
            }
        }
    }
    if !matches!(updates.0.status(), UpdateStatus::Staged { .. }) {
        return;
    }
    if !(office.update_restart_requested
        || (settings.automatic_safe_restart && !office.update_deferred))
    {
        return;
    }
    if office.settings_dirty || profile_or_document_dirty(&office) {
        office.status =
            "Update downloaded. Save or discard configuration edits before restarting.".into();
        return;
    }
    if office
        .snapshot
        .tasks
        .iter()
        .any(|task| !task.state.is_terminal())
        || !office.snapshot.approvals.is_empty()
    {
        office.status =
            "Update downloaded. Restart will wait for active work and approvals.".into();
        return;
    }
    if !office.workflow.chief_message.trim().is_empty()
        || office.workflow.chief_submission_pending
        || office.workflow.objective_pending
        || office.pending_note.is_some()
    {
        office.status =
            "Update downloaded. Finish or save the current request before restarting.".into();
        return;
    }
    let installed_app = match installed_bundle() {
        Ok(bundle) => bundle,
        Err(error) => {
            office.update_deferred = true;
            office.error = error;
            return;
        }
    };
    office.update_restart_requested = false;
    office.update_installing = true;
    office.status = "Preparing verified update and saving the workspace…".into();
    let updater = updates.0.clone();
    let controller = lifecycle.0.clone();
    let endpoint = runtime.endpoint.clone();
    let token = runtime.token.clone();
    let (sender, receiver) = mpsc::sync_channel(1);
    runtime.install_result = Some(Mutex::new(receiver));
    std::thread::spawn(move || {
        let result = (|| {
            let mut controller = controller
                .lock()
                .map_err(|_| "Service lifecycle is unavailable")?;
            if !controller
                .instance()
                .is_some_and(|instance| instance.ownership == ServiceOwnership::Owned)
            {
                return Err("Close attached DeskBound windows and update from the window that owns the service".into());
            }
            rpc(&endpoint, &token, Command::PrepareUpdate)?;
            let closed = controller
                .close(ActiveWorkClose::CancelAndQuit)
                .map_err(|error| error.detail().to_owned());
            if let Err(error) = closed {
                let _ = rpc(&endpoint, &token, Command::ReleaseUpdate);
                return Err(error);
            }
            if !matches!(closed, Ok(CloseOutcome::Quit { stopped_owned_service: true, ref unresolved }) if !unresolved.is_active())
            {
                let _ = controller.start();
                return Err("The service could not reach a safe stopped state".into());
            }
            if let Err(error) = updater.launch_install(&installed_app, std::process::id()) {
                let _ = controller.start();
                return Err(error);
            }
            Ok(())
        })();
        let _ = sender.send(result);
    });
}

fn profile_or_document_dirty(office: &Office) -> bool {
    let profile_dirty = office.configuration.as_ref().is_some_and(|configuration| {
        office
            .snapshot
            .agents
            .iter()
            .find(|agent| agent.id == configuration.id)
            != Some(configuration)
    });
    let document_dirty = office.document.as_ref().is_some_and(|document| {
        format!("{:x}", Sha256::digest(document.text.as_bytes())) != document.hash
    });
    profile_dirty || document_dirty
}

fn installed_bundle() -> Result<PathBuf, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let bundle = executable
        .ancestors()
        .find(|path| path.file_name().is_some_and(|name| name == "DeskBound.app"))
        .ok_or("Automatic installation is available only from a packaged DeskBound.app")?;
    if !bundle.is_dir() {
        return Err("Installed bundle is unavailable".into());
    }
    Ok(bundle.to_path_buf())
}

fn rpc(endpoint: &str, token: &str, command: Command) -> Result<Response, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|error| error.to_string())?;
    let response = client
        .post(format!("{}/rpc", endpoint.trim_end_matches('/')))
        .bearer_auth(token)
        .json(&Request {
            command_id: uuid::Uuid::new_v4().to_string(),
            command,
        })
        .send()
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())?;
    let reply: Reply = response.json().map_err(|error| error.to_string())?;
    reply.result.map_err(|error| error.message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_development_executable_is_not_an_installable_bundle() {
        assert!(installed_bundle().is_err());
    }
}
