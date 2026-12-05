use deskbound_protocol::{
    application::{Snapshot, ThreadMessage},
    workflow::{
        ArtifactPage, ArtifactReference, EvidenceHit, HandoffPackage, JobRecord, ObjectiveRecord,
    },
};
use std::collections::BTreeMap;

#[derive(Debug, Default)]
pub(crate) struct WorkspaceState {
    pub(crate) objectives: Vec<ObjectiveRecord>,
    pub(crate) jobs: Vec<JobRecord>,
    pub(crate) selected_objective: Option<String>,
    pub(crate) selected_job: Option<String>,
    pub(crate) board_offset: usize,
    pub(crate) next_board_offset: Option<usize>,
    pub(crate) board_sequence: Option<u64>,
    pub(crate) requested_board_sequence: Option<u64>,
    pub(crate) objective_goal: String,
    pub(crate) objective_project: String,
    pub(crate) objective_form_open: bool,
    pub(crate) objective_pending: bool,
    pub(crate) chief_message: String,
    pub(crate) chief_drafts: BTreeMap<String, String>,
    pub(crate) chief_submission_pending: bool,
    pub(crate) chief_thread_id: Option<String>,
    pub(crate) inspected_thread_id: Option<String>,
    pub(crate) inspected_messages: Vec<ThreadMessage>,
    pub(crate) chief_history_sequence: Option<u64>,
    pub(crate) evidence_query: String,
    pub(crate) evidence_hits: Vec<EvidenceHit>,
    pub(crate) evidence_next_offset: Option<usize>,
    pub(crate) selected_artifact: Option<ArtifactReference>,
    pub(crate) artifact_page: Option<ArtifactPage>,
    pub(crate) artifact_next_offset: Option<u64>,
    pub(crate) handoff: Option<HandoffPackage>,
    pub(crate) detail_tab: usize,
}

impl WorkspaceState {
    pub(crate) fn selected_objective(&self) -> Option<&ObjectiveRecord> {
        self.selected_objective
            .as_ref()
            .and_then(|id| self.objectives.iter().find(|objective| objective.id == *id))
    }

    pub(crate) fn selected_job(&self) -> Option<&JobRecord> {
        self.selected_job
            .as_ref()
            .and_then(|id| self.jobs.iter().find(|job| job.id == *id))
    }

    pub(crate) fn reconcile_snapshot(&mut self, snapshot: &Snapshot) -> Option<String> {
        if self.selected_objective.is_none() {
            self.selected_objective = self.objectives.last().map(|objective| objective.id.clone());
        }
        let thread_id = self
            .selected_objective()
            .and_then(|objective| objective.chief_task_id.as_ref())
            .and_then(|task_id| snapshot.tasks.iter().find(|task| task.id == *task_id))
            .map(|task| task.thread_id.clone());
        if thread_id != self.chief_thread_id {
            self.chief_thread_id = thread_id.clone();
            self.chief_history_sequence = None;
            self.inspected_thread_id = None;
            self.inspected_messages.clear();
        }
        thread_id
    }

    pub(crate) fn replace_board(
        &mut self,
        objectives: Vec<ObjectiveRecord>,
        jobs: Vec<JobRecord>,
        next_offset: Option<usize>,
        snapshot: &Snapshot,
    ) -> Option<String> {
        let prior_selection = self.selected_objective.clone();
        for objective in objectives {
            if let Some(existing) = self
                .objectives
                .iter_mut()
                .find(|existing| existing.id == objective.id)
            {
                *existing = objective;
            } else {
                self.objectives.push(objective);
            }
        }
        self.jobs = jobs;
        if !self.selected_objective.as_ref().is_some_and(|selected| {
            self.objectives
                .iter()
                .any(|objective| &objective.id == selected)
        }) {
            self.selected_objective = prior_selection
                .filter(|selected| {
                    self.objectives
                        .iter()
                        .any(|objective| &objective.id == selected)
                })
                .or_else(|| self.objectives.last().map(|objective| objective.id.clone()));
        }
        if !self
            .selected_job
            .as_ref()
            .is_some_and(|selected| self.jobs.iter().any(|job| &job.id == selected))
        {
            self.selected_job = self.jobs.first().map(|job| job.id.clone());
        }
        self.next_board_offset = next_offset;
        self.board_sequence = Some(snapshot.sequence);
        self.reconcile_snapshot(snapshot)
    }

    pub(crate) fn select_objective(&mut self, objective_id: String) {
        if let Some(current) = &self.selected_objective {
            if !self.chief_message.is_empty() {
                self.chief_drafts
                    .insert(current.clone(), std::mem::take(&mut self.chief_message));
            }
        }
        self.selected_objective = Some(objective_id);
        self.chief_message = self
            .selected_objective
            .as_ref()
            .and_then(|id| self.chief_drafts.remove(id))
            .unwrap_or_default();
        self.selected_job = None;
        self.board_offset = 0;
        self.next_board_offset = None;
        self.chief_thread_id = None;
        self.chief_history_sequence = None;
        self.inspected_thread_id = None;
        self.inspected_messages.clear();
        self.evidence_hits.clear();
        self.selected_artifact = None;
        self.artifact_page = None;
        self.handoff = None;
    }

    pub(crate) fn begin_new_objective(&mut self) {
        if let Some(current) = &self.selected_objective {
            if !self.chief_message.is_empty() {
                self.chief_drafts
                    .insert(current.clone(), std::mem::take(&mut self.chief_message));
            }
        }
        self.selected_objective = None;
        self.chief_thread_id = None;
        self.selected_job = None;
        self.inspected_thread_id = None;
        self.inspected_messages.clear();
        self.objective_form_open = true;
        self.objective_goal.clear();
        self.evidence_hits.clear();
        self.selected_artifact = None;
        self.artifact_page = None;
        self.handoff = None;
    }

    pub(crate) fn replace_job(&mut self, job: JobRecord) {
        if let Some(existing) = self.jobs.iter_mut().find(|existing| existing.id == job.id) {
            *existing = job;
        } else {
            self.jobs.push(job);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deskbound_protocol::{
        application::Snapshot,
        workflow::{JobDraft, JobState, WorkflowRole},
    };

    #[test]
    fn board_keeps_selection_when_page_refreshes() {
        let selected = objective("selected");
        let mut state = WorkspaceState {
            selected_objective: Some(selected.id.clone()),
            ..Default::default()
        };
        state.replace_board(
            vec![selected.clone()],
            vec![job("job-one", &selected.id)],
            None,
            &Snapshot::default(),
        );
        assert_eq!(state.selected_objective.as_deref(), Some("selected"));
        assert_eq!(state.selected_job.as_deref(), Some("job-one"));
    }

    fn objective(id: &str) -> ObjectiveRecord {
        ObjectiveRecord {
            id: id.into(),
            request: deskbound_protocol::workflow::ObjectiveRequest {
                goal: "A durable test objective".into(),
                project_path: "/project".into(),
                boundary: Default::default(),
            },
            chief_task_id: None,
            clarification: None,
            created_sequence: 1,
        }
    }

    fn job(id: &str, objective_id: &str) -> JobRecord {
        JobRecord {
            id: id.into(),
            draft: JobDraft {
                objective_id: objective_id.into(),
                title: "Inspect evidence".into(),
                role: WorkflowRole::Scout,
                dependencies: Vec::new(),
                spec_revision: None,
                review_of: None,
                instructions: String::new(),
            },
            state: JobState::Ready,
            owner_task_id: None,
            attempt: 0,
            handoff_id: None,
            review_handoff_id: None,
            created_sequence: 1,
        }
    }
}
