use deskbound_protocol::application::{CandidateChanges, CandidateDiff, TaskRecord};

pub(crate) fn inspect(
    task: &TaskRecord,
    path_offset: usize,
    path_limit: usize,
) -> Result<CandidateChanges, String> {
    let _ = (task, path_offset, path_limit);
    Err("Candidate inspection is not implemented".into())
}

pub(crate) fn diff(task: &TaskRecord, offset: u64, limit: usize) -> Result<CandidateDiff, String> {
    let _ = (task, offset, limit);
    Err("Candidate diff is not implemented".into())
}
