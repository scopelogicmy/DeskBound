use deskbound_protocol::application::{Response, Snapshot};
use rusqlite::Connection;

pub(crate) fn continue_conversation(
    database: &Connection,
    snapshot: &mut Snapshot,
    thread_id: &str,
    title: &str,
    base_revision: Option<&str>,
) -> Result<Response, String> {
    let _ = (database, snapshot, thread_id, title, base_revision);
    Err("Conversation continuation is not implemented".into())
}
