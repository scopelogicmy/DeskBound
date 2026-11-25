use deskbound_protocol::application::{
    CandidateApplication, CandidateRevision, Snapshot, TaskRecord,
};
use rusqlite::Connection;

pub(crate) fn apply(
    database: &mut Connection,
    snapshot: &Snapshot,
    task: &TaskRecord,
    candidate_revision: &CandidateRevision,
    expected_branch: &str,
    expected_head: &str,
) -> Result<CandidateApplication, String> {
    let _ = (
        database,
        snapshot,
        task,
        candidate_revision,
        expected_branch,
        expected_head,
    );
    Err("Candidate application is not implemented".into())
}

pub(crate) fn reconcile(database: &mut Connection) -> Result<(), String> {
    let _ = database;
    Ok(())
}
