mod output;
pub(crate) mod workflow;

pub(crate) use output::{OutputPage, OutputViewer};

use crate::connection::Connection;
use bevy::prelude::Resource;
use deskbound_desktop::lifecycle::ServiceController;
use deskbound_protocol::application::*;
use deskbound_protocol::settings::{SettingsDocument, SettingsScope};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum WorkspaceView {
    #[default]
    Office,
    Work,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum AppRoute {
    #[default]
    Chief,
    Settings,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ThreadDraft {
    pub(crate) message: String,
    pub(crate) follow_up: String,
    pub(crate) base_revision: String,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingNote {
    pub(crate) thread_id: String,
    pub(crate) text: String,
    pub(crate) after_sequence: u64,
}

#[derive(Resource)]
pub(crate) struct Office {
    pub(crate) snapshot: Snapshot,
    pub(crate) thread_drafts: BTreeMap<String, ThreadDraft>,
    pub(crate) draft_thread: Option<String>,
    pub(crate) recent_projects: Vec<String>,
    pub(crate) workspace_view: WorkspaceView,
    pub(crate) task_details_open: bool,
    pub(crate) task_composer_open: bool,
    pub(crate) task_submission_pending: bool,
    pub(crate) agent_configuration_open: bool,
    pub(crate) selected_task: Option<String>,
    pub(crate) selected_agent: String,
    pub(crate) ui_scale: f32,
    pub(crate) reduced_motion: bool,
    pub(crate) list_only: bool,
    pub(crate) started: Instant,
    pub(crate) benchmark: Option<Duration>,
    pub(crate) messages: Vec<ThreadMessage>,
    pub(crate) has_more: bool,
    pub(crate) search: String,
    pub(crate) approval_to_open: Option<String>,
    pub(crate) pending_note: Option<PendingNote>,
    pub(crate) composer: String,
    pub(crate) project: String,
    pub(crate) task_title: String,
    pub(crate) error: String,
    pub(crate) connected: bool,
    pub(crate) configuration: Option<AgentConfiguration>,
    pub(crate) configuration_original: Option<AgentConfiguration>,
    pub(crate) configuration_dirty: bool,
    pub(crate) configuration_save_pending: bool,
    pub(crate) document_original: Option<Document>,
    pub(crate) document_dirty: bool,
    pub(crate) document_save_pending: bool,
    pub(crate) tab: usize,
    pub(crate) configuration_tab: usize,
    pub(crate) documents: Vec<String>,
    pub(crate) document: Option<Document>,
    pub(crate) document_path: String,
    pub(crate) service_url: String,
    pub(crate) status: String,
    pub(crate) follow_live: bool,
    pub(crate) output_viewer: OutputViewer,
    pub(crate) candidate_changes: Option<CandidateChanges>,
    pub(crate) candidate_diff: Option<CandidateDiff>,
    pub(crate) candidate_diff_request: Option<String>,
    pub(crate) application: Option<CandidateApplication>,
    pub(crate) verification_runs: Vec<VerificationRun>,
    pub(crate) verification_output: Option<VerificationPage>,
    pub(crate) verification_output_request: Option<String>,
    pub(crate) continuation_pending: Option<String>,
    pub(crate) continuation_title: String,
    pub(crate) continuation_base: String,
    pub(crate) selected_delivery: Option<String>,
    pub(crate) route: AppRoute,
    pub(crate) workflow: workflow::WorkspaceState,
    pub(crate) settings_document: Option<SettingsDocument>,
    pub(crate) project_settings_document: Option<SettingsDocument>,
    pub(crate) settings_group: usize,
    pub(crate) settings_dirty: bool,
    pub(crate) settings_global_dirty: bool,
    pub(crate) settings_project_dirty: bool,
    pub(crate) settings_request_pending: bool,
    pub(crate) settings_pending_scope: Option<SettingsScope>,
    pub(crate) provider_capabilities: Option<String>,
    pub(crate) provider_usage: Vec<deskbound_protocol::workflow::ProviderUsage>,
    pub(crate) provider_capabilities_requested: bool,
    pub(crate) update_restart_requested: bool,
    pub(crate) update_deferred: bool,
    pub(crate) update_installing: bool,
}

impl Office {
    pub(crate) fn new(
        service_url: String,
        reduced_motion: bool,
        list_only: bool,
        benchmark: Option<Duration>,
    ) -> Self {
        Self {
            snapshot: Snapshot::default(),
            thread_drafts: BTreeMap::new(),
            draft_thread: None,
            recent_projects: Vec::new(),
            workspace_view: WorkspaceView::Work,
            task_details_open: true,
            task_composer_open: false,
            task_submission_pending: false,
            agent_configuration_open: false,
            selected_task: None,
            selected_agent: "builder".into(),
            ui_scale: 1.,
            reduced_motion,
            list_only,
            started: Instant::now(),
            benchmark,
            messages: Vec::new(),
            has_more: false,
            search: String::new(),
            approval_to_open: None,
            pending_note: None,
            composer: String::new(),
            project: String::new(),
            task_title: String::new(),
            error: String::new(),
            connected: false,
            configuration: None,
            configuration_original: None,
            configuration_dirty: false,
            configuration_save_pending: false,
            document_original: None,
            document_dirty: false,
            document_save_pending: false,
            tab: 0,
            configuration_tab: 1,
            documents: Vec::new(),
            document: None,
            document_path: "AGENTS.md".into(),
            service_url,
            status: String::new(),
            follow_live: true,
            output_viewer: OutputViewer::default(),
            candidate_changes: None,
            candidate_diff: None,
            candidate_diff_request: None,
            application: None,
            verification_runs: Vec::new(),
            verification_output: None,
            verification_output_request: None,
            continuation_pending: None,
            continuation_title: String::new(),
            continuation_base: String::new(),
            selected_delivery: None,
            route: AppRoute::Chief,
            workflow: workflow::WorkspaceState::default(),
            settings_document: None,
            project_settings_document: None,
            settings_group: 0,
            settings_dirty: false,
            settings_global_dirty: false,
            settings_project_dirty: false,
            settings_request_pending: false,
            settings_pending_scope: None,
            provider_capabilities: None,
            provider_usage: Vec::new(),
            provider_capabilities_requested: false,
            update_restart_requested: false,
            update_deferred: false,
            update_installing: false,
        }
    }

    pub(crate) fn confirm_note(&mut self, messages: &[ThreadMessage]) {
        let Some(pending) = self.pending_note.as_ref() else {
            return;
        };
        if !messages.iter().any(|message| {
            message.thread_id == pending.thread_id
                && message.sequence > pending.after_sequence
                && message.text == pending.text
                && message.kind == MessageKind::User
        }) {
            return;
        }
        if self.draft_thread.as_deref() == Some(&pending.thread_id) && self.composer == pending.text
        {
            self.composer.clear();
        }
        if let Some(draft) = self.thread_drafts.get_mut(&pending.thread_id) {
            if draft.message == pending.text {
                draft.message.clear();
            }
        }
        self.pending_note = None;
    }

    pub(crate) fn reconcile_draft(&mut self) {
        self.restore_thread_draft(self.selected_thread());
    }

    fn restore_thread_draft(&mut self, thread: Option<String>) {
        if thread == self.draft_thread {
            return;
        }
        if let Some(previous) = self.draft_thread.take() {
            self.thread_drafts.insert(
                previous,
                ThreadDraft {
                    message: std::mem::take(&mut self.composer),
                    follow_up: std::mem::take(&mut self.continuation_title),
                    base_revision: std::mem::take(&mut self.continuation_base),
                },
            );
        }
        let draft = thread
            .as_ref()
            .and_then(|id| self.thread_drafts.get(id))
            .cloned()
            .unwrap_or_default();
        self.composer = draft.message;
        self.continuation_title = draft.follow_up;
        self.continuation_base = draft.base_revision;
        self.draft_thread = thread;
    }

    pub(crate) fn remember_project(&mut self, project: String) {
        if project.trim().is_empty() {
            return;
        }
        self.recent_projects.retain(|existing| existing != &project);
        self.recent_projects.insert(0, project);
        self.recent_projects.truncate(8);
    }

    pub(crate) fn task(&self) -> Option<&TaskRecord> {
        self.selected_task
            .as_ref()
            .and_then(|id| self.snapshot.tasks.iter().find(|task| task.id == *id))
    }
    pub(crate) fn selected_thread(&self) -> Option<String> {
        self.task().map(|task| task.thread_id.clone())
    }
    pub(crate) fn request_history(
        &self,
        network: &Network,
        before: Option<u64>,
    ) -> Result<(), String> {
        if let Some(thread_id) = self.selected_thread() {
            network.send(Command::ReadThread {
                thread_id,
                before,
                limit: 80,
                search: self.search.clone(),
            })?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VerificationPage {
    pub(crate) verification_id: String,
    pub(crate) offset: u64,
    pub(crate) next_offset: Option<u64>,
    pub(crate) total_bytes: u64,
    pub(crate) text: String,
}

#[derive(Resource)]
pub(crate) struct Lifecycle(pub(crate) std::sync::Arc<Mutex<ServiceController>>);

#[derive(Resource, Clone)]
pub(crate) struct UpdateService(pub(crate) deskbound_desktop::updater::Updater);

impl UpdateService {
    pub(crate) fn new(data_directory: std::path::PathBuf) -> Self {
        Self(deskbound_desktop::updater::Updater::new(data_directory))
    }
}

impl Lifecycle {
    pub(crate) fn new(controller: ServiceController) -> Self {
        Self(std::sync::Arc::new(Mutex::new(controller)))
    }
}

#[derive(Resource, Default)]
pub(crate) struct Shutdown {
    pub(crate) prompt: Option<ShutdownPrompt>,
    pub(crate) message: String,
}

#[derive(Debug, Clone)]
pub(crate) struct ShutdownPrompt {
    pub(crate) active: ActiveWork,
    pub(crate) force: bool,
}

#[derive(Resource)]
pub(crate) struct Network(Mutex<Connection>);
impl Network {
    pub(crate) fn start(url: String, token: String) -> Self {
        Self(Mutex::new(Connection::start(url, token)))
    }

    pub(crate) fn drain(&self) -> Vec<Result<Response, String>> {
        let Ok(mut connection) = self.0.lock() else {
            return Vec::new();
        };
        connection.drain()
    }

    pub(crate) fn is_connected(&self) -> bool {
        self.0
            .lock()
            .is_ok_and(|connection| connection.is_connected())
    }

    pub(crate) fn send(&self, command: Command) -> Result<String, String> {
        self.0
            .lock()
            .map_err(|_| "Network lock poisoned")?
            .send(command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_threads_preserves_each_unsent_message_and_follow_up() {
        let mut office = Office::new("http://127.0.0.1".into(), false, false, None);
        office.restore_thread_draft(Some("first".into()));
        office.composer = "First message".into();
        office.continuation_title = "First follow-up".into();
        office.restore_thread_draft(Some("second".into()));
        assert!(office.composer.is_empty());
        assert!(office.continuation_title.is_empty());
        office.composer = "Second message".into();
        office.restore_thread_draft(Some("first".into()));
        assert_eq!(office.composer, "First message");
        assert_eq!(office.continuation_title, "First follow-up");
        office.restore_thread_draft(Some("second".into()));
        assert_eq!(office.composer, "Second message");
    }
    #[test]
    fn notes_clear_only_after_a_new_record_for_the_correct_thread() -> Result<(), String> {
        let mut office = Office::new("http://127.0.0.1".into(), false, false, None);
        office.restore_thread_draft(Some("thread".into()));
        office.composer = "Keep this note".into();
        office.pending_note = Some(PendingNote {
            thread_id: "thread".into(),
            text: office.composer.clone(),
            after_sequence: 10,
        });
        let mut message = ThreadMessage {
            id: "message".into(),
            run_id: RunId::parse("run".into())?,
            thread_id: "thread".into(),
            task_id: "task".into(),
            sequence: 10,
            kind: MessageKind::User,
            text: office.composer.clone(),
            output: None,
        };
        office.confirm_note(&[message.clone()]);
        assert!(office.pending_note.is_some());
        message.sequence = 11;
        message.thread_id = "other".into();
        office.confirm_note(&[message.clone()]);
        assert!(!office.composer.is_empty());
        message.thread_id = "thread".into();
        office.confirm_note(&[message]);
        assert!(office.pending_note.is_none());
        assert!(office.composer.is_empty());
        Ok(())
    }
}
