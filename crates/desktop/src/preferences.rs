use crate::state::{Office, ThreadDraft, WorkspaceView};
use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{self, SyncSender, TrySendError};

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct SavedWorkspace {
    project: String,
    recent_projects: Vec<String>,
    selected_task: Option<String>,
    selected_agent: String,
    task_title: String,
    work_view: bool,
    ui_scale: f32,
    reduced_motion: bool,
    thread_drafts: BTreeMap<String, ThreadDraft>,
}

impl SavedWorkspace {
    fn capture(office: &Office) -> Self {
        let mut thread_drafts = office.thread_drafts.clone();
        if let Some(thread) = &office.draft_thread {
            thread_drafts.insert(
                thread.clone(),
                ThreadDraft {
                    message: office.composer.clone(),
                    follow_up: office.continuation_title.clone(),
                    base_revision: office.continuation_base.clone(),
                },
            );
        }
        thread_drafts.retain(|_, draft| {
            !draft.message.is_empty()
                || !draft.follow_up.is_empty()
                || !draft.base_revision.is_empty()
        });
        Self {
            project: office.project.clone(),
            recent_projects: office.recent_projects.clone(),
            selected_task: office.selected_task.clone(),
            selected_agent: office.selected_agent.clone(),
            task_title: office.task_title.clone(),
            work_view: office.workspace_view == WorkspaceView::Work,
            ui_scale: office.ui_scale,
            reduced_motion: office.reduced_motion,
            thread_drafts,
        }
    }

    fn restore(self, office: &mut Office) {
        office.project = self.project;
        office.recent_projects = self.recent_projects;
        office.selected_task = self.selected_task;
        if !self.selected_agent.is_empty() {
            office.selected_agent = self.selected_agent;
        }
        office.task_title = self.task_title;
        office.workspace_view = if self.work_view {
            WorkspaceView::Work
        } else {
            WorkspaceView::Office
        };
        office.ui_scale = if (1. ..=1.5).contains(&self.ui_scale) {
            self.ui_scale
        } else {
            1.
        };
        office.reduced_motion = self.reduced_motion;
        office.thread_drafts = self.thread_drafts;
    }
}

#[derive(Resource)]
pub(crate) struct WorkspacePersistence {
    sender: Option<SyncSender<SavedWorkspace>>,
    errors: Mutex<mpsc::Receiver<String>>,
    saved: SavedWorkspace,
    latest: SavedWorkspace,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl WorkspacePersistence {
    pub(crate) fn start(path: Option<PathBuf>, office: &mut Office) -> Self {
        let (error_sender, errors) = mpsc::sync_channel(1);
        let mut worker = None;
        let sender = path.map(|path| {
            match fs::read(&path) {
                Ok(bytes) => match serde_json::from_slice::<SavedWorkspace>(&bytes) {
                    Ok(saved) => saved.restore(office),
                    Err(error) => {
                        office.error = format!("Saved workspace could not be read: {error}")
                    }
                },
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => office.error = format!("Saved workspace could not be read: {error}"),
            }
            let (sender, receiver) = mpsc::sync_channel::<SavedWorkspace>(1);
            worker = Some(std::thread::spawn(move || {
                while let Ok(mut saved) = receiver.recv() {
                    while let Ok(newer) = receiver.try_recv() {
                        saved = newer;
                    }
                    if let Err(error) = save_workspace(&path, &saved) {
                        let _ =
                            error_sender.try_send(format!("Workspace could not be saved: {error}"));
                    }
                }
            }));
            sender
        });
        Self {
            sender,
            errors: Mutex::new(errors),
            saved: SavedWorkspace::capture(office),
            latest: SavedWorkspace::capture(office),
            worker,
        }
    }
}

impl Drop for WorkspacePersistence {
    fn drop(&mut self) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(self.latest.clone());
            drop(sender);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn save_workspace(path: &Path, saved: &SavedWorkspace) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec(saved)?;
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)?
    };
    #[cfg(not(unix))]
    let file = fs::File::create(&temporary)?;
    use std::io::Write;
    let mut file = file;
    file.write_all(&bytes)?;
    file.sync_all()?;
    fs::rename(temporary, path)
}

pub(crate) fn reconcile_draft(mut office: ResMut<Office>) {
    office.reconcile_draft();
}

pub(crate) fn persist_workspace(
    mut persistence: ResMut<WorkspacePersistence>,
    mut office: ResMut<Office>,
) {
    if let Ok(errors) = persistence.errors.lock() {
        if let Ok(error) = errors.try_recv() {
            office.error = error;
        }
    }
    let saved = SavedWorkspace::capture(&office);
    persistence.latest = saved.clone();
    if saved == persistence.saved {
        return;
    }
    if let Some(sender) = &persistence.sender {
        match sender.try_send(saved.clone()) {
            Ok(()) => persistence.saved = saved,
            Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Disconnected(_)) => {
                office.error = "Workspace saving stopped; drafts remain in this window.".into()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_round_trip_preserves_drafts_without_serializing_runtime_state()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = std::env::temp_dir().join(format!(
            "deskbound-workspace-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        let path = directory.join("workspace.json");
        let saved = SavedWorkspace {
            project: "/project".into(),
            selected_task: Some("task-1".into()),
            thread_drafts: BTreeMap::from([(
                "thread-1".into(),
                ThreadDraft {
                    message: "Keep this draft".into(),
                    ..default()
                },
            )]),
            ..default()
        };
        save_workspace(&path, &saved)?;
        save_workspace(&path, &saved)?;
        let decoded: SavedWorkspace = serde_json::from_slice(&fs::read(&path)?)?;
        assert!(decoded == saved);
        assert_eq!(fs::read_dir(&directory)?.count(), 1);
        fs::remove_dir_all(directory)?;
        Ok(())
    }
    #[test]
    fn dropping_persistence_flushes_the_latest_draft_to_disk()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = std::env::temp_dir().join(format!(
            "deskbound-workspace-flush-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        let path = directory.join("workspace.json");
        let mut office = Office::new("http://127.0.0.1".into(), false, false, None);
        let mut persistence = WorkspacePersistence::start(Some(path.clone()), &mut office);
        office.task_title = "Do not lose this request".into();
        persistence.latest = SavedWorkspace::capture(&office);
        drop(persistence);
        let saved: SavedWorkspace = serde_json::from_slice(&fs::read(path)?)?;
        assert_eq!(saved.task_title, office.task_title);
        fs::remove_dir_all(directory)?;
        Ok(())
    }
    #[test]
    fn restoring_legacy_preferences_uses_a_readable_default_text_scale() {
        let mut office = Office::new("http://127.0.0.1".into(), false, false, None);
        SavedWorkspace::default().restore(&mut office);
        assert_eq!(office.ui_scale, 1.);
        SavedWorkspace {
            ui_scale: 1.25,
            ..default()
        }
        .restore(&mut office);
        assert_eq!(office.ui_scale, 1.25);
    }
}
