use super::database::{Database, Dialect, Value};
use deskbound_protocol::application::{MessageKind, MessageOutputReference, RunId, ThreadMessage};

const MESSAGE_PREVIEW_BYTES: usize = 8192;

pub(crate) struct RecentHistory {
    pub(crate) messages: Vec<ThreadMessage>,
    pub(crate) has_older: bool,
}

pub(crate) fn recent_history(
    database: &mut Database,
    thread_id: &str,
    maximum_messages: usize,
) -> Result<RecentHistory, String> {
    let sql = match database.dialect() {
        Dialect::Sqlite => {
            "SELECT id,thread_id,task_id,sequence,kind,substr(CAST(text AS BLOB),1,?2),run_id,length(CAST(text AS BLOB)) FROM messages WHERE thread_id=?1 ORDER BY sequence DESC, rowid DESC LIMIT ?3"
        }
        Dialect::Postgres => {
            "SELECT id,thread_id,task_id,sequence,kind,substring(convert_to(text,'UTF8') from 1 for ?2::bigint::integer),run_id,octet_length(text) FROM messages WHERE thread_id=?1 ORDER BY sequence DESC, rowid DESC LIMIT ?3"
        }
    };
    let rows = database.query(
        sql,
        &[
            thread_id.into(),
            Value::try_from(MESSAGE_PREVIEW_BYTES as u64)?,
            Value::try_from(maximum_messages.saturating_add(1) as u64)?,
        ],
    )?;
    let mut messages = Vec::new();
    for row in rows {
        let total_bytes = row.unsigned(7)?;
        let text = readable_preview(row.bytes(5)?)?;
        let output = (total_bytes > text.len() as u64).then_some(MessageOutputReference {
            total_bytes,
            next_offset: text.len() as u64,
        });
        messages.push(ThreadMessage {
            id: row.text(0)?,
            run_id: RunId::parse(row.text(6)?)?,
            thread_id: row.text(1)?,
            task_id: row.text(2)?,
            sequence: row.unsigned(3)?,
            kind: serde_json::from_str::<MessageKind>(&row.text(4)?)
                .map_err(|error| error.to_string())?,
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
    database: &mut Database,
    thread_id: &str,
    task_id: &str,
    run_id: &RunId,
    sequence: u64,
    text: &str,
) -> Result<(), String> {
    database.execute(
        "INSERT INTO messages(id,thread_id,task_id,sequence,kind,text,run_id) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        &[
            crate::new_id().into(),
            thread_id.into(),
            task_id.into(),
            Value::try_from(sequence)?,
            serde_json::to_string(&MessageKind::User)
                .map_err(|error| error.to_string())?
                .into(),
            text.into(),
            run_id.as_str().into(),
        ],
    )?;
    Ok(())
}

pub(crate) fn register_scoped_credential(
    database: &mut Database,
    token: &str,
    task_id: &str,
) -> Result<(), String> {
    database.execute(
        "INSERT INTO principals(hash,task_id) VALUES(?1,?2)",
        &[crate::hash(token).into(), task_id.into()],
    )?;
    database.execute(
        "INSERT INTO session_credentials(task_id,token) VALUES(?1,?2)",
        &[task_id.into(), token.into()],
    )?;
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
        let mut database = crate::persistence::database::Database::open(
            &crate::persistence::database::Backend::Sqlite {
                path: ":memory:".into(),
            },
        )?;
        crate::persistence::initialize(&mut database)?;
        let run_id = RunId::parse("run-database-helper".into())?;
        for index in 0..5 {
            database.execute(
                "INSERT INTO messages(id,thread_id,task_id,sequence,kind,text,run_id) VALUES(?1,'thread','task',?2,?3,?4,?5)",
                &[
                    format!("message-{index}").into(),
                    index.into(),
                    serde_json::to_string(&MessageKind::User)?.into(),
                    format!("body {index}").into(),
                    run_id.as_str().into(),
                ],
            )?;
        }
        let history = recent_history(&mut database, "thread", 3)?;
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
