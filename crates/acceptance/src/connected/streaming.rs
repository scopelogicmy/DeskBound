use super::{Client, Result};
use deskbound_protocol::application::*;
use serde_json::json;
use std::{fs, path::Path, thread, time::Duration};

#[derive(Default)]
pub(super) struct ScenarioEvidence {
    pub message_id: String,
    pub duplicate_updates: usize,
    pub interrupted: bool,
    pub large_output_bytes: usize,
    pub tool_exit_codes: Vec<i32>,
}

pub(super) fn exercise(
    client: &Client,
    task: &TaskRecord,
    report: &Path,
    evidence: &mut ScenarioEvidence,
) -> Result<()> {
    let stream_id = client.id();
    evidence.message_id = stream_id.clone();
    let bursts = [
        "overlapping burst: ",
        "pause preserved: ",
        "stream complete",
    ];
    for (index, text) in bursts.iter().enumerate() {
        client.mcp(
            "report_message",
            Command::ReportMessage {
                task_id: task.id.clone(),
                message_id: stream_id.clone(),
                kind: MessageKind::Assistant,
                text: (*text).into(),
                append: true,
            },
        )?;
        if index != bursts.len() - 1 {
            thread::sleep(Duration::from_millis(18));
        }
    }

    let duplicate_id = client.id();
    let append = Request {
        command_id: duplicate_id.clone(),
        command: Command::ReportMessage {
            task_id: task.id.clone(),
            message_id: stream_id.clone(),
            kind: MessageKind::Assistant,
            text: " once".into(),
            append: true,
        },
    };
    client.mcp_request("report_message", append.clone())?;
    client.mcp_request("report_message", append)?;
    let messages = match client.mcp(
        "read_thread",
        Command::ReadThread {
            thread_id: task.thread_id.clone(),
            before: None,
            limit: 200,
            search: String::new(),
        },
    )? {
        Response::Messages { messages, .. } => messages,
        _ => return Err("Expected thread messages after duplicate delivery".into()),
    };
    let stored = messages
        .iter()
        .find(|message| message.id == stream_id)
        .ok_or("Streamed message missing")?;
    if stored.text.matches(" once").count() != 1 {
        return Err("Duplicate command delivery changed text more than once".into());
    }
    evidence.duplicate_updates = 1;

    let interrupted_id = client.id();
    client.mcp(
        "report_message",
        Command::ReportMessage {
            task_id: task.id.clone(),
            message_id: interrupted_id.clone(),
            kind: MessageKind::Assistant,
            text: "Partial output; interrupted before completion.".into(),
            append: false,
        },
    )?;
    evidence.interrupted = true;

    let output = client.checked(
        task,
        report,
        "python3",
        &[
            "-c",
            "import sys; sys.stdout.buffer.write(b'x' * (256 * 1024))",
        ],
    )?;
    if output.stdout.len() != 256 * 1024 || output.stdout.iter().any(|byte| *byte != b'x') {
        return Err("Large-output command did not produce the expected bytes".into());
    }
    evidence.large_output_bytes = output.stdout.len();
    let messages = match client.mcp(
        "read_thread",
        Command::ReadThread {
            thread_id: task.thread_id.clone(),
            before: None,
            limit: 200,
            search: "xxxxxxxx".into(),
        },
    )? {
        Response::Messages {
            messages,
            has_more: false,
        } => messages,
        _ => return Err("Large tool output was not available in the bounded thread page".into()),
    };
    let mut recorded_bytes = 0;
    for message in messages.iter().filter(|message| {
        matches!(&message.kind, MessageKind::Tool { operation, exit_code: Some(0), .. } if operation.starts_with("python3 -c import sys;"))
    }) {
        if message.text.bytes().any(|byte| byte != b'x') { return Err("Recorded output preview differs from actual output".into()); }
        recorded_bytes += message.text.len();
        let mut next = message.output.as_ref().map(|output| output.next_offset);
        while let Some(offset) = next {
            let Response::MessageOutput { text, next_offset, run_id, .. } = client.mcp("read_message_output", Command::ReadMessageOutput {
                message_id: message.id.clone(), offset, limit: 64 * 1024,
            })? else { return Err("Expected recorded message output page".into()); };
            if run_id != task.run_id || text.bytes().any(|byte| byte != b'x') || next_offset.is_some_and(|next| next <= offset) {
                return Err("Recorded output page attribution, content, or cursor is invalid".into());
            }
            recorded_bytes += text.len();
            next = next_offset;
        }
    }
    if recorded_bytes != evidence.large_output_bytes {
        return Err("Recorded large tool output differs from the actual process output".into());
    }
    fs::write(
        report.join(format!("streaming-{}.json", task.id)),
        serde_json::to_vec_pretty(
            &json!({"task_id":task.id,"thread_id":task.thread_id,"stream_message_id":stream_id,"duplicate_command_id":duplicate_id,"duplicate_delivery_updates":evidence.duplicate_updates,"interrupted_message_id":interrupted_id,"scripted_interruption_notice_recorded":evidence.interrupted,"large_output_bytes":evidence.large_output_bytes,"large_output_chunk_bytes":32*1024,"tool_exit_codes":evidence.tool_exit_codes}),
        )?,
    )?;
    Ok(())
}
