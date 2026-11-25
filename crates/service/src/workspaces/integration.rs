use deskbound_protocol::application::CandidateRevision;
use std::path::{Path, PathBuf};

#[allow(
    dead_code,
    reason = "the delivery effect worker consumes these fields once integration is implemented"
)]
pub(crate) struct IntegratedCandidate {
    pub worktree: PathBuf,
    pub revision: CandidateRevision,
}

pub(crate) fn integrate(
    _project: &Path,
    _data_dir: &Path,
    _planner_task_id: &str,
    _attempt: u8,
    _base_revision: &str,
    _builder_revisions: &[(String, CandidateRevision)],
) -> Result<IntegratedCandidate, String> {
    Err("Delivery integration is not implemented".into())
}
