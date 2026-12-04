use deskbound_protocol::application::{MessageKind, MessageOutputReference, RunId, ThreadMessage};
use rusqlite::{Connection, params};

const MESSAGE_PREVIEW_BYTES: usize = 8192;

pub(crate) struct RecentHistory {
    pub(crate) messages: Vec<ThreadMessage>,
    pub(crate) has_older: bool,
}

pub(crate) fn recent_history(
    database: &Connection,
    thread_id: &str,
    maximum_messages: usize,
) -> Result<RecentHistory, String> {
    let mut statement = database
        .prepare(
            "SELECT id,thread_id,task_id,sequence,kind,substr(CAST(text AS BLOB),1,?2),run_id,length(CAST(text AS BLOB)) FROM messages WHERE thread_id=?1 ORDER BY sequence DESC, rowid DESC LIMIT ?3",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(
            params![
                thread_id,
                MESSAGE_PREVIEW_BYTES,
                maximum_messages.saturating_add(1)
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, u64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Vec<u8>>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, u64>(7)?,
                ))
            },
        )
        .map_err(|error| error.to_string())?;
    let mut messages = Vec::new();
    for row in rows {
        let (id, thread_id, task_id, sequence, kind, preview, run_id, total_bytes) =
            row.map_err(|error| error.to_string())?;
        let text = readable_preview(preview)?;
        let output = (total_bytes > text.len() as u64).then_some(MessageOutputReference {
            total_bytes,
            next_offset: text.len() as u64,
        });
        messages.push(ThreadMessage {
            id,
            run_id: RunId::parse(run_id)?,
            thread_id,
            task_id,
            sequence,
            kind: serde_json::from_str::<MessageKind>(&kind).map_err(|error| error.to_string())?,
            text,
            output,
        });
    }
    let has_older = messages.len() > maximum_messages;
    messages.truncate(maximum_messages);
    messages.reverse();
    Ok(RecentHistory {
        messages,
        has_older,
    })
}

pub(crate) fn insert_user_message(
    database: &Connection,
    thread_id: &str,
    task_id: &str,
    run_id: &RunId,
    sequence: u64,
    text: &str,
) -> Result<(), String> {
    database
        .execute(
            "INSERT INTO messages(id,thread_id,task_id,sequence,kind,text,run_id) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                crate::new_id(),
                thread_id,
                task_id,
                sequence,
                serde_json::to_string(&MessageKind::User).map_err(|error| error.to_string())?,
                text,
                run_id.as_str(),
            ],
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
}

pub(crate) fn register_scoped_credential(
    database: &Connection,
    token: &str,
    task_id: &str,
) -> Result<(), String> {
    database
        .execute(
            "INSERT INTO principals(hash,task_id) VALUES(?1,?2)",
            params![crate::hash(token), task_id],
        )
        .map_err(|error| error.to_string())?;
    database
        .execute(
            "INSERT INTO session_credentials(task_id,token) VALUES(?1,?2)",
            params![task_id, token],
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn readable_preview(mut preview: Vec<u8>) -> Result<String, String> {
    let valid_bytes =
        std::str::from_utf8(&preview).map_or_else(|error| error.valid_up_to(), |_| preview.len());
    preview.truncate(valid_bytes);
    String::from_utf8(preview).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::{readable_preview, recent_history};

    #[test]
    fn previews_end_on_a_character_boundary() {
        let mut preview = "€".repeat(3000).into_bytes();
        preview.truncate(8192);
        assert_eq!(readable_preview(preview).map(|text| text.len()), Ok(8190));
        assert_eq!(readable_preview("plain".into()).as_deref(), Ok("plain"));
        assert!(readable_preview(vec![0xf0, 0x9f]).is_ok());
    }

    #[test]
    fn recent_history_orders_ascending_and_reports_older_messages()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        use deskbound_protocol::application::{MessageKind, RunId};
        let database = rusqlite::Connection::open_in_memory()?;
        crate::persistence::initialize(&database)?;
        let run_id = RunId::parse("run-database-helper".into())?;
        for index in 0..5 {
            database.execute(
                "INSERT INTO messages(id,thread_id,task_id,sequence,kind,text,run_id) VALUES(?1,'thread','task',?2,?3,?4,?5)",
                rusqlite::params![
                    format!("message-{index}"),
                    index,
                    serde_json::to_string(&MessageKind::User)?,
                    format!("body {index}"),
                    run_id.as_str(),
                ],
            )?;
        }
        let history = recent_history(&database, "thread", 3)?;
        assert!(history.has_older);
        assert_eq!(
            history
                .messages
                .iter()
                .map(|message| message.sequence)
                .collect::<Vec<_>>(),
            [2, 3, 4]
        );
        assert!(
            history
                .messages
                .iter()
                .all(|message| message.output.is_none())
        );
        Ok(())
    }
}
